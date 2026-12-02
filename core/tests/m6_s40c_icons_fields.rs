// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! AC-M6-40-6 (a) and (d) over every QML file: action and decoration icons up to 22 px use their
//! `-symbolic` name, and every field for a secret is a `Kirigami.PasswordField`.

use kestic_test_support::workspace::workspace_root;
use std::fs;

/// The QML files of the GUI with their names.
fn qml_files() -> Vec<(String, String)> {
    sources("gui/src/qml", "qml")
}

/// The files with extension `ext` in the workspace folder `dir`, with their names.
fn sources(dir: &str, ext: &str) -> Vec<(String, String)> {
    let root = workspace_root().join(dir);
    let mut out: Vec<(String, String)> = fs::read_dir(&root)
        .unwrap_or_else(|e| panic!("read {dir}: {e}"))
        .map(|e| e.expect("entry").path())
        .filter(|p| p.extension().is_some_and(|x| x == ext))
        .map(|p| {
            (
                p.file_name().expect("name").to_string_lossy().into_owned(),
                fs::read_to_string(&p).expect("read source"),
            )
        })
        .collect();
    out.sort();
    out
}

/// The lines of the block that opens on line `start`.
fn block(lines: &[&str], start: usize) -> Vec<String> {
    let (mut opened, mut closed) = (0usize, 0usize);
    let mut out = Vec::new();
    for line in &lines[start..] {
        opened += line.matches('{').count();
        closed += line.matches('}').count();
        out.push((*line).to_string());
        if closed >= opened {
            break;
        }
    }
    out
}

/// The lines of `block` at its own depth (without nested items).
fn own_lines(block: &[String]) -> Vec<String> {
    let (mut opened, mut closed) = (0usize, 0usize);
    let mut out = Vec::new();
    for line in block {
        if opened == closed + 1 {
            out.push(line.clone());
        }
        opened += line.matches('{').count();
        closed += line.matches('}').count();
    }
    out
}

/// The line that opens the innermost QML object around line `at` (a line `Type {`).
fn enclosing_object(lines: &[&str], at: usize) -> Option<usize> {
    // Braces closed below the current line and not yet opened again.
    let mut unopened = 0usize;
    for i in (0..at).rev() {
        let line = lines[i];
        unopened += line.matches('}').count();
        let opens = line.matches('{').count();
        if opens > unopened {
            if opens_object(line) {
                return Some(i);
            }
            unopened = 0;
        } else {
            unopened -= opens;
        }
    }
    None
}

/// The type name of the object that opens on `line`, e.g. `Kirigami.Icon` for
/// `delegate: Kirigami.Icon {`.
fn type_name(line: &str) -> String {
    let t = line.trim().trim_end_matches('{').trim();
    let t = t.rsplit_once(": ").map_or(t, |(_, ty)| ty);
    t.split_whitespace().next().unwrap_or_default().to_string()
}

/// Whether `line` opens a QML object (`Type {` or `property: Type {`).
fn opens_object(line: &str) -> bool {
    line.trim().ends_with('{')
        && type_name(line)
            .chars()
            .next()
            .is_some_and(char::is_uppercase)
}

/// The value of the property on line `at`, with its continuation lines; a value that opens a
/// `{ … }` block includes the whole block.
fn value_at(lines: &[&str], at: usize, prefix: &str) -> String {
    let first = lines[at].trim_start()[prefix.len()..].trim().to_string();
    if first.starts_with('{') {
        return block(lines, at).join("\n");
    }
    let mut value = first;
    for line in &lines[at + 1..] {
        let t = line.trim_start();
        let continues = t.starts_with('?')
            || t.starts_with(':')
            || t.starts_with("||")
            || t.starts_with("&&")
            || t.starts_with('"')
            || t.starts_with('(')
            || value.trim_end().ends_with('?')
            || value.trim_end().ends_with(':')
            || value.trim_end().ends_with('(');
        if !continues {
            break;
        }
        value.push(' ');
        value.push_str(t);
    }
    value
}

/// The string literals in `value` that name an icon: not compared with `===`/`!==`, not a
/// `case` label, and spelt like an icon name.
fn icon_literals(value: &str) -> Vec<String> {
    let parts: Vec<&str> = value.split('"').collect();
    let mut out = Vec::new();
    for i in (1..parts.len()).step_by(2) {
        let lit = parts[i];
        let before = parts[i - 1].trim_end();
        let after = parts.get(i + 1).map_or("", |s| s.trim_start());
        let compared = before.ends_with("===")
            || before.ends_with("!==")
            || before.ends_with("==")
            || before.ends_with("!=")
            || before.ends_with("case")
            || after.starts_with("===")
            || after.starts_with("!==");
        let spelt = !lit.is_empty()
            && lit
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !compared && spelt {
            out.push(lit.to_string());
        }
    }
    out
}

/// The literals that the function `name` of `lines` returns.
fn function_returns(lines: &[&str], name: &str) -> Vec<String> {
    let opener = format!("function {name}(");
    let Some(at) = lines.iter().position(|l| l.contains(&opener)) else {
        return Vec::new();
    };
    block(lines, at)
        .iter()
        .filter_map(|l| l.split_once("return ").map(|(_, r)| r.to_string()))
        .flat_map(|r| icon_literals(&r))
        .collect()
}

/// The functions of `lines` that `value` calls, e.g. `chooser.cardIcon(…)`.
fn called_functions(lines: &[&str], value: &str) -> Vec<String> {
    lines
        .iter()
        .filter_map(|l| {
            let rest = l.trim_start().strip_prefix("function ")?;
            Some(rest.split('(').next()?.to_string())
        })
        .filter(|f| value.contains(&format!(".{f}(")) || value.contains(&format!(" {f}(")))
        .collect()
}

/// Whether the object `own` (its own lines) of type `ty` shows its icon larger than 22 px.
fn shows_large(ty: &str, own: &[String]) -> bool {
    if ty == "Kirigami.PlaceholderMessage" {
        return true;
    }
    if ty == "TitleSubtitleDelegate" {
        // With a subtitle, the delegate draws its icon at `iconSizes.medium`.
        return own.iter().any(|l| l.trim_start().starts_with("subtitle:"));
    }
    own.iter().any(|l| {
        let t = l.trim();
        let sizing = ["Width", "Height", "iconSize", "width:", "height:"]
            .iter()
            .any(|k| t.contains(k));
        let large_unit = [
            "iconSizes.medium",
            "iconSizes.large",
            "iconSizes.huge",
            "iconSizes.enormous",
            "gridUnit",
        ]
        .iter()
        .any(|k| t.contains(k));
        let large_number = t
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse::<u32>().ok())
            .any(|n| n >= 32);
        sizing && (large_unit || large_number)
    })
}

/// One icon name in the GUI: where it is, whether it shows larger than 22 px, and whether it
/// shows a state (the `source` of an icon item, the icon of a message) rather than an action or a
/// decoration.
struct IconUse {
    place: String,
    name: String,
    large: bool,
    shows_state: bool,
}

/// The icon properties of a QML object.
const ICON_PROPERTIES: &[&str] = &["icon.name:", "icon.source:", "iconName:", "iconSource:"];

/// The types whose `source` is an icon name.
const ICON_TYPES: &[&str] = &["Kirigami.Icon", "RowIcon"];

/// Every icon name that the QML gives as a literal, directly or through a function of the same
/// file.
fn qml_icon_uses() -> Vec<IconUse> {
    let mut out = Vec::new();
    for (file, src) in qml_files() {
        let lines: Vec<&str> = src.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let t = line.trim_start();
            let Some(object) = enclosing_object(&lines, i) else {
                continue;
            };
            let ty = type_name(lines[object]);
            let prefix = ICON_PROPERTIES
                .iter()
                .find(|p| t.starts_with(**p))
                .copied()
                .or_else(|| {
                    (t.starts_with("source:") && ICON_TYPES.contains(&ty.as_str()))
                        .then_some("source:")
                });
            let Some(prefix) = prefix else {
                continue;
            };
            let value = value_at(&lines, i, prefix);
            let large = shows_large(&ty, &own_lines(&block(&lines, object)));
            let mut names = icon_literals(&value);
            for f in called_functions(&lines, &value) {
                names.extend(function_returns(&lines, &f));
            }
            for name in names {
                out.push(IconUse {
                    place: format!("{file}:{}", i + 1),
                    name,
                    large,
                    shows_state: prefix == "source:" || ty.ends_with("Message"),
                });
            }
        }
    }
    out
}

/// The row icons that the models of the restore area hand to the QML (`iconName` roles); the
/// rows draw them at 16 px.
fn model_icon_uses() -> Vec<IconUse> {
    let mut out = Vec::new();
    for (file, src) in sources("gui/src/models", "rs") {
        let lines: Vec<&str> = src.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let t = line.trim_start();
            let is_icon_fn = (t.starts_with("fn ")
                || t.starts_with("pub(crate) fn ")
                || t.starts_with("pub fn "))
                && (t.contains("fn icon_name(") || t.contains("fn change_icon("));
            if !is_icon_fn {
                continue;
            }
            for (j, l) in block(&lines, i).iter().enumerate() {
                if let Some((_, right)) = l.split_once("=>") {
                    for name in icon_literals(right) {
                        out.push(IconUse {
                            place: format!("{file}:{}", i + j + 1),
                            name,
                            large: false,
                            shows_state: false,
                        });
                    }
                }
            }
        }
    }
    out
}

/// The status icons that U14 and ui §6.2 name; they keep their names at every size.
const STATUS_ICONS: &[&str] = &[
    "state-ok",
    "state-warning",
    "state-error",
    "state-pause",
    "state-sync",
    "state-offline",
    "state-information",
    "chronometer",
    "alarm-symbolic",
    "network-connect",
    "network-disconnect",
    "object-locked",
    "process-stop",
    "drive-removable-media",
    "security-high",
];

/// AC-M6-40-6 (a): every action and decoration icon up to 22 px in the QML, and every row icon of
/// the restore models, is a `-symbolic` name; the status icons of U14/§6.2 where an icon item or a
/// message shows a state, and large icons, keep their names.
#[test]
fn ac_m6_40_6_a_symbolic_icons() {
    let qml = qml_icon_uses();
    assert!(
        qml.len() >= 150,
        "the scan found only {} icon names in the QML, so it misses some",
        qml.len()
    );
    assert!(
        qml.iter().any(|u| u.large) && qml.iter().any(|u| !u.large),
        "the scan tells no large icon from a small one"
    );
    let models = model_icon_uses();
    assert!(
        models.len() >= 10,
        "the scan found only {} row icons in the models",
        models.len()
    );
    let not_symbolic: Vec<String> = qml
        .iter()
        .chain(models.iter())
        .filter(|u| !u.large)
        .filter(|u| !u.name.ends_with("-symbolic"))
        .filter(|u| !(u.shows_state && STATUS_ICONS.contains(&u.name.as_str())))
        .map(|u| format!("{}: {}", u.place, u.name))
        .collect();
    assert!(
        not_symbolic.is_empty(),
        "(a) small action or decoration icons without -symbolic: {not_symbolic:#?}"
    );
}

/// The objects of `lines` as (first line, type, own lines).
fn objects(lines: &[&str]) -> Vec<(usize, String, Vec<String>)> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, l)| opens_object(l))
        .map(|(i, l)| (i, type_name(l), own_lines(&block(lines, i))))
        .collect()
}

/// Whether the text field `own` asks for a secret, by its label or accessible name.
fn asks_for_secret(own: &[String]) -> bool {
    own.iter().any(|l| {
        let t = l.trim_start();
        let named = t.starts_with("Kirigami.FormData.label:") || t.starts_with("Accessible.name:");
        let lower = t.to_lowercase();
        named
            && ["password", "secret", "passphrase", "token"]
                .iter()
                .any(|word| lower.contains(word))
    })
}

/// AC-M6-40-6 (d): every field for a secret is a `Kirigami.PasswordField`; no other field hides
/// its text with `TextInput.Password`.
#[test]
fn ac_m6_40_6_d_password_fields() {
    let mut masked_field_count = 0;
    let mut hidden_elsewhere = Vec::new();
    let mut plain_fields_for_hidden_text = Vec::new();
    for (file, src) in qml_files() {
        let lines: Vec<&str> = src.lines().collect();
        for (at, ty, own) in objects(&lines) {
            let place = format!("{file}:{}", at + 1);
            if ty == "Kirigami.PasswordField" {
                masked_field_count += 1;
                continue;
            }
            if own.iter().any(|l| l.contains("TextInput.Password")) {
                hidden_elsewhere.push(format!("{place}: {ty}"));
            }
            if ty.ends_with("TextField") && asks_for_secret(&own) {
                plain_fields_for_hidden_text.push(format!("{place}: {ty}"));
            }
        }
    }
    assert!(
        masked_field_count >= 7,
        "(d) only {masked_field_count} Kirigami.PasswordField in the QML; the destination forms, the repository password form, the update password dialog and the secret variables need one each"
    );
    assert!(
        hidden_elsewhere.is_empty(),
        "(d) fields that hide their text without being a Kirigami.PasswordField: {hidden_elsewhere:#?}"
    );
    assert!(
        plain_fields_for_hidden_text.is_empty(),
        "(d) text fields for a password or secret key that are no Kirigami.PasswordField: {plain_fields_for_hidden_text:#?}"
    );
}
