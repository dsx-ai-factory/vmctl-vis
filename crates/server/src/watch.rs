// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Watch directories so editor saves that replace the manifest keep working.
//! Events only wake observation; they never trigger a stack operation.
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{Arc, RwLock},
    time::Duration,
};
use tokio::sync::mpsc;

pub(super) struct Manifests {
    watcher: Option<RecommendedWatcher>,
    paths: Arc<RwLock<BTreeSet<PathBuf>>>,
    directories: BTreeSet<PathBuf>,
    events: mpsc::Receiver<()>,
}

impl Manifests {
    pub fn new() -> Self {
        let paths = Arc::new(RwLock::new(BTreeSet::<PathBuf>::new()));
        let targets = paths.clone();
        // Coalesce bursts and keep memory bounded while inventory is slow.
        let (tx, events) = mpsc::channel(1);
        let watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            let relevant = match event {
                Ok(event) => {
                    event.need_rescan()
                        || (!matches!(event.kind, EventKind::Access(_))
                            && event.paths.iter().any(|changed| {
                                targets
                                    .read()
                                    .unwrap()
                                    .iter()
                                    .any(|p| p.starts_with(changed))
                            }))
                }
                Err(_) => true,
            };
            if relevant {
                let _ = tx.try_send(());
            }
        })
        .map_err(|error| eprintln!("Manifest watcher unavailable; using periodic reads: {error}"))
        .ok();
        Self {
            watcher,
            paths,
            directories: BTreeSet::new(),
            events,
        }
    }

    pub fn sync(&mut self, paths: impl Iterator<Item = PathBuf>) {
        let paths: BTreeSet<_> = paths.collect();
        let directories: BTreeSet<_> = paths
            .iter()
            .filter_map(|p| p.parent().map(PathBuf::from))
            .collect();
        *self.paths.write().unwrap() = paths;
        let Some(watcher) = &mut self.watcher else {
            return;
        };
        for directory in self.directories.difference(&directories) {
            let _ = watcher.unwatch(directory);
        }
        self.directories.retain(|d| directories.contains(d));
        for directory in directories
            .difference(&self.directories)
            .cloned()
            .collect::<Vec<_>>()
        {
            // Periodic reads remain the fallback for unavailable paths and
            // filesystems without notifications. Retry registration next pass.
            if watcher
                .watch(&directory, RecursiveMode::NonRecursive)
                .is_ok()
            {
                self.directories.insert(directory);
            }
        }
    }

    pub async fn changed(&mut self) {
        if self.events.recv().await.is_none() {
            std::future::pending::<()>().await;
        }
        // A short settling window avoids reading the intermediate truncate/write
        // of a save. Do not extend it indefinitely under a busy external writer.
        tokio::time::sleep(Duration::from_millis(200)).await;
        while self.events.try_recv().is_ok() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn watches_writes_replacements_and_recreation_without_read_feedback() {
        let dir = tempfile::tempdir().unwrap();
        // Match Document::load, including macOS's /var -> /private/var alias.
        let directory = dir.path().canonicalize().unwrap();
        let path = directory.join("vm.yaml");
        std::fs::write(&path, "original").unwrap();
        let mut watcher = Manifests::new();
        watcher.sync(std::iter::once(path.clone()));
        assert!(watcher.directories.contains(&directory));
        for change in ["write", "rename", "remove", "recreate"] {
            match change {
                "write" | "recreate" => std::fs::write(&path, change).unwrap(),
                "rename" => {
                    let replacement = dir.path().join(".temp.yaml");
                    std::fs::write(&replacement, change).unwrap();
                    std::fs::rename(replacement, &path).unwrap();
                }
                _ => std::fs::remove_file(&path).unwrap(),
            }
            tokio::time::timeout(Duration::from_secs(3), watcher.changed())
                .await
                .unwrap();
        }
        std::fs::read(&path).unwrap();
        std::fs::write(dir.path().join("unrelated"), "ignore").unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(350), watcher.changed())
                .await
                .is_err()
        );
        watcher.sync(std::iter::empty());
        std::fs::write(&path, "unwatched").unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(350), watcher.changed())
                .await
                .is_err()
        );
    }
}
