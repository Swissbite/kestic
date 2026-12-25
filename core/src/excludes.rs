// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Exclude rules, linting, path evaluation, folder import, and cleanup.

pub mod cleanup;
pub mod eval;
pub mod form;
pub mod import;
pub mod lint;
pub mod matching;
pub mod rules;

pub use cleanup::{
    MissingExcludeFoldersPlan, MissingExcludedFolder, MissingExpertExcludeLine,
    apply_missing_exclude_cleanup, apply_missing_exclude_cleanup_for_backup,
    is_backup_source_reachable, scan_missing_exclude_folders,
    scan_missing_exclude_folders_for_backup,
};
#[cfg(test)]
pub(crate) use eval::expand_home_var;
pub use eval::{
    ExcludeMatchSource, ExcludePathTestResult, SourceRepoMatch, evaluate_exclude_path,
    find_other_repositories_in_source, onboarding_default_excludes, own_repository_exclude_rule,
    user_downloads_dir,
};
pub use import::{
    ExcludeFolderImportPlan, ImportSkipReason, ImportableExcludeFolder, KeptExpertRule,
    apply_exclude_folder_import, has_importable_exclude_folders, plan_exclude_folder_import,
};
pub use lint::{ExcludeLintKind, ExcludeLintWarning, lint_exclude_rules};
pub use rules::{
    ExcludeLineKind, ExcludeRules, TRASH_EXCLUDE_PATTERNS, classify_exclude_line,
    expand_folder_rule_path, has_excluded_descendant, literal_exclude_pattern,
    merge_exclude_folders, normalize_folder_rule, validate_exclude_larger_than,
};
pub(crate) use rules::{folder_rule_line, normalize_and_expand_rule};

#[cfg(test)]
mod tests;
