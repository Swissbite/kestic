#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Tests the job selection of the Verify workflow (ci-scope.sh) against example file lists and job
# results, and checks that verify.yml and the justfile use it. Part of `just _static-checks`.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd -- "$here/../.." && pwd)"
# shellcheck source=ci-scope.sh
source "$here/ci-scope.sh"

failures=0
check() {
    local expected="$1" actual="$2" what="$3"
    if [ "$expected" != "$actual" ]; then
        echo "FAIL: $what: expected '$expected', got '$actual'" >&2
        failures=$((failures + 1))
    fi
}

# Scope of a pull request (or of event $2) changing the files $1 (one per line).
scope_of() {
    ci_scope "${2:-pull_request}" <<< "$1"
}

# `pass` or `fail`: verdict in scope $1 over the `<job> <result>` lines $2.
verdict_of() {
    if ci_verdict "$1" <<< "$2" > /dev/null 2>&1; then echo pass; else echo fail; fi
}

# The value of output $2 in scope $1.
output_of() {
    ci_outputs "$1" | sed -n "s/^$2=//p"
}

# Job results of a run in which every job of scope $1 succeeded and the others were skipped.
results_for() {
    local job
    for job in $CI_ALWAYS_JOBS $CI_GATED_JOBS; do
        if ci_job_runs "$job" "$1"; then echo "$job success"; else echo "$job skipped"; fi
    done
}

# Like results_for, with job $2 reporting $3 instead.
results_with() {
    results_for "$1" | sed "s/^$2 .*/$2 $3/"
}

# AC-M6-14-1 (a): documentation and non-verify CI/tooling files skip build, clippy, tests, smoke and .deb.
docs_lists=(
    "docs/releases/v0.5.0.md"
    "docs/releases/README.md
.agents/skills/kestic-milestone-autonomy/SKILL.md
.agents/skills/leitstand/watch.sh"
    ".devcontainer/README.md
.devcontainer/Containerfile
docs/screenshots/notes.txt"
    ".github/ISSUE_TEMPLATE/bug.yml
.github/PULL_REQUEST_TEMPLATE.md
.github/renovate.json"
    ".github/workflows/codeql.yml
.github/workflows/pages.yml
.github/workflows/security.yml
.github/workflows/ci-image-cleanup.yml"
    "CLAUDE.md"
)
for files in "${docs_lists[@]}"; do
    check docs "$(scope_of "$files")" "AC-M6-14-1 (a): scope of ${files//$'\n'/, }"
done
for job in clippy build release test deb-check spec-tests site; do
    check false "$(output_of docs "$job")" "AC-M6-14-1 (a): $job is switched off for docs"
done

# AC-M6-14-1 (b): reuse lint and the size check (`checks`) still run.
if ! ci_job_runs checks docs; then check runs skipped "AC-M6-14-1 (b): checks in scope docs"; fi
if ! ci_job_runs ci-image docs; then check runs skipped "AC-M6-14-1 (b): ci-image in scope docs"; fi
static_checks="$(sed -n '/^_static-checks:/,/^$/p' "$root/justfile")"
check true "$(grep -qx '    reuse lint' <<< "$static_checks" && echo true || echo false)" \
    "AC-M6-14-1 (b): _static-checks runs reuse lint"
check true "$(grep -qx '    just _check-file-sizes' <<< "$static_checks" && echo true || echo false)" \
    "AC-M6-14-1 (b): _static-checks runs the size check"
check true "$(grep -qx '    \.github/scripts/check-workflow-shells\.sh' <<< "$static_checks" && echo true || echo false)" \
    "AC-M6-14-1 (b): _static-checks runs check-workflow-shells.sh"
check true "$(grep -qx '    \.github/scripts/test-ci-scope\.sh' <<< "$static_checks" && echo true || echo false)" \
    "AC-M6-14-1 (b): _static-checks runs test-ci-scope.sh"
check true "$(grep -qx '    scripts/check-guardrails\.sh' <<< "$static_checks" && echo true || echo false)" \
    "AC-M6-14-1 (b): _static-checks runs check-guardrails.sh"
check true "$(grep -qx '    cargo deny --all-features check' <<< "$static_checks" && echo true || echo false)" \
    "AC-M0-01-1: _static-checks runs cargo deny --all-features check"
check true "$(grep -qF 'cargo deny --all-features check' "$root/.github/workflows/security.yml" && echo true || echo false)" \
    "AC-M0-01-1: security.yml runs cargo deny --all-features check"

# AC-M6-14-1 (c): `verify` reports success when the switched-off jobs are skipped.
check pass "$(verdict_of docs "$(results_for docs)")" "AC-M6-14-1 (c): verdict of a docs run"

# AC-M6-14-2 (a): the specification or root docs run the tests that read them; README.md also runs site tests.
check spec "$(scope_of "docs/spec/verhalten/index.md")" "AC-M6-14-2 (a): scope of docs/spec only"
for doc in ACCESSIBILITY.md CONTRIBUTING.md AGENTS.md; do
    check spec "$(scope_of "$doc")" "AC-M6-14-2 (a): scope of $doc"
done
check spec-site "$(scope_of "README.md")" "AC-M6-14-2 (a)/(b): scope of README.md only"
check true "$(output_of spec-site spec-tests)" "AC-M6-14-2 (a)/(b): spec-tests runs for README.md"
check true "$(output_of spec-site site)" "AC-M6-14-2 (a)/(b): site runs for README.md"
check spec-site "$(scope_of "docs/spec/adr/0001-tech-stack-rust-cxx-qt-kirigami.md
README.md
docs/releases/v0.5.0.md")" "AC-M6-14-2 (a)/(b): scope of docs/spec with README.md and release docs"
check true "$(output_of spec spec-tests)" "AC-M6-14-2 (a): spec-tests runs for the spec"
for job in clippy build release test deb-check site; do
    check false "$(output_of spec "$job")" "AC-M6-14-2 (a): $job is switched off for the spec"
done
check pass "$(verdict_of spec "$(results_for spec)")" "AC-M6-14-2 (a): verdict of a spec run"
check fail "$(verdict_of spec "$(results_with spec spec-tests skipped)")" \
    "AC-M6-14-2 (a): spec-tests skipped in a spec run"

# AC-M6-14-2 (b): site/** runs online/offline builds and site assertions without clippy or shards.
for files in "site/src/pages/index.astro" "site/package.json" "site/src/content/docs/en/index.md" \
    "site/src/pages/index.astro
docs/releases/v0.5.0.md"; do
    check site "$(scope_of "$files")" "AC-M6-14-2 (b): scope of ${files//$'\n'/, }"
done
check true "$(output_of site site)" "AC-M6-14-2 (b): site job runs for site"
for job in clippy build release test deb-check spec-tests; do
    check false "$(output_of site "$job")" "AC-M6-14-2 (b): $job is switched off for site"
done
check pass "$(verdict_of site "$(results_for site)")" "AC-M6-14-2 (b): verdict of a site run"
check fail "$(verdict_of site "$(results_with site site skipped)")" \
    "AC-M6-14-2 (b): site skipped in a site run"

check spec-site "$(scope_of "docs/spec/adr/0001-tech-stack-rust-cxx-qt-kirigami.md
README.md
site/src/screenshots.ts")" "AC-M6-14-2 (a)/(b): scope of docs/spec with root docs and site"
check true "$(output_of spec-site spec-tests)" "AC-M6-14-2 (a)/(b): spec-tests runs for spec-site"
check true "$(output_of spec-site site)" "AC-M6-14-2 (a)/(b): site runs for spec-site"
for job in clippy build release test deb-check; do
    check false "$(output_of spec-site "$job")" "AC-M6-14-2 (a)/(b): $job is switched off for spec-site"
done
check pass "$(verdict_of spec-site "$(results_for spec-site)")" "AC-M6-14-2 (a)/(b): verdict of a spec-site run"

# AC-M6-14-2 (a): every Rust file that names docs/spec/ (or joins "spec" as a path segment) is a
# spec test, one test module in <crate>/tests/it/, and every spec test exists in its package.
while IFS= read -r file; do
    module="$(basename "$file" .rs)"
    check true "$([[ "$file" == */tests/it/"$module".rs ]] && grep -q " $module\$" <<< "$CI_SPEC_TESTS" &&
        echo true || echo false)" "AC-M6-14-2 (a): $file reads docs/spec/ and is in CI_SPEC_TESTS"
done < <(cd "$root" && git grep -lE '"[^"]*docs/spec|join\("spec([/"]|\b)' -- '*.rs')
while read -r package module; do
    found=false
    while IFS= read -r file; do
        [ -n "$file" ] || continue
        crate="${file%%/*}"
        if grep -qx "name = \"$package\"" "$root/$crate/Cargo.toml" &&
            grep -qx "mod $module;" "$root/$crate/tests/it/main.rs"; then
            found=true
            break
        fi
    done < <(cd "$root" && git ls-files -- "*/tests/it/$module.rs")
    check true "$found" "AC-M6-14-2 (a): spec test $package $module exists"
done <<< "$CI_SPEC_TESTS"
check false "$(grep -q 'mount_and_source_guards_restic' <<< "$CI_SPEC_TESTS" && echo true || echo false)" \
    "AC-M6-14-2 (a): non-spec heavy test mount_and_source_guards_restic is excluded from CI_SPEC_TESTS"
check 6 "$(grep -c . <<< "$CI_SPEC_TESTS")" "AC-M6-14-2 (a): number of spec tests"

# AC-M6-14-2 (a)/(b): every integration test that reads root docs or site/ is in CI_SPEC_TESTS or
# _site-tests (except tests that only inspect unrelated paths or comments).
site_tests_block="$(sed -n '/^_site-tests:/,/^$/p' "$root/justfile")"
while IFS= read -r file; do
    module="$(basename "$file" .rs)"
    if [ "$module" = manpage ]; then
        continue
    elif [ "$module" = docs_html ]; then
        check true "$(grep -qF 'deb_packaging::docs_html::' <<< "$site_tests_block" && echo true || echo false)" \
            "AC-M6-14-2 (b): $file reads README.md and is in _site-tests"
    else
        check true "$([[ "$file" == */tests/it/"$module".rs ]] && grep -q " $module\$" <<< "$CI_SPEC_TESTS" &&
            echo true || echo false)" "AC-M6-14-2 (a): $file reads root docs and is in CI_SPEC_TESTS"
    fi
done < <(cd "$root" && git grep -lE '"(README|ACCESSIBILITY|CONTRIBUTING|AGENTS)\.md"' -- '*/tests/it/*.rs')
while IFS= read -r file; do
    module="$(basename "$file" .rs)"
    case "$module" in
        m5_gui_smoke | clippy_lints) continue ;;
    esac
    check true "$(grep -qF "$module" <<< "$site_tests_block" && echo true || echo false)" \
        "AC-M6-14-2 (b): $file reads site/ and is in _site-tests"
done < <(cd "$root" && git grep -lE '"site/' -- '*/tests/it/*.rs')

# AC-M6-14-2 (c): translations, code, verify/release workflows, or anything else runs everything.
full_lists=(
    "po/de/kestic.po"
    "core/src/lib.rs"
    "README.md
core/src/lib.rs"
    "docs/spec/glossary.md
po/de/kestic.po"
    ".github/workflows/verify.yml"
    ".github/workflows/ci-image.yml"
    ".github/workflows/release.yml"
    ".github/scripts/ci-scope.sh"
    ".github/actions/kestic-setup/action.yml"
    ".github/PULL_REQUEST_TEMPLATE_evil.sh"
    "LICENSES/GPL-3.0-or-later.txt"
    "justfile"
    "Cargo.lock"
    "gui/src/window/Main.qml"
    "packaging/net.daester.Kestic.desktop"
    "core/src/notes.md"
    "packaging/README.md"
    "docs.rs"
    "site"
    ""
)
for files in "${full_lists[@]}"; do
    check full "$(scope_of "$files")" "AC-M6-14-2 (c): scope of '${files//$'\n'/, }'"
done
check full "$(printf 'docs/a.md\ncore/src/lib.rs' | ci_scope pull_request)" \
    "AC-M6-14-2 (c): no trailing newline"
for job in clippy build release test deb-check; do
    check true "$(output_of full "$job")" "AC-M6-14-2 (c): $job runs in a full run"
done
check false "$(output_of full spec-tests)" "AC-M6-14-2 (c): the unit tests cover the spec tests"
check false "$(output_of full site)" "AC-M6-14-2 (c): release/test cover the site tests"

# AC-M6-14-2 (c): a file moved out of the code into docs/ still counts as a code change.
# The temporary repository uses neither the user's nor the system's git configuration.
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
repo="$tmp/repo"
mkdir -p "$repo" "$tmp/home"
in_repo() {
    (cd "$repo" && unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE && \
        HOME="$tmp/home" XDG_CONFIG_HOME="$tmp/home/.config" GIT_CONFIG_GLOBAL=/dev/null \
        GIT_CONFIG_NOSYSTEM=1 GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid \
        GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid "$@")
}
in_repo git init -q
in_repo git commit -q --allow-empty -m base
mkdir -p "$repo/core/src"
printf 'pub fn a() {}\n' > "$repo/core/src/a.rs"
in_repo git add core/src/a.rs
in_repo git commit -q -m code
base="$(in_repo git rev-parse HEAD)"
mkdir -p "$repo/docs"
in_repo git mv core/src/a.rs docs/a.md
in_repo git commit -q -m move
check full "$(in_repo changed_files "$base" HEAD | ci_scope pull_request)" \
    "AC-M6-14-2 (c): code renamed into docs/"
check "scope=full" "$(in_repo ci_scope_main outputs pull_request "$base" HEAD 2> /dev/null |
    head -n 1)" "AC-M6-14-2 (c): outputs of the rename"

# AC-M6-14-1 (a), AC-M6-14-2 (a): names outside ASCII keep their scope.
mkdir -p "$repo/docs/spec"
printf 'x\n' > "$repo/docs/spec/übersicht.md"
printf 'x\n' > "$repo/docs/änderungen.md"
in_repo git add docs
in_repo git commit -q -m umlauts
check spec "$(in_repo changed_files HEAD^ HEAD | ci_scope pull_request)" \
    "AC-M6-14-2 (a): docs/spec file with an umlaut"
check docs "$(in_repo changed_files HEAD^ HEAD | grep -v '^docs/spec/' | ci_scope pull_request)" \
    "AC-M6-14-1 (a): docs file with an umlaut"

# AC-M6-14-3 (a), (b): pushes and other events run everything, whatever changed.
for event in push workflow_dispatch workflow_run schedule; do
    check full "$(scope_of "README.md" "$event")" "AC-M6-14-3 (a): scope of $event with README.md"
    check full "$(scope_of "docs/spec/verhalten/index.md" "$event")" "AC-M6-14-3 (a): scope of $event with docs/spec"
done
check "scope=full" "$(ci_scope_main outputs push 2> /dev/null | head -n 1)" \
    "AC-M6-14-3 (a): outputs of a push compare no files"
for job in test release; do
    check true "$(output_of "$(scope_of "README.md" push)" "$job")" \
        "AC-M6-14-3 (b): $job (screenshots, .deb) runs on a push"
done

# AC-M6-14-4 (a): success, and skipped for switched-off jobs, count as success.
check pass "$(verdict_of full "$(results_for full)")" "AC-M6-14-4 (a): all succeeded"
check pass "$(verdict_of docs "$(results_with docs clippy success)")" \
    "AC-M6-14-4 (a): a switched-off job that ran anyway"

# AC-M6-14-4 (b): failure or cancelled fail, so does a needed job that was skipped or is missing.
for scope in full spec site spec-site docs; do
    for job in ci-image scope checks clippy test deb-check spec-tests site; do
        check fail "$(verdict_of "$scope" "$(results_with "$scope" "$job" failure)")" \
            "AC-M6-14-4 (b): $job failed in scope $scope"
        check fail "$(verdict_of "$scope" "$(results_with "$scope" "$job" cancelled)")" \
            "AC-M6-14-4 (b): $job cancelled in scope $scope"
    done
    check fail "$(verdict_of "$scope" "$(results_with "$scope" checks skipped)")" \
        "AC-M6-14-4 (b): checks skipped in scope $scope"
    check fail "$(verdict_of "$scope" "$(results_for "$scope" | grep -v '^checks ')")" \
        "AC-M6-14-4 (b): checks missing in scope $scope"
done
check fail "$(verdict_of full "$(results_with full build skipped)")" "AC-M6-14-4 (b): build skipped in a full run"
check fail "$(verdict_of full "$(results_for full | grep -v '^test ')")" "AC-M6-14-4 (b): test missing in a full run"
check fail "$(verdict_of "" "$(results_for full)")" "AC-M6-14-4 (b): no scope (the scope job failed)"
check fail "$(verdict_of docs "$(results_for docs)
new-job skipped")" "AC-M6-14-4 (b): an unknown job counts as needed"

# AC-M6-14-4 (c): verify.yml filters no paths on its triggers, gates each job by the scope and lets
# `verify` decide with ci-scope.sh.
verify_yml="$root/.github/workflows/verify.yml"
triggers="$(sed -n '/^on:/,/^[a-z]/p' "$verify_yml")"
check false "$(grep -qE '^\s*(paths|paths-ignore):' <<< "$triggers" && echo true || echo false)" \
    "AC-M6-14-4 (c): no paths filter on the triggers of verify.yml"
check false "$(grep -qE '^\s*paths-ignore:' "$verify_yml" && echo true || echo false)" \
    "AC-M6-14-4 (c): no paths-ignore in verify.yml"
for job in $CI_GATED_JOBS; do
    block="$(sed -n "/^  $job:/,/^  [a-z]/p" "$verify_yml")"
    check true "$(grep -qF "if: needs.scope.outputs.$job == 'true'" <<< "$block" && echo true || echo false)" \
        "AC-M6-14-4 (c): job $job runs only when its scope needs it"
done
for job in $CI_ALWAYS_JOBS; do
    block="$(sed -n "/^  $job:/,/^  [a-z]/p" "$verify_yml")"
    check false "$(grep -qF 'needs.scope.outputs' <<< "$block" && echo true || echo false)" \
        "AC-M6-14-4 (c): job $job does not depend on the scope"
done
verify_job="$(awk '/^  verify:$/{in_job=1; print; next} in_job && /^(  [a-z][a-z-]*:|[^ #])/{exit} in_job{print}' "$verify_yml")"
verify_needs="$(sed -n 's/^    needs: \[\(.*\)\]$/\1/p' <<< "$verify_job" | tr -d ' ' | tr ',' '\n' | sort)"
check "$(printf '%s\n' $CI_ALWAYS_JOBS $CI_GATED_JOBS | sort)" "$verify_needs" \
    "AC-M6-14-4 (c): verify needs every job"
check true "$(grep -qx '    if: always()' <<< "$verify_job" && echo true || echo false)" \
    "AC-M6-14-4 (b): verify reports even when a job failed or was skipped"
check true "$(grep -qF '.github/scripts/ci-scope.sh verdict "$SCOPE"' <<< "$verify_job" && echo true || echo false)" \
    "AC-M6-14-4 (c): verify decides with ci-scope.sh"
check true "$(grep -qF 'ci-scope.sh outputs "$EVENT_NAME"' "$verify_yml" && echo true || echo false)" \
    "AC-M6-14-4 (c): the scope job runs ci-scope.sh"
check true "$(grep -qF '.github/scripts/ci-just.sh _spec-tests' "$verify_yml" && echo true || echo false)" \
    "AC-M6-14-2 (a): the spec-tests job runs _spec-tests"
check true "$(grep -qF '.github/scripts/ci-just.sh _site-tests' "$verify_yml" && echo true || echo false)" \
    "AC-M6-14-2 (b): the site job runs _site-tests"
checks_block="$(sed -n '/^  checks:/,/^  [a-z]/p' "$verify_yml")"
check true "$(grep -qF '.github/scripts/ci-just.sh _static-checks' <<< "$checks_block" && echo true || echo false)" \
    "AC-M6-14-1 (b): the checks job runs _static-checks"
site_tests_recipe="$(sed -n '/^_site-tests:/,/^$/p' "$root/justfile")"
check true "$(grep -qF 'KESTIC_SCREENSHOTS_ALLOW_MISSING=true just site' <<< "$site_tests_recipe" && echo true || echo false)" \
    "AC-M6-14-2 (b): _site-tests runs online site build"
check true "$(grep -qx '    just site-offline' <<< "$site_tests_recipe" && echo true || echo false)" \
    "AC-M6-14-2 (b): _site-tests runs offline site build"
for mod in spec_docs_and_dbus pdeathsig_isolation spec_verhalten_sync deb_packaging::apt_keyrings_and_scripts::ac_m7_276_6_ deb_packaging::docs_html::; do
    check true "$(grep -qF "$mod" <<< "$site_tests_recipe" && echo true || echo false)" \
        "AC-M6-14-2 (b): _site-tests runs $mod"
done
pages_pr="$(sed -n '/^  pull_request:/,/^  [a-z]/p' "$root/.github/workflows/pages.yml")"
for branch in main next-release '"m[0-9]"' '"m[0-9][0-9]"'; do
    check true "$(grep -qF "$branch" <<< "$pages_pr" && echo true || echo false)" \
        "AC-M6-14-2 (b): pages.yml pull_request validates $branch"
done

if [ "$failures" -ne 0 ]; then
    echo "test-ci-scope.sh: $failures failure(s)" >&2
    exit 1
fi
echo "test-ci-scope.sh: all checks passed"
