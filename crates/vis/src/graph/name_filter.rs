// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;
use regex::Regex;

#[derive(Clone, Default)]
pub(super) struct NameFilter {
    pub(super) pattern: String,
    regex: Option<Regex>,
    pub(super) error: Option<String>,
}

impl PartialEq for NameFilter {
    fn eq(&self, other: &Self) -> bool {
        self.pattern == other.pattern
            && self.expression() == other.expression()
            && self.error == other.error
    }
}

impl Eq for NameFilter {}

impl NameFilter {
    pub(super) fn expression(&self) -> Option<&str> {
        self.regex.as_ref().map(Regex::as_str)
    }

    pub(super) fn matches(&self, node: &Node) -> bool {
        self.regex.as_ref().is_some_and(|regex| {
            regex.is_match(&node.name) || node.resources.iter().any(|id| regex.is_match(&id.name))
        })
    }

    pub(super) fn active(&self) -> bool {
        self.regex.is_some()
    }

    pub(super) fn set_pattern(&mut self, pattern: String) -> bool {
        self.pattern = pattern;
        let regex = if self.pattern.is_empty() {
            Ok(None)
        } else {
            Regex::new(&self.pattern).map(Some)
        };
        match regex {
            Ok(regex) => {
                self.regex = regex;
                self.error = None;
                true
            }
            Err(error) => {
                // Preserve the last valid expression while an edit is incomplete.
                self.error = Some(
                    error
                        .to_string()
                        .lines()
                        .last()
                        .unwrap_or("Invalid regex")
                        .trim_start_matches("error: ")
                        .to_owned(),
                );
                false
            }
        }
    }
}
