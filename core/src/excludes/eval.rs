// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Path evaluation against exclude rules and repository discovery in sources.

use super::matching::restic_pattern_matches;
use super::rules::{
    ExcludeRule, ExcludeRules, TRASH_EXCLUDE_PATTERNS, folder_rule_line, normalize_folder_rule,
};
use crate::model::{Destination, DestinationId, DestinationKind};
use crate::mount::normalize_lexical_path;
use crate::restore::target::resolve_path;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Which part of the exclude configuration matched a tested path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExcludeMatchSource {
    Empty,
    None,
    Folder,
    Trash,
    Expert,
}

/// Result of testing a path against [`ExcludeRules`] («Test path…»).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludePathTestResult {
    pub included: bool,
    pub matched_rule: Option<String>,
    /// 1-based line number in expert `lines` if matched by an expert rule.
    pub matched_line: Option<usize>,
    pub matched_source: ExcludeMatchSource,
}

pub(crate) fn expand_home_var(pattern: &str, home_dir: Option<&Path>) -> String {
    let resolved_home = home_dir
        .map(Path::to_path_buf)
        .or_else(crate::mount::current_home_dir);
    let home_str = resolved_home
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned());

    let bytes = pattern.as_bytes();
    let mut out = String::with_capacity(pattern.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'$' {
            let ch = pattern[i..].chars().next().expect("non-empty");
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        // `$$` escapes a literal `$`, matching restic's exclude-file env expansion.
        if bytes.get(i + 1) == Some(&b'$') {
            out.push('$');
            i += 2;
            continue;
        }
        // `${NAME}` braced variable token.
        if bytes.get(i + 1) == Some(&b'{')
            && let Some(close_rel) = pattern[i + 2..].find('}')
        {
            let var_name = &pattern[i + 2..i + 2 + close_rel];
            if var_name == "HOME" {
                if let Some(ref home) = home_str {
                    out.push_str(home);
                }
            } else if !var_name.is_empty()
                && let Ok(val) = std::env::var(var_name)
            {
                out.push_str(&val);
            }
            i += 2 + close_rel + 1;
            continue;
        }
        // `$NAME` bare identifier token (`[A-Za-z0-9_]+`), matching Go's `os.ExpandEnv`.
        let start = i + 1;
        let mut end = start;
        while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
            end += 1;
        }
        if end > start {
            let var_name = &pattern[start..end];
            if var_name == "HOME" {
                if let Some(ref home) = home_str {
                    out.push_str(home);
                }
            } else if let Ok(val) = std::env::var(var_name) {
                out.push_str(&val);
            }
            i = end;
        } else {
            // Lone `$` (such as `[$]`, `$/`, or trailing `$`) stays literal.
            out.push('$');
            i += 1;
        }
    }
    out
}

enum CompiledExcludeRule {
    Folder {
        display: String,
        expanded: String,
    },
    Trash {
        display: &'static str,
        expanded: String,
    },
    ExpertPattern {
        line_no: usize,
        display: String,
        expanded: String,
    },
    ExpertNegated {
        line_no: usize,
        display: String,
        expanded: String,
    },
}

fn compile_exclude_rules(
    rules: &ExcludeRules,
    home_dir: Option<&Path>,
) -> Vec<CompiledExcludeRule> {
    let mut compiled = Vec::with_capacity(
        rules.folders.len()
            + usize::from(rules.exclude_trash) * TRASH_EXCLUDE_PATTERNS.len()
            + rules.lines.len(),
    );
    for folder in &rules.folders {
        let norm_folder = normalize_folder_rule(folder, home_dir);
        if norm_folder.is_empty() {
            continue;
        }
        let expanded = expand_home_var(&folder_rule_line(&norm_folder), home_dir);
        compiled.push(CompiledExcludeRule::Folder {
            display: folder.clone(),
            expanded,
        });
    }
    if rules.exclude_trash {
        for &pat in &TRASH_EXCLUDE_PATTERNS {
            compiled.push(CompiledExcludeRule::Trash {
                display: pat,
                expanded: expand_home_var(pat, home_dir),
            });
        }
    }
    for (idx, raw_line) in rules.lines.iter().enumerate() {
        let line_no = idx + 1;
        let Some(parsed) = ExcludeRule::parse_line(raw_line) else {
            continue;
        };
        match parsed {
            ExcludeRule::Pattern(pat) => {
                let expanded = expand_home_var(&pat, home_dir);
                compiled.push(CompiledExcludeRule::ExpertPattern {
                    line_no,
                    display: pat,
                    expanded,
                });
            }
            ExcludeRule::Negated(neg) => {
                let expanded = expand_home_var(&neg, home_dir);
                compiled.push(CompiledExcludeRule::ExpertNegated {
                    line_no,
                    display: format!("!{neg}"),
                    expanded,
                });
            }
        }
    }
    compiled
}

fn eval_compiled_rules_on_prefix(
    compiled: &[CompiledExcludeRule],
    prefix: &[&str],
    ignore_case: bool,
) -> ExcludePathTestResult {
    let mut excluded = false;
    let mut matched_rule: Option<String> = None;
    let mut matched_line: Option<usize> = None;
    let mut matched_source = ExcludeMatchSource::None;

    for rule in compiled {
        match rule {
            CompiledExcludeRule::Folder { display, expanded } => {
                if restic_pattern_matches(expanded, prefix, true, ignore_case) {
                    excluded = true;
                    matched_rule = Some(display.clone());
                    matched_line = None;
                    matched_source = ExcludeMatchSource::Folder;
                }
            }
            CompiledExcludeRule::Trash { display, expanded } => {
                if restic_pattern_matches(expanded, prefix, true, ignore_case) {
                    excluded = true;
                    matched_rule = Some((*display).to_string());
                    matched_line = None;
                    matched_source = ExcludeMatchSource::Trash;
                }
            }
            CompiledExcludeRule::ExpertPattern {
                line_no,
                display,
                expanded,
            } => {
                if restic_pattern_matches(expanded, prefix, true, ignore_case) {
                    excluded = true;
                    matched_rule = Some(display.clone());
                    matched_line = Some(*line_no);
                    matched_source = ExcludeMatchSource::Expert;
                }
            }
            CompiledExcludeRule::ExpertNegated {
                line_no,
                display,
                expanded,
            } => {
                if restic_pattern_matches(expanded, prefix, true, ignore_case) {
                    excluded = false;
                    matched_rule = Some(display.clone());
                    matched_line = Some(*line_no);
                    matched_source = ExcludeMatchSource::Expert;
                }
            }
        }
    }

    ExcludePathTestResult {
        included: !excluded,
        matched_rule,
        matched_line,
        matched_source,
    }
}

/// Evaluates whether `test_path` would be backed up or excluded under `rules` using restic's
/// top-down directory traversal (stopping at the first effectively excluded ancestor directory).
pub fn evaluate_exclude_path(
    rules: &ExcludeRules,
    source_root: &Path,
    home_dir: Option<&Path>,
    test_path: &str,
) -> ExcludePathTestResult {
    let raw_test = test_path.trim();
    if raw_test.is_empty() {
        return ExcludePathTestResult {
            included: true,
            matched_rule: None,
            matched_line: None,
            matched_source: ExcludeMatchSource::Empty,
        };
    }

    let candidate_path = if Path::new(raw_test).is_absolute() {
        normalize_lexical_path(Path::new(raw_test))
    } else {
        normalize_lexical_path(&source_root.join(raw_test))
    };
    let candidate_str = candidate_path.to_string_lossy().into_owned();
    let abs_comps: Vec<&str> = candidate_str
        .trim_start_matches('/')
        .split('/')
        .filter(|c| !c.is_empty())
        .collect();
    if abs_comps.is_empty() {
        return ExcludePathTestResult {
            included: true,
            matched_rule: None,
            matched_line: None,
            matched_source: ExcludeMatchSource::None,
        };
    }

    let norm_src = normalize_lexical_path(source_root);
    let src_str = norm_src.to_string_lossy();
    let src_comps_len = src_str
        .trim_start_matches('/')
        .split('/')
        .filter(|c| !c.is_empty())
        .count();
    let start_len = if candidate_path.starts_with(&norm_src) && src_comps_len > 0 {
        src_comps_len.min(abs_comps.len())
    } else {
        1
    };

    let compiled = compile_exclude_rules(rules, home_dir);
    let mut last_verdict = ExcludePathTestResult {
        included: true,
        matched_rule: None,
        matched_line: None,
        matched_source: ExcludeMatchSource::None,
    };
    for prefix_len in start_len..=abs_comps.len() {
        let verdict =
            eval_compiled_rules_on_prefix(&compiled, &abs_comps[..prefix_len], rules.ignore_case);
        if !verdict.included {
            return verdict;
        }
        last_verdict = verdict;
    }
    last_verdict
}

/// A local Kestic destination whose repository lies inside a backup source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRepoMatch {
    pub destination_id: DestinationId,
    pub destination_name: String,
    pub(crate) repo_path: PathBuf,
    /// Normalized folder rule (`$HOME/...` or `/...`) to add to [`ExcludeRules::folders`].
    pub normalized_rule: String,
    /// Escaped restic exclude line for expert syntax (`ExcludeRules::lines`).
    pub(crate) expert_line: String,
}

/// Resolves `source` and `repo_path` with [`resolve_path`] and, if
/// `resolved_repo` lies inside or equals `resolved_source`, returns the path relative to
/// `normalize_lexical_path(source)` plus its normalized folder rule (`$HOME/...` or `/...`).
fn match_local_repo_in_source(
    source: &Path,
    repo_path: &Path,
    home_dir: Option<&Path>,
) -> Option<(PathBuf, String)> {
    let resolved_source = resolve_path(source);
    let resolved_repo = resolve_path(repo_path);
    if resolved_source.as_os_str().is_empty() || resolved_repo.as_os_str().is_empty() {
        return None;
    }
    let rel = resolved_repo.strip_prefix(&resolved_source).ok()?;
    let base_source = if source.is_absolute() {
        normalize_lexical_path(source)
    } else {
        resolved_source.clone()
    };
    let rule_path = if rel.as_os_str().is_empty() {
        base_source
    } else {
        base_source.join(rel)
    };
    let normalized_rule = normalize_folder_rule(&rule_path.to_string_lossy(), home_dir);
    if normalized_rule.is_empty() {
        return None;
    }
    Some((rule_path, normalized_rule))
}

/// Returns the automatic normalized folder exclude rule when `destination` is a local destination
/// whose repository lies inside (or equals) `source` after resolving symbolic links and `..`.
pub fn own_repository_exclude_rule(
    source: &Path,
    destination: &Destination,
    home_dir: Option<&Path>,
) -> Option<String> {
    let DestinationKind::Local { path } = &destination.kind else {
        return None;
    };
    match_local_repo_in_source(source, path, home_dir).map(|(_, norm)| norm)
}

/// Returns all other local Kestic destinations whose repository lies inside (or equals) `source`
/// and is not already excluded by `excludes`.
pub fn find_other_repositories_in_source(
    source: &Path,
    own_destination_id: Option<&DestinationId>,
    destinations: &[Destination],
    excludes: Option<&ExcludeRules>,
    home_dir: Option<&Path>,
) -> Vec<SourceRepoMatch> {
    let mut matches = Vec::new();
    for dest in destinations {
        if own_destination_id == Some(&dest.id) {
            continue;
        }
        let DestinationKind::Local { path } = &dest.kind else {
            continue;
        };
        let Some((rule_path, normalized_rule)) = match_local_repo_in_source(source, path, home_dir)
        else {
            continue;
        };
        if let Some(rules) = excludes {
            let eval = evaluate_exclude_path(rules, source, home_dir, &rule_path.to_string_lossy());
            if !eval.included {
                continue;
            }
        }
        let expert_line = folder_rule_line(&normalized_rule);
        matches.push(SourceRepoMatch {
            destination_id: dest.id.clone(),
            destination_name: dest.name.clone(),
            repo_path: path.clone(),
            normalized_rule,
            expert_line,
        });
    }
    matches
}

/// Resolves the user's download directory from `user-dirs.dirs` (`XDG_DOWNLOAD_DIR`),
/// falling back to `$HOME/Downloads` when `user-dirs.dirs` is absent or has no entry.
pub fn user_downloads_dir(
    home_dir: Option<&Path>,
    xdg_config_home: Option<&Path>,
) -> Option<PathBuf> {
    let cfg_dir = xdg_config_home
        .map(Path::to_path_buf)
        .or_else(|| home_dir.map(|h| h.join(".config")));
    if let Some(cfg) = cfg_dir {
        let user_dirs = cfg.join("user-dirs.dirs");
        if let Ok(contents) = std::fs::read_to_string(&user_dirs) {
            for raw_line in contents.lines() {
                let line = raw_line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some(val) = line.strip_prefix("XDG_DOWNLOAD_DIR=") {
                    let unquoted = val.trim().trim_matches('"').trim_matches('\'');
                    if !unquoted.is_empty() {
                        if let Some(rest) = unquoted
                            .strip_prefix("$HOME/")
                            .or_else(|| unquoted.strip_prefix("${HOME}/"))
                        {
                            if let Some(home) = home_dir {
                                return Some(home.join(rest));
                            }
                        } else if unquoted == "$HOME" || unquoted == "${HOME}" {
                            if let Some(home) = home_dir {
                                return Some(home.to_path_buf());
                            }
                        } else {
                            return Some(PathBuf::from(unquoted));
                        }
                    }
                }
            }
        }
    }
    home_dir.map(|h| h.join("Downloads"))
}

/// Returns the default exclude rules for a backup created by the onboarding wizard:
/// `$HOME/.cache`, Trash (`$HOME/.local/share/Trash`), the user's download folder from
/// `user-dirs.dirs`, `--exclude-caches`, and `--one-file-system`.
pub fn onboarding_default_excludes(
    home_dir: Option<&Path>,
    xdg_config_home: Option<&Path>,
) -> ExcludeRules {
    let mut folders = vec!["$HOME/.cache".to_string()];
    if let Some(downloads) = user_downloads_dir(home_dir, xdg_config_home) {
        let norm = normalize_folder_rule(&downloads.to_string_lossy(), home_dir);
        if !norm.is_empty() && norm != "$HOME" && !folders.contains(&norm) {
            folders.push(norm);
        }
    }
    ExcludeRules {
        folders,
        exclude_caches: true,
        exclude_trash: true,
        one_file_system: true,
        ..ExcludeRules::default()
    }
}

#[cfg(test)]
mod tests;
