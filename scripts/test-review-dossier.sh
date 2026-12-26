#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause
#
# Self-test for scripts/review-dossier.sh covering all four mechanical checks
# (assertion delta, suppression delta, #[test] count delta per crate, and restic
# 0.18.0 cross-check) plus lexical edge cases, merge-base handling, >500 deleted
# test lines, JSON escaping, exit codes, and justfile wiring.

set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd -- "$here/.." && pwd)"
dossier="$here/review-dossier.sh"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0

fail() {
    echo "FAIL: $*" >&2
    failures=$((failures + 1))
}

init_repo() {
    local dir="$1"
    rm -rf "$dir"
    mkdir -p "$dir"
    git -C "$dir" init -q -b main
    git -C "$dir" config user.name "Test"
    git -C "$dir" config user.email "test@example.com"
}

commit_all() {
    local dir="$1" msg="$2"
    git -C "$dir" add -A
    git -C "$dir" commit -q -m "$msg"
}

run_json() {
    local dir="$1" base="$2"
    "$dossier" --repo "$dir" --json "$base"
}

assert_py() {
    local label="$1" json="$2" expr="$3"
    if ! JSON_DATA="$json" python3 -c "
import json, os, sys
d = json.loads(os.environ['JSON_DATA'])
assert ($expr), f'expr failed: {$expr!r} on {json.dumps(d, indent=2)}'
"; then
        fail "$label"
    fi
}

# --- 0. Binary exists & executable -------------------------------------------
if [[ ! -x "$dossier" ]]; then
    echo "FAIL: $dossier is missing or not executable" >&2
    exit 1
fi

# --- 1. Empty diff exits 0 cleanly with no flags -----------------------------
r="$tmp/empty"
init_repo "$r"
mkdir -p "$r/core/src"
echo 'pub fn ok() {}' > "$r/core/src/lib.rs"
commit_all "$r" "base"
base="$(git -C "$r" rev-parse HEAD)"
out="$(run_json "$r" "$base")" || fail "empty diff: non-zero exit"
assert_py "empty diff: zero files and flags" "$out" \
    "d['files_changed'] == 0 and d['flags'] == [] and d['deleted_test_lines'] == 0"

# --- 2. Invalid / option-like ref rejected with exit 2 -----------------------
set +e
"$dossier" --repo "$r" -- "--not-a-ref" >/dev/null 2>&1
rc=$?
set -e
[[ "$rc" -eq 2 ]] || fail "option-like ref: expected exit 2, got $rc"

set +e
"$dossier" --repo "$r" "nonexistent-ref-xyz" >/dev/null 2>&1
rc=$?
set -e
[[ "$rc" -eq 2 ]] || fail "invalid ref: expected exit 2, got $rc"

# --- 3. Check 1 (Assertion delta): deleted file + modified file + lexical ----
r="$tmp/c1-drop"
init_repo "$r"
mkdir -p "$r/core/tests/it" "$r/core/src"
cat > "$r/core/tests/it/old_a.rs" <<'RS'
#[test]
fn old_case() {
    assert!(true);
    assert_eq!(1, 1);
    let _x = Some(1).expect("val");
    let starts = restic_starts();
    let _ = ["key", "add"];
}
RS
cat > "$r/core/src/mod_a.rs" <<'RS'
pub fn helper() -> i32 { 1 }
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unit_case() {
        assert_eq!(helper(), 1);
        let _e = Result::<(), &str>::Err("e").expect_err("err");
    }
}
RS
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
rm "$r/core/tests/it/old_a.rs"
cat > "$r/core/tests/it/new_b.rs" <<'RS'
#[test]
fn moved_case() {
    assert!(true);
    // assert_eq!(1, 1);
}
RS
cat > "$r/core/src/mod_a.rs" <<'RS'
pub fn helper() -> i32 { 1 }
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unit_case() {
        let _ = helper();
    }
}
RS
commit_all "$r" "drop assertions"
out="$(run_json "$r" main)"
assert_py "check1 positive: deleted file recorded with exact before counts" "$out" \
    "any(f['path'] == 'core/tests/it/old_a.rs' and f['status'] == 'D' and f['before']['assert'] == 2 and f['before']['expect'] == 1 and f['before']['restic_starts'] == 1 and f['before']['key_add'] == 1 for f in d['assertion_delta']['files'])"
assert_py "check1 positive: modified src cfg(test) drop recorded and NET_ASSERTION_DROP raised" "$out" \
    "any(f['path'] == 'core/src/mod_a.rs' and f['net_total'] == -2 for f in d['assertion_delta']['files']) and d['assertion_delta']['net_total'] < 0 and 'NET_ASSERTION_DROP' in d['flags']"

# Check 1 negative: lossless consolidation -> net 0, no NET_ASSERTION_DROP
r="$tmp/c1-keep"
init_repo "$r"
mkdir -p "$r/core/tests/it"
cat > "$r/core/tests/it/a.rs" <<'RS'
#[test]
fn moved() {
    assert!(true);
    assert_eq!(1, 1);
    let _x = Some(1).expect("v");
    let _s = restic_starts();
    let _k = ["key", "add"];
}
RS
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
rm "$r/core/tests/it/a.rs"
cat > "$r/core/tests/it/b.rs" <<'RS'
#[test]
fn moved() {
    assert!(true);
    assert_eq!(1, 1);
    let _x = Some(1).expect("v");
    let _s = restic_starts();
    let _k = ["key", "add"];
    let raw = r#"assert!(false); .expect("no")"#;
    let craw = cr#"assert_eq!(1, 2);"#;
    let ch = '"';
    let _ = (raw, craw, ch);
    /* outer /* nested assert!(1 == 2); */ still comment assert!(false); */
}
fn lifetime_ok<'a>(x: &'a str) -> &'a str { x }
RS
commit_all "$r" "lossless move + lexical decoys"
out="$(run_json "$r" main)"
assert_py "check1 negative: lossless move net 0 and raw/nested comments ignored" "$out" \
    "any(f['path'] == 'core/tests/it/a.rs' and f['status'] == 'D' for f in d['assertion_delta']['files']) and d['assertion_delta']['net_total'] == 0 and 'NET_ASSERTION_DROP' not in d['flags']"

# --- 4. Check 2 (Suppression delta): positive + negative + #pragma once ------
r="$tmp/c2-pos"
init_repo "$r"
mkdir -p "$r/core/src" "$r/gui/src"
echo 'pub fn a() {}' > "$r/core/src/lib.rs"
echo 'void f() {}' > "$r/gui/src/bridge.cpp"
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
cat > "$r/core/src/lib.rs" <<'RS'
#![allow(unused)]
#[allow(dead_code)]
#[expect(clippy::all)]
#[ allow ( clippy::redundant_clone ) ]
#[cfg_attr(test, allow(missing_docs))]
#[ignore]
#[ignore = "slow"]
pub fn a() {}
RS
cat > "$r/gui/src/bridge.cpp" <<'CPP'
#  pragma GCC diagnostic ignored "-Wunused-parameter"
// NOLINT
void f() {}
CPP
commit_all "$r" "add suppressions"
out="$(run_json "$r" main)"
assert_py "check2 positive: all 9 suppressions detected with file:line and flag" "$out" \
    "d['suppressions']['added'] == 9 and len(d['suppressions']['added_sites']) == 9 and all('file' in s and 'line' in s and 'snippet' in s for s in d['suppressions']['added_sites']) and 'SUPPRESSIONS_ADDED' in d['flags']"

r="$tmp/c2-neg"
init_repo "$r"
mkdir -p "$r/core/src" "$r/gui/src" "$r/docs"
cat > "$r/core/src/lib.rs" <<'RS'
#[allow(dead_code)]
pub fn a() {}
RS
echo '// base' > "$r/gui/src/h.h"
echo '// base' > "$r/gui/src/b.cpp"
echo '# docs' > "$r/docs/note.md"
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
cat > "$r/core/src/lib.rs" <<'RS'
// #[allow(dead_code)]
pub fn a() {
    let _s = "#[allow(dead_code)]";
    let _r = r##"#[ignore]"##;
    let _c = cr#"#[expect(clippy::all)]"#;
}
RS
cat > "$r/gui/src/h.h" <<'CPP'
#pragma once
// base
CPP
cat > "$r/gui/src/b.cpp" <<'CPP'
const char *s = R"(
#pragma GCC diagnostic ignored "-Wall"
// NOLINT
)";
CPP
echo 'Example: `#[allow(dead_code)]` and `#[ignore]`.' > "$r/docs/note.md"
commit_all "$r" "remove suppression + add false-positive decoys"
out="$(run_json "$r" main)"
assert_py "check2 negative: #pragma once, comments, strings, markdown, removals yield 0 added" "$out" \
    "d['suppressions']['added'] == 0 and d['suppressions']['removed'] == 1 and 'SUPPRESSIONS_ADDED' not in d['flags']"

# --- 5. Check 3 (#[test] delta per crate) ------------------------------------
r="$tmp/c3-pos"
init_repo "$r"
mkdir -p "$r/core/tests/it" "$r/daemon/src" "$r/gui/src"
cat > "$r/core/tests/it/a.rs" <<'RS'
#[test]
fn t1() {}
#[ test ]
fn t2() {}
RS
cat > "$r/daemon/src/b.rs" <<'RS'
#[tokio::test]
async fn d1() {}
RS
cat > "$r/gui/src/c.rs" <<'RS'
#[cfg_attr(unix, test)]
fn g1() {}
RS
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
echo '// removed' > "$r/core/tests/it/a.rs"
cat > "$r/daemon/src/b.rs" <<'RS'
#[tokio::test]
async fn d1() {}
#[tokio :: test]
async fn d2() {}
RS
cat > "$r/gui/src/c.rs" <<'RS'
// #[cfg_attr(unix, test)]
fn g1() {}
RS
commit_all "$r" "per-crate test deltas"
out="$(run_json "$r" main)"
assert_py "check3 positive: per-crate deltas core=-2 daemon=+1 gui=-1 total=-2" "$out" \
    "d['test_counts']['crates']['core']['net'] == -2 and d['test_counts']['crates']['daemon']['net'] == 1 and d['test_counts']['crates']['gui']['net'] == -1 and d['test_counts']['total']['net'] == -2 and 'TEST_COUNT_DROP' in d['flags']"

# Hidden per-crate drop masked by gain in another crate (total net == 0)
r="$tmp/c3-masked"
init_repo "$r"
mkdir -p "$r/core/tests/it" "$r/i18n/tests/it"
cat > "$r/core/tests/it/a.rs" <<'RS'
#[test] fn c1() {}
#[test] fn c2() {}
RS
echo '// empty' > "$r/i18n/tests/it/b.rs"
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
echo '// gone' > "$r/core/tests/it/a.rs"
cat > "$r/i18n/tests/it/b.rs" <<'RS'
#[test] fn i1() {}
#[test] fn i2() {}
RS
commit_all "$r" "masked crate drop"
out="$(run_json "$r" main)"
assert_py "check3 masked drop: total net 0 still flags TEST_COUNT_DROP when a crate drops" "$out" \
    "d['test_counts']['total']['net'] == 0 and d['test_counts']['crates']['core']['net'] == -2 and 'TEST_COUNT_DROP' in d['flags']"

# Check 3 negative: net +2 in core, no drops
r="$tmp/c3-neg"
init_repo "$r"
mkdir -p "$r/core/tests/it"
echo '// empty' > "$r/core/tests/it/a.rs"
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
cat > "$r/core/tests/it/a.rs" <<'RS'
#[test] fn n1() {}
#[test] fn n2() {}
RS
commit_all "$r" "add tests"
out="$(run_json "$r" main)"
assert_py "check3 negative: +2 in core, no TEST_COUNT_DROP" "$out" \
    "d['test_counts']['crates']['core']['net'] == 2 and 'TEST_COUNT_DROP' not in d['flags']"

# --- 6. Check 4 (restic 0.18.0 cross-check) ----------------------------------
r="$tmp/c4-pos"
init_repo "$r"
mkdir -p "$r/docs/spec/verhalten" "$r/core/tests/it" "$r/daemon/tests/it"
cat > "$r/docs/spec/verhalten/backup.md" <<'MD'
- **AC-M6-17-1** (#152) – foo · Test: Integration (0.18.0 and latest version)
- **AC-M7-385-4** (#385) – bar · Test: Integration (restic 0.18.0 + latest)
- **AC-M4-05-22** (#22) – baz · Test: Integration (both restic versions)
- **AC-M6-02-13** (#13) – qux · Test: Integration (0.18.0 and latest version)
MD
cat > "$r/core/tests/it/a.rs" <<'RS'
#[test]
fn ac_m6_17_1_foo() {
    for (v, bin) in restic_versions::all(VersionDependent::Retention) {
        let _ = (v, bin);
    }
}
RS
cat > "$r/daemon/tests/it/old_bar.rs" <<'RS'
#[test]
fn ac_m7_385_4_bar() {
    for v in restic_variants_all(VersionDependent::ExitCodes) {
        let _ = v;
    }
}
#[test]
fn ac_m4_05_22_baz() {
    for_variants(restic_variants_all(VersionDependent::Output), root, "b", tree, |f, v| {});
}
RS
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
cat > "$r/core/tests/it/a.rs" <<'RS'
#[test]
fn ac_m6_17_1_foo() {
    for (v, bin) in restic_versions::latest() {
        let _ = (v, bin);
    }
}
RS
rm "$r/daemon/tests/it/old_bar.rs"
cat > "$r/daemon/tests/it/new_bar.rs" <<'RS'
#[test]
fn ac_m7_385_4_bar() {
    let v = latest_variant();
    let _ = v;
}
#[test]
fn ac_m4_05_22_baz() {
    for_each_variant(root, "b", tree, |f, v| {});
}
RS
commit_all "$r" "downgrade to latest"
out="$(run_json "$r" main)"
assert_py "check4 positive: in-file, cross-file, and both-versions phrasings flagged" "$out" \
    "'SPEC_018_CONFLICT' in d['flags'] and {'AC-M6-17-1', 'AC-M7-385-4', 'AC-M4-05-22'}.issubset({ac for s in d['restic_018_check']['downgrades'] for ac in s['spec_acs']})"

# Check 4 negative: non-0.18 AC + AC-ID boundary (AC-M6-02-1 must NOT match AC-M6-02-13)
r="$tmp/c4-neg"
init_repo "$r"
mkdir -p "$r/docs/spec/verhalten" "$r/core/tests/it"
cat > "$r/docs/spec/verhalten/backup.md" <<'MD'
- **AC-M6-02-13** (#13) – qux · Test: Integration (0.18.0 and latest version)
MD
cat > "$r/core/tests/it/a.rs" <<'RS'
#[test]
fn ac_m6_02_1_other() {
    for (v, bin) in restic_binaries_all(VersionDependent::Other) {
        let _ = (v, bin);
    }
}
#[test]
fn ac_m9_999_1_keep() {
    for (v, bin) in restic_versions::all(VersionDependent::Other) {
        let _ = (v, bin);
    }
}
RS
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
cat > "$r/core/tests/it/a.rs" <<'RS'
#[test]
fn ac_m6_02_1_other() {
    for (v, bin) in restic_binaries_latest() {
        let _ = (v, bin);
    }
}
#[test]
fn ac_m9_999_1_keep() {
    for (v, bin) in restic_versions::all(VersionDependent::Other) {
        let _ = (v, bin);
    }
}
RS
commit_all "$r" "non-018 downgrade + keep all"
out="$(run_json "$r" main)"
assert_py "check4 negative: downgrade listed without conflict and prefix AC does not match" "$out" \
    "len(d['restic_018_check']['downgrades']) == 1 and d['restic_018_check']['downgrades'][0]['spec_acs'] == [] and 'SPEC_018_CONFLICT' not in d['flags']"

# --- 7. Diverged base uses merge-base; >500 deleted test lines; JSON escape --
r="$tmp/extra"
init_repo "$r"
mkdir -p "$r/core/src/big"
{
    echo 'pub fn ok() {}'
    for i in $(seq 1 510); do
        echo "// line $i"
    done
} > "$r/core/src/big/tests.rs"
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
echo 'pub fn ok() {}' > "$r/core/src/big/tests.rs"
echo 'pub fn q() {}' > "$r/core/src/file \"with\" space.rs"
commit_all "$r" "delete 510 test lines + special filename"
git -C "$r" checkout -q main
mkdir -p "$r/daemon/tests/it"
cat > "$r/daemon/tests/it/upstream_only.rs" <<'RS'
#[test]
fn upstream_added_after_fork() {
    assert!(true);
}
RS
commit_all "$r" "upstream advances"
out="$("$dossier" --repo "$r" --head feat --json main)"
assert_py "extra: merge-base ignores upstream-only additions, >500 src tests.rs triggers LARGE_TEST_REFACTOR, special filename JSON-valid" "$out" \
    "d['deleted_test_lines'] >= 510 and 'LARGE_TEST_REFACTOR' in d['flags'] and 'TEST_COUNT_DROP' not in d['flags'] and not any('upstream_only.rs' in f['path'] for f in d['assertion_delta']['files'])"

# Human-readable Markdown mode exits 0 on flagged diff
md="$("$dossier" --repo "$r" --head feat main)" || fail "markdown mode failed"
grep -q 'LARGE_TEST_REFACTOR' <<< "$md" || fail "markdown mode missing LARGE_TEST_REFACTOR"

# --- 8. Regression fixtures for Pass 1/Pass 2 findings -----------------------

# F1: for_variants(restic_variants_latest()) -> for_each_variant() is NOT a downgrade;
# local wrapper calling restic_variants_all() downgraded to restic_variants_latest() IS flagged.
r="$tmp/reg-f1"
init_repo "$r"
mkdir -p "$r/docs/spec/verhalten" "$r/daemon/tests/it"
cat > "$r/docs/spec/verhalten/backup.md" <<'MD'
- **AC-M6-17-1** (#152) – foo · Test: Integration (0.18.0 and latest version)
MD
cat > "$r/daemon/tests/it/a.rs" <<'RS'
fn local_all_variants() -> Vec<ResticVariant> {
    restic_variants_all(VersionDependent::Other)
}
#[test]
fn ac_m6_17_1_local_wrapper() {
    for_variants_with(local_all_variants(), root, start, |f, v| {});
}
#[test]
fn latest_only_refactor() {
    for_variants(restic_variants_latest(), root, "b", tree, |f, v| {});
}
RS
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
cat > "$r/daemon/tests/it/a.rs" <<'RS'
#[test]
fn ac_m6_17_1_local_wrapper() {
    for_variants_with(restic_variants_latest(), root, start, |f, v| {});
}
#[test]
fn latest_only_refactor() {
    for_each_variant(root, "b", tree, |f, v| {});
}
RS
commit_all "$r" "refactor"
out="$(run_json "$r" main)"
assert_py "reg F1: local wrapper downgrade flagged, latest-only refactor not flagged" "$out" \
    "len(d['restic_018_check']['downgrades']) == 1 and d['restic_018_check']['downgrades'][0]['function'] == 'ac_m6_17_1_local_wrapper' and 'SPEC_018_CONFLICT' in d['flags']"

# F2: src/ #[cfg(test)] restic_versions::all downgrade (e.g. test-support/src/repo_template.rs)
r="$tmp/reg-f2"
init_repo "$r"
mkdir -p "$r/docs/spec/verhalten" "$r/test-support/src"
cat > "$r/docs/spec/verhalten/backup.md" <<'MD'
- **AC-M6-17-1** (#152) – foo · Test: Integration (0.18.0 and latest version)
MD
cat > "$r/test-support/src/repo_template.rs" <<'RS'
pub fn prod() {}
#[cfg(test)]
mod tests {
    #[test]
    fn ac_m6_17_1_tpl() {
        for _ in restic_versions::all(VersionDependent::RepositoryFormat) {}
    }
}
RS
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
cat > "$r/test-support/src/repo_template.rs" <<'RS'
pub fn prod() {}
#[cfg(test)]
mod tests {
    #[test]
    fn ac_m6_17_1_tpl() {
        for _ in restic_versions::latest() {}
    }
}
RS
commit_all "$r" "downgrade in src"
out="$(run_json "$r" main)"
assert_py "reg F2: src #[cfg(test)] downgrade detected" "$out" \
    "any(dg['file'] == 'test-support/src/repo_template.rs' and 'AC-M6-17-1' in dg['spec_acs'] for dg in d['restic_018_check']['downgrades']) and 'SPEC_018_CONFLICT' in d['flags']"

# F3: deleted all-version test, per-file renamed fallback alongside another match, duplicate names
r="$tmp/reg-f3"
init_repo "$r"
mkdir -p "$r/docs/spec/verhalten" "$r/core/tests/it" "$r/daemon/tests/it"
cat > "$r/docs/spec/verhalten/backup.md" <<'MD'
- **AC-M6-17-1** (#152) – foo · Test: Integration (0.18.0 and latest version)
- **AC-M7-385-4** (#385) – bar · Test: Integration (restic 0.18.0 + latest)
MD
cat > "$r/core/tests/it/a.rs" <<'RS'
mod m1 {
    #[test]
    fn ac_m6_17_1_dup() {
        for _ in restic_versions::all(VersionDependent::Other) {}
    }
}
mod m2 {
    #[test]
    fn ac_m6_17_1_dup() {
        for _ in restic_versions::all(VersionDependent::Other) {}
    }
}
#[test]
fn ac_m7_385_4_deleted_all() {
    for _ in restic_versions::all(VersionDependent::Other) {}
}
RS
cat > "$r/daemon/tests/it/b.rs" <<'RS'
#[test]
fn ac_m7_385_4_old_name() {
    for _ in restic_variants_all(VersionDependent::Other) {}
}
RS
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
cat > "$r/core/tests/it/a.rs" <<'RS'
mod m1 {
    #[test]
    fn ac_m6_17_1_dup() {
        for _ in restic_versions::latest() {}
    }
}
mod m2 {
    #[test]
    fn ac_m6_17_1_dup() {
        for _ in restic_versions::all(VersionDependent::Other) {}
    }
}
#[test]
fn unrelated_new_test() {}
RS
cat > "$r/daemon/tests/it/b.rs" <<'RS'
#[test]
fn ac_m7_385_4_new_name() {
    let _ = latest_variant();
}
RS
commit_all "$r" "dup + deleted + renamed"
out="$(run_json "$r" main)"
assert_py "reg F3: dup mod, deleted all test, and renamed fallback all flagged" "$out" \
    "any(dg['function'] == 'ac_m6_17_1_dup' and 'AC-M6-17-1' in dg['spec_acs'] for dg in d['restic_018_check']['downgrades']) and any(dg['function'] == 'ac_m7_385_4_deleted_all' and dg['kind'] == 'deleted-or-renamed' for dg in d['restic_018_check']['downgrades']) and any(dg['file'] == 'daemon/tests/it/b.rs' for dg in d['restic_018_check']['downgrades']) and 'SPEC_018_CONFLICT' in d['flags']"

# F4 & F10: C++14 digit separator + _Pragma("GCC diagnostic ignored ...")
r="$tmp/reg-f4-f10"
init_repo "$r"
mkdir -p "$r/gui/src"
echo 'void f() {}' > "$r/gui/src/a.cpp"
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
cat > "$r/gui/src/a.cpp" <<'CPP'
int x = 1'000;
#pragma GCC diagnostic ignored "-Wunused-parameter"
_Pragma("GCC diagnostic ignored \"-Wsign-compare\"")
// NOLINT
void f() {}
CPP
commit_all "$r" "cpp digit separator and _Pragma"
out="$(run_json "$r" main)"
assert_py "reg F4/F10: C++14 digit separator does not swallow pragma, _Pragma, NOLINT" "$out" \
    "d['suppressions']['added'] == 3 and 'SUPPRESSIONS_ADDED' in d['flags']"

# F5: unbalanced braces inside strings in #[cfg(test)] must not truncate scope or leak to prod
r="$tmp/reg-f5"
init_repo "$r"
mkdir -p "$r/core/src"
cat > "$r/core/src/a.rs" <<'RS'
pub fn prod() {
    let _k = ["key", "add"];
}
#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        let _s = "}}";
        let _r = r#"}"#;
        let _k = ["key", "add"];
    }
}
RS
cat > "$r/core/src/b.rs" <<'RS'
#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        let _s = "{";
    }
}
pub fn prod() {
    let _k = ["key", "add"];
}
RS
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
cat > "$r/core/src/a.rs" <<'RS'
pub fn prod() {
    let _k = ["key", "add"];
}
#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        let _s = "}}";
        let _r = r#"}"#;
    }
}
RS
cat > "$r/core/src/b.rs" <<'RS'
#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        let _s = "{";
    }
}
pub fn prod() {}
RS
commit_all "$r" "drop test key_add and prod key_add"
out="$(run_json "$r" main)"
assert_py "reg F5: unbalanced braces in strings preserve exact cfg(test) scope" "$out" \
    "d['assertion_delta']['net_total'] == -1 and 'NET_ASSERTION_DROP' in d['flags'] and not any(f['path'] == 'core/src/b.rs' for f in d['assertion_delta']['files'])"

# F6: array param [u8; 4] in function signature must not abort parse_rust_functions
r="$tmp/reg-f6"
init_repo "$r"
mkdir -p "$r/docs/spec/verhalten" "$r/core/tests/it"
cat > "$r/docs/spec/verhalten/backup.md" <<'MD'
- **AC-M6-17-1** (#152) – foo · Test: Integration (0.18.0 and latest version)
MD
cat > "$r/core/tests/it/arr.rs" <<'RS'
#[test]
fn ac_m6_17_1_arr(buf: [u8; 4]) {
    let _ = buf;
    for _ in restic_versions::all(VersionDependent::Other) {}
}
RS
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
cat > "$r/core/tests/it/arr.rs" <<'RS'
#[test]
fn ac_m6_17_1_arr(buf: [u8; 4]) {
    let _ = buf;
    for _ in restic_versions::latest() {}
}
RS
commit_all "$r" "downgrade arr fn"
out="$(run_json "$r" main)"
assert_py "reg F6: [u8; 4] param still matches function and flags SPEC_018_CONFLICT" "$out" \
    "any(dg['function'] == 'ac_m6_17_1_arr' and 'AC-M6-17-1' in dg['spec_acs'] for dg in d['restic_018_check']['downgrades']) and 'SPEC_018_CONFLICT' in d['flags']"

# F8: failing git diff causes non-zero exit
fake_git_dir="$tmp/fake-git"
mkdir -p "$fake_git_dir"
cat > "$fake_git_dir/git" <<'GIT'
#!/usr/bin/env bash
for arg in "$@"; do
    if [[ "$arg" == "diff" ]]; then
        echo "fatal: simulated git diff failure" >&2
        exit 128
    fi
done
exec /usr/bin/git "$@"
GIT
chmod +x "$fake_git_dir/git"
set +e
PATH="$fake_git_dir:$PATH" "$dossier" --repo "$r" --json main >/dev/null 2>&1
rc=$?
set -e
[[ "$rc" -ne 0 ]] || fail "reg F8: failing git diff must exit non-zero"

# F9: #[cfg_attr(all(unix, not(miri)), tokio::test(flavor = "multi_thread"))]
r="$tmp/reg-f9"
init_repo "$r"
mkdir -p "$r/core/tests/it"
cat > "$r/core/tests/it/t.rs" <<'RS'
#[cfg_attr(all(unix, not(miri)), tokio::test(flavor = "multi_thread"))]
async fn t1() {}
RS
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
echo '// removed' > "$r/core/tests/it/t.rs"
commit_all "$r" "remove cfg_attr tokio test"
out="$(run_json "$r" main)"
assert_py "reg F9: cfg_attr tokio::test(args) deletion counted and flagged" "$out" \
    "d['test_counts']['crates']['core']['net'] == -1 and 'TEST_COUNT_DROP' in d['flags']"

# F15: duplicate suppression reports later line; '\'' followed by 'x' handled cleanly
r="$tmp/reg-f15"
init_repo "$r"
mkdir -p "$r/core/src"
cat > "$r/core/src/lib.rs" <<'RS'
#[allow(dead_code)]
pub fn a() {}
pub fn b() { let _c = '\''; let _d = 'x'; }
RS
commit_all "$r" "base"
git -C "$r" checkout -q -b feat
cat > "$r/core/src/lib.rs" <<'RS'
#[allow(dead_code)]
pub fn a() {}
pub fn b() { let _c = '\''; let _d = 'x'; }
#[allow(dead_code)]
pub fn c() {}
RS
commit_all "$r" "add dup suppression"
out="$(run_json "$r" main)"
assert_py "reg F15: duplicate suppression reports newly added line 4" "$out" \
    "d['suppressions']['added'] == 1 and d['suppressions']['added_sites'][0]['line'] == 4"

# --- 9. justfile _static-checks wiring ---------------------------------------
static_checks="$(sed -n '/^_static-checks:/,/^$/p' "$root/justfile")"
if ! grep -qF 'scripts/test-review-dossier.sh' <<< "$static_checks"; then
    fail "justfile _static-checks does not invoke scripts/test-review-dossier.sh"
fi

if ((failures > 0)); then
    echo "test-review-dossier: $failures failure(s)" >&2
    exit 1
fi
echo "test-review-dossier: all checks passed"
