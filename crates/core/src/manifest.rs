//! Desired topology projected from the same typed document used by the form.
//! Missing references remain visible while a user is constructing a draft.
use crate::{
    Document, Edge, EdgeKind, Field, Node, NodeKind, ResourceId, ResourceKind, Topology, schema::*,
};
use std::collections::BTreeMap;

fn node(
    id: String,
    name: String,
    kind: NodeKind,
    resources: Vec<ResourceId>,
    fields: Vec<Field>,
) -> Node {
    Node {
        id,
        name,
        kind,
        resources,
        fields,
    }
}
fn edge(
    id: String,
    from: &str,
    to: String,
    kind: EdgeKind,
    label: String,
    fields: Vec<Field>,
) -> Edge {
    Edge {
        id,
        from: from.into(),
        to,
        kind,
        label,
        fields,
    }
}

fn external_network(name: String) -> Node {
    node(
        format!("network:{name}"),
        name,
        NodeKind::ExternalNetwork,
        Vec::new(),
        vec![Field::new(
            "Reference",
            "Undeclared; must exist at deployment",
        )],
    )
}

pub fn topology(doc: &Document) -> Topology {
    profiling::scope!("manifest.topology");
    let config = &doc.config;
    let version = config.version.unwrap_or(Version::V1);
    let mut t = Topology {
        name: doc.name(),
        version: version.as_str().into(),
        source: doc
            .source
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "New document".into()),
        nodes: Vec::new(),
        edges: Vec::new(),
        diagnostics: Vec::new(),
    };
    let mut networks: BTreeMap<String, Node> = BTreeMap::new();
    let actual = |key: &str| -> String {
        if key == "default" {
            return key.into();
        }
        config
            .networks
            .get(key)
            .and_then(|n| n.name.as_ref())
            .filter(|s| !s.is_empty())
            .cloned()
            .unwrap_or_else(|| key.into())
    };
    for (key, n) in &config.networks {
        let name = n.name.as_ref().filter(|s| !s.is_empty()).unwrap_or(key);
        let kind = if n.external == Some(true) {
            NodeKind::ExternalNetwork
        } else {
            NodeKind::Network
        };
        let id = format!("network:{name}");
        let res = ResourceId::new(ResourceKind::Network, key);
        let entry = networks.entry(name.clone()).or_insert_with(|| {
            node(
                id.clone(),
                name.clone(),
                kind,
                Vec::new(),
                vec![Field::new(
                    "MTU",
                    n.mtu.map(|m| m.to_string()).unwrap_or_else(|| {
                        if kind == NodeKind::Network {
                            "1500 (default)".into()
                        } else {
                            "external / unspecified".into()
                        }
                    }),
                )],
            )
        });
        if entry.kind != kind {
            t.diagnostics.push(format!(
                "Network {name} has conflicting ownership declarations"
            ));
        }
        entry.resources.push(res.clone());
        entry.fields.push(Field::new("Local alias", key));
        if let Some(options) = &n.options {
            entry.fields.push(Field::new(
                "Forward LLDP",
                options.forward_lldp.unwrap_or(false).to_string(),
            ));
        }
        if let Some(link) = &n.link {
            let link_id = format!("interface:{}", link.interface);
            if !t.nodes.iter().any(|n| n.id == link_id) {
                t.nodes.push(node(
                    link_id.clone(),
                    link.interface.clone(),
                    NodeKind::Interface,
                    vec![res],
                    vec![Field::new(
                        "Host interface",
                        "Required at deployment; not discovered",
                    )],
                ));
            }
            t.edges.push(edge(
                format!("link:{key}"),
                &id,
                link_id,
                EdgeKind::Link,
                "host link".into(),
                Vec::new(),
            ));
        }
    }
    for (key, d) in &config.devices {
        let fields = match d {
            DeviceConfig::Build(d) => vec![Field::new("Build", &d.build)],
            DeviceConfig::Image(d) => vec![Field::new("Image", &d.image)],
        };
        t.nodes.push(node(
            format!("device:{key}"),
            key.clone(),
            NodeKind::Device,
            vec![ResourceId::new(ResourceKind::Device, key)],
            fields,
        ));
    }
    for (key, v) in &config.volumes {
        t.nodes.push(node(
            format!("volume:{key}"),
            key.clone(),
            NodeKind::Volume,
            vec![ResourceId::new(ResourceKind::Volume, key)],
            vec![
                Field::new("Size", &v.size),
                Field::new("Managed name", format!("{}/{key}", t.name)),
            ],
        ));
    }
    for (key, i) in &config.images {
        t.nodes.push(node(
            format!("image:{key}"),
            key.clone(),
            NodeKind::Image,
            vec![ResourceId::new(ResourceKind::Image, key)],
            vec![Field::new("Build", &i.build)],
        ));
        if version != Version::V1 {
            t.diagnostics.push(
                "Top-level images require format 0.1; use inline VM image builds in 0.2+".into(),
            );
        }
    }
    for (key, vm) in &config.vms {
        let id = format!("vm:{key}");
        let res = ResourceId::new(ResourceKind::Vm, key);
        let nics = vm.effective_nics(version);
        t.nodes.push(node(
            id.clone(),
            key.clone(),
            NodeKind::Machine,
            vec![res.clone()],
            vec![
                Field::new("Image", vm.image.label()),
                Field::new(
                    "vCPUs",
                    vm.cpus
                        .filter(|n| *n > 0)
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "image / runtime default".into()),
                ),
                Field::new(
                    "Memory MiB",
                    vm.memory_mib
                        .filter(|n| *n > 0)
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "image / runtime default".into()),
                ),
                Field::new(
                    "Managed NICs",
                    (nics.len()
                        + vm.devices
                            .values()
                            .filter(|d| d.network.as_ref().is_some_and(|n| !n.is_empty()))
                            .count())
                    .to_string(),
                ),
            ],
        ));
        if let VmImage::Tag(tag) = &vm.image
            && config.images.contains_key(tag)
        {
            t.edges.push(edge(
                format!("image:{key}"),
                &id,
                format!("image:{tag}"),
                EdgeKind::Image,
                "image".into(),
                Vec::new(),
            ));
        }
        for (slot, nic) in nics.iter().enumerate() {
            let name = actual(&nic.network);
            let net = networks
                .entry(name.clone())
                .or_insert_with(|| external_network(name));
            t.edges.push(edge(
                format!("nic:{key}:{slot}"),
                &id,
                net.id.clone(),
                EdgeKind::Nic,
                format!("NIC {slot}"),
                vec![
                    Field::new("Network reference", &nic.network),
                    Field::new("IP intent", nic.ip.as_deref().unwrap_or("unspecified")),
                    Field::new(
                        "MAC",
                        nic.mac.as_deref().unwrap_or("assigned at deployment"),
                    ),
                ],
            ));
        }
        for (binding, d) in &vm.devices {
            if let Some(network) = d.network.as_deref().filter(|n| !n.is_empty()) {
                let name = actual(network);
                let net = networks
                    .entry(name.clone())
                    .or_insert_with(|| external_network(name));
                t.edges.push(edge(
                    format!("device-nic:{key}:{binding}"),
                    &id,
                    net.id.clone(),
                    EdgeKind::Nic,
                    format!("{binding}:{}", d.port),
                    vec![
                        Field::new("Network reference", network),
                        Field::new("Device", &d.source),
                        Field::new("Port", &d.port),
                        Field::new(
                            "PCI address",
                            d.pci_address.as_deref().unwrap_or("automatic"),
                        ),
                    ],
                ));
            }
            t.edges.push(edge(
                format!("binding:{key}:{binding}"),
                &id,
                format!("device:{}", d.source),
                EdgeKind::Device,
                format!("{binding}:{}", d.port),
                vec![
                    Field::new(
                        "PCI address",
                        d.pci_address.as_deref().unwrap_or("automatic"),
                    ),
                    Field::new(
                        "Ports",
                        "Only declared bindings are shown; device package is not resolved",
                    ),
                ],
            ));
        }
        for (i, v) in vm.volumes.iter().enumerate() {
            t.edges.push(edge(
                format!("volume:{key}:{i}"),
                &id,
                format!("volume:{}", v.source),
                EdgeKind::Volume,
                if v.read_only == Some(true) {
                    "read only"
                } else {
                    "read/write"
                }
                .into(),
                Vec::new(),
            ));
        }
        for (i, d) in vm.depends_on.iter().enumerate() {
            t.edges.push(edge(
                format!("depends:{key}:{i}"),
                &id,
                format!("vm:{d}"),
                EdgeKind::Dependency,
                "depends on".into(),
                Vec::new(),
            ));
        }
        if let Some(target) = &vm.power_target
            && !target.is_empty()
        {
            t.edges.push(edge(
                format!("power:{key}"),
                &id,
                format!("vm:{target}"),
                EdgeKind::Power,
                "power target".into(),
                Vec::new(),
            ));
        }
        if vm.allow_egress == Some(true) {
            let egress = format!("egress:{key}");
            let mut fields = vec![Field::new(
                "Scope",
                "Per-VM host-mediated egress; not a shared L2 segment",
            )];
            for p in &vm.publish {
                fields.push(Field::new(
                    "TCP publication",
                    format!("{} > {}", p.host_port, p.guest_port),
                ));
            }
            t.nodes.push(node(
                egress.clone(),
                format!("{key} egress"),
                NodeKind::Egress,
                vec![res],
                fields,
            ));
            t.edges.push(edge(
                format!("egress-edge:{key}"),
                &id,
                egress,
                EdgeKind::Egress,
                "egress".into(),
                Vec::new(),
            ));
        }
    }
    t.nodes.extend(networks.into_values());
    for e in &t.edges {
        if !t.nodes.iter().any(|n| n.id == e.to) {
            t.diagnostics
                .push(format!("{} references missing {}", e.from, e.to));
            t.nodes.push(node(
                e.to.clone(),
                e.to.clone(),
                NodeKind::Missing,
                Vec::new(),
                vec![Field::new(
                    "Problem",
                    "Create this resource or remove the reference",
                )],
            ));
        }
    }
    t.nodes
        .sort_by(|a, b| a.kind.cmp(&b.kind).then(a.name.cmp(&b.name)));
    t.diagnostics.sort();
    t.diagnostics.dedup();
    t
}
