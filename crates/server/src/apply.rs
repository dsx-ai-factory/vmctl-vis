// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Save the reviewed editor model before the existing restart workflow.
use super::{ApiError, Service};
use anyhow::{Context, Result, ensure};
use std::{io::Write, path::Path};
use vmctl_viz_api::{ApplyRequest, Stack};
use vmctl_viz_core::document::read_manifest;
use vmctl_viz_core::{Document, comparison, schema};

impl Service {
    pub(super) async fn save_draft(&self, stack: &Stack, draft: ApplyRequest) -> Result<String> {
        let path = Path::new(stack.path.as_deref().context(ApiError::conflict(
            "Connect a host manifest before applying",
        ))?);
        let path = std::fs::canonicalize(path).map_err(|e| ApiError::manifest(e.into()))?;
        let original = read_manifest(&path).map_err(ApiError::manifest)?;
        let current = Document::new(
            schema::from_yaml(
                std::str::from_utf8(&original)
                    .context(ApiError::conflict("Host file is not UTF-8"))?,
            )
            .context(ApiError::conflict("Host file is invalid"))?,
            path.parent().context("Host file has no parent")?.into(),
        );
        ensure!(
            current.name() == stack.name,
            ApiError::conflict("Host file now names another stack; reopen it before applying")
        );
        ensure!(
            comparison::revision(&current.config) == draft.expected_revision,
            ApiError::conflict(
                "Host file changed since this review. Review the latest state and retry."
            )
        );
        let config = schema::from_yaml(&draft.yaml).map_err(ApiError::invalid)?;
        let next = Document::new(config, current.base.clone());
        ensure!(
            next.name() == stack.name,
            ApiError::invalid("Applying cannot rename a connected stack")
        );

        // A sibling file preserves the manifest's relative asset paths and
        // implicit stack name. Validate before replacing anything or stopping VMs.
        let mut file = tempfile::Builder::new()
            .prefix(".vmctl-viz-apply-")
            .suffix(".yaml")
            .tempfile_in(&current.base)?;
        file.write_all(draft.yaml.as_bytes())?;
        file.as_file_mut()
            .set_permissions(std::fs::metadata(&path)?.permissions())?;
        file.as_file_mut().sync_all()?;
        self.command(
            &[
                "stack",
                "validate",
                "-f",
                file.path().to_str().context("Host path is not UTF-8")?,
            ],
            Some(&current.base),
            None,
            self.config.read_timeout,
        )
        .await
        .map_err(|error| {
            // vmctl reserves exit 2 for invalid input. Other failures do not
            // establish that the draft is invalid (e.g. permissions or a crash).
            if error
                .downcast_ref::<super::prepare::CommandFailure>()
                .is_some_and(|failure| failure.status.code() == Some(2))
            {
                ApiError::invalid(error)
            } else if error.downcast_ref::<ApiError>().is_some() {
                ApiError::from(error)
            } else {
                ApiError::unavailable(error)
            }
        })?;
        ensure!(
            !self.stop.is_cancelled(),
            ApiError::unavailable(super::shutdown::INTERRUPTED)
        );
        ensure!(
            read_manifest(&path).map_err(ApiError::manifest)? == original,
            ApiError::conflict("Host file changed during validation; no changes were saved")
        );
        file.persist(path)
            .map_err(|e| anyhow::anyhow!("Could not save host file: {}", e.error))?;
        self.refresh.notify_one();
        Ok(comparison::revision(&next.config))
    }
}
