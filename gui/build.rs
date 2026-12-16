// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: BSD-2-Clause

use cc::compile_commands::{CompileCommandCollector, json_compilation_database};
use cxx_qt_build::{CxxQtBuilder, QmlModule};
use std::env;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

fn emit_po_rerun_directives(po_dir: &Path, variant_script: &Path) {
    println!("cargo:rerun-if-changed={}", po_dir.display());
    println!("cargo:rerun-if-changed={}", variant_script.display());
    if let Ok(entries) = fs::read_dir(po_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                println!("cargo:rerun-if-changed={}", path.display());
                let po_file = path.join("kestic.po");
                if po_file.is_file() {
                    println!("cargo:rerun-if-changed={}", po_file.display());
                }
            }
        }
    }
}

fn compile_all_catalogs(workspace_root: &Path, out_dir: &Path, locale_roots: &[PathBuf]) {
    let po_dir = workspace_root.join("po");
    let variant_script = workspace_root.join("scripts/po-generate-variants.sh");
    emit_po_rerun_directives(&po_dir, &variant_script);

    let stage_dir = out_dir.join("po-stage");
    let variants_out = Command::new(&variant_script)
        .arg(&po_dir)
        .arg(&stage_dir)
        .output()
        .expect("run scripts/po-generate-variants.sh");
    assert!(
        variants_out.status.success(),
        "po-generate-variants.sh failed:\n{}",
        String::from_utf8_lossy(&variants_out.stderr)
    );

    let linguas = fs::read_to_string(stage_dir.join("LINGUAS")).expect("read staged LINGUAS");
    let langs: Vec<String> = linguas
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    assert!(!langs.is_empty(), "staged LINGUAS is empty");

    let compiled_dir = out_dir.join("compiled-mo");
    let _ = fs::remove_dir_all(&compiled_dir);
    fs::create_dir_all(&compiled_dir).expect("create compiled-mo dir");

    for lang in &langs {
        let po_file = stage_dir.join(format!("{lang}.po"));
        let mo_file = compiled_dir.join(format!("{lang}.mo"));
        let out = Command::new("msgfmt")
            .arg("--check")
            .arg("-o")
            .arg(&mo_file)
            .arg(&po_file)
            .output()
            .unwrap_or_else(|e| panic!("run msgfmt on {}: {e}", po_file.display()));
        assert!(
            out.status.success(),
            "msgfmt failed on {}:\n{}",
            po_file.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.trim().is_empty(),
            "msgfmt emitted warnings on {}:\n{stderr}",
            po_file.display()
        );
    }

    let pid = std::process::id();
    for locale_root in locale_roots {
        fs::create_dir_all(locale_root).expect("create locale root");
        if let Ok(existing) = fs::read_dir(locale_root) {
            for entry in existing.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if entry.path().is_dir() && !langs.iter().any(|l| l == &name) {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
        for lang in &langs {
            let dest_dir = locale_root.join(lang).join("LC_MESSAGES");
            fs::create_dir_all(&dest_dir).expect("create LC_MESSAGES directory");
            let dest_file = dest_dir.join("kestic.mo");
            let tmp_file = dest_dir.join(format!("kestic.mo.{pid}.tmp"));
            fs::copy(compiled_dir.join(format!("{lang}.mo")), &tmp_file)
                .expect("copy compiled kestic.mo");
            fs::rename(&tmp_file, &dest_file).expect("atomically install kestic.mo");
        }
    }
}

const SMOKE_CPP_FILES: &[&str] = &[
    "src/smoke/smoke_helper.cpp",
    "src/smoke/smoke_m1.cpp",
    "src/smoke/smoke_m2.cpp",
    "src/smoke/smoke_m3.cpp",
    "src/smoke/smoke_m3_editors.cpp",
    "src/smoke/smoke_m3_pages.cpp",
    "src/smoke/smoke_m4.cpp",
    "src/smoke/smoke_m4_browse.cpp",
    "src/smoke/smoke_m4_lists.cpp",
    "src/smoke/smoke_m4_restore.cpp",
    "src/smoke/smoke_main_menu.cpp",
    "src/smoke/smoke_m5.cpp",
    "src/smoke/smoke_m5_destinations.cpp",
    "src/smoke/smoke_m5_restic_install.cpp",
    "src/smoke/smoke_m6.cpp",
    "src/smoke/smoke_m6_layout.cpp",
    "src/smoke/smoke_m6_form_geom.cpp",
    "src/smoke/smoke_m6_dispatch.cpp",
    "src/smoke/smoke_m6_async.cpp",
    "src/smoke/smoke_m6_logs_notify.cpp",
    "src/smoke/smoke_m6_retention.cpp",
    "src/smoke/smoke_m6_keys.cpp",
    "src/smoke/smoke_m6_header.cpp",
    "src/smoke/smoke_m6_a11y.cpp",
    "src/smoke/smoke_m6_a11y_dialogs.cpp",
    "src/smoke/smoke_m6_s09.cpp",
    "src/smoke/smoke_m6_backup_forms.cpp",
    "src/smoke/smoke_m6_adopt.cpp",
    "src/smoke/smoke_m6_dest_forms.cpp",
    "src/smoke/smoke_m6_present.cpp",
    "src/smoke/smoke_m6_states.cpp",
    "src/smoke/smoke_m6_kit.cpp",
    "src/smoke/smoke_m6_onboarding.cpp",
    "src/smoke/smoke_m6_kit_renew.cpp",
    "src/smoke/smoke_m6_connect.cpp",
    "src/smoke/smoke_m6_host_key.cpp",
    "src/smoke/smoke_m7_s385.cpp",
    "src/smoke/smoke_m7_s573.cpp",
    "src/smoke/smoke_m8_s574.cpp",
    "src/smoke/smoke_m8_s552.cpp",
    "src/smoke/smoke_m8_s547.cpp",
    "src/smoke/smoke_m7_change_password.cpp",
];

const SMOKE_HEADERS: &[&str] = &[
    "src/smoke/smoke_common.h",
    "src/smoke/smoke_helper.h",
    "src/smoke/smoke_m3_util.h",
    "src/smoke/smoke_m4_util.h",
    "src/smoke/smoke_m5_util.h",
    "src/smoke/smoke_m6.h",
    "src/smoke/smoke_m6_a11y.h",
];

const QML_FILES: &[&str] = &[
    "src/window/Main.qml",
    "src/window/MainGeometry.qml",
    "src/window/MainRouter.qml",
    "src/window/MainBottomNavBar.qml",
    "src/window/MainMenu.qml",
    "src/shared/DaemonAnswer.qml",
    "src/shared/ExcludeFolderPickerDialog.qml",
    "src/window/MainHeaderArea.qml",
    "src/window/MainDialogs.qml",
    "src/window/HandbookUrlDialog.qml",
    "src/window/MainAboutPage.qml",
    "src/window/AboutWindow.qml",
    "src/window/DiagnosticExportDialog.qml",
    "src/window/PageFocusManager.qml",
    "src/window/WindowShortcuts.qml",
    "src/shared/ShowCommandDialog.qml",
    "src/destination/UpdatePasswordDialog.qml",
    "src/destination/ChangeRepoPasswordDialog.qml",
    "src/backup/RenameBackupDialog.qml",
    "src/backup/RemoveBackupDialog.qml",
    "src/destination/RemoveDestinationDialog.qml",
    "src/window/QuitConfirmDialog.qml",
    "src/backup/ConditionOverrideDialog.qml",
    "src/shared/UnsavedChangesDialog.qml",
    "src/shared/UnsavedTabSwitchDialog.qml",
    "src/overview/OverviewPage.qml",
    "src/backup/BackupsPage.qml",
    "src/backup/BackupDetailPage.qml",
    "src/backup/BackupSourceEditPage.qml",
    "src/backup/BackupExcludesEditPage.qml",
    "src/backup/BackupRetentionPage.qml",
    "src/backup/RetentionTimeline.qml",
    "src/backup/BackupPreviewPage.qml",
    "src/backup/BackupReassignPage.qml",
    "src/restore/RestorePage.qml",
    "src/restore/RestorePlaceholderPage.qml",
    "src/restore/ActiveMountBanner.qml",
    "src/restore/RestoreSnapshotsPage.qml",
    "src/restore/RestoreBrowsePage.qml",
    "src/restore/RestoreSearchPage.qml",
    "src/restore/RestoreComparePage.qml",
    "src/restore/RestoreDialog.qml",
    "src/restore/DeleteSnapshotsDialog.qml",
    "src/backup/BackupFullConfigPage.qml",
    "src/backup/BackupScheduleEditPage.qml",
    "src/backup/BackupConditionsEditPage.qml",
    "src/destination/DestinationsPage.qml",
    "src/destination/DestinationDetailPage.qml",
    "src/destination/DestinationEditPage.qml",
    "src/destination/DestinationMaintenancePage.qml",
    "src/destination/ForeignCleanupDialog.qml",
    "src/run/HistoryPage.qml",
    "src/run/RunDetailPage.qml",
    "src/destination/DestinationDraft.qml",
    "src/destination/DestinationTypeChooser.qml",
    "src/destination/DestinationDetailsForm.qml",
    "src/destination/HostKeyReplaceDialog.qml",
    "src/destination/OldDailyKeyDialog.qml",
    "src/destination/DestinationPasswordForm.qml",
    "src/destination/RecoveryKitSheet.qml",
    "src/destination/RemovableMediaKitDialog.qml",
    "src/destination/AdoptBackupsPage.qml",
    "src/destination/RecoveryKitPage.qml",
    "src/destination/KitOutcomeMessage.qml",
    "src/wizard/WizardPage.qml",
    "src/shared/EditorPage.qml",
    "src/shared/DialogAction.qml",
    "src/shared/DialogFooter.qml",
    "src/shared/FocusRing.qml",
    "src/shared/PageActionsBar.qml",
    "src/shared/KeyboardList.qml",
    "src/shared/RowChevron.qml",
    "src/shared/RowIcon.qml",
    "src/shared/FieldError.qml",
    "src/shared/TitleSubtitleDelegate.qml",
    "src/shared/QueryStatus.qml",
    "src/shared/FilterField.qml",
    "src/shared/KindChips.qml",
    "src/shared/LiteralMessage.qml",
    "src/window/ToastHost.qml",
    "src/window/NavRow.qml",
    "src/shared/TabNavTextArea.qml",
    "src/shared/ReturnActivator.qml",
    "src/wizard/WizardProgress.qml",
    "src/wizard/OnboardingResticBanner.qml",
    "src/wizard/AddDestinationWizard.qml",
    "src/wizard/NewBackupWizard.qml",
    "src/settings/SettingsDialog.qml",
];

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .expect("gui crate has workspace root parent");
    let default_target_locale = workspace_root.join("target/locale");

    // cargo-deb only maps asset paths starting with `target/release/` to the
    // profile directory it actually builds; place the catalogs there as well.
    // OUT_DIR = <target>/<profile>/build/…/out (depth below `build` varies by
    // Cargo version), so the profile directory is the parent of `build`.
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let profile_dir = out_dir
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "build"))
        .and_then(Path::parent)
        .expect("OUT_DIR lies below <target>/<profile>/build");

    let custom_locale = env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .filter(|d| *d != workspace_root.join("target"))
        .map(|d| d.join("locale"));

    let mut locale_roots = vec![default_target_locale.clone(), profile_dir.join("locale")];
    if let Some(ref extra_locale) = custom_locale {
        locale_roots.push(extra_locale.clone());
    }
    compile_all_catalogs(workspace_root, &out_dir, &locale_roots);

    let dev_locale = custom_locale.unwrap_or(default_target_locale);
    println!(
        "cargo:rustc-env=KESTIC_DEV_LOCALE_DIR={}",
        dev_locale.display()
    );

    for qml in QML_FILES {
        println!("cargo:rerun-if-changed={qml}");
    }
    for cpp in ["src/qt_bridge.h", "src/qt_bridge.cpp"]
        .into_iter()
        .chain(SMOKE_HEADERS.iter().copied())
        .chain(SMOKE_CPP_FILES.iter().copied())
    {
        println!("cargo:rerun-if-changed={cpp}");
    }

    remove_stale_qmltypes("net/daester/kestic");
    compile_qml_to_bytecode_only(&out_dir);

    let mut builder =
        CxxQtBuilder::new_qml_module(QmlModule::new("net.daester.kestic").qml_files(QML_FILES))
            .file("src/backend.rs")
            .file("src/build_info.rs")
            .file("src/models.rs")
            .file("src/qt_bridge.rs")
            .cpp_file("src/qt_bridge.cpp")
            .qt_module("Widgets")
            .qt_module("Quick");
    if env::var_os("CARGO_FEATURE_TEST_HARNESS").is_some() {
        // Qt Test sends the smoke's input events; the shipped binary does not link it.
        builder = builder.qt_module("Test").file("src/smoke.rs");
        for cpp in SMOKE_CPP_FILES {
            builder = builder.cpp_file(cpp);
        }
    }

    // Records the command of every C++ file compiled for the crate, for scripts/clazy.sh.
    let (collector, compile_commands) = CompileCommandCollector::new();
    let collector = Arc::new(collector);
    // SAFETY: Configures an additional C++ include path, warnings as errors and the logger of the
    // compile commands during build-script compilation.
    let builder = unsafe {
        builder.cc_builder(|cc| {
            cc.flag("-isystem/usr/include/KF6/KI18n");
            cc.warnings_into_errors(true);
            cc.message_logger(Some(collector.clone()));
        })
    };
    builder.build();
    fs::write(
        out_dir.join("compile_commands.json"),
        json_compilation_database(compile_commands).to_string(),
    )
    .expect("write compile_commands.json");
}

/// Makes cxx-qt-build compile the QML module to bytecode only, without the C++ that
/// qmlcachegen generates from the bindings by default.
///
/// That C++ calls functions of Qt's private API, so the binary and with it the `.deb`
/// (`qt6-*-private-abi (= <version>)` from dpkg-shlibdeps) would install only next to the exact
/// Qt patch version it was built with. Bytecode is loaded by any Qt; one whose bytecode format
/// differs compiles the QML sources, which stay in the module's resources, at start instead.
///
/// qt-build-utils 0.10 offers no option for `--only-bytecode`. It finds its tools through
/// `qmake -query QT_HOST_LIBEXECS` and takes qmake from `QMAKE`, so this writes a folder with a
/// `qmlcachegen` that adds the flag, links to the other tools of that folder, and a `qmake` that
/// names the new folder as `QT_HOST_LIBEXECS` and passes every other call to the real qmake.
fn compile_qml_to_bytecode_only(out_dir: &Path) {
    let real_qmake = real_qmake();
    let output = Command::new(&real_qmake)
        .args(["-query", "QT_HOST_LIBEXECS"])
        .output()
        .unwrap_or_else(|e| panic!("run {} -query: {e}", real_qmake.display()));
    assert!(
        output.status.success(),
        "{} -query QT_HOST_LIBEXECS failed",
        real_qmake.display()
    );
    let libexecs = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());

    let tools = out_dir.join("qml-bytecode-tools");
    if tools.exists() {
        fs::remove_dir_all(&tools).expect("remove previous qml-bytecode-tools");
    }
    fs::create_dir_all(&tools).expect("create qml-bytecode-tools");
    for entry in
        fs::read_dir(&libexecs).unwrap_or_else(|e| panic!("read {}: {e}", libexecs.display()))
    {
        let entry = entry.expect("entry of QT_HOST_LIBEXECS");
        if entry.file_name() != "qmlcachegen" {
            symlink(entry.path(), tools.join(entry.file_name())).expect("link Qt tool");
        }
    }

    let qmlcachegen = libexecs.join("qmlcachegen");
    assert!(
        qmlcachegen.is_file(),
        "no qmlcachegen in QT_HOST_LIBEXECS {}",
        libexecs.display()
    );
    write_script(
        &tools.join("qmlcachegen"),
        &format!(
            "exec {} --only-bytecode \"$@\"\n",
            shell_quote(&qmlcachegen)
        ),
    );
    write_script(
        &tools.join("qmake"),
        &format!(
            "case \"$*\" in\n\
             \x20 \"-query QT_HOST_LIBEXECS\" | \"-query QT_HOST_LIBEXECS/get\") printf '%s\\n' {}; exit 0 ;;\n\
             esac\n\
             exec {} \"$@\"\n",
            shell_quote(&tools),
            shell_quote(&real_qmake)
        ),
    );

    // SAFETY: The build script is single-threaded here; cxx-qt-build reads `QMAKE` afterwards.
    unsafe { env::set_var("QMAKE", tools.join("qmake")) };
}

/// The qmake cxx-qt-build would use: `QMAKE` if set, else `qmake6` or `qmake` from `PATH`.
fn real_qmake() -> PathBuf {
    if let Some(qmake) = env::var_os("QMAKE") {
        return PathBuf::from(qmake);
    }
    let path = env::var_os("PATH").unwrap_or_default();
    ["qmake6", "qmake"]
        .iter()
        .flat_map(|name| env::split_paths(&path).map(move |dir| dir.join(name)))
        .find(|candidate| candidate.is_file())
        .expect("qmake6 or qmake in PATH, or QMAKE set")
}

/// Writes an executable `/bin/sh` script. qt-build-utils runs the tools with an empty
/// environment, so the script names every program by its full path.
fn write_script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, format!("#!/bin/sh\n{body}"))
        .unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .unwrap_or_else(|e| panic!("make {} executable: {e}", path.display()));
}

/// A path as one single-quoted shell word.
fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

/// Deletes the module's `plugin.qmltypes` left in `OUT_DIR` by a previous build.
///
/// qt-build-utils 0.10 runs qmlcachegen *before* qmltyperegistrar writes the
/// current `plugin.qmltypes`, while the generated `qmldir` already points at it.
/// On a rebuild qmlcachegen therefore compiles QML against the C++ types of the
/// previous build; when the bridges changed in between (e.g. a CI cache from
/// another commit), bindings compiled to C++ crashed with SIGSEGV. Bytecode is not
/// compiled against these types, but without the file every build stays like a
/// clean one.
///
/// Upstream: KDAB/cxx-qt#1508, fixed by #1509 (not yet released as of 0.10.0).
/// Remove this workaround once the cxx-qt version in use contains that fix.
fn remove_stale_qmltypes(module_dirs: &str) {
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let qmltypes = out_dir
        .join("qt-build-utils/qml_modules")
        .join(module_dirs)
        .join("plugin.qmltypes");
    match fs::remove_file(&qmltypes) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => panic!("cannot remove stale {}: {e}", qmltypes.display()),
    }
}
