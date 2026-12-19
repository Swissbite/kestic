// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[test]
fn known_hosts_names_follow_ssh() {
    let target = |port, alias: Option<&str>| SshTarget {
        hostname: "nas.local".to_string(),
        port,
        host_key_alias: alias.map(ToOwned::to_owned),
    };
    assert_eq!(target(22, None).known_hosts_name(), "nas.local");
    assert_eq!(target(2222, None).known_hosts_name(), "[nas.local]:2222");
    assert_eq!(target(2222, Some("mynas")).known_hosts_name(), "mynas");
}

#[test]
fn entries_of_ssh_keygen_find_output_are_parsed() {
    let out = format!(
        "# Host [h]:2222 found: line 1\n\
         [h]:2222 ssh-ed25519 {KEY_A}\n\
         |1|abc=|def= ecdsa-sha2-nistp256 {KEY_ECDSA} comment\n\
         @cert-authority * ssh-ed25519 {KEY_A}\n\
         @revoked [h]:2222 ssh-ed25519 {KEY_B}\n"
    );
    let entries = parse_entries(&out);
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].key_type, "ssh-ed25519");
    assert_eq!(entries[1].key, KEY_ECDSA);
    assert!(entries[2].revoked);
    assert_eq!(entries[2].key, KEY_B);
}

/// M5-S01: a `known_hosts` file Kestic cannot read is skipped, as ssh skips it, instead of
/// failing the check.
#[test]
fn m5_01_unreadable_known_hosts_file_is_skipped() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("dir");
    let file = dir.path().join("known_hosts");
    fs::write(&file, format!("nas.local ssh-ed25519 {KEY_A}\n")).expect("write");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).expect("chmod");
    let found = lookup("nas.local", &file);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("chmod back");
    assert!(
        matches!(&found, Ok(entries) if entries.is_empty()),
        "{found:?}"
    );
    let readable = lookup("nas.local", &file).expect("readable file");
    assert_eq!(readable.len(), 1, "the readable file is read");
}

/// M5-S01 (AC-M5-01-7): a line whose key ssh cannot read (cut off, no base64, the blob of
/// another type, nothing after the type) is no entry, as for ssh.
#[test]
fn m5_01_lines_with_an_unreadable_key_are_no_entries() {
    let cut = &KEY_A[..KEY_A.len() - 8];
    let type_only = "AAAAC3NzaC1lZDI1NTE5";
    for (case, line) in [
        ("cut off", format!("h ssh-ed25519 {cut}")),
        ("no base64", "h ssh-ed25519 garbage!".to_string()),
        ("other type", format!("h ssh-rsa {KEY_A}")),
        ("type only", format!("h ssh-ed25519 {type_only}")),
        ("revoked, cut off", format!("@revoked h ssh-ed25519 {cut}")),
    ] {
        assert!(parse_entries(&line).is_empty(), "{case}: {line}");
    }
}

/// M5-S01 (AC-M5-01-7): a line for the host whose key ssh cannot read does not count as a
/// changed key; the key the server shows is trusted.
#[test]
fn m5_01_an_unreadable_key_line_is_no_changed_key() {
    let cut = &KEY_A[..KEY_A.len() - 8];
    for line in [
        format!("h.example ssh-ed25519 {cut}\n"),
        "h.example ssh-ed25519 garbage!\n".to_string(),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = temp_paths(dir.path());
        fs::write(&paths.user, &line).expect("write user known_hosts");
        assert_eq!(
            trust(&paths, &scanned("h.example", KEY_B)).expect("trust"),
            HostKeyCheck::Known,
            "{line}"
        );
        assert_eq!(
            fs::read_to_string(&paths.kestic).expect("read"),
            format!("h.example ssh-ed25519 {KEY_B}\n"),
            "the shown key is written"
        );
    }
}

#[test]
fn a_line_that_is_no_utf8_neither_blocks_nor_changes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = KnownHostsPaths {
        kestic: dir.path().join("kestic").join("known_hosts"),
        user: dir.path().join("known_hosts.user"),
        system: dir.path().join("known_hosts.system"),
        ssh_config: None,
    };
    fs::create_dir_all(dir.path().join("kestic")).expect("mkdir");
    let keep = b"keep.example ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKeepKeepKeepKeepKeepKeepKeepKeepKeepKeepKe\n# caf\xe9\n";
    let gone = b"gone.example ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGoneGoneGoneGoneGoneGoneGoneGoneGoneGoneGo\n";
    fs::write(&paths.kestic, [&keep[..], &gone[..]].concat()).expect("write");
    assert!(
        forget(&paths, "gone.example").expect("forget"),
        "line removed"
    );
    assert_eq!(fs::read(&paths.kestic).expect("read"), keep.to_vec());
    let key = ScannedHostKey {
        name: "new.example".to_string(),
        host: "new.example".to_string(),
        port: 22,
        key_type: "ssh-ed25519".to_string(),
        key: "AAAAC3NzaC1lZDI1NTE5AAAAINewNewNewNewNewNewNewNewNewNewNewNewNewNewNe".to_string(),
        fingerprint_sha256: String::new(),
    };
    assert_eq!(trust(&paths, &key).expect("trust"), HostKeyCheck::Known);
    let written = fs::read(&paths.kestic).expect("read");
    assert!(
        written.starts_with(keep),
        "the other lines keep their bytes"
    );
    assert!(written.ends_with(b"new.example ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAINewNewNewNewNewNewNewNewNewNewNewNewNewNewNe\n"));
}

#[test]
fn forget_matches_case_insensitively_and_strips_only_target_from_multi_host_lines() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = temp_paths(dir.path());
    let content = format!(
        "H.Example ssh-ed25519 {KEY_A}\n\
         h.example,two.example ssh-ed25519 {KEY_A}\n\
         other.example ssh-ed25519 {KEY_B}\n\
         @cert-authority h.example ssh-ed25519 {KEY_A}\n"
    );
    fs::write(&paths.kestic, content).expect("write");

    assert!(forget(&paths, "h.example").expect("forget"));
    assert_eq!(
        fs::read_to_string(&paths.kestic).expect("read"),
        format!(
            "two.example ssh-ed25519 {KEY_A}\n\
             other.example ssh-ed25519 {KEY_B}\n\
             @cert-authority h.example ssh-ed25519 {KEY_A}\n"
        )
    );
    assert!(
        !forget(&paths, "h.example").expect("second forget"),
        "nothing left to remove"
    );
}

const KEY_A: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIDs3azM0A+L/eWx8w8fjCWEg9C28yO26W7PfAf94XvHq";
const KEY_B: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIKJIQrwuBBjZZ5pj4R9SRKB6ie3rmpih689TdvvKAeGQ";
const KEY_ECDSA: &str = "AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBHhEg4IZO4e7gCyzonrFu4UUPaxndtB0O5MABz3p9IwkTKD/kEBm7NH52lzDAh36YJlhaUXUPigG6NGlr619FKQ=";

fn temp_paths(dir: &Path) -> KnownHostsPaths {
    fs::create_dir_all(dir.join("kestic")).expect("mkdir");
    KnownHostsPaths {
        kestic: dir.join("kestic").join("known_hosts"),
        user: dir.join("known_hosts.user"),
        system: dir.join("known_hosts.system"),
        ssh_config: None,
    }
}

fn scanned(name: &str, key: &str) -> ScannedHostKey {
    ScannedHostKey {
        name: name.to_string(),
        host: "h.example".to_string(),
        port: 22,
        key_type: "ssh-ed25519".to_string(),
        key: key.to_string(),
        fingerprint_sha256: String::new(),
    }
}

/// M5-S01 (AC-M5-01-4): a name from `ssh -G` that would be a pattern, a marker or a broken
/// line in `known_hosts` is refused before any key is scanned or written; a plain alias and
/// an IPv6 address pass.
#[test]
fn m5_01_names_from_the_ssh_configuration_must_be_plain() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = dir.path().join("ssh_config");
    fs::write(
        &config,
        "Host star\n  HostKeyAlias *\n\
         Host question\n  HostKeyAlias nas?\n\
         Host negated\n  HostKeyAlias !nas\n\
         Host list\n  HostKeyAlias a,b\n\
         Host hashed\n  HostKeyAlias |1|abc\n\
         Host spaced\n  HostKeyAlias \"a b\"\n\
         Host marker\n  HostKeyAlias @revoked\n\
         Host dash\n  HostName -oProxyCommand=x\n\
         Host pipe\n  HostName a|b\n\
         Host alias\n  HostName 127.0.0.1\n  HostKeyAlias mynas\n\
         Host six\n  HostName ::1\n\
         Host literal\n  HostName 127.0.0.1\n  HostKeyAlias none\n",
    )
    .expect("write ssh_config");
    let config = Some(config.as_path());
    for host in [
        "star", "question", "negated", "list", "hashed", "spaced", "marker", "dash", "pipe",
    ] {
        let resolved = resolve_target(host, 22, "anna", config);
        assert!(
            matches!(resolved, Err(HostKeyError::UnusableName(_))),
            "{host}: {resolved:?}"
        );
    }
    let alias = resolve_target("alias", 22, "anna", config).expect("plain alias");
    assert_eq!(alias.known_hosts_name(), "mynas");
    let six = resolve_target("six", 2222, "anna", config).expect("IPv6 address");
    assert_eq!(six.known_hosts_name(), "[::1]:2222");
    // ssh takes the alias `none` literally; only a jump host is turned off by `none`.
    let literal = resolve_target("literal", 22, "anna", config).expect("alias none");
    assert_eq!(literal.known_hosts_name(), "none");

    // Trust writes nothing for such a name either.
    let paths = temp_paths(dir.path());
    let refused = trust(&paths, &scanned("*", KEY_A));
    assert!(
        matches!(refused, Err(HostKeyError::UnusableName(_))),
        "{refused:?}"
    );
    assert!(!paths.kestic.exists(), "nothing written");
}

/// M5-S01 (AC-M5-01-4, AC-M5-01-7): a revoked entry for another key of the server does not
/// stop trusting the key it shows, as in [`check_host_key`]; the revoked key itself stays a
/// changed key.
#[test]
fn m5_01_trust_reads_a_revoked_entry_like_the_check() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = temp_paths(dir.path());
    let revoked = format!("@revoked h.example ssh-ed25519 {KEY_A}\n");
    fs::write(&paths.user, &revoked).expect("write user known_hosts");

    assert_eq!(
        trust(&paths, &scanned("h.example", KEY_A)).expect("trust revoked"),
        HostKeyCheck::Changed(ChangedHostKey::in_file(&paths.user))
    );
    assert!(!paths.kestic.exists(), "the revoked key is not written");
    assert_eq!(
        trust(&paths, &scanned("h.example", KEY_B)).expect("trust"),
        HostKeyCheck::Known
    );
    assert_eq!(
        fs::read_to_string(&paths.kestic).expect("read"),
        format!("h.example ssh-ed25519 {KEY_B}\n"),
        "the shown key is written"
    );
    assert_eq!(
        fs::read_to_string(&paths.user).expect("read user"),
        revoked,
        "the user's file stays as it is"
    );
}

/// M5-S01 (AC-M5-01-5 (c)): resolving the host name counts against the time of the key scan;
/// a resolver that does not answer leaves the name itself, at once after the limit.
#[test]
fn m5_01_name_resolution_stays_within_the_time_limit() {
    fn hanging(_: &str, _: u16) -> Vec<std::net::IpAddr> {
        // quiet window: a resolver that does not answer within the limit
        std::thread::sleep(Duration::from_secs(30));
        Vec::new()
    }
    fn twice(_: &str, _: u16) -> Vec<std::net::IpAddr> {
        let ip = std::net::IpAddr::from([192, 0, 2, 7]);
        vec![ip, ip, std::net::IpAddr::from([192, 0, 2, 8])]
    }
    let target = SshTarget {
        hostname: "nas.example".to_string(),
        port: 22,
        host_key_alias: None,
    };
    let started = std::time::Instant::now();
    let addresses = scan_addresses(&target, Duration::from_millis(300), hanging);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "waited {:?}",
        started.elapsed()
    );
    assert_eq!(addresses, vec!["nas.example".to_string()]);
    assert_eq!(
        scan_addresses(&target, Duration::from_secs(5), twice),
        vec!["192.0.2.7".to_string(), "192.0.2.8".to_string()]
    );
}

/// M5-S01 (AC-M5-01-5 (c)): a command of the user's configuration that ssh started in the
/// background and that holds ssh's output open does not hold up the check either.
#[test]
fn m5_01_a_background_command_of_the_configuration_does_not_hold_up_the_check() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = dir.path().join("ssh_config");
    let marker = format!("kestic-match-bg-{}", std::process::id());
    fs::write(
        &config,
        format!("Match exec \"(sleep 30; : {marker}) >&2 & true\"\n  HostKeyAlias slow\n"),
    )
    .expect("write");
    let paths = temp_paths(dir.path()).with_ssh_config(Some(&config));
    let started = std::time::Instant::now();
    let checked = check_host_key("nas.example", 22, "anna", &paths, Duration::from_secs(1));
    let elapsed = started.elapsed();
    assert!(
        matches!(checked, Err(HostKeyError::ConfigNoAnswer { .. })),
        "{checked:?}"
    );
    assert!(elapsed < Duration::from_secs(3), "waited {elapsed:?}");
}

/// M5-S01 (AC-M5-01-5 (c)): `ssh -G`, which may run commands of the user's configuration
/// (`Match exec`), counts against the time of the host key check.
#[test]
fn m5_01_asking_ssh_counts_against_the_time_limit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = dir.path().join("ssh_config");
    let marker = format!("kestic-match-exec-{}", std::process::id());
    fs::write(
        &config,
        format!("Match exec \"sleep 5; : {marker}\"\n  HostKeyAlias slow\n"),
    )
    .expect("write");
    let paths = temp_paths(dir.path()).with_ssh_config(Some(&config));
    let started = std::time::Instant::now();
    let checked = check_host_key("nas.example", 22, "anna", &paths, Duration::from_secs(1));
    let elapsed = started.elapsed();
    assert!(
        matches!(checked, Err(HostKeyError::ConfigNoAnswer { .. })),
        "{checked:?}"
    );
    assert!(elapsed < Duration::from_secs(3), "waited {elapsed:?}");
    // The command of the configuration ends with ssh.
    kestic_test_support::wait::wait_for_value(
        Duration::from_secs(5),
        "no command of the configuration left running",
        || {
            fs::read_dir("/proc")
                .expect("/proc")
                .filter_map(|entry| fs::read(entry.ok()?.path().join("cmdline")).ok())
                .map(|cmdline| String::from_utf8_lossy(&cmdline).replace('\0', " "))
                .filter(|cmdline| cmdline.contains(&marker))
                .collect::<Vec<String>>()
        },
        Vec::is_empty,
    );
}

/// A fresh public key of `key_type` (`ed25519`, `ecdsa`), in base64.
fn fresh_key(dir: &Path, key_type: &str) -> String {
    let file = dir.join(format!(
        "fresh-{key_type}-{}",
        crate::model::RunId::generate().expect("id")
    ));
    let out = Command::new("ssh-keygen")
        .args(["-q", "-t", key_type, "-N", "", "-f"])
        .arg(&file)
        .output()
        .expect("ssh-keygen");
    assert!(out.status.success(), "{out:?}");
    let public = fs::read_to_string(file.with_extension("pub")).expect("public key");
    public.split_whitespace().nth(1).expect("key").to_string()
}

fn replacement_of(name: &str, old: &str, new: &str) -> HostKeyReplacement {
    HostKeyReplacement {
        new: scanned(name, new),
        old_key_type: "ssh-ed25519".to_string(),
        old_key: old.to_string(),
        old_fingerprint_sha256: String::new(),
        kept: Vec::new(),
    }
}

fn target(name: &str) -> SshTarget {
    SshTarget {
        hostname: name.to_string(),
        port: 22,
        host_key_alias: None,
    }
}

/// AC-M6-62-3: replacing the key of one server changes only its lines in Kestic's file: a
/// line of several servers keeps the others, a hashed and a differently written line of
/// the server go, everything else keeps its bytes and order, and the file stays `0600`.
#[test]
fn ac_m6_62_3_replace_touches_only_that_host() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = temp_paths(dir.path());
    let hashed_file = dir.path().join("hashed");
    fs::write(&hashed_file, format!("h.example ssh-ed25519 {KEY_A}\n")).expect("write");
    let out = Command::new("ssh-keygen")
        .arg("-H")
        .arg("-f")
        .arg(&hashed_file)
        .output()
        .expect("ssh-keygen -H");
    assert!(out.status.success(), "{out:?}");
    let hashed = fs::read_to_string(&hashed_file).expect("hashed line");
    assert!(hashed.starts_with("|1|"), "{hashed}");
    let before: Vec<u8> = [
        b"# my servers\n".to_vec(),
        format!("other.example ssh-ed25519 {KEY_B}\n").into_bytes(),
        format!("h.example,two.example ssh-ed25519 {KEY_A}\n").into_bytes(),
        format!("[h.example]:2222 ssh-ed25519 {KEY_A}\n").into_bytes(),
        b"# caf\xe9\n".to_vec(),
        hashed.into_bytes(),
        format!("H.Example ssh-ed25519 {KEY_A}\n").into_bytes(),
        format!("@cert-authority h.example ssh-ed25519 {KEY_A}\n").into_bytes(),
        format!("h.example ssh-ed25519 {KEY_A}\n").into_bytes(),
        format!("last.example ecdsa-sha2-nistp256 {KEY_ECDSA}\n").into_bytes(),
    ]
    .concat();
    fs::write(&paths.kestic, &before).expect("write");
    fs::set_permissions(&paths.kestic, fs::Permissions::from_mode(0o600)).expect("chmod");

    let replaced = replace(&paths, &replacement_of("h.example", KEY_A, KEY_B)).expect("replace");
    assert_eq!(replaced, HostKeyCheck::Known);

    let after = fs::read(&paths.kestic).expect("read");
    // (a) no old line of the server is left; ssh finds only the confirmed key.
    let entries = lookup("h.example", &paths.kestic).expect("lookup");
    assert_eq!(
        entries,
        vec![KnownEntry {
            revoked: false,
            key_type: "ssh-ed25519".to_string(),
            key: KEY_B.to_string(),
        }],
        "only the confirmed key is left for the server"
    );
    // (b) exactly one new line, at the end.
    let new_line = format!("h.example ssh-ed25519 {KEY_B}\n");
    assert!(
        after.ends_with(new_line.as_bytes()),
        "{}",
        String::from_utf8_lossy(&after)
    );
    assert_eq!(
        String::from_utf8_lossy(&after).matches(&new_line).count(),
        1,
        "one line with the new key"
    );
    // (c) the other lines keep their bytes and order.
    let expected: Vec<u8> = [
        b"# my servers\n".to_vec(),
        format!("other.example ssh-ed25519 {KEY_B}\n").into_bytes(),
        format!("two.example ssh-ed25519 {KEY_A}\n").into_bytes(),
        format!("[h.example]:2222 ssh-ed25519 {KEY_A}\n").into_bytes(),
        b"# caf\xe9\n".to_vec(),
        format!("@cert-authority h.example ssh-ed25519 {KEY_A}\n").into_bytes(),
        format!("last.example ecdsa-sha2-nistp256 {KEY_ECDSA}\n").into_bytes(),
        new_line.into_bytes(),
    ]
    .concat();
    assert_eq!(after, expected, "{}", String::from_utf8_lossy(&after));
    // (d) only the owner can read the file.
    let mode = fs::metadata(&paths.kestic)
        .expect("metadata")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

/// AC-M6-62-4 (a) to (c): a replacement is offered only when the old entries are all in
/// Kestic's own file and none of them is revoked; the offer names the type that conflicts.
#[test]
fn ac_m6_62_4_no_replacement_outside_kestics_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = temp_paths(dir.path());
    let old_ecdsa = fresh_key(dir.path(), "ecdsa");
    let kestic = paths.kestic.as_path();
    let entry = |key_type: &str, key: &str, revoked: bool| KnownEntry {
        revoked,
        key_type: key_type.to_string(),
        key: key.to_string(),
    };
    let ed = "ssh-ed25519";
    let ec = "ecdsa-sha2-nistp256";
    let shown = vec![
        (ed.to_string(), KEY_A.to_string()),
        (ec.to_string(), KEY_ECDSA.to_string()),
    ];
    let offer = |entries: &[(&Path, KnownEntry)], file: &Path| match changed(
        file,
        entries,
        &shown,
        &target("h.example"),
        &paths,
    )
    .expect("changed")
    {
        HostKeyCheck::Changed(c) => c,
        other => panic!("{other:?}"),
    };

    // (c) only in Kestic's file: offered, for the type that conflicts (not the current
    // ed25519).
    let only_kestic = [
        (kestic, entry(ed, KEY_A, false)),
        (kestic, entry(ec, &old_ecdsa, false)),
    ];
    let offered = offer(&only_kestic, kestic);
    let replacement = offered.replacement.expect("replacement offered");
    assert_eq!(replacement.new.key_type, ec);
    assert_eq!(replacement.new.key, KEY_ECDSA);
    assert_eq!(replacement.new.name, "h.example");
    assert_eq!(replacement.old_key, old_ecdsa);
    assert_ne!(
        replacement.old_fingerprint_sha256, replacement.new.fingerprint_sha256,
        "the dialog shows two different fingerprints"
    );
    assert!(replacement.new.fingerprint_sha256.starts_with("SHA256:"));

    // (a) also in the user's or the system file: no offer, that file is not Kestic's.
    for other in [paths.user.as_path(), paths.system.as_path()] {
        let both = [
            (kestic, entry(ed, KEY_B, false)),
            (other, entry(ed, KEY_B, false)),
        ];
        let found = offer(&both, kestic);
        assert_eq!(found.file, kestic);
        assert_eq!(found.replacement, None, "{}", other.display());
        let elsewhere = [(other, entry(ed, KEY_B, false))];
        assert_eq!(
            offer(&elsewhere, other).replacement,
            None,
            "{}",
            other.display()
        );
    }
    // (b) a revoked key in any file: no offer.
    let revoked = [
        (kestic, entry(ed, KEY_B, false)),
        (paths.user.as_path(), entry(ed, KEY_A, true)),
    ];
    assert_eq!(offer(&revoked, kestic).replacement, None);
    let revoked_own = [(kestic, entry(ed, KEY_A, true))];
    assert_eq!(offer(&revoked_own, kestic).replacement, None);

    // (c) a server that shows only other types now: its preferred key replaces the entry.
    let old_rsa = fresh_key(dir.path(), "rsa");
    let rsa_only = [(kestic, entry("ssh-rsa", &old_rsa, false))];
    let shown_ed = vec![(ed.to_string(), KEY_B.to_string())];
    let other_type = match changed(kestic, &rsa_only, &shown_ed, &target("h.example"), &paths)
        .expect("changed")
    {
        HostKeyCheck::Changed(c) => c.replacement.expect("replacement offered"),
        other => panic!("{other:?}"),
    };
    assert_eq!(other_type.new.key, KEY_B);
    assert_eq!(other_type.old_key_type, "ssh-rsa");
    assert_eq!(other_type.old_key, old_rsa);
}

/// AC-M6-62-4 (d): when the files changed between the offer and the confirmation, nothing is
/// written and the answer is what a new test would find.
#[test]
fn ac_m6_62_4_replace_refuses_what_changed_meanwhile() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = temp_paths(dir.path());
    let third = fresh_key(dir.path(), "ed25519");
    let replacement = replacement_of("h.example", KEY_A, KEY_B);

    // The user's file got an entry for the server.
    fs::write(&paths.kestic, format!("h.example ssh-ed25519 {KEY_A}\n")).expect("write");
    fs::write(&paths.user, format!("h.example ssh-ed25519 {third}\n")).expect("write");
    assert_eq!(
        replace(&paths, &replacement).expect("replace"),
        HostKeyCheck::Changed(ChangedHostKey::in_file(&paths.user))
    );
    assert_eq!(
        fs::read_to_string(&paths.kestic).expect("read"),
        format!("h.example ssh-ed25519 {KEY_A}\n")
    );
    fs::remove_file(&paths.user).expect("remove");

    // Kestic's file has a third key, or the old one revoked.
    for line in [
        format!("h.example ssh-ed25519 {third}\nh.example ssh-ed25519 {KEY_A}\n"),
        format!("@revoked h.example ssh-ed25519 {KEY_B}\nh.example ssh-ed25519 {KEY_A}\n"),
    ] {
        fs::write(&paths.kestic, &line).expect("write");
        assert_eq!(
            replace(&paths, &replacement).expect("replace"),
            HostKeyCheck::Changed(ChangedHostKey::in_file(&paths.kestic)),
            "{line}"
        );
        assert_eq!(fs::read_to_string(&paths.kestic).expect("read"), line);
    }

    // The old line is gone (the destination was removed): the server is new again.
    fs::write(
        &paths.kestic,
        "other.example ssh-ed25519 ".to_string() + KEY_A + "\n",
    )
    .expect("write");
    assert_eq!(
        replace(&paths, &replacement).expect("replace"),
        HostKeyCheck::Unknown(replacement.new.clone())
    );
    assert_eq!(
        fs::read_to_string(&paths.kestic).expect("read"),
        format!("other.example ssh-ed25519 {KEY_A}\n")
    );
}

#[test]
fn line_names_split_patterns_and_skip_markers() {
    assert_eq!(
        line_names("a,[b]:22 ssh-ed25519 K").collect::<Vec<_>>(),
        vec!["a", "[b]:22"]
    );
    assert_eq!(line_names("@revoked a ssh-rsa K").count(), 0);
    assert_eq!(line_names("# a").count(), 0);
}

/// AC-M6-62-3 (a) and (c): a pattern line for the server also stands for other servers, so it
/// is neither offered for replacement nor rewritten; an indented line and one with a comment
/// that is not UTF-8 keep the bytes of their other servers.
#[test]
fn ac_m6_62_3_replace_keeps_patterns_indented_and_non_utf8_lines() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = temp_paths(dir.path());
    let replacement = replacement_of("h.example", KEY_A, KEY_B);
    let kestic = paths.kestic.as_path();
    let old = KnownEntry {
        revoked: false,
        key_type: "ssh-ed25519".to_string(),
        key: KEY_A.to_string(),
    };
    let shown = vec![("ssh-ed25519".to_string(), KEY_B.to_string())];

    for pattern in [
        format!("*.example ssh-ed25519 {KEY_A}\n"),
        format!("h.example,*.example ssh-ed25519 {KEY_A}\n"),
    ] {
        fs::write(kestic, &pattern).expect("write");
        let offered = match changed(
            kestic,
            &[(kestic, old.clone())],
            &shown,
            &target("h.example"),
            &paths,
        )
        .expect("changed")
        {
            HostKeyCheck::Changed(c) => c,
            other => panic!("{other:?}"),
        };
        assert_eq!(offered.replacement, None, "(a) no offer for {pattern}");
        assert_eq!(
            replace(&paths, &replacement).expect("replace"),
            HostKeyCheck::Changed(ChangedHostKey::in_file(kestic)),
            "{pattern}"
        );
        assert_eq!(
            fs::read_to_string(kestic).expect("read"),
            pattern,
            "(c) pattern line kept"
        );
    }

    fs::write(
        kestic,
        format!("  h.example,two.example ssh-ed25519 {KEY_A}\n"),
    )
    .expect("write");
    assert_eq!(
        replace(&paths, &replacement).expect("replace"),
        HostKeyCheck::Known
    );
    assert_eq!(
        fs::read_to_string(kestic).expect("read"),
        format!("  two.example ssh-ed25519 {KEY_A}\nh.example ssh-ed25519 {KEY_B}\n"),
        "(c) indented line keeps its other server"
    );

    let mut non_utf8 = format!("h.example,two.example ssh-ed25519 {KEY_A} caf").into_bytes();
    non_utf8.extend_from_slice(b"\xe9\n");
    fs::write(kestic, &non_utf8).expect("write");
    assert_eq!(
        replace(&paths, &replacement).expect("replace"),
        HostKeyCheck::Known
    );
    let mut expected = format!("two.example ssh-ed25519 {KEY_A} caf").into_bytes();
    expected.extend_from_slice(b"\xe9\n");
    expected.extend_from_slice(format!("h.example ssh-ed25519 {KEY_B}\n").as_bytes());
    assert_eq!(
        fs::read(kestic).expect("read"),
        expected,
        "(c) comment bytes kept"
    );
}

/// AC-M6-62-4 (c): the offer for the conflicting type of two stored types can be confirmed;
/// afterwards the file has only the confirmed key for the server.
#[test]
fn ac_m6_62_4_offer_for_one_of_two_types_can_be_confirmed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = temp_paths(dir.path());
    let old_ecdsa = fresh_key(dir.path(), "ecdsa");
    let kestic = paths.kestic.as_path();
    let ed = "ssh-ed25519";
    let ec = "ecdsa-sha2-nistp256";
    fs::write(
        kestic,
        format!("h.example {ed} {KEY_A}\nh.example {ec} {old_ecdsa}\n"),
    )
    .expect("write");
    let entries: Vec<(&Path, KnownEntry)> = lookup("h.example", kestic)
        .expect("lookup")
        .into_iter()
        .map(|e| (kestic, e))
        .collect();
    let shown = vec![
        (ed.to_string(), KEY_A.to_string()),
        (ec.to_string(), KEY_ECDSA.to_string()),
    ];
    let offer =
        match changed(kestic, &entries, &shown, &target("h.example"), &paths).expect("changed") {
            HostKeyCheck::Changed(c) => c.replacement.expect("replacement offered"),
            other => panic!("{other:?}"),
        };
    assert_eq!(offer.old_key_type, ec);

    assert_eq!(
        replace(&paths, &offer).expect("replace"),
        HostKeyCheck::Known
    );
    let keys: Vec<String> = lookup("h.example", kestic)
        .expect("lookup")
        .into_iter()
        .map(|e| e.key)
        .collect();
    assert_eq!(keys, vec![KEY_ECDSA.to_string()]);
}

/// AC-M6-62-4 (d): a line that ssh-keygen found for the server but that the file no longer has
/// there is not removed.
#[test]
fn ac_m6_62_4_a_moved_line_is_not_taken_for_the_server() {
    let entry = KnownEntry {
        revoked: false,
        key_type: "ssh-ed25519".to_string(),
        key: KEY_A.to_string(),
    };
    let own = format!("h.example ssh-ed25519 {KEY_A}\n");
    let other = format!("other.example ssh-ed25519 {KEY_A}\n");
    assert!(still_the_entry(Some(own.as_bytes()), &entry, "h.example"));
    assert!(!still_the_entry(
        Some(other.as_bytes()),
        &entry,
        "h.example"
    ));
    assert!(!still_the_entry(None, &entry, "h.example"));
}

/// AC-M6-62-1: a stored key ssh-keygen cannot print a fingerprint of still ends as a changed
/// key, only without an offer.
#[test]
fn ac_m6_62_1_unprintable_old_key_stays_a_changed_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = temp_paths(dir.path());
    let kestic = paths.kestic.as_path();
    let broken = KnownEntry {
        revoked: false,
        key_type: "ssh-ed25519".to_string(),
        key: "AAAA".to_string(),
    };
    let shown = vec![("ssh-ed25519".to_string(), KEY_B.to_string())];
    let found = changed(
        kestic,
        &[(kestic, broken)],
        &shown,
        &target("h.example"),
        &paths,
    )
    .expect("a changed key, not a tool error");
    assert_eq!(
        found,
        HostKeyCheck::Changed(ChangedHostKey::in_file(kestic))
    );
}

/// AC-M6-62-4 (a): a certificate authority line for the server in the user's or the system
/// file counts as an entry there: no offer, and a replacement writes nothing.
#[test]
fn ac_m6_62_4_cert_authority_outside_kestics_file_stops_the_offer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = temp_paths(dir.path());
    let kestic = paths.kestic.as_path();
    let own = format!("h.example ssh-ed25519 {KEY_A}\n");
    let old = KnownEntry {
        revoked: false,
        key_type: "ssh-ed25519".to_string(),
        key: KEY_A.to_string(),
    };
    let shown = vec![("ssh-ed25519".to_string(), KEY_B.to_string())];
    for other in [paths.user.clone(), paths.system.clone()] {
        fs::write(kestic, &own).expect("write");
        fs::write(
            &other,
            format!("@cert-authority h.example ssh-ed25519 {KEY_B}\n"),
        )
        .expect("write");
        let offered = match changed(
            kestic,
            &[(kestic, old.clone())],
            &shown,
            &target("h.example"),
            &paths,
        )
        .expect("changed")
        {
            HostKeyCheck::Changed(c) => c,
            other => panic!("{other:?}"),
        };
        assert_eq!(offered.replacement, None, "no offer: {}", other.display());
        assert_eq!(
            replace(&paths, &replacement_of("h.example", KEY_A, KEY_B)).expect("replace"),
            HostKeyCheck::Changed(ChangedHostKey::in_file(&other)),
            "{}",
            other.display()
        );
        assert_eq!(
            fs::read_to_string(kestic).expect("read"),
            own,
            "nothing written"
        );
        fs::remove_file(&other).expect("remove");
    }
}

#[test]
fn remaining_login_timeout_uses_remaining_precheck_budget() {
    assert_eq!(
        remaining_login_timeout(None, Duration::from_secs(4)),
        TOOL_TIMEOUT
    );
    assert_eq!(
        remaining_login_timeout(Some(Duration::from_secs(15)), Duration::from_secs(4)),
        Duration::from_secs(11)
    );
    assert_eq!(
        remaining_login_timeout(Some(Duration::from_secs(15)), Duration::from_secs(15)),
        Duration::ZERO
    );
    assert_eq!(
        remaining_login_timeout(Some(Duration::from_secs(15)), Duration::from_secs(20)),
        Duration::ZERO
    );
}

#[test]
fn login_failure_zero_budget_returns_none_without_spawning_ssh() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sentinel = dir.path().join("ssh-ran");
    let config = dir.path().join("ssh_config");
    fs::write(
        &config,
        format!("Match exec \"touch {}\"\n", sentinel.display()),
    )
    .expect("write");
    let paths = temp_paths(dir.path()).with_ssh_config(Some(&config));
    assert_eq!(
        login_failure("nas.example", 22, "anna", &paths, Duration::ZERO),
        None
    );
    assert!(!sentinel.exists(), "ssh must not run with zero budget");
}

#[test]
fn login_failure_respects_short_remaining_budget() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = dir.path().join("ssh_config");
    let marker = format!("kestic-login-timeout-{}", std::process::id());
    fs::write(
        &config,
        format!("Match exec \"sleep 5; : {marker}\"\n  HostKeyAlias slow\n"),
    )
    .expect("write");
    let paths = temp_paths(dir.path()).with_ssh_config(Some(&config));
    let started = std::time::Instant::now();
    let result = login_failure("nas.example", 22, "anna", &paths, Duration::from_secs(1));
    let elapsed = started.elapsed();
    assert_eq!(result, None);
    assert!(elapsed < Duration::from_secs(3), "waited {elapsed:?}");
    kestic_test_support::wait::wait_for_value(
        Duration::from_secs(5),
        "no ssh Match exec left running",
        || {
            fs::read_dir("/proc")
                .expect("/proc")
                .filter_map(|entry| fs::read(entry.ok()?.path().join("cmdline")).ok())
                .map(|cmdline| String::from_utf8_lossy(&cmdline).replace('\0', " "))
                .filter(|cmdline| cmdline.contains(&marker))
                .collect::<Vec<String>>()
        },
        Vec::is_empty,
    );
}
