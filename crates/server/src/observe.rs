// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Adapt the installed vmctl CLI without reading its private state database.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::collections::BTreeMap;
use vmctl_viz_api::{ManifestStatus, Resource, ResourceKind};
use vmctl_viz_core::Document;

#[derive(Clone, Debug)]
pub struct Deployment {
    pub name: String,
    pub path: Option<String>,
    pub networks: Vec<String>,
    pub manifest_status: ManifestStatus,
}

// Go's tabwriter aligns columns by Unicode character count. Slice by the
// heading positions, preserving spaces (including repeated spaces) in paths.
pub fn catalog(text: &str) -> Result<Vec<Deployment>> {
    let mut lines = text.lines();
    let header = lines.next().context("stack list returned no header")?;
    let headings = ["NAME", "MANIFEST", "STATUS", "VMS", "NETWORKS", "VOLUMES"];
    let offsets: Vec<_> = headings
        .iter()
        .map(|h| header.find(h).map(|b| header[..b].chars().count()))
        .collect::<Option<_>>()
        .context("unsupported vm stack list columns")?;
    ensure!(
        offsets.windows(2).all(|w| w[0] < w[1]),
        "invalid stack list columns"
    );
    lines
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let field = |a: usize, b: usize| {
                line.chars()
                    .skip(a)
                    .take(b.saturating_sub(a))
                    .collect::<String>()
                    .trim()
                    .to_owned()
            };
            let name = field(offsets[0], offsets[1]);
            let path = field(offsets[1], offsets[2]);
            ensure!(
                !name.is_empty() && !path.is_empty(),
                "invalid stack catalog row"
            );
            for i in 3..6 {
                field(
                    offsets[i],
                    offsets.get(i + 1).copied().unwrap_or(line.chars().count()),
                )
                .parse::<u64>()
                .context("invalid stack resource count")?;
            }
            Ok(Deployment {
                name,
                path: (path != "-").then_some(path),
                networks: Vec::new(),
                manifest_status: serde_json::from_value(Value::String(field(
                    offsets[2], offsets[3],
                )))?,
            })
        })
        .collect()
}

pub fn networks(text: &str) -> Result<BTreeMap<String, Resource>> {
    let mut lines = text.lines();
    ensure!(
        lines
            .next()
            .is_some_and(|l| l.split_whitespace().collect::<Vec<_>>()
                == [
                    "ID", "NAME", "BRIDGE", "MTU", "EXPORT", "RUNTIME", "HOST", "IFACE", "MAC"
                ]),
        "unsupported vm network list columns"
    );
    lines
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let cells: Vec<_> = line.split_whitespace().collect();
            ensure!(cells.len() == 8, "invalid network list row");
            Ok((
                cells[1].to_owned(),
                Resource {
                    kind: ResourceKind::Network,
                    name: cells[1].into(),
                    state: "present".into(),
                    detail: format!(
                        "Bridge {} · MTU {} · export {} / {}",
                        cells[2], cells[3], cells[4], cells[5]
                    ),
                    declared: false,
                    observed: Some(BTreeMap::from([(
                        "MTU".into(),
                        cells[3]
                            .parse::<u32>()
                            .context("invalid network MTU")?
                            .to_string(),
                    )])),
                },
            ))
        })
        .collect()
}

pub fn inspect_networks(text: &str) -> Result<Vec<String>> {
    let line = text
        .lines()
        .find(|l| l.starts_with("NETWORKS"))
        .context("stack inspect omitted NETWORKS")?;
    let value = line["NETWORKS".len()..].trim();
    Ok(if value == "-" {
        vec![]
    } else {
        value.split(", ").map(str::to_owned).collect()
    })
}

pub fn json_list(text: &str, key: Option<&str>) -> Result<Vec<Value>> {
    let mut value: Value = serde_json::from_str(text).context("invalid vmctl JSON")?;
    if let Some(key) = key {
        value = value
            .get(key)
            .cloned()
            .context("vmctl JSON omitted resource list")?;
    }
    if value.is_null() {
        return Ok(vec![]);
    }
    value
        .as_array()
        .cloned()
        .context("vmctl resource list is not an array")
}

fn string<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

pub struct Inventory {
    pub machines: Result<Vec<Value>>,
    pub devices: Result<Vec<Value>>,
    pub volumes: Result<Vec<Value>>,
    pub networks: Result<BTreeMap<String, Resource>>,
}

pub fn resources(
    name: &str,
    doc: Option<&Document>,
    deployment: Option<&Deployment>,
    inv: &Inventory,
) -> Vec<Resource> {
    let mut resources = BTreeMap::<(ResourceKind, String), Resource>::new();
    for (kind, result) in [
        (ResourceKind::Vm, &inv.machines),
        (ResourceKind::Device, &inv.devices),
        (ResourceKind::Volume, &inv.volumes),
    ] {
        if let Ok(values) = result {
            for v in values.iter().filter(|v| string(v, "stack") == name) {
                let resource_name = string(v, "name").to_owned();
                let state = string(
                    v,
                    if kind == ResourceKind::Vm {
                        "state"
                    } else {
                        "phase"
                    },
                );
                // Whitelist display fields: never return guest environment values.
                let detail = if kind == ResourceKind::Vm {
                    let health = v
                        .get("health_observation")
                        .map(|v| string(v, "status"))
                        .unwrap_or("unknown");
                    format!(
                        "{} · {} CPUs · {} MiB · health {}",
                        string(v, "image"),
                        v["cpus"],
                        v["memory_mib"],
                        health
                    )
                } else if kind == ResourceKind::Volume {
                    format!(
                        "{} bytes · attached to {}",
                        v["size_bytes"],
                        string(v, "attached_machine_name")
                    )
                } else {
                    string(v, "image").to_owned()
                };
                resources.insert(
                    (kind, resource_name.clone()),
                    Resource {
                        kind,
                        name: resource_name,
                        state: if state.is_empty() { "unknown" } else { state }.into(),
                        detail,
                        declared: false,
                        observed: Some(if kind == ResourceKind::Vm {
                            [("cpus", "CPUs"), ("memory_mib", "Memory (MiB)")]
                                .into_iter()
                                .filter_map(|(key, label)| {
                                    v[key]
                                        .as_u64()
                                        .filter(|n| *n > 0)
                                        .map(|n| (label.into(), n.to_string()))
                                })
                                .collect()
                        } else {
                            BTreeMap::new()
                        }),
                    },
                );
            }
        }
    }
    if let (Some(deployment), Ok(networks)) = (deployment, &inv.networks) {
        for name in &deployment.networks {
            if let Some(r) = networks.get(name) {
                resources.insert((ResourceKind::Network, name.clone()), r.clone());
            }
        }
    }
    if let Some(doc) = doc {
        for id in doc.resources() {
            let (kind, actual, available, detail) = match id.kind {
                vmctl_viz_core::ResourceKind::Vm => {
                    (ResourceKind::Vm, id.name, inv.machines.is_ok(), "")
                }
                vmctl_viz_core::ResourceKind::Device => (
                    ResourceKind::Device,
                    format!("{name}/{}", id.name),
                    inv.devices.is_ok(),
                    "",
                ),
                vmctl_viz_core::ResourceKind::Volume => (
                    ResourceKind::Volume,
                    format!("{name}/{}", id.name),
                    inv.volumes.is_ok(),
                    "",
                ),
                vmctl_viz_core::ResourceKind::Network => {
                    let network = &doc.config.networks[&id.name];
                    (
                        ResourceKind::Network,
                        network.name.clone().unwrap_or(id.name),
                        inv.networks.is_ok(),
                        "",
                    )
                }
                vmctl_viz_core::ResourceKind::Image => (ResourceKind::Image, id.name, false, ""),
            };
            let key = (kind, actual.clone());
            let observed = if kind == ResourceKind::Network {
                inv.networks
                    .as_ref()
                    .ok()
                    .and_then(|n| n.get(&actual))
                    .cloned()
            } else {
                None
            };
            let r = resources.entry(key).or_insert_with(|| {
                observed.unwrap_or(Resource {
                    kind,
                    name: actual,
                    state: if available { "absent" } else { "unknown" }.into(),
                    detail: if !available && detail.is_empty() {
                        "Observation unavailable"
                    } else {
                        detail
                    }
                    .into(),
                    declared: true,
                    observed: None,
                })
            });
            r.declared = true;
        }
    }
    resources.into_values().collect()
}

pub fn stack_state(resources: &[Resource]) -> String {
    let vms: Vec<_> = resources
        .iter()
        .filter(|r| r.kind == ResourceKind::Vm)
        .collect();
    let state = if resources
        .iter()
        .any(|r| r.state == "unknown" && r.kind != ResourceKind::Image)
    {
        "unknown"
    } else if !vms.is_empty() && vms.iter().all(|r| r.state == "running") {
        "running"
    } else if vms.iter().any(|r| r.state == "running") {
        "partial"
    } else if vms.iter().any(|r| r.state == "frozen") {
        "frozen"
    } else if vms.iter().any(|r| r.state == "stopped") {
        "stopped"
    } else if resources
        .iter()
        .any(|r| !matches!(r.state.as_str(), "absent" | "unknown"))
    {
        "resources only"
    } else {
        "not deployed"
    };
    state.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_preserves_paths_and_rejects_contract_changes() {
        let table = format!(
            "{:<10}{:<30}{:<10}{:<5}{:<10}{}\n{:<10}{:<30}{:<10}{:<5}{:<10}{}\n",
            "NAME",
            "MANIFEST",
            "STATUS",
            "VMS",
            "NETWORKS",
            "VOLUMES",
            "lab",
            "/tmp/é  lab/vm.yaml",
            "current",
            2,
            1,
            0
        );
        assert_eq!(
            catalog(&table).unwrap()[0].path.as_deref(),
            Some("/tmp/é  lab/vm.yaml")
        );
        assert!(catalog("unexpected output").is_err());
    }

    #[test]
    fn errors_are_unknown_not_absent_and_environment_is_not_exposed() {
        let doc = Document::new(
            vmctl_viz_core::schema::from_yaml(
                "version: '0.6'\nname: lab\nvms:\n  app:\n    image: test\n",
            )
            .unwrap(),
            ".".into(),
        );
        let inv = Inventory {
            machines: Err(anyhow::anyhow!("offline")),
            devices: Ok(vec![]),
            volumes: Ok(vec![]),
            networks: Ok(BTreeMap::new()),
        };
        let rows = resources("lab", Some(&doc), None, &inv);
        assert_eq!(rows[0].state, "unknown");
        assert_eq!(stack_state(&rows), "unknown");
        let inv = Inventory {
            machines: Ok(vec![
                serde_json::json!({"name":"app","stack":"lab","state":"running","env":{"SECRET":"do-not-return"}}),
            ]),
            ..inv
        };
        let rows = resources("lab", Some(&doc), None, &inv);
        assert_eq!(stack_state(&rows), "running");
        assert!(
            !serde_json::to_string(&rows)
                .unwrap()
                .contains("do-not-return")
        );
    }

    #[test]
    fn comparison_fields_are_explicit_normalized_and_allowlisted() {
        let doc = Document::new(vmctl_viz_core::schema::from_yaml(
            "version: '0.6'\nname: lab\nnetworks:\n  lan:\n    name: actual\n    mtu: 9000\nvms:\n  app:\n    image: test\n    cpus: 4\n    env:\n      SECRET:\n        value: private-value\n  missing:\n    image: test\n"
        ).unwrap(), ".".into());
        let inv = Inventory {
            machines: Ok(vec![
                serde_json::json!({"name":"app", "stack":"lab", "state":"running", "cpus":2, "memory_mib":2048, "env":{"TOKEN":"private-value"}}),
                serde_json::json!({"name":"extra", "stack":"lab", "state":"unknown"}),
            ]),
            devices: Ok(vec![]),
            volumes: Ok(vec![]),
            networks: networks(
                "ID NAME BRIDGE MTU EXPORT RUNTIME HOST IFACE MAC\n1 actual br0 1500 - - - -\n",
            ),
        };
        let rows = resources("lab", Some(&doc), None, &inv);
        let app = rows.iter().find(|r| r.name == "app").unwrap();
        assert_eq!(app.observed.as_ref().unwrap()["CPUs"], "2");
        assert_eq!(app.observed.as_ref().unwrap()["Memory (MiB)"], "2048");
        let extra = rows.iter().find(|r| r.name == "extra").unwrap();
        assert!(!extra.declared && extra.observed.is_some());
        let missing = rows.iter().find(|r| r.name == "missing").unwrap();
        assert!(missing.declared && missing.observed.is_none() && missing.state == "absent");
        let network = rows.iter().find(|r| r.name == "actual").unwrap();
        assert_eq!(network.observed.as_ref().unwrap()["MTU"], "1500");
        assert!(
            !serde_json::to_string(&rows)
                .unwrap()
                .contains("private-value")
        );
    }
}
