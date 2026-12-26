// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::backup::write_exclude_file_with_home;
use crate::model::{Backup, Destination, DestinationKind, ModelError, Source};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

#[test]
fn ac_m2_01_7_and_01_9_simple_folder_rule_home_relative_vs_outside_home() {
    let home_alt = Path::new("/home/alt");

    // AC-M2-01-7: folder inside $HOME -> `$HOME/Downloads`
    let mut rules_inside = ExcludeRules {
        folders: vec!["/home/alt/Downloads".to_string()],
        ..ExcludeRules::default()
    };
    assert_eq!(
        rules_inside.to_exclude_file_contents_with_home(Some(home_alt)),
        "$HOME/Downloads\n"
    );
    rules_inside.normalize_folders(Some(home_alt));
    assert_eq!(rules_inside.folders, vec!["$HOME/Downloads"]);
    assert_eq!(
        normalize_folder_rule("/home/alt/Downloads/", Some(home_alt)),
        "$HOME/Downloads"
    );

    // AC-M2-01-9: folder outside $HOME -> absolute anchored path `/media/daten/tmp`
    let mut rules_outside = ExcludeRules {
        folders: vec!["/media/daten/tmp".to_string()],
        ..ExcludeRules::default()
    };
    assert_eq!(
        rules_outside.to_exclude_file_contents_with_home(Some(home_alt)),
        "/media/daten/tmp\n"
    );
    rules_outside.normalize_folders(Some(home_alt));
    assert_eq!(rules_outside.folders, vec!["/media/daten/tmp"]);

    // Also verify persisted exclude file via write_exclude_file_with_home.
    let dir = TempDir::new().expect("tempdir");
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    let mut backup = Backup::new("Folders", Source::folder("/home/alt"), dest.id).expect("backup");
    backup.excludes = ExcludeRules {
        folders: vec![
            "/home/alt/Downloads".to_string(),
            "/media/daten/tmp".to_string(),
        ],
        ..ExcludeRules::default()
    };
    let excl_path =
        write_exclude_file_with_home(dir.path(), &backup, Some(home_alt)).expect("write excl");
    assert_eq!(
        fs::read_to_string(excl_path).expect("read excl"),
        "$HOME/Downloads\n/media/daten/tmp\n"
    );
}

#[test]
fn exclude_options_validation() {
    // Size validation.
    assert_eq!(validate_exclude_larger_than("500M").unwrap(), "500M");
    assert_eq!(validate_exclude_larger_than(" 2G ").unwrap(), "2G");
    assert_eq!(validate_exclude_larger_than("1024").unwrap(), "1024");
    assert!(matches!(
        validate_exclude_larger_than(""),
        Err(ModelError::InvalidBackup(ref msg)) if msg.contains("must not be blank")
    ));
    assert!(matches!(
        validate_exclude_larger_than("0"),
        Err(ModelError::InvalidBackup(ref msg)) if msg.contains("greater than 0")
    ));
    assert!(matches!(
        validate_exclude_larger_than("0G"),
        Err(ModelError::InvalidBackup(ref msg)) if msg.contains("greater than 0")
    ));
    assert!(matches!(
        validate_exclude_larger_than("500X"),
        Err(ModelError::InvalidBackup(ref msg)) if msg.contains("invalid exclude_larger_than size")
    ));
    assert!(matches!(
        validate_exclude_larger_than("-10M"),
        Err(ModelError::InvalidBackup(ref msg)) if msg.contains("invalid exclude_larger_than size")
    ));

    let bad_size = ExcludeRules {
        exclude_larger_than: Some("0M".to_string()),
        ..ExcludeRules::default()
    };
    assert!(matches!(
        bad_size.validate(),
        Err(ModelError::InvalidBackup(ref msg)) if msg.contains("greater than 0")
    ));

    let bad_marker = ExcludeRules {
        exclude_if_present: vec!["   ".to_string()],
        ..ExcludeRules::default()
    };
    assert!(matches!(
        bad_marker.validate(),
        Err(ModelError::InvalidBackup(ref msg)) if msg.contains("exclude_if_present")
    ));

    let bad_folder = ExcludeRules {
        folders: vec!["/tmp/a\nb".to_string()],
        ..ExcludeRules::default()
    };
    assert!(matches!(
        bad_folder.validate(),
        Err(ModelError::InvalidBackup(ref msg)) if msg.contains("newlines or NUL")
    ));

    let bad_bang_folder = ExcludeRules {
        folders: vec!["!important".to_string()],
        ..ExcludeRules::default()
    };
    assert!(matches!(
        bad_bang_folder.validate(),
        Err(ModelError::InvalidBackup(ref msg)) if msg.contains("must not start with '!' or '#'")
    ));

    let bad_hash_folder = ExcludeRules {
        folders: vec!["#comment".to_string()],
        ..ExcludeRules::default()
    };
    assert!(matches!(
        bad_hash_folder.validate(),
        Err(ModelError::InvalidBackup(ref msg)) if msg.contains("must not start with '!' or '#'")
    ));

    let bad_nul_folder = ExcludeRules {
        folders: vec!["/tmp/a\0b".to_string()],
        ..ExcludeRules::default()
    };
    assert!(matches!(
        bad_nul_folder.validate(),
        Err(ModelError::InvalidBackup(ref msg)) if msg.contains("newlines or NUL")
    ));

    let bad_newline_line = ExcludeRules {
        lines: vec!["*.tmp\n*.bak".to_string()],
        ..ExcludeRules::default()
    };
    assert!(matches!(
        bad_newline_line.validate(),
        Err(ModelError::InvalidBackup(ref msg)) if msg.contains("must not contain newlines or NUL")
    ));
}

#[test]
fn issue_379_folder_rule_lines_take_the_name_literally() {
    let home = Path::new("/home/u");
    let line = |folder: &str| {
        let rules = ExcludeRules {
            folders: vec![folder.to_string()],
            ..ExcludeRules::default()
        };
        rules.to_exclude_file_contents_with_home(Some(home))
    };
    let masked = [
        ("/home/u/Fotos [2020]", "$HOME/Fotos \\[2020\\]\n"),
        ("/home/u/a*b?", "$HOME/a\\*b\\?\n"),
        ("/home/u/back\\slash", "$HOME/back\\\\slash\n"),
        ("/data/x]y", "/data/x\\]y\n"),
    ];
    for (folder, expected) in masked {
        assert_eq!(line(folder), expected, "(a) {folder}");
    }
    let dollar = [
        ("/home/u/Kosten $X", "$HOME/Kosten [$]X\n"),
        ("/data/$HOME/z", "/data/[$]HOME/z\n"),
        ("/data/end$", "/data/end[$]\n"),
    ];
    for (folder, expected) in dollar {
        assert_eq!(line(folder), expected, "(b) {folder}");
    }
    assert_eq!(
        line("/home/u/Grüne Ordner"),
        "$HOME/Grüne Ordner\n",
        "(c) spaces and umlauts"
    );
    assert_eq!(line("/home/u"), "$HOME\n", "(d) the home folder itself");
    assert_eq!(
        line("/home/u/Kosten $X"),
        "$HOME/Kosten [$]X\n",
        "(d) only the prefix stays a variable"
    );
    let expert = ExcludeRules::from_text("$HOME/.cache\n**/*.[ot]mp\n!keep\\?");
    assert_eq!(
        expert.to_exclude_file_contents_with_home(Some(home)),
        "$HOME/.cache\n**/*.[ot]mp\n!keep\\?\n",
        "(e) expert lines unchanged"
    );
    assert_eq!(
        literal_exclude_pattern("/data/a\nb\rc.txt"),
        "/data/a?b?c.txt",
        "(f) line breaks"
    );
}

/// AC-M8-709-4: `classify_exclude_line` distinguishes blank/comment, negated, plain path, and glob lines.
#[test]
fn ac_m8_709_4_classify_exclude_line_distinguishes_plain_glob_negated_and_comments() {
    assert_eq!(classify_exclude_line(""), ExcludeLineKind::BlankOrComment);
    assert_eq!(
        classify_exclude_line("   # comment"),
        ExcludeLineKind::BlankOrComment
    );
    assert_eq!(
        classify_exclude_line("!dir/inner"),
        ExcludeLineKind::Negated("dir/inner".to_string())
    );
    assert_eq!(
        classify_exclude_line("$HOME/.cache"),
        ExcludeLineKind::PlainPath("$HOME/.cache".to_string())
    );
    assert_eq!(
        classify_exclude_line(r"a\*b"),
        ExcludeLineKind::PlainPath(r"a\*b".to_string())
    );
    assert_eq!(
        classify_exclude_line("*.tmp"),
        ExcludeLineKind::GlobPattern("*.tmp".to_string())
    );
    assert_eq!(
        classify_exclude_line("dir/?oo"),
        ExcludeLineKind::GlobPattern("dir/?oo".to_string())
    );
    assert_eq!(
        classify_exclude_line("file[12].txt"),
        ExcludeLineKind::GlobPattern("file[12].txt".to_string())
    );
}
