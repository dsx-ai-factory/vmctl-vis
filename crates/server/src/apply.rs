//! Save the reviewed editor model before the existing restart workflow.
use super::Service;
use anyhow::{Context, Result, ensure};
use std::{io::Write, path::Path};
use vmctl_viz_api::{ApplyRequest, Stack};
use vmctl_viz_core::{Document, comparison, schema};

impl Service {
    pub(super) async fn save_draft(&self, stack: &Stack, draft: ApplyRequest) -> Result<String> {
        let path = Path::new(
            stack
                .path
                .as_deref()
                .context("Connect a host manifest before applying")?,
        );
        let path = std::fs::canonicalize(path)?;
        let original = std::fs::read(&path)?;
        ensure!(
            original.len() <= 16 * 1024 * 1024,
            "manifest exceeds 16 MiB"
        );
        let current = Document::new(
            schema::from_yaml(std::str::from_utf8(&original)?)?,
            path.parent().context("Host file has no parent")?.into(),
        );
        ensure!(
            current.name() == stack.name,
            "Host file now names another stack; reopen it before applying"
        );
        ensure!(
            comparison::revision(&current.config) == draft.expected_revision,
            "Host file changed since this review. Review the latest state and retry."
        );
        let config = schema::from_yaml(&draft.yaml)?;
        let next = Document::new(config, current.base.clone());
        ensure!(
            next.name() == stack.name,
            "Applying cannot rename a connected stack"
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
        .await?;
        ensure!(!self.stop.is_cancelled(), super::shutdown::INTERRUPTED);
        ensure!(
            std::fs::read(&path)? == original,
            "Host file changed during validation; no changes were saved"
        );
        file.persist(path)
            .map_err(|e| anyhow::anyhow!("Could not save host file: {}", e.error))?;
        self.refresh.notify_one();
        Ok(comparison::revision(&next.config))
    }
}
