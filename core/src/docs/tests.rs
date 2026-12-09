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
    assert_eq!(
        help_target_for_connection_test(ConnectionTestCode::WrongPassword),
        Some(DocTarget {
            page: "troubleshooting",
            anchor: Some("wrong_password"),
        }),
        "ConnectionTestCode::WrongPassword maps to troubleshooting#wrong_password"
    );
    assert_eq!(
        help_target_for_connection_test(ConnectionTestCode::AuthFailed),
        Some(DocTarget {
            page: "troubleshooting",
            anchor: Some("auth_failed"),
        }),
        "ConnectionTestCode::AuthFailed maps to troubleshooting#auth_failed"
    );
    assert_eq!(
        help_target_for_connection_test(ConnectionTestCode::InvalidInput),
        None,
        "form validation code has no troubleshooting anchor"
    );
}
