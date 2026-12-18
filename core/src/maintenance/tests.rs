// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn lines_of(text: &str) -> Vec<String> {
    text.lines().map(ToOwned::to_owned).collect()
}

#[test]
fn parse_prune_dry_run_prefers_total_prune_and_remaining_on_real_fixtures() {
    let f18 = lines_of(include_str!("../../tests/fixtures/prune_restic_0.18.0.txt"));
    let s18 = parse_prune_dry_run_output(&f18, "restic prune --dry-run --no-lock".to_string());
    assert_eq!(s18.delete_packs, Some(4), "restic 0.18 total prune blobs");
    assert_eq!(s18.keep_packs, Some(8), "restic 0.18 remaining blobs");
    assert_eq!(
        s18.freed_bytes(),
        Some(1_297),
        "restic 0.18 freed_bytes must come from total prune (1.267 KiB)"
    );

    let f19 = lines_of(include_str!("../../tests/fixtures/prune_restic_0.19.1.txt"));
    let s19 = parse_prune_dry_run_output(&f19, "restic prune --dry-run --no-lock".to_string());
    assert_eq!(s19.delete_packs, Some(8), "restic 0.19 total prune blobs");
    assert_eq!(s19.keep_packs, Some(8), "restic 0.19 remaining blobs");
    assert_eq!(
        s19.freed_bytes(),
        Some(1_003_857),
        "restic 0.19 freed_bytes must come from total prune (980.330 KiB)"
    );
}

#[test]
fn parse_prune_dry_run_repack_only_and_rejects_unused_size_after_prune() {
    let repack_only = lines_of(
        "to repack:             6 blobs / 1.148 MiB\n\
         this removes:          4 blobs / 512 KiB\n\
         to delete:             0 blobs / 0 B\n\
         total prune:           4 blobs / 512 KiB\n\
         remaining:             10 blobs / 2 MiB\n\
         unused size after prune: 1.5 MiB (75.00% of remaining size)",
    );
    let summary = parse_prune_dry_run_output(&repack_only, String::new());
    assert_eq!(summary.delete_packs, Some(4));
    assert_eq!(summary.keep_packs, Some(10));
    assert_eq!(
        summary.freed_bytes(),
        Some(512 * 1024),
        "repack-only prune must report total prune size, not 0 B from to delete"
    );

    // `unused size after prune:` is remaining unused space, never freed space.
    let unused_only = lines_of("unused size after prune: 1.5 MiB (75.00% of remaining size)");
    let unused_summary = parse_prune_dry_run_output(&unused_only, String::new());
    assert_eq!(unused_summary.freed_bytes(), None);
    assert_eq!(unused_summary.delete_packs, None);
    assert_eq!(unused_summary.keep_packs, None);
}

#[test]
fn parse_prune_dry_run_legacy_malformed_and_empty_outputs() {
    let legacy = lines_of("to delete: 12 packs (3.4 MiB)\nto keep: 20 packs");
    let legacy_summary = parse_prune_dry_run_output(&legacy, String::new());
    assert_eq!(legacy_summary.delete_packs, Some(12));
    assert_eq!(legacy_summary.keep_packs, Some(20));
    assert_eq!(legacy_summary.freed_size().as_deref(), Some("3.4 MiB"));

    // Size-without-space token (`12MiB`) or size-only (`0 B`) must not be misparsed as pack/blob count.
    let malformed = lines_of("to delete: 12MiB");
    let malformed_summary = parse_prune_dry_run_output(&malformed, String::new());
    assert_eq!(malformed_summary.delete_packs, None);

    let size_only = lines_of("to delete: 0 B");
    let size_only_summary = parse_prune_dry_run_output(&size_only, String::new());
    assert_eq!(size_only_summary.delete_packs, None);
    assert_eq!(size_only_summary.freed_bytes(), Some(0));

    // Pack count must come from the same summary line as freed_summary.
    let mixed = lines_of("to delete: 4 blobs / 512 KiB\ntotal prune: 0 B");
    let mixed_summary = parse_prune_dry_run_output(&mixed, String::new());
    assert_eq!(mixed_summary.freed_bytes(), Some(0));
    assert_eq!(mixed_summary.delete_packs, None);

    let empty = parse_prune_dry_run_output(&[], "cmd".to_string());
    assert_eq!(empty.delete_packs, None);
    assert_eq!(empty.keep_packs, None);
    assert_eq!(empty.freed_bytes(), None);
}
