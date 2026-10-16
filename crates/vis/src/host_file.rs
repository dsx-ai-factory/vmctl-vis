//! Synchronize the connected host file separately from runtime observations.
use super::{
    client::{Client, Reply},
    launcher::Launcher,
};
use eframe::egui;
use std::{path::Path, sync::mpsc::Receiver};
use vmctl_viz_api::Manifest;
use vmctl_viz_core::{
    Document,
    comparison::revision,
    schema::{self, StackConfig},
};

pub(super) struct HostFile {
    // Exporting a copy changes Document's dirty baseline, but must not make
    // editor changes safe to overwrite with an external host-file update.
    baseline: StackConfig,
    revision: String,
    client: Option<Client>,
    pending: Option<(String, Receiver<Reply>)>,
    incoming: Option<(String, StackConfig)>,
    retry_at: f64,
    error: String,
    pub changed: bool,
}

impl HostFile {
    pub fn new(doc: &Document) -> Self {
        Self {
            baseline: doc.config.clone(),
            revision: revision(&doc.config),
            client: None,
            pending: None,
            incoming: None,
            retry_at: 0.,
            error: String::new(),
            changed: false,
        }
    }

    pub fn saved(&mut self, config: StackConfig) {
        self.revision = revision(&config);
        self.baseline = config;
        self.pending = None;
        self.incoming = None;
        self.changed = false;
        self.error.clear();
    }

    /// Returns true when a new model was installed, preserving the document's
    /// identity, layout and undo history. Inventory never enters the model.
    pub fn tick(&mut self, ui: &egui::Ui, launcher: &Launcher, doc: &mut Document) -> bool {
        let client = launcher.client();
        if self.client.as_ref() != Some(&client) {
            self.pending = None;
            self.incoming = None;
            self.error.clear();
            self.changed = false;
            self.retry_at = 0.;
            self.client = Some(client.clone());
        }
        let stack = launcher.snapshot().and_then(|s| {
            s.stacks.iter().find(|s| {
                doc.source.is_some() && s.path.as_deref().map(Path::new) == doc.source.as_deref()
            })
        });
        let Some(stack) = stack.filter(|_| launcher.fresh(ui)) else {
            return false;
        };
        if let Some(error) = &stack.manifest_error {
            self.error = format!("Host file unavailable: {error}. Keeping the editor model.");
            self.pending = None;
            self.incoming = None;
            self.changed = true;
            return false;
        }
        let Some(host_revision) = &stack.revision else {
            return false;
        };
        self.changed = host_revision != &self.revision;
        if !self.changed {
            self.error.clear();
            self.pending = None;
            self.incoming = None;
            return false;
        }
        let time = ui.input(|i| i.time);
        if let Some((requested, reply)) = self
            .pending
            .as_ref()
            .and_then(|(r, rx)| rx.try_recv().ok().map(|reply| (r.clone(), reply)))
        {
            self.pending = None;
            // Ignore replies from superseded observations. The manifest may
            // also have changed between the snapshot and this HTTP read.
            if &requested == host_revision {
                match reply
                    .and_then(|v| serde_json::from_value::<Manifest>(v).map_err(|e| e.to_string()))
                    .and_then(|m| {
                        if Some(Path::new(&m.path)) != doc.source.as_deref() {
                            return Err("Host file path changed; reopen the live stack.".into());
                        }
                        schema::from_yaml(&m.yaml).map_err(|e| e.to_string())
                    }) {
                    Ok(config) if revision(&config) == requested => {
                        self.error.clear();
                        self.incoming = Some((requested, config));
                    }
                    Ok(_) => {} // Wait for the next matching snapshot.
                    Err(error) => self.error = format!("Cannot reload host file: {error}"),
                }
            }
            self.retry_at = time + 1.;
        }
        if self
            .incoming
            .as_ref()
            .is_some_and(|(r, _)| r != host_revision)
        {
            self.incoming = None;
        }
        if let Some((_, config)) = &self.incoming
            && (doc.config == self.baseline || doc.config == *config)
        {
            return self.reload(doc);
        }
        if self.pending.is_none() && self.incoming.is_none() && time >= self.retry_at {
            self.pending = Some((
                host_revision.clone(),
                client.request(ui.ctx(), &format!("/stacks/{}/manifest", stack.id), None),
            ));
        }
        false
    }

    fn reload(&mut self, doc: &mut Document) -> bool {
        let Some((_, config)) = self.incoming.take() else {
            return false;
        };
        doc.commit(config.clone());
        doc.mark_exported(config.clone());
        self.saved(config);
        true
    }

    fn keep(&mut self, doc: &mut Document) {
        if let Some((_, config)) = self.incoming.take() {
            // Keep the draft relative to the newly acknowledged host version.
            doc.mark_exported(config.clone());
            self.saved(config);
        }
    }

    pub fn banner(&mut self, ui: &mut egui::Ui, doc: &mut Document) -> bool {
        let mut reloaded = false;
        if self.changed || !self.error.is_empty() {
            egui::Panel::bottom("host_file_status").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if !self.error.is_empty() {
                        ui.colored_label(super::Palette::of(ui).warning, &self.error);
                    } else if self.incoming.is_some() {
                        ui.label("Host file changed. Your editor changes are preserved.");
                        if ui.button("Reload host file").on_hover_text("Replace the editor model with the host file. Undo restores your draft.").clicked() {
                            reloaded = self.reload(doc);
                        }
                        if ui.button("Keep editor changes").on_hover_text("Keep this draft for review. Apply & restart will overwrite the host file with it.").clicked() {
                            self.keep(doc);
                        }
                    } else {
                        ui.spinner();
                        ui.label("Reloading changed host file…");
                    }
                });
            });
        }
        reloaded
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vmctl_viz_api::Snapshot;
    use vmctl_viz_core::{ResourceId, ResourceKind, manifest};

    struct Harness {
        ctx: egui::Context,
        launcher: Launcher,
        doc: Document,
        host: HostFile,
    }

    impl Harness {
        fn new() -> Self {
            let config = schema::from_yaml(
                "version: '0.6'\nname: lab\nvms:\n  app:\n    image: test/app\n    cpus: 2\n",
            )
            .unwrap();
            let mut doc = Document::new(config, "/host".into());
            doc.source = Some("/host/vm.yaml".into());
            let launcher = Launcher::default();
            let mut host = HostFile::new(&doc);
            host.client = Some(launcher.client());
            Self {
                ctx: egui::Context::default(),
                launcher,
                doc,
                host,
            }
        }

        fn observe(&mut self, config: &StackConfig, error: Option<&str>) {
            let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
                "observed_at": 1, "age_seconds": 0, "warnings": [],
                "stacks": [{"id": "lab", "name": "lab", "path": "/host/vm.yaml",
                    "discovered": true, "revision": revision(config), "manifest_status": "current",
                    "manifest_error": error, "state": "running", "resources": [], "job": null}]
            }))
            .unwrap();
            self.launcher.set_snapshot_for_test(snapshot);
        }

        fn reply(&mut self, requested: &StackConfig, yaml: &str) {
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(Ok(
                serde_json::json!({"path": "/host/vm.yaml", "yaml": yaml}),
            ))
            .unwrap();
            self.host.pending = Some((revision(requested), rx));
        }

        fn frame(&mut self) -> bool {
            // Replies are injected above; tests never issue HTTP requests.
            self.host.retry_at = f64::INFINITY;
            let mut reloaded = false;
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    time: Some(1.),
                    ..Default::default()
                },
                |ui| {
                    reloaded = self.host.tick(ui, &self.launcher, &mut self.doc);
                },
            );
            output.textures_delta.clear();
            reloaded
        }

        fn changed(&self, cpus: u32) -> StackConfig {
            let mut config = self.doc.config.clone();
            config.vms.get_mut("app").unwrap().cpus = Some(cpus);
            config
        }

        fn receive(&mut self, config: &StackConfig) -> bool {
            self.observe(config, None);
            self.reply(config, &vmctl_viz_core::document_yaml(config).unwrap());
            self.frame()
        }
    }

    #[test]
    fn clean_editor_reloads_topology_properties_and_keeps_identity() {
        let mut h = Harness::new();
        let mut config = h.changed(8);
        let vm = config.vms["app"].clone();
        config.vms.insert("worker".into(), vm);
        assert!(h.receive(&config));
        assert_eq!(h.doc.config.vms["app"].cpus, Some(8));
        assert!(manifest::topology(&h.doc).nodes.iter().any(|n| {
            n.resources
                .contains(&ResourceId::new(ResourceKind::Vm, "worker"))
        }));
        assert_eq!(h.doc.source.as_deref(), Some(Path::new("/host/vm.yaml")));
        assert!(!h.doc.dirty());
        assert!(!h.host.changed);
        assert!(!h.frame(), "same revision must not reload again");
        h.doc.undo();
        assert_eq!(h.doc.config.vms["app"].cpus, Some(2));
        assert!(!h.frame(), "undo is an intentional local edit");
    }

    #[test]
    fn conflict_preserves_even_exported_edits_and_both_choices_work() {
        for reload in [false, true] {
            let mut h = Harness::new();
            let external = h.changed(4);
            let draft = h.changed(8);
            h.doc.commit(draft.clone());
            h.doc.mark_exported(draft.clone());
            assert!(!h.doc.dirty());
            assert!(!h.receive(&external));
            assert_eq!(h.doc.config, draft);
            assert!(h.host.changed);
            if reload {
                assert!(h.host.reload(&mut h.doc));
                assert_eq!(h.doc.config, external);
                h.doc.undo();
                assert_eq!(h.doc.config, draft);
            } else {
                h.host.keep(&mut h.doc);
                assert_eq!(h.doc.config, draft);
                assert!(h.doc.dirty());
            }
            assert!(!h.host.changed);
            assert!(!h.frame());
        }
    }

    #[test]
    fn pending_reads_do_not_overwrite_new_edits_or_accept_stale_results() {
        let mut h = Harness::new();
        let first = h.changed(4);
        let latest = h.changed(8);
        h.observe(&latest, None);
        h.reply(&first, &vmctl_viz_core::document_yaml(&first).unwrap());
        assert!(!h.frame());
        assert_eq!(h.doc.config.vms["app"].cpus, Some(2));
        h.reply(&latest, &vmctl_viz_core::document_yaml(&first).unwrap());
        assert!(
            !h.frame(),
            "file must match the requested snapshot revision"
        );
        h.reply(&latest, &vmctl_viz_core::document_yaml(&latest).unwrap());
        let draft = h.changed(16);
        h.doc.commit(draft.clone());
        assert!(!h.frame());
        assert_eq!(h.doc.config, draft);
        // A subsequent external change supersedes the conflict's cached file.
        let newest = h.changed(32);
        assert!(!h.receive(&newest));
        h.host.reload(&mut h.doc);
        assert_eq!(h.doc.config, newest);
    }

    #[test]
    fn invalid_or_missing_files_keep_the_last_model_and_recover() {
        let mut h = Harness::new();
        let original = h.doc.config.clone();
        let changed = h.changed(4);
        h.observe(&changed, Some("No such file"));
        assert!(!h.frame());
        assert!(h.host.error.contains("No such file"));
        assert_eq!(h.doc.config, original);
        h.observe(&changed, None);
        h.reply(&changed, "vms: [");
        assert!(!h.frame());
        assert!(h.host.error.contains("Cannot reload"));
        assert_eq!(h.doc.config, original);
        assert!(h.receive(&changed));
        assert!(h.host.error.is_empty());
    }

    #[test]
    fn own_apply_and_semantically_identical_saves_do_not_conflict() {
        let mut h = Harness::new();
        let saved = h.changed(4);
        h.doc.commit(saved.clone());
        assert!(h.receive(&saved));
        assert!(!h.host.changed);
        let saved = h.changed(8);
        let draft = h.changed(16);
        h.doc.commit(draft.clone());
        h.host.saved(saved.clone());
        h.observe(&saved, None);
        assert!(!h.frame());
        assert_eq!(h.doc.config, draft);
        assert!(!h.host.changed);
    }
}
