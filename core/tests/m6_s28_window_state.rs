// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S28 the window size between starts (`AC-M6-28-4`; the GUI smoke in
//! `daemon/tests/m6_s28_gui_smoke.rs` checks that the window uses it).

use kestic_core::window_state::{
    WindowGeometry, WindowSize, load_window_geometry, save_window_geometry, startup_geometry,
    window_state_path,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;

const MINIMUM: WindowSize = WindowSize {
    width: 468,
    height: 432,
};
const DEFAULT: WindowSize = WindowSize {
    width: 1180,
    height: 740,
};

fn geometry(width: i32, height: i32, x: Option<i32>, y: Option<i32>) -> WindowGeometry {
    WindowGeometry {
        width,
        height,
        x,
        y,
    }
}

/// AC-M6-28-4 (a), (b): a saved size lands in `<state>/window.toml`, inside the state folder
/// of Kestic, and the next start reads it back.
#[test]
fn ac_m6_28_4_size_is_saved_in_the_state_folder_and_read_back() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let state = tmp.path().join("state").join("kestic");
    let saved = geometry(1000, 800, Some(40), Some(30));
    save_window_geometry(&state, saved, "xcb").expect("save");

    let path = window_state_path(&state);
    assert_eq!(
        path,
        state.join("window.toml"),
        "(a) file in the state folder"
    );
    assert!(path.is_file(), "(a) file written");
    let mode = fs::metadata(&path).expect("stat").permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "(a) only the owner reads the file");
    assert_eq!(
        load_window_geometry(&state),
        Some(saved),
        "(b) read back as saved"
    );
    assert_eq!(
        startup_geometry(load_window_geometry(&state), "xcb", MINIMUM, DEFAULT),
        saved,
        "(b) the start uses the saved geometry"
    );
}

/// AC-M6-28-4 (c): the position is saved and restored where the platform lets the window place
/// itself, never under Wayland.
#[test]
fn ac_m6_28_4_position_only_where_the_platform_allows_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let state = tmp.path().join("kestic");
    let with_position = geometry(1000, 800, Some(40), Some(30));

    assert_eq!(
        startup_geometry(Some(with_position), "xcb", MINIMUM, DEFAULT),
        with_position,
        "(c) X11 restores the position"
    );
    assert_eq!(
        startup_geometry(Some(with_position), "wayland", MINIMUM, DEFAULT),
        geometry(1000, 800, None, None),
        "(c) Wayland restores the size only"
    );
    assert_eq!(
        startup_geometry(Some(with_position), "wayland-egl", MINIMUM, DEFAULT),
        geometry(1000, 800, None, None),
        "(c) every Wayland platform plugin restores the size only"
    );

    save_window_geometry(&state, with_position, "wayland").expect("save");
    assert_eq!(
        load_window_geometry(&state),
        Some(geometry(1000, 800, None, None)),
        "(c) Wayland saves no position"
    );
    let text = fs::read_to_string(window_state_path(&state)).expect("read");
    assert!(
        !text.contains('x') && !text.contains('y'),
        "(c) no coordinates in the file: {text}"
    );
}

/// AC-M6-28-4 (d): without a file, with a file that does not parse and with a size below the
/// minimum the window starts at the default size, without a position.
#[test]
fn ac_m6_28_4_default_size_without_a_usable_value() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let state = tmp.path().join("kestic");
    let fallback = geometry(DEFAULT.width, DEFAULT.height, None, None);

    assert_eq!(load_window_geometry(&state), None, "(d) no file, no value");
    assert_eq!(
        startup_geometry(load_window_geometry(&state), "xcb", MINIMUM, DEFAULT),
        fallback,
        "(d) no file"
    );

    fs::create_dir_all(&state).expect("mkdir");
    fs::write(window_state_path(&state), "width = \"wide\"\n").expect("write");
    assert_eq!(
        load_window_geometry(&state),
        None,
        "(d) a file that does not parse"
    );

    assert_eq!(
        startup_geometry(
            Some(geometry(300, 800, Some(1), Some(2))),
            "xcb",
            MINIMUM,
            DEFAULT
        ),
        fallback,
        "(d) narrower than the minimum"
    );
    assert_eq!(
        startup_geometry(
            Some(geometry(1000, 100, Some(1), Some(2))),
            "xcb",
            MINIMUM,
            DEFAULT
        ),
        fallback,
        "(d) lower than the minimum"
    );
    assert_eq!(
        startup_geometry(
            Some(geometry(MINIMUM.width, MINIMUM.height, None, None)),
            "xcb",
            MINIMUM,
            DEFAULT
        ),
        geometry(MINIMUM.width, MINIMUM.height, None, None),
        "(d) exactly the minimum is usable"
    );
}

/// AC-M6-28-4 (d): a file that does not parse is overwritten by the next save, and only a small
/// regular file counts: a FIFO (which would block the start) and an oversized file read as no
/// value.
#[test]
fn ac_m6_28_4_unusable_files_are_ignored_and_replaced() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let state = tmp.path().join("kestic");
    fs::create_dir_all(&state).expect("mkdir");
    let path = window_state_path(&state);

    fs::write(&path, "width = \"wide\"\n").expect("write");
    let saved = geometry(900, 700, Some(5), Some(6));
    save_window_geometry(&state, saved, "xcb").expect("save over the unreadable file");
    assert_eq!(
        load_window_geometry(&state),
        Some(saved),
        "(d) the next save replaces a file that does not parse"
    );

    let mut large = String::from("width = 900\nheight = 700\n");
    large.push_str(&"# padding\n".repeat(1000));
    fs::write(&path, large).expect("write large file");
    assert_eq!(load_window_geometry(&state), None, "(d) an oversized file");

    fs::remove_file(&path).expect("remove");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &path,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .expect("mkfifo");
    assert_eq!(load_window_geometry(&state), None, "(d) a FIFO");
}
