// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

mod backup;
mod bootstrap;
mod code_conversions;
mod common;
mod deb_packaging;
mod destination;
mod guardrails;
mod keys;
mod pdeathsig_isolation;
mod restic;
mod restore;
mod retention;
mod run;
mod schedule;
mod spec_code_structure;
mod spec_docs_and_dbus;
mod spec_verhalten_sync;
