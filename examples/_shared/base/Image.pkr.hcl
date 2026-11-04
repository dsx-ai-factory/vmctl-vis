# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

packer {
  required_version = ">= 1.14.0"
  required_plugins {
    qemu = {
      version = "= 1.1.5"
      source = "github.com/hashicorp/qemu"
    }
  }
}
variable "vm_ssh_authorized_key" {
  type = string
  sensitive = true
}
variable "vm_ssh_private_key_file" {
  type = string
  sensitive = true
}
variable "vm_parent_url" { type = string }
variable "vm_parent_checksum" { type = string }
variable "vm_parent_virtual_size_bytes" { type = string }
locals { vm_from = "library/ubuntu-26.04-amd64:latest" }
source "qemu" "tutorial" {
  iso_url = var.vm_parent_url
  iso_checksum = var.vm_parent_checksum
  disk_image = true
  use_backing_file = true
  skip_compaction = true
  accelerator = "kvm"
  headless = true
  format = "qcow2"
  disk_size = "8192M"
  output_directory = "output/tutorial"
  vm_name = "tutorial.qcow2"
  memory = 1024
  cpus = 1
  ssh_username = "vm"
  ssh_private_key_file = var.vm_ssh_private_key_file
  ssh_timeout = "10m"
  shutdown_command = "sudo shutdown -P now"
  cd_label = "cidata"
  cd_content = {
    "meta-data" = "instance-id: tutorial-build\nlocal-hostname: tutorial-build\n"
    "user-data" = <<-CLOUD
      #cloud-config
      users:
        - name: vm
          groups: [adm, sudo]
          shell: /bin/bash
          sudo: ALL=(ALL) NOPASSWD:ALL
          ssh_authorized_keys:
            - ${var.vm_ssh_authorized_key}
      disable_root: true
      ssh_pwauth: false
    CLOUD
  }
}
build {
  sources = ["source.qemu.tutorial"]
  provisioner "file" {
    source = "network.sh"
    destination = "/tmp/tutorial-network.sh"
  }
  provisioner "file" {
    source = "first-boot.sh"
    destination = "/tmp/tutorial-first-boot.sh"
  }
  provisioner "file" {
    source = "volume.sh"
    destination = "/tmp/tutorial-volume.sh"
  }
  provisioner "file" {
    source = "authorize-key.sh"
    destination = "/tmp/tutorial-authorize-key.sh"
  }
  provisioner "shell" {
    execute_command = "chmod +x '{{ .Path }}'; sudo -E '{{ .Path }}'"
    script = "install.sh"
  }
}
locals {
  vm_format = "qcow2"
  vm_arch = "x86_64"
  vm_cpus = "1"
  vm_memory_mib = "512"
  vm_ssh_user = "vm"
  vm_probes = jsonencode({ version = 1, readiness = { provider = "ssh", user = "vm", command = ["test", "-f", "/var/lib/tutorial/configured"], timeout = "10s", attempts = 60, interval = "2s" } })
}
