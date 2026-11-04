// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Bounded Ethernet/IP metadata decoding. Captured bytes are discarded after
//! decoding; neither payloads nor HTTP/SSH contents are retained.
use std::net::{Ipv4Addr, Ipv6Addr};

#[derive(Clone, Debug)]
pub(super) struct Packet {
    pub source_mac: String,
    pub destination_mac: String,
    pub source: Option<String>,
    pub destination: Option<String>,
    pub source_port: Option<u16>,
    pub destination_port: Option<u16>,
    pub protocol: String,
    pub vni: Option<u32>,
    pub outer_source: Option<String>,
    pub outer_destination: Option<String>,
}
fn word(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(i..i + 2)?.try_into().ok()?))
}
fn mac(b: &[u8]) -> String {
    b.iter()
        .map(|v| format!("{v:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

pub(super) fn decode(b: &[u8]) -> Option<Packet> {
    ethernet(b, true)
}
fn ethernet(b: &[u8], tunnel: bool) -> Option<Packet> {
    let mut p = Packet {
        source_mac: mac(b.get(6..12)?),
        destination_mac: mac(b.get(..6)?),
        source: None,
        destination: None,
        source_port: None,
        destination_port: None,
        protocol: String::new(),
        vni: None,
        outer_source: None,
        outer_destination: None,
    };
    let mut kind = word(b, 12)?;
    let mut offset = 14;
    // At most two VLAN tags. No unbounded header walking on untrusted frames.
    for _ in 0..2 {
        if matches!(kind, 0x8100 | 0x88a8) {
            kind = word(b, offset + 2)?;
            offset += 4;
        }
    }
    let b = b.get(offset..)?;
    let (transport, payload) = match kind {
        0x0800 => {
            if b.len() < 20 || b[0] >> 4 != 4 {
                return None;
            }
            let header = usize::from(b[0] & 15) * 4;
            let total = usize::from(word(b, 2)?);
            if header < 20 || total < header {
                return None;
            }
            let b = b.get(..total.min(b.len()))?;
            p.source = Some(Ipv4Addr::new(b[12], b[13], b[14], b[15]).to_string());
            p.destination = Some(Ipv4Addr::new(b[16], b[17], b[18], b[19]).to_string());
            if word(b, 6)? & 0x3fff != 0 {
                p.protocol = "IPv4 fragment".into();
                return Some(p);
            }
            (b[9], b.get(header..)?)
        }
        0x86dd => {
            if b.len() < 40 || b[0] >> 4 != 6 {
                return None;
            }
            p.source = Some(Ipv6Addr::from(<[u8; 16]>::try_from(&b[8..24]).ok()?).to_string());
            p.destination =
                Some(Ipv6Addr::from(<[u8; 16]>::try_from(&b[24..40]).ok()?).to_string());
            let end = (40 + usize::from(word(b, 4)?)).min(b.len());
            let mut next = b[6];
            let mut pos = 40;
            for _ in 0..8 {
                if !matches!(next, 0 | 43 | 60 | 51) {
                    break;
                }
                let h = b.get(pos..end)?;
                let length = (usize::from(*h.get(1)?) + if next == 51 { 2 } else { 1 })
                    * if next == 51 { 4 } else { 8 };
                next = h[0];
                pos += length;
            }
            if next == 44 {
                p.protocol = "IPv6 fragment".into();
                return Some(p);
            }
            (next, b.get(pos..end)?)
        }
        0x0806 => {
            p.protocol = "ARP".into();
            if b.len() >= 28 && word(b, 0)? == 1 && word(b, 2)? == 0x0800 && b[4..6] == [6, 4] {
                p.source = Some(Ipv4Addr::new(b[14], b[15], b[16], b[17]).to_string());
                p.destination = Some(Ipv4Addr::new(b[24], b[25], b[26], b[27]).to_string());
            }
            return Some(p);
        }
        _ => {
            p.protocol = format!("Ethernet 0x{kind:04x}");
            return Some(p);
        }
    };
    p.protocol = match transport {
        6 => "TCP".into(),
        17 => "UDP".into(),
        1 => "ICMP".into(),
        58 => "ICMPv6".into(),
        n => format!("IP {n}"),
    };
    if matches!(transport, 6 | 17) {
        p.source_port = word(payload, 0);
        p.destination_port = word(payload, 2);
    }
    if tunnel && transport == 17 && matches!(p.destination_port, Some(4789 | 8472)) {
        let vx = payload.get(8..)?;
        if vx.len() >= 8 && vx[0] & 0x08 != 0 {
            p.vni = Some(u32::from_be_bytes([0, vx[4], vx[5], vx[6]]));
            p.outer_source = p.source.take();
            p.outer_destination = p.destination.take();
            p.source_port = None;
            p.destination_port = None;
            p.protocol = "VXLAN".into();
            if let Some(inner) = ethernet(&vx[8..], false) {
                p.source = inner.source;
                p.destination = inner.destination;
                p.source_port = inner.source_port;
                p.destination_port = inner.destination_port;
                p.protocol = inner.protocol;
            }
        }
    }
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn tcp() -> Vec<u8> {
        let mut b = vec![0; 54];
        b[..6].copy_from_slice(&[2, 0, 0, 0, 0, 2]);
        b[6..12].copy_from_slice(&[2, 0, 0, 0, 0, 1]);
        b[12..14].copy_from_slice(&0x0800u16.to_be_bytes());
        b[14] = 0x45;
        b[16..18].copy_from_slice(&40u16.to_be_bytes());
        b[23] = 6;
        b[26..30].copy_from_slice(&[10, 0, 0, 1]);
        b[30..34].copy_from_slice(&[10, 0, 0, 2]);
        b[34..38].copy_from_slice(&[0xc0, 0, 0, 80]);
        b[46] = 0x50;
        b
    }
    #[test]
    fn tcp_vlan_vxlan_and_truncated_frames() {
        let b = tcp();
        let p = decode(&b).unwrap();
        assert_eq!(p.source.as_deref(), Some("10.0.0.1"));
        assert_eq!(p.destination_port, Some(80));
        assert_eq!(p.vni, None);
        let mut vlan = b[..12].to_vec();
        vlan.extend([0x81, 0, 0, 10]);
        vlan.extend(&b[12..]);
        assert_eq!(decode(&vlan).unwrap().destination_port, Some(80));
        let mut vx = b[..34].to_vec();
        vx[23] = 17;
        vx.extend([0xc0, 0, 0x12, 0xb5, 0, 0, 0, 0]); // UDP 4789
        vx.extend([8, 0, 0, 0, 0x12, 0x34, 0x56, 0]);
        vx.extend(&b);
        let total = (vx.len() - 14) as u16;
        vx[16..18].copy_from_slice(&total.to_be_bytes());
        let p = decode(&vx).unwrap();
        assert_eq!(p.vni, Some(0x123456));
        assert_eq!(p.protocol, "TCP");
        assert_eq!(p.outer_source.as_deref(), Some("10.0.0.1"));
        assert_eq!(p.destination_port, Some(80));
        for end in 0..vx.len() {
            let _ = decode(&vx[..end]);
        }
        let mut fragment = b;
        fragment[20] = 0x20;
        assert_eq!(decode(&fragment).unwrap().source_port, None);
    }
    #[test]
    fn ipv6_extensions_do_not_become_ports() {
        let mut b = vec![0; 14 + 40 + 8 + 8];
        b[12..14].copy_from_slice(&0x86ddu16.to_be_bytes());
        b[14] = 0x60;
        b[18..20].copy_from_slice(&16u16.to_be_bytes());
        b[20] = 0;
        b[54] = 17;
        b[62..66].copy_from_slice(&[0, 53, 0xc0, 0]);
        let p = decode(&b).unwrap();
        assert_eq!(p.protocol, "UDP");
        assert_eq!(p.source_port, Some(53));
        b[20] = 44;
        assert_eq!(decode(&b).unwrap().protocol, "IPv6 fragment");
    }
}
