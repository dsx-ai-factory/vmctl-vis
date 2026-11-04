@echo off
REM SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
REM SPDX-License-Identifier: MIT

"%~dp0vmctl-vis-server.exe" --dist "%~dp0dist" %*
