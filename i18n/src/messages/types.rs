// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Core message types, placeholder substitution, and `i18n_noop` markers.

/// Marks `msgid` for extraction (`xgettext --keyword=i18n_noop:1`) without translating it.
pub const fn i18n_noop(msgid: &'static str) -> &'static str {
    msgid
}

/// Marks a singular and plural msgid pair for extraction (`xgettext --keyword=i18np_noop:1,2`)
/// without translating it.
pub(super) const fn i18np_noop(
    singular: &'static str,
    plural: &'static str,
) -> (&'static str, &'static str) {
    (singular, plural)
}

/// Pattern of a percentage: the place of the number and the percent sign differ between
/// languages («25%», «25 %»), so the catalog holds it, as in KDE's own catalogs.
pub const PERCENT_PATTERN: &str = i18n_noop("%1%");

/// A backup run that failed, with the name of the backup: the title of the notification and
/// what a screen reader announces in the window.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageArg {
    Text(String),
    Percent(u8),
}

/// The plural side of a [`Message`] whose form depends on a count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PluralForm {
    /// English plural msgid; [`Message::msgid`] holds the singular.
    pub msgid_plural: &'static str,
    /// The count that picks the form and fills `%1`.
    pub n: u64,
}

/// Translatable text: English msgid with `%1`… placeholders and their arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub msgid: &'static str,
    pub args: Vec<MessageArg>,
    /// Set for a text with singular and plural: `%1` is the count, `args` fill `%2`….
    pub plural: Option<PluralForm>,
}

impl Message {
    /// Message without placeholders.
    pub fn new(msgid: &'static str) -> Self {
        Self {
            msgid,
            args: Vec::new(),
            plural: None,
        }
    }

    /// Message in the singular or plural form of `forms` (from [`i18np_noop`]) for `n`; `%1` is
    /// `n`.
    pub(super) fn plural(forms: (&'static str, &'static str), n: u64) -> Self {
        Self::plural_with_args(forms, n, &[])
    }

    /// Message in the singular or plural form of `forms` (from [`i18np_noop`]) for `n`; `%1` is
    /// `n` and `args` fill `%2`….
    pub(super) fn plural_with_args(
        forms: (&'static str, &'static str),
        n: u64,
        args: &[&str],
    ) -> Self {
        Self {
            msgid: forms.0,
            args: args
                .iter()
                .map(|a| MessageArg::Text((*a).to_string()))
                .collect(),
            plural: Some(PluralForm {
                msgid_plural: forms.1,
                n,
            }),
        }
    }

    /// Message whose `%1`… placeholders are filled from `args`.
    pub fn with_args(msgid: &'static str, args: &[&str]) -> Self {
        Self {
            msgid,
            args: args
                .iter()
                .map(|a| MessageArg::Text((*a).to_string()))
                .collect(),
            plural: None,
        }
    }

    /// Adds `percent` as the next argument.
    #[must_use]
    pub(super) fn with_percent(mut self, percent: u8) -> Self {
        self.args.push(MessageArg::Percent(percent));
        self
    }

    /// The arguments as text, percentages formatted by `format_percent`.
    pub fn rendered_args(&self, format_percent: impl Fn(u8) -> String) -> Vec<String> {
        self.args
            .iter()
            .map(|arg| match arg {
                MessageArg::Text(text) => text.clone(),
                MessageArg::Percent(p) => format_percent(*p),
            })
            .collect()
    }

    /// Untranslated English text (msgid with substituted arguments), for logs and fallbacks.
    pub fn english(&self) -> String {
        let args = self.rendered_args(english_percent);
        match self.plural {
            Some(PluralForm { msgid_plural, n }) => {
                let template = if n == 1 { self.msgid } else { msgid_plural };
                let mut all = vec![n.to_string()];
                all.extend(args);
                substitute_placeholders(template, &all)
            }
            None => substitute_placeholders(self.msgid, &args),
        }
    }
}

/// `percent` in English («25%»).
pub fn english_percent(percent: u8) -> String {
    substitute_placeholders(PERCENT_PATTERN, &[percent.to_string()])
}

/// Single-pass `%1`..`%9` substitution (a `%` not followed by a used digit stays as it is).
pub fn substitute_placeholders(template: &str, args: &[String]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '%'
            && let Some(digit) = chars.peek().and_then(|d| d.to_digit(10))
            && digit > 0
            && let Some(arg) = args.get(digit as usize - 1)
        {
            out.push_str(arg);
            chars.next();
            continue;
        }
        out.push(ch);
    }
    out
}

/// Text shown to the user: either a translatable message or raw data (restic or system
/// error detail), which is shown as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiText {
    Message(Message),
    Raw(String),
}

/// Rounds a percentage to a whole number from 0 to 100; `NaN` becomes 0.
pub fn rounded_percent(value: f64) -> u8 {
    // A float has no checked conversion to an integer, so the whole number is found by
    // comparison instead of a cast.
    let rounded = value.round();
    (0..=100u8)
        .rev()
        .find(|&p| f64::from(p) <= rounded)
        .unwrap_or(0)
}
