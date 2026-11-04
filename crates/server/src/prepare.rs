// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Prepare VM images through the installed vm CLI before applying a stack.
use super::{Service, document};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeSet, fmt, path::Path, process::ExitStatus};
use vmctl_vis_api::Stack;
use vmctl_vis_core::schema::VmImage;

#[derive(Debug)]
pub(super) struct CommandFailure {
    pub command: String,
    pub status: ExitStatus,
    pub stderr: String,
}
impl fmt::Display for CommandFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "vm {} failed ({}): {}",
            self.command,
            self.status,
            self.stderr.trim()
        )
    }
}
impl std::error::Error for CommandFailure {}

// vm currently exposes human diagnostics, not structured CLI errors. Only
// recover from these specific diagnostics; permissions, corrupt catalogs,
// transport failures, and other errors must never look like cache misses.
fn field<'a>(error: &'a anyhow::Error, summary: &str, label: &str) -> Option<&'a str> {
    let failure = error.downcast_ref::<CommandFailure>()?;
    if !matches!(failure.status.code(), Some(1 | 2)) {
        return None;
    }
    let mut lines = failure.stderr.trim().lines();
    if lines.next()?.strip_prefix("vm: ")? != summary {
        return None;
    }
    lines.find_map(|line| {
        line.strip_prefix("  ")?
            .strip_prefix(label)?
            .strip_prefix(": ")
    })
}

pub(super) fn quote(value: &str) -> String {
    if !value.is_empty()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_./:@%+=,-".contains(&c))
    {
        value.to_owned()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

impl Service {
    pub(super) async fn prepare_images(&self, stack: &Stack) -> Result<()> {
        let path = stack
            .path
            .as_deref()
            .context("Up requires a saved manifest")?;
        let doc = document(Path::new(path))?;
        ensure!(
            doc.name() == stack.name,
            "manifest stack name changed; refresh before operating"
        );
        self.log(&stack.id, "Preparing stack images…\n").await;
        self.action_command(
            &["stack", "validate", "-f", path],
            Some(&doc.base),
            &stack.id,
        )
        .await?;

        let mut builds: BTreeSet<String> = doc.config.images.keys().cloned().collect();
        let mut images = BTreeSet::new();
        for (name, vm) in &doc.config.vms {
            let tag = match &vm.image {
                VmImage::Tag(tag) => tag.clone(),
                VmImage::Build(build) => {
                    let tag = build
                        .tag
                        .clone()
                        .unwrap_or_else(|| format!("{}/{name}", doc.name()));
                    builds.insert(tag.clone());
                    tag
                }
            };
            images.insert(tag);
        }
        images.extend(builds.iter().cloned());
        let mut preparation = Preparation {
            service: self,
            stack,
            path,
            cwd: &doc.base,
            builds,
            ready: BTreeSet::new(),
            active: BTreeSet::new(),
        };
        for image in images {
            preparation.image(&image).await?;
        }
        ensure!(
            document(Path::new(path))?.config == doc.config,
            "the saved manifest changed while preparing images; run Up again to apply the updated file"
        );
        self.log(&stack.id, "Image preparation complete.\n").await;
        Ok(())
    }
}

struct Preparation<'a> {
    service: &'a Service,
    stack: &'a Stack,
    path: &'a str,
    cwd: &'a Path,
    builds: BTreeSet<String>,
    ready: BTreeSet<String>,
    active: BTreeSet<String>,
}
impl Preparation<'_> {
    async fn run(&self, args: &[&str]) -> Result<String> {
        self.service
            .action_command(args, Some(self.cwd), &self.stack.id)
            .await
    }

    async fn note(&self, message: &str) {
        self.service
            .log(&self.stack.id, &format!("{message}\n"))
            .await;
    }

    async fn image(&mut self, reference: &str) -> Result<()> {
        if self.ready.contains(reference) {
            return Ok(());
        }
        ensure!(
            self.active.insert(reference.into()),
            "image build dependency cycle involving {reference}"
        );
        if self.builds.contains(reference) {
            self.note(&format!("Building {reference} if its inputs changed…"))
                .await;
            let mut parents = BTreeSet::new();
            loop {
                match self
                    .run(&["stack", "build", "-f", self.path, "--", reference])
                    .await
                {
                    Ok(_) => break,
                    Err(error) => {
                        let parent =
                            field(&error, "image recipe parent is unavailable", "parent image")
                                .map(str::to_owned);
                        let Some(parent) = parent else {
                            return Err(error);
                        };
                        if !parents.insert(parent.clone()) {
                            return Err(
                                error.context("parent image remains unavailable after preparation")
                            );
                        }
                        self.note(&format!(
                            "Preparing missing parent {parent} for {reference}…"
                        ))
                        .await;
                        Box::pin(self.image(&parent)).await?;
                        self.note(&format!("Retrying build of {reference}…")).await;
                    }
                }
            }
        } else {
            self.note(&format!("Checking cached image {reference}…"))
                .await;
            match self.run(&["image", "layers", "--", reference]).await {
                Ok(_) => self.note(&format!("Using cached image {reference}.")).await,
                Err(error)
                    if field(&error, "image not found", "requested image") == Some(reference) =>
                {
                    self.note(&format!("Pulling missing image {reference}…"))
                        .await;
                    if let Err(error) = self
                        .run(&["pull", "--tag", reference, "--", reference])
                        .await
                    {
                        if field(&error, "registry reference is invalid", "problem")
                            == Some("registry reference must include an explicit registry host")
                        {
                            return Err(error.context(format!(
                                "No download source is configured for {reference}. Use a registry-qualified image name or set default-registry in the backend's .vm.cfg, then run Up again."
                            )));
                        }
                        return Err(error);
                    }
                    self.run(&["image", "layers", "--", reference])
                        .await
                        .with_context(|| {
                            format!(
                                "prepared image {reference} is not available in the stack's catalog"
                            )
                        })?;
                    self.note(&format!("Image {reference} is ready.")).await;
                }
                Err(error) => return Err(error),
            }
        }
        self.active.remove(reference);
        self.ready.insert(reference.into());
        Ok(())
    }
}
