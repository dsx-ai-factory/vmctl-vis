<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# UI copy

- Keep the app UI terse and functional: resource names, values, states, controls, and actionable errors.
- Do not add caveats, disclaimers, conditional explanations, implementation commentary, tutorial prose, or filler labels to the UI. This includes tooltips, canvas overlays, panels, dialogs, empty states, and backend or schema strings displayed by the UI.
- Do not add node hover panels or dump resource fields on hover. Resource details belong in Properties.
- Use tooltips only for concise control names, shortcuts, truncated values, or actual data. Do not repeat the visible label or append explanatory paragraphs.
- Keep technical limitations, inference rules, defaults, and architecture explanations in documentation or code comments.
- Express actual state concisely, such as "Stale", "Unavailable", or "Related VNI". Keep errors specific and actionable. Existing destructive-action confirmations should state the concrete effect briefly, without extra commentary.
- Review all user-visible strings touched by a change, including strings supplied by the backend and generated schema, before finishing.
