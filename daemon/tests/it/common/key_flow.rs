// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! A restic wrapper for the key flows (create, renew, remove a recovery key) that logs each call
//! to `calls.log` and fails single steps on marker files.

use kestic_core::restic::quote_shell;
use kestic_test_support::tools::write_executable;
use std::path::{Path, PathBuf};

/// A restic wrapper that logs the arguments of every call and fails on marker files:
/// `fail-add` (`key add`, before storing), `fail-proof` (every `snapshots` with a password
/// file), `fail-remove` (`key remove`). A shell script `on-remove` runs in the wrapper right
/// before a `key remove`.
pub fn logging_restic(work: &Path, bin: &Path) -> PathBuf {
    let wrapper = work.join("logging-restic");
    let marker = |name: &str| quote_shell(&work.join(name).to_string_lossy());
    write_executable(
        &wrapper,
        &format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$*\" >> {log}\n\
             case \" $* \" in\n\
             \x20 *\" snapshots \"*\" --password-file \"*|*\" --password-file \"*\" snapshots \"*) [ -f {proof} ] && exit 1 ;;\n\
             \x20 *\" key remove \"*) [ -f {hook} ] && . {hook}; [ -f {remove} ] && exit 1 ;;\n\
             \x20 *\" key add \"*) [ -f {add} ] && {{ echo 'injected failure' >&2; exit 1; }} ;;\n\
             esac\n\
             exec {bin} \"$@\"\n",
            log = marker("calls.log"),
            proof = marker("fail-proof"),
            remove = marker("fail-remove"),
            hook = marker("on-remove"),
            add = marker("fail-add"),
            bin = quote_shell(&bin.to_string_lossy()),
        ),
    );
    wrapper
}
