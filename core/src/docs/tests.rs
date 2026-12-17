// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::fs;
use tempfile::TempDir;

/// AC-M6-13-3 (a): resolves to local `file://` offline HTML when installed, and falls back to the
/// `/kestic/docs/` website URL when the offline HTML is absent.
#[test]
fn ac_m6_13_3_offline_first_and_online_fallback() {
    let empty_root = TempDir::new().expect("tempdir");
    let root_target = DocTarget {
        page: "",
        anchor: None,
    };
    assert_eq!(
        resolve_doc_url_with_root(root_target, empty_root.path()),
        "https://swissbite.github.io/kestic/docs/",
        "(a) missing offline index falls back to online /kestic/docs/"
    );

    let anchor_target = DocTarget {
        page: "troubleshooting",
        anchor: Some("wrong_password"),
    };
    assert_eq!(
        resolve_doc_url_with_root(anchor_target, empty_root.path()),
        "https://swissbite.github.io/kestic/docs/troubleshooting/#wrong_password",
        "(a) missing offline troubleshooting falls back to online anchor URL"
    );

    let guide_target = DocTarget {
        page: "guides/custom-certificate",
        anchor: None,
    };
    assert_eq!(
        resolve_doc_url_with_root(guide_target, empty_root.path()),
        "https://swissbite.github.io/kestic/docs/guides/custom-certificate/",
        "(a) missing offline guide falls back to online guide URL"
    );

    let offline_root = TempDir::new().expect("tempdir");
    fs::write(offline_root.path().join("index.html"), "<html></html>").expect("write index");
    fs::create_dir_all(offline_root.path().join("troubleshooting")).expect("mkdir troubleshooting");
    fs::write(
        offline_root.path().join("troubleshooting/index.html"),
        "<html></html>",
    )
    .expect("write troubleshooting");
    fs::create_dir_all(offline_root.path().join("guides/custom-certificate"))
        .expect("mkdir custom-certificate");
    fs::write(
        offline_root
            .path()
            .join("guides/custom-certificate/index.html"),
        "<html></html>",
    )
    .expect("write custom-certificate");

    assert_eq!(
        resolve_doc_url_with_root(root_target, offline_root.path()),
        format!("file://{}/index.html", offline_root.path().display()),
        "(a) installed offline index resolves to file:// URL"
    );
    assert_eq!(
        resolve_doc_url_with_root(anchor_target, offline_root.path()),
        format!(
            "file://{}/troubleshooting/index.html#wrong_password",
            offline_root.path().display()
        ),
        "(a) installed offline troubleshooting resolves to file:// URL with anchor"
    );
    assert_eq!(
        resolve_doc_url_with_root(guide_target, offline_root.path()),
        format!(
            "file://{}/guides/custom-certificate/index.html",
            offline_root.path().display()
        ),
        "(a) installed offline guide resolves to file:// URL"
    );

    // Special characters (#, %, space) in offline root are percent-encoded before #anchor.
    let special_dir = offline_root.path().join("kestic#docs 100%");
    fs::create_dir_all(special_dir.join("troubleshooting")).expect("mkdir special");
    fs::write(
        special_dir.join("troubleshooting/index.html"),
        "<html></html>",
    )
    .expect("write special");
    let special_url = resolve_doc_url_with_root(anchor_target, &special_dir);
    assert!(
        special_url.contains("kestic%23docs%20100%25/troubleshooting/index.html#wrong_password"),
        "special characters in path must be percent-encoded before #anchor: {special_url}"
    );
}

/// AC-M6-13-5 (c): `CertificateUntrusted` maps to the custom-certificate guide and every other
/// `ErrorKind` maps to its matching troubleshooting anchor; `ConnectionTestCode` maps matching
/// errors to their handbook targets.
#[test]
fn ac_m6_13_5_c_error_kind_and_connection_test_anchor_mapping() {
    let cert_target = help_target_for_error_kind(ErrorKind::CertificateUntrusted);
    assert_eq!(
        cert_target,
        DocTarget {
            page: "guides/custom-certificate",
            anchor: None,
        },
        "CertificateUntrusted maps to custom-certificate guide"
    );

    for kind in ErrorKind::ALL {
        if kind == ErrorKind::CertificateUntrusted {
            continue;
        }
        assert_eq!(
            help_target_for_error_kind(kind),
            DocTarget {
                page: "troubleshooting",
                anchor: Some(kind.as_str()),
            },
            "ErrorKind::{kind:?} maps to troubleshooting#{}",
            kind.as_str()
        );
    }

    assert_eq!(
        help_target_for_connection_test(ConnectionTestCode::CertificateUntrusted),
        Some(DocTarget {
            page: "guides/custom-certificate",
            anchor: None,
        }),
        "ConnectionTestCode::CertificateUntrusted maps to custom-certificate guide"
    );
    for (code, expected_anchor) in [
        (ConnectionTestCode::WrongPassword, "wrong_password"),
        (ConnectionTestCode::RepositoryMissing, "repo_missing"),
        (
            ConnectionTestCode::DestinationUnreachable,
            "destination_unreachable",
        ),
        (ConnectionTestCode::NotResponding, "destination_unreachable"),
        (ConnectionTestCode::AuthFailed, "auth_failed"),
        (ConnectionTestCode::SshKeyRejected, "auth_failed"),
        (ConnectionTestCode::SecretStoreLocked, "secret_store_locked"),
        (ConnectionTestCode::ResticUnavailable, "restic_unavailable"),
        (ConnectionTestCode::UnknownHostKey, "host_key_unknown"),
        (ConnectionTestCode::HostKeyChanged, "host_key_changed"),
        (ConnectionTestCode::CommandFailed, "unknown"),
        (ConnectionTestCode::Internal, "unknown"),
    ] {
        assert_eq!(
            help_target_for_connection_test(code),
            Some(DocTarget {
                page: "troubleshooting",
                anchor: Some(expected_anchor),
            }),
            "ConnectionTestCode::{code:?} maps to troubleshooting#{expected_anchor}"
        );
    }
    for code in [
        ConnectionTestCode::InvalidInput,
        ConnectionTestCode::DuplicateLocation,
        ConnectionTestCode::RepositoryExists,
        ConnectionTestCode::NotWritable,
        ConnectionTestCode::MissingPassword,
        ConnectionTestCode::DaemonUnreachable,
        ConnectionTestCode::NotALocalPath,
        ConnectionTestCode::UnsupportedScheme,
        ConnectionTestCode::ReservedVariable,
        ConnectionTestCode::ProgramMissing,
        ConnectionTestCode::JumpHostUnsupported,
        ConnectionTestCode::OtherRepository,
        ConnectionTestCode::CredentialsNotEntered,
        ConnectionTestCode::CredentialsRequired,
        ConnectionTestCode::SecretInUrl,
        ConnectionTestCode::UnusableSshName,
        ConnectionTestCode::UnquotablePath,
        ConnectionTestCode::SshConfigTimeout,
        ConnectionTestCode::SftpUnavailable,
    ] {
        assert_eq!(
            help_target_for_connection_test(code),
            None,
            "ConnectionTestCode::{code:?} has no troubleshooting anchor"
        );
    }
}

/// AC-M9-389-4 (a), (b): language resolution from UI language lists (`de`, `de-AT`, `de-CH`,
/// `de-LI`, `en` ahead of `de`, unrecognized tags) with `de-ch -> de -> en` offline fallback and
/// localized online URLs (`/docs/`, `/de/docs/`, `/de-ch/docs/`).
#[test]
fn ac_m9_389_4_a_and_b_docs_locale_and_url_resolution() {
    assert_eq!(resolve_docs_locale(&["de"]), DocsLocale::De);
    assert_eq!(resolve_docs_locale(&["de-DE"]), DocsLocale::De);
    assert_eq!(resolve_docs_locale(&["de_AT"]), DocsLocale::De);
    assert_eq!(resolve_docs_locale(&["de-AT"]), DocsLocale::De);
    assert_eq!(resolve_docs_locale(&["de-CH"]), DocsLocale::DeCh);
    assert_eq!(resolve_docs_locale(&["de_CH"]), DocsLocale::DeCh);
    assert_eq!(resolve_docs_locale(&["de-Latn-CH"]), DocsLocale::DeCh);
    assert_eq!(resolve_docs_locale(&["de-LI"]), DocsLocale::DeCh);
    assert_eq!(resolve_docs_locale(&["de-DE-x-ch"]), DocsLocale::De);
    assert_eq!(
        resolve_docs_locale(&["en-US", "de-DE"]),
        DocsLocale::En,
        "(a) en ahead of de picks English"
    );
    assert_eq!(
        resolve_docs_locale(&["fr", "de-CH"]),
        DocsLocale::DeCh,
        "(b) first supported language wins"
    );
    assert_eq!(resolve_docs_locale(&["fr", "de"]), DocsLocale::De);
    assert_eq!(resolve_docs_locale(&["fr"]), DocsLocale::En);
    assert_eq!(resolve_docs_locale(&["C"]), DocsLocale::En);
    assert_eq!(resolve_docs_locale(&[] as &[&str]), DocsLocale::En);

    let root_target = DocTarget {
        page: "",
        anchor: None,
    };
    let anchor_target = DocTarget {
        page: "troubleshooting",
        anchor: Some("wrong_password"),
    };
    let guide_target = DocTarget {
        page: "guides/custom-certificate",
        anchor: None,
    };

    // Offline with EN, DE, and DE-CH installed:
    // - de/de-DE/de-AT resolve to `de/...`
    // - de-CH/de-LI resolve to `de-ch/...`
    let full_root = TempDir::new().expect("tempdir");
    for prefix in ["", "de/", "de-ch/"] {
        fs::create_dir_all(full_root.path().join(format!("{prefix}troubleshooting")))
            .expect("mkdir ts");
        fs::create_dir_all(
            full_root
                .path()
                .join(format!("{prefix}guides/custom-certificate")),
        )
        .expect("mkdir guide");
        fs::write(
            full_root.path().join(format!("{prefix}index.html")),
            "<html></html>",
        )
        .expect("index");
        fs::write(
            full_root
                .path()
                .join(format!("{prefix}troubleshooting/index.html")),
            "<html></html>",
        )
        .expect("ts file");
        fs::write(
            full_root
                .path()
                .join(format!("{prefix}guides/custom-certificate/index.html")),
            "<html></html>",
        )
        .expect("guide file");
    }

    for tag in ["en-US", "fr"] {
        assert_eq!(
            resolve_doc_url_for_languages(root_target, full_root.path(), &[tag]),
            format!("file://{}/index.html", full_root.path().display()),
            "(a) offline EN index for {tag}"
        );
    }
    assert_eq!(
        resolve_doc_url_for_languages(root_target, full_root.path(), &["en-US", "de-CH"]),
        format!("file://{}/index.html", full_root.path().display()),
        "(a) en ahead of de-CH resolves offline EN index"
    );
    for (tags, expected_prefix) in [
        (&["de", "de-DE", "de_DE", "de-AT", "de_AT"][..], "de/"),
        (
            &[
                "de-CH",
                "de_CH",
                "de_CH.UTF-8",
                "de-LI",
                "de_LI",
                "de_LI.UTF-8",
                "de-Latn-CH",
            ][..],
            "de-ch/",
        ),
    ] {
        for tag in tags {
            assert_eq!(
                resolve_doc_url_for_languages(root_target, full_root.path(), &[tag]),
                format!(
                    "file://{}/{expected_prefix}index.html",
                    full_root.path().display()
                ),
                "(a) offline {expected_prefix} index for {tag}"
            );
            assert_eq!(
                resolve_doc_url_for_languages(anchor_target, full_root.path(), &[tag]),
                format!(
                    "file://{}/{expected_prefix}troubleshooting/index.html#wrong_password",
                    full_root.path().display()
                ),
                "(a) offline {expected_prefix} anchor for {tag}"
            );
            assert_eq!(
                resolve_doc_url_for_languages(guide_target, full_root.path(), &[tag]),
                format!(
                    "file://{}/{expected_prefix}guides/custom-certificate/index.html",
                    full_root.path().display()
                ),
                "(a) offline {expected_prefix} guide for {tag}"
            );
        }
    }

    // Missing offline root: localized online fallback URLs.
    let missing_root = TempDir::new().expect("tempdir");
    assert_eq!(
        resolve_doc_url_for_languages(root_target, missing_root.path(), &["en-US"]),
        "https://swissbite.github.io/kestic/docs/"
    );
    assert_eq!(
        resolve_doc_url_for_languages(anchor_target, missing_root.path(), &["fr"]),
        "https://swissbite.github.io/kestic/docs/troubleshooting/#wrong_password"
    );
    assert_eq!(
        resolve_doc_url_for_languages(root_target, missing_root.path(), &["de-DE"]),
        "https://swissbite.github.io/kestic/de/docs/"
    );
    assert_eq!(
        resolve_doc_url_for_languages(anchor_target, missing_root.path(), &["de-AT"]),
        "https://swissbite.github.io/kestic/de/docs/troubleshooting/#wrong_password"
    );
    assert_eq!(
        resolve_doc_url_for_languages(root_target, missing_root.path(), &["de-CH"]),
        "https://swissbite.github.io/kestic/de-ch/docs/"
    );
    assert_eq!(
        resolve_doc_url_for_languages(guide_target, missing_root.path(), &["de-LI"]),
        "https://swissbite.github.io/kestic/de-ch/docs/guides/custom-certificate/"
    );
    assert_eq!(
        resolve_doc_url_for_languages(anchor_target, missing_root.path(), &["de_CH"]),
        "https://swissbite.github.io/kestic/de-ch/docs/troubleshooting/#wrong_password"
    );
}

/// AC-M9-389-4 (a): offline fallback chain for Swiss/Liechtenstein German (`de-ch/ -> de/ -> en`),
/// including partial `de-ch/` installations and symlink escape rejection.
#[test]
fn ac_m9_389_4_a_de_ch_offline_fallbacks_and_symlink_hardening() {
    let anchor_target = DocTarget {
        page: "troubleshooting",
        anchor: Some("wrong_password"),
    };

    // Offline with EN + DE (no `de-ch/`): `de-CH`/`de-LI` fall back to `de/`.
    let de_en_root = TempDir::new().expect("tempdir");
    for prefix in ["", "de/"] {
        fs::create_dir_all(de_en_root.path().join(format!("{prefix}troubleshooting")))
            .expect("mkdir ts");
        fs::write(
            de_en_root.path().join(format!("{prefix}index.html")),
            "<html></html>",
        )
        .expect("index");
        fs::write(
            de_en_root
                .path()
                .join(format!("{prefix}troubleshooting/index.html")),
            "<html></html>",
        )
        .expect("ts file");
    }
    for tag in ["de-CH", "de_CH", "de-LI", "de_LI.UTF-8"] {
        assert_eq!(
            resolve_doc_url_for_languages(anchor_target, de_en_root.path(), &[tag]),
            format!(
                "file://{}/de/troubleshooting/index.html#wrong_password",
                de_en_root.path().display()
            ),
            "(a) absent de-ch/ falls back to de/ for {tag}"
        );
    }

    // Partial `de-ch/` install: `de-ch/index.html` exists, `de-ch/troubleshooting` missing -> falls back to `de/`.
    fs::create_dir_all(de_en_root.path().join("de-ch")).expect("mkdir de-ch");
    fs::write(de_en_root.path().join("de-ch/index.html"), "<html></html>").expect("de-ch index");
    for tag in ["de-CH", "de-LI"] {
        assert_eq!(
            resolve_doc_url_for_languages(anchor_target, de_en_root.path(), &[tag]),
            format!(
                "file://{}/de/troubleshooting/index.html#wrong_password",
                de_en_root.path().display()
            ),
            "(a) partial de-ch/ falls back to de/ for {tag}"
        );
    }

    // Offline with ONLY EN installed: `de`, `de-CH`, `de-LI` fall back to EN offline HTML.
    let en_only_root = TempDir::new().expect("tempdir");
    fs::write(en_only_root.path().join("index.html"), "<html></html>").expect("en index");
    fs::create_dir_all(en_only_root.path().join("troubleshooting")).expect("en ts");
    fs::write(
        en_only_root.path().join("troubleshooting/index.html"),
        "<html></html>",
    )
    .expect("en ts file");
    for tag in ["de", "de-CH", "de-LI"] {
        assert_eq!(
            resolve_doc_url_for_languages(anchor_target, en_only_root.path(), &[tag]),
            format!(
                "file://{}/troubleshooting/index.html#wrong_password",
                en_only_root.path().display()
            ),
            "(a) missing DE and DE-CH offline pages fall back to EN offline for {tag}"
        );
    }

    // Symlink inside `de-ch/` pointing outside `offline_root` must be rejected and fall back to `de/`.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = TempDir::new().expect("outside tempdir");
        let outside_dir = outside.path().join("escape");
        fs::create_dir_all(&outside_dir).expect("mkdir outside");
        fs::write(outside_dir.join("index.html"), "<html>secret</html>").expect("write outside");
        symlink(&outside_dir, de_en_root.path().join("de-ch/linked")).expect("create symlink");
        fs::create_dir_all(de_en_root.path().join("de/linked")).expect("mkdir de linked");
        fs::write(
            de_en_root.path().join("de/linked/index.html"),
            "<html>safe de</html>",
        )
        .expect("write de linked");
        let url = resolve_doc_url_for_languages(
            DocTarget {
                page: "linked",
                anchor: None,
            },
            de_en_root.path(),
            &["de_CH"],
        );
        assert_eq!(
            url,
            format!(
                "file://{}/de/linked/index.html",
                de_en_root.path().display()
            ),
            "escaping symlink under de-ch/ must be rejected and fall back cleanly"
        );
    }
}

#[test]
fn docs_locale_strips_modifiers_and_rejects_malformed_tags() {
    assert_eq!(resolve_docs_locale(&["de_CH.UTF-8"]), DocsLocale::DeCh);
    assert_eq!(resolve_docs_locale(&["de_DE.UTF-8@euro"]), DocsLocale::De);
    assert_eq!(resolve_docs_locale(&["de_LI@euro"]), DocsLocale::DeCh);
    assert_eq!(resolve_docs_locale(&["de-Latn-LI"]), DocsLocale::DeCh);
    assert_eq!(resolve_docs_locale(&["de-DE-u-rg-chzzzz"]), DocsLocale::De);
    assert_eq!(resolve_docs_locale(&["C.UTF-8"]), DocsLocale::En);
    assert_eq!(resolve_docs_locale(&["POSIX"]), DocsLocale::En);
    assert_eq!(resolve_docs_locale(&["POSIX", "de"]), DocsLocale::En);
    assert_eq!(resolve_docs_locale(&["", "  ", "de-CH"]), DocsLocale::DeCh);
    assert_eq!(resolve_docs_locale(&["  DE_ch  "]), DocsLocale::DeCh);

    // Malformed / hostile tags must be skipped rather than matched as a valid locale.
    assert_eq!(resolve_docs_locale(&[""]), DocsLocale::En);
    assert_eq!(resolve_docs_locale(&["   "]), DocsLocale::En);
    assert_eq!(resolve_docs_locale(&["---"]), DocsLocale::En);
    assert_eq!(resolve_docs_locale(&["___"]), DocsLocale::En);
    assert_eq!(resolve_docs_locale(&["../de"]), DocsLocale::En);
    assert_eq!(resolve_docs_locale(&["de-../../etc"]), DocsLocale::En);
    assert_eq!(resolve_docs_locale(&["de--CH"]), DocsLocale::En);
    assert_eq!(resolve_docs_locale(&["de--CH", "de-DE"]), DocsLocale::De);
    assert_eq!(resolve_docs_locale(&["de-!@#"]), DocsLocale::En);
}

#[test]
fn docs_url_hardening_rejects_traversal_symlinks_and_encodes_anchors() {
    let root = TempDir::new().expect("tempdir");
    fs::write(root.path().join("index.html"), "<html></html>").expect("en index");
    fs::create_dir_all(root.path().join("troubleshooting")).expect("en ts");
    fs::write(
        root.path().join("troubleshooting/index.html"),
        "<html></html>",
    )
    .expect("en ts");
    fs::create_dir_all(root.path().join("de")).expect("de dir");
    fs::write(root.path().join("de/index.html"), "<html></html>").expect("de index");

    // Empty anchor is omitted; leading/trailing slashes on page are normalized.
    assert_eq!(
        resolve_doc_url_for_languages(
            DocTarget {
                page: "/troubleshooting/",
                anchor: Some(""),
            },
            root.path(),
            &["en"],
        ),
        format!(
            "file://{}/troubleshooting/index.html",
            root.path().display()
        )
    );

    // Partial DE install: `de/index.html` exists, `de/troubleshooting` missing -> falls back to EN offline.
    for tag in ["de", "de-AT", "de-CH", "de-LI"] {
        assert_eq!(
            resolve_doc_url_for_languages(
                DocTarget {
                    page: "troubleshooting",
                    anchor: Some("wrong_password"),
                },
                root.path(),
                &[tag],
            ),
            format!(
                "file://{}/troubleshooting/index.html#wrong_password",
                root.path().display()
            ),
            "partial DE install must fall back to EN offline for {tag}"
        );
    }

    // EN-only offline root for de-AT and de-LI falls back to EN offline index.
    let en_only = TempDir::new().expect("tempdir");
    fs::write(en_only.path().join("index.html"), "<html></html>").expect("en index");
    for tag in ["de-AT", "de-LI"] {
        assert_eq!(
            resolve_doc_url_for_languages(
                DocTarget {
                    page: "",
                    anchor: None,
                },
                en_only.path(),
                &[tag],
            ),
            format!("file://{}/index.html", en_only.path().display())
        );
    }

    // Path traversal in page falls back safely to handbook root instead of escaping offline_root.
    assert_eq!(
        resolve_doc_url_for_languages(
            DocTarget {
                page: "../../etc/passwd",
                anchor: Some("bad #fragment?x"),
            },
            root.path(),
            &["en"],
        ),
        format!(
            "file://{}/index.html#bad%20%23fragment%3Fx",
            root.path().display()
        )
    );

    // Symlink pointing outside offline_root must not produce a file:// URL to the escaped target.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = TempDir::new().expect("outside tempdir");
        let outside_dir = outside.path().join("escape");
        fs::create_dir_all(&outside_dir).expect("mkdir outside");
        fs::write(outside_dir.join("index.html"), "<html>secret</html>").expect("write outside");
        symlink(&outside_dir, root.path().join("linked")).expect("create symlink");
        let url = resolve_doc_url_for_languages(
            DocTarget {
                page: "linked",
                anchor: None,
            },
            root.path(),
            &["en"],
        );
        assert_eq!(
            url, "https://swissbite.github.io/kestic/docs/linked/",
            "symlink escaping offline_root must be rejected and fall back to online URL"
        );
    }
}
