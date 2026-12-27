// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

/// AC-M7-496-1 (a): shortens `$HOME` prefixes to `~` while preserving sibling prefixes and
/// `..` traversal paths.
#[test]
fn shorten_home_with_handles_home_and_traversal() {
    let home = Path::new("/home/alice");
    assert_eq!(
        shorten_home_with("/home/alice/Restored/Docs", Some(home)),
        "~/Restored/Docs"
    );
    assert_eq!(shorten_home_with("/home/alice", Some(home)), "~");
    assert_eq!(
        shorten_home_with("/home/alice/", Some(Path::new("/home/alice/"))),
        "~"
    );
    assert_eq!(
        shorten_home_with("/home/alice2/Docs", Some(home)),
        "/home/alice2/Docs"
    );
    assert_eq!(
        shorten_home_with("/home/alice/../bob/Docs", Some(home)),
        "/home/alice/../bob/Docs"
    );
    assert_eq!(shorten_home_with("/tmp/out", None), "/tmp/out");
}
