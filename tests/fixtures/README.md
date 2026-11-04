<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# Editor fixtures

These synthetic documents preserve editor, layout, export, and browser regression
coverage. They are not runnable tutorials. `editor.yaml` includes every major
resource kind; `controllers.yaml` and `large-topology.yaml` cover controller and
compute-fabric graph shapes. External interfaces, registry references and build
paths are intentionally unresolved. Do not deploy them.

The app's `--demo` opens `examples/01-first-lan/vm.yaml`. Tests that need the old
resource names load these fixtures explicitly, independently of the curriculum.
