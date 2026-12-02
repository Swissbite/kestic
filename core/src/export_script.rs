// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The configuration of a backup as a bash script that backs up and applies the retention with
//! restic alone, without Kestic. The script holds no secret: it asks for the repository password
//! and the backend credentials with `read -rs` when it runs.

use crate::backup::{backup_args, forget_rule_args};
use crate::model::{Backup, Destination, ModelError, RunId};
use crate::restic::quote_shell;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use thiserror::Error;

/// Why the script was not written.
#[derive(Debug, Error)]
pub enum ExportWriteError {
    /// The file exists and overwriting was not allowed; nothing was written.
    #[error("the file exists: {0}")]
    Exists(String),
    #[error("writing the script failed: {0}")]
    Io(#[from] std::io::Error),
}

/// The expansion of the shell variable that holds the path of the temporary exclude file.
const EXCLUDE_FILE_VAR: &str = "\"$exclude_file\"";

/// The script for `backup` on `destination`; folder rules below `home_dir` are written as in
/// the exclude file of a run.
pub fn export_script(
    backup: &Backup,
    destination: &Destination,
    home_dir: Option<&Path>,
) -> Result<String, ModelError> {
    backup.excludes.validate()?;
    backup.retention.validate()?;
    let kind = &destination.kind;
    let mut out = String::new();
    out.push_str("#!/usr/bin/env bash\n");
    out.push_str(&format!(
        "# Backup «{}» to «{}», exported from Kestic.\n",
        one_line(&backup.name),
        one_line(&destination.name)
    ));
    out.push_str(
        "# Runs restic alone: it backs up, then applies the retention. It holds no password and\n\
         # asks for each one when it runs. restic comes from PATH.\n\
         set -euo pipefail\n\n\
         if ! command -v restic >/dev/null 2>&1; then\n\
         \x20   echo 'restic not found in PATH.' >&2\n\
         \x20   exit 1\n\
         fi\n\n",
    );
    out.push_str(&format!(
        "export RESTIC_REPOSITORY={}\n",
        quote_shell(&kind.repository_uri())
    ));
    for (name, value) in kind.backend_plain_env() {
        out.push_str(&format!("export {name}={}\n", quote_shell(&value)));
    }
    out.push('\n');
    let password_prompt = format!(
        "Password of the destination «{}»: ",
        one_line(&destination.name)
    );
    push_secret_read(&mut out, "RESTIC_PASSWORD", &password_prompt);
    for slot in kind.backend_secret_slots() {
        push_secret_read(&mut out, &slot.env_name, &format!("{}: ", slot.env_name));
    }

    if backup.excludes.has_exclude_file_entries() {
        let contents = backup.excludes.to_exclude_file_contents_with_home(home_dir);
        let delimiter = heredoc_delimiter(&contents);
        out.push_str(
            "exclude_file=\"$(mktemp)\"\n\
             trap 'rm -f -- \"$exclude_file\"' EXIT\n",
        );
        out.push_str(&format!("cat > \"$exclude_file\" <<'{delimiter}'\n"));
        out.push_str(&contents);
        out.push_str(&format!("{delimiter}\n\n"));
    }

    let options = kind.restic_backend_options();
    out.push_str("backup_status=0\n");
    out.push_str(&restic_line(
        &options,
        &backup_args(backup, EXCLUDE_FILE_VAR),
    ));
    out.push_str(
        " || backup_status=$?\n\
         # Exit code 3: some files could not be read; the snapshot exists, so the retention applies.\n\
         if [ \"$backup_status\" -ne 0 ] && [ \"$backup_status\" -ne 3 ]; then\n\
         \x20   exit \"$backup_status\"\n\
         fi\n",
    );
    let retention = backup.retention.to_forget_args();
    if !retention.is_empty() {
        out.push('\n');
        out.push_str(&restic_line(&options, &forget_rule_args(backup)));
        out.push('\n');
    }
    out.push_str("exit \"$backup_status\"\n");
    Ok(out)
}

/// `text` without line breaks or other control characters, for a comment or a prompt.
fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Reads the secret `variable` from the terminal or standard input without echo and exports it.
fn push_secret_read(out: &mut String, variable: &str, prompt: &str) {
    out.push_str(&format!(
        "IFS= read -rsp {} {variable} || true\necho >&2\nexport {variable}\n\n",
        quote_shell(prompt)
    ));
}

/// A heredoc delimiter that is no line of `contents`.
fn heredoc_delimiter(contents: &str) -> String {
    let mut delimiter = "KESTIC_EXCLUDES".to_string();
    while contents.lines().any(|line| line == delimiter) {
        delimiter.push('_');
    }
    delimiter
}

/// `restic <options> <args>`, every argument quoted except the exclude file variable.
fn restic_line(options: &[String], args: &[String]) -> String {
    let mut line = "restic".to_string();
    let mut after_exclude_flag = false;
    for arg in options.iter().chain(args) {
        line.push(' ');
        if after_exclude_flag && arg == EXCLUDE_FILE_VAR {
            line.push_str(arg);
        } else {
            line.push_str(&quote_shell(arg));
        }
        after_exclude_flag = arg == "--exclude-file" || arg == "--iexclude-file";
    }
    line
}

/// The file name the save dialog proposes for the script of the backup `backup_name`.
pub fn suggested_file_name(backup_name: &str) -> String {
    let words: Vec<String> = backup_name
        .split(|c: char| c.is_whitespace() || c == '/' || c.is_control())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    if words.is_empty() {
        "kestic-backup.sh".to_string()
    } else {
        format!("{}.sh", words.join("-"))
    }
}

/// Writes `script` to `path`, readable, writable and executable by the owner only (0700). An
/// existing file is replaced only with `overwrite`; otherwise the call fails with
/// [`ExportWriteError::Exists`] and leaves the file as it was.
pub fn write_export_script(
    path: &Path,
    script: &str,
    overwrite: bool,
) -> Result<(), ExportWriteError> {
    if !overwrite {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(SCRIPT_MODE)
            .open(path)
            .map_err(|e| match e.kind() {
                ErrorKind::AlreadyExists => ExportWriteError::Exists(path.display().to_string()),
                _ => ExportWriteError::Io(e),
            })?;
        let written = fill(file, script);
        if written.is_err() {
            let _ = fs::remove_file(path);
        }
        return Ok(written?);
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("the path names no file"))?;
    let nonce = RunId::generate().map_err(|e| std::io::Error::other(e.to_string()))?;
    let tmp = parent.join(format!(".{}.{nonce}.tmp", name.to_string_lossy()));
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(SCRIPT_MODE)
        .open(&tmp)
        .and_then(|file| fill(file, script))
        .and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    Ok(written?)
}

/// Owner may read, write and run the script; nobody else may do anything.
const SCRIPT_MODE: u32 = 0o700;

/// Writes `script` into `file` and sets the mode the umask may have narrowed at creation.
fn fill(mut file: fs::File, script: &str) -> std::io::Result<()> {
    file.set_permissions(fs::Permissions::from_mode(SCRIPT_MODE))?;
    file.write_all(script.as_bytes())?;
    file.sync_all()
}
