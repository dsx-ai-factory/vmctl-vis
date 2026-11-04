// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Shared VNI selection for the traffic field and scenario configuration.
use anyhow::{Result, ensure};
use serde::{Deserialize, Deserializer};
use std::{fmt, str::FromStr};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VniFilter(Vec<u32>);

impl VniFilter {
    fn new(mut values: Vec<u32>) -> Result<Self> {
        ensure!(
            values.iter().all(|vni| *vni <= 0xff_ffff),
            "VNI must be 0–16777215"
        );
        values.sort_unstable();
        values.dedup();
        Ok(Self(values))
    }

    pub fn contains(&self, vni: u32) -> bool {
        self.0.binary_search(&vni).is_ok()
    }

    pub fn matches(&self, vni: Option<u32>) -> bool {
        self.0.is_empty() || vni.is_some_and(|vni| self.contains(vni))
    }
}

impl FromStr for VniFilter {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        let values = text
            .split(',')
            .map(|part| {
                let part = part.trim();
                ensure!(
                    !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()),
                    "Use comma-separated VNI numbers"
                );
                Ok(part.parse::<u32>()?)
            })
            .collect::<Result<Vec<_>>>()?;
        Self::new(values)
    }
}

impl fmt::Display for VniFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, vni) in self.0.iter().enumerate() {
            if index > 0 {
                f.write_str(",")?;
            }
            vni.fmt(f)?;
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for VniFilter {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Selection {
            One(u32),
            Many(Vec<u32>),
            Text(String),
        }
        let result = match Option::<Selection>::deserialize(d)? {
            None => Ok(Self::default()),
            Some(Selection::One(vni)) => Self::new(vec![vni]),
            Some(Selection::Many(vnis)) => Self::new(vnis),
            Some(Selection::Text(text)) => text.parse(),
        };
        result.map_err(serde::de::Error::custom)
    }
}
