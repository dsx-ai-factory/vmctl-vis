// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Mermaid flowcharts preserve topology semantics; Mermaid chooses the layout.
use crate::{NodeKind, Topology};
use std::{collections::BTreeMap, fmt::Write};

pub fn render(t: &Topology) -> String {
    let mut out = String::from("flowchart TB\n");
    let ids: BTreeMap<_, _> = t
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    for (i, n) in t.nodes.iter().enumerate() {
        let label = escape(&format!("{} · {}", n.name, n.kind.label()));
        let (open, close) = match n.kind {
            NodeKind::Volume => ("[(", ")]"),
            NodeKind::Network | NodeKind::ExternalNetwork => ("{{", "}}"),
            NodeKind::Egress => ("([", "])"),
            _ => ("[", "]"),
        };
        writeln!(out, "    n{i}{open}\"{label}\"{close}").unwrap();
    }
    for e in &t.edges {
        if let (Some(from), Some(to)) = (ids.get(e.from.as_str()), ids.get(e.to.as_str())) {
            let arrow = if e.kind.is_relationship() {
                "-.->"
            } else {
                "---"
            };
            let label = escape(&format!("{}: {}", e.kind.label(), e.label));
            writeln!(out, "    n{from} {arrow}|\"{label}\"| n{to}").unwrap();
        }
    }
    out
}

// Entity-escape syntax and HTML characters without touching readable names.
// https://mermaid.js.org/syntax/flowchart.html#entity-codes-to-escape-characters
fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | ':' | '/' | '·') {
            out.push(c);
        } else if c.is_control() {
            out.push(' ');
        } else {
            write!(out, "#{};", c as u32).unwrap();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_every_resource_and_parallel_connection() {
        let doc = crate::Document::new(
            crate::schema::from_yaml(
                r#"
version: "0.6"
name: test
networks:
  admin: {}
  alias: {name: admin}
  empty: {}
vms:
  a: {image: base, nics: [{network: admin}, {network: alias}], depends_on: [b]}
  b: {image: base, nics: []}
"#,
            )
            .unwrap(),
            "/tmp".into(),
        );
        let t = crate::manifest::topology(&doc);
        let output = render(&t);
        assert_eq!(
            output.lines().filter(|l| l.contains(" · ")).count(),
            t.nodes.len()
        );
        assert_eq!(
            output.lines().filter(|l| l.contains("|\"")).count(),
            t.edges.len()
        );
        assert_eq!(output.matches("NIC:").count(), 2);
        assert!(output.contains("-.->|\"Depends on:"));
        assert!(output.contains("empty"));
        assert_eq!(output, render(&t));
    }

    #[test]
    fn names_cannot_inject_mermaid_or_html_syntax() {
        let mut t = crate::manifest::topology(&crate::test_document());
        t.nodes[0].name = "end\"<script>&|`[x]\nflowchart LR".into();
        t.edges[0].label = "#quot;\"| --> new[\"injected\"]".into();
        let output = render(&t);
        assert!(!output.contains("<script>"));
        assert!(!output.contains("\nflowchart LR"));
        assert!(output.contains("end#34;#60;script#62;#38;#124;#96;#91;x#93; flowchart LR"));
        assert!(output.contains("#35;quot#59;#34;#124;"));
        assert_eq!(output.lines().count(), 1 + t.nodes.len() + t.edges.len());
    }
}
