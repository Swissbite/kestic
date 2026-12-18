// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! CXX bridge to the Qt helpers of the product: clipboard, KI18n substitution, local UTC offset
//! and global keyboard handling.

#[cxx::bridge]
pub(crate) mod ffi {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qqmlapplicationengine.h");
        type QQmlApplicationEngine = cxx_qt_lib::QQmlApplicationEngine;

        include!("src/qt_bridge.h");
        #[namespace = "kestic::bridge"]
        fn copy_to_clipboard(text: &str);

        #[namespace = "kestic::bridge"]
        fn open_external_url(url: &str) -> bool;

        #[namespace = "kestic::bridge"]
        fn has_open_popup_in_active_window() -> bool;

        #[namespace = "kestic::bridge"]
        fn i18n_subs(msgid: &str, args: &[&str]) -> String;

        #[namespace = "kestic::bridge"]
        fn i18np_subs(singular: &str, plural: &str, n: i64, args: &[&str]) -> String;

        /// `n` with the digit grouping of the locale, as KI18n shows counts.
        #[namespace = "kestic::bridge"]
        fn format_count(n: i64) -> String;

        /// `value` with `decimals` decimal places and the decimal separator and digit grouping of
        /// the locale.
        #[namespace = "kestic::bridge"]
        fn format_decimal(value: f64, decimals: i32) -> String;

        /// The date in the short or long date format of the locale.
        #[namespace = "kestic::bridge"]
        fn format_date(year: i32, month: i32, day: i32, long_format: bool) -> String;

        #[namespace = "kestic::bridge"]
        fn local_offset_seconds(unix_secs: i64) -> i32;

        #[namespace = "kestic::bridge"]
        fn ui_languages() -> Vec<String>;

        #[namespace = "kestic::bridge"]
        fn install_keyboard_handlers(engine: Pin<&mut QQmlApplicationEngine>);
    }
}
