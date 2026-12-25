// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Daemon localization abstraction.
//!
//! Uses `i18n("...")` call sites so GNU `xgettext --keyword=i18n:1` extracts every
//! daemon tray, notification, and error string into `po/de/kestic.po`, while
//! allowing `gui` (`cxx-kde-frameworks`) or test doubles to supply translations.

use kestic_core::time_text::{Date, DateLength, TimeFormat};
use kestic_i18n::messages::{Message, PERCENT_PATTERN, UiText, substitute_placeholders};
use std::sync::{Arc, OnceLock, RwLock};

use std::fmt;

/// Translation backend invoked by `i18n`.
pub trait DaemonTranslator: Send + Sync {
    fn translate(&self, msgid: &str) -> String;

    fn translate_subs(&self, msgid: &str, args: &[&str]) -> String {
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        substitute_placeholders(&self.translate(msgid), &args)
    }

    /// Plural-aware translation: `%1` is `n`, further `%N` come from `args`. Without a catalog
    /// the English rule applies (singular only for 1).
    fn translate_plural(&self, singular: &str, plural: &str, n: u64, args: &[&str]) -> String {
        let n_text = n.to_string();
        let mut all: Vec<&str> = vec![&n_text];
        all.extend_from_slice(args);
        self.translate_subs(if n == 1 { singular } else { plural }, &all)
    }

    /// `n` with the digits and grouping of the language; without a locale as plain digits.
    fn format_count(&self, n: i64) -> String {
        n.to_string()
    }

    /// `date` in the date format of the locale; without a locale as `YYYY-MM-DD`.
    fn format_date(&self, date: Date, _length: DateLength) -> String {
        date.to_string()
    }
}

/// Identity fallback translator returning the English source string verbatim.
#[derive(Debug, Default)]
pub struct PassthroughTranslator;

impl DaemonTranslator for PassthroughTranslator {
    fn translate(&self, msgid: &str) -> String {
        msgid.to_string()
    }
}

/// Callback-backed translator used by `kestic daemon` to delegate plain lookups,
/// `.subs(...)` formatting and plural forms directly to KI18n, and numbers to `QLocale`.
pub struct CallbackSubsTranslator<F0, F1, F2, F3, F4> {
    pub translate_fn: F0,
    pub translate_subs_fn: F1,
    pub translate_plural_fn: F2,
    pub format_count_fn: F3,
    pub format_date_fn: F4,
}

impl<F0, F1, F2, F3, F4> DaemonTranslator for CallbackSubsTranslator<F0, F1, F2, F3, F4>
where
    F0: Fn(&str) -> String + Send + Sync,
    F1: Fn(&str, &[&str]) -> String + Send + Sync,
    F2: Fn(&str, &str, u64, &[&str]) -> String + Send + Sync,
    F3: Fn(i64) -> String + Send + Sync,
    F4: Fn(Date, DateLength) -> String + Send + Sync,
{
    fn translate(&self, msgid: &str) -> String {
        (self.translate_fn)(msgid)
    }

    fn translate_subs(&self, msgid: &str, args: &[&str]) -> String {
        (self.translate_subs_fn)(msgid, args)
    }

    fn translate_plural(&self, singular: &str, plural: &str, n: u64, args: &[&str]) -> String {
        (self.translate_plural_fn)(singular, plural, n, args)
    }

    fn format_count(&self, n: i64) -> String {
        (self.format_count_fn)(n)
    }

    fn format_date(&self, date: Date, length: DateLength) -> String {
        (self.format_date_fn)(date, length)
    }
}

static TRANSLATOR: OnceLock<RwLock<Arc<dyn DaemonTranslator>>> = OnceLock::new();

fn translator_lock() -> &'static RwLock<Arc<dyn DaemonTranslator>> {
    TRANSLATOR.get_or_init(|| RwLock::new(Arc::new(PassthroughTranslator)))
}

/// Installs the active [`DaemonTranslator`] for this daemon process.
pub fn set_daemon_translator(translator: Arc<dyn DaemonTranslator>) {
    let mut guard = translator_lock()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = translator;
}

/// Deferred translation handle returned by [`i18n`].
///
/// Mirrors the GUI `PendingI18n` wrapper so GNU `xgettext --keyword=i18n:1`
/// extracts every msgid while placeholders are passed natively via `.subs(...)`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PendingI18n(pub(crate) &'static str);

impl PendingI18n {
    pub(crate) fn subs(self, args: &[&str]) -> String {
        let guard = translator_lock()
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.translate_subs(self.0, args)
    }
}

impl fmt::Display for PendingI18n {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let guard = translator_lock()
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f.write_str(&guard.translate(self.0))
    }
}

impl From<PendingI18n> for String {
    fn from(value: PendingI18n) -> Self {
        value.to_string()
    }
}

/// Translates `msgid` using the currently installed daemon translator.
///
/// Named `i18n` so `xgettext --keyword=i18n:1` extracts all daemon strings alongside GUI code.
pub(crate) fn i18n(msgid: &'static str) -> PendingI18n {
    PendingI18n(msgid)
}

/// Plural-aware translation (`i18np`) in the daemon language: `%1` is `n`, further `%N` come
/// from `args`.
///
/// Named `i18np` so `xgettext --keyword=i18np:1,2` extracts both forms.
pub fn i18np(
    singular: &'static str,
    plural: &'static str,
    n: impl TryInto<u64>,
    args: &[&str],
) -> String {
    let guard = translator_lock()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.translate_plural(singular, plural, n.try_into().unwrap_or(u64::MAX), args)
}

/// Translates a [`Message`] (code → msgid mapping in `kestic_i18n::messages`) in the
/// daemon language (tray, notifications, run history); a percentage follows the language's
/// pattern.
pub fn tr(message: &Message) -> String {
    let guard = translator_lock()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let args = message.rendered_args(|p| percent_text(guard.as_ref(), p));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if let Some(plural) = message.plural {
        return guard.translate_plural(message.msgid, plural.msgid_plural, plural.n, &args);
    }
    if args.is_empty() {
        return guard.translate(message.msgid);
    }
    guard.translate_subs(message.msgid, &args)
}

/// Points in time in the daemon language and the date format of its locale, for
/// [`kestic_core::time_text`].
#[derive(Debug, Default, Clone, Copy)]
pub struct DaemonTimeFormat;

impl TimeFormat for DaemonTimeFormat {
    fn tr(&self, message: &Message) -> String {
        tr(message)
    }

    fn date(&self, date: Date, length: DateLength) -> String {
        translator_lock()
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .format_date(date, length)
    }
}

/// `percent` in the daemon language («25%», German «25 %»): the number from the translator's
/// locale in the catalog's percent pattern.
fn percent_text(translator: &dyn DaemonTranslator, percent: u8) -> String {
    translator.translate_subs(
        PERCENT_PATTERN,
        &[&translator.format_count(i64::from(percent))],
    )
}

/// Translates a [`UiText`]: messages via [`tr`], raw detail unchanged.
pub fn tr_text(text: &UiText) -> String {
    match text {
        UiText::Message(m) => tr(m),
        UiText::Raw(raw) => raw.clone(),
    }
}

#[cfg(test)]
mod tests;
