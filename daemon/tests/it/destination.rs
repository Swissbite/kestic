// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination setup, connection editing, USB, SFTP, S3, generic, and availability integration
//! tests.

mod availability_and_backoff;
mod edit_local_and_rest;
mod edit_remote_backends;
mod local_and_rest;
mod s3_and_generic;
mod sftp_host_keys_and_ssh;
mod sftp_setup_and_writable;
mod usb_dir_guard;
mod usb_operations_and_edges;
mod usb_plugin;
mod usb_safe_removal;
mod usb_transitions;
