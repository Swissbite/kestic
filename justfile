# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

set fallback := false

# One id per `just` invocation: test fixtures (template repositories with generated passwords)
# live in target/kestic-test-fixtures/<id> and are removed after the run.
fixture_run := uuid()
fixtures_dir := absolute_path(env_var_or_default("CARGO_TARGET_DIR", "target")) / "kestic-test-fixtures"

# List available recipes
default:
    @just --list

# The CI runs the same recipes in parallel jobs (.github/workflows/verify.yml). Locally, steps
# that do not depend on each other run at the same time (scripts/verify-parallel.sh); each step's
# output is printed as one block once it ends, and the first failing step stops the run.
# Full suite pass (fmt, file sizes, deny, reuse, clippy, deb build, smoke, nextest)
verify:
    scripts/verify-parallel.sh \
        _static-checks \
        _clippy \
        deb \
        _build-test-harness \
        _smoke-run:_build-test-harness \
        _nextest:_build-test-harness,deb

# Checks that build nothing: formatting, file sizes, the clazy and clang-tidy scripts, licenses
# and advisories, REUSE, hidden Unicode characters in tracked files, the merge rule, the watcher,
# the GitHub token and the GitHub text rules of the agent container, the Leitstand watch loop, the
# release version arithmetic, the release asset names, screenshots and flags, the job selection of
# the Verify workflow and the screenshot source of the Pages site
_static-checks:
    cargo fmt --all -- --check
    just _check-file-sizes
    scripts/test-check-file-sizes.sh
    scripts/check-qml-tokens.sh
    scripts/test-check-qml-tokens.sh
    scripts/test-po-sync.sh
    scripts/check-guardrails.sh
    scripts/test-check-guardrails.sh
    scripts/test-smoke-gallery.sh
    scripts/test-verify-parallel.sh
    scripts/test-review-dossier.sh
    scripts/test-clazy.sh
    scripts/test-clang-tidy.sh
    scripts/test-build-apt-repo.sh
    cargo deny --all-features check
    reuse lint
    .github/scripts/check-hidden-unicode.sh
    .github/scripts/test-check-hidden-unicode.sh
    .github/scripts/check-workflow-shells.sh
    .github/scripts/test-check-workflow-shells.sh
    .devcontainer/test-gh-wrapper.sh
    .devcontainer/test-kestic-agent-watch.sh
    .devcontainer/test-kestic-agent-token.sh
    .devcontainer/test-kestic-agent-backends.sh
    .devcontainer/test-github-thread.sh
    .agents/skills/leitstand/test-watch.sh .devcontainer/github-trust.jq
    .github/scripts/test-release-version.sh
    .github/scripts/test-release-assets.sh
    .github/scripts/test-release-screenshots.sh
    .github/scripts/test-release-flags.sh
    .github/scripts/test-ci-scope.sh
    .github/scripts/test-codeql-scope.sh
    .github/scripts/test-pages-screenshots.sh

# clippy without and with the test harness, then clazy over the C++ code of gui/src/ and
# clang-tidy over qt_bridge.cpp with the compile commands of the test-harness build
# (scripts/clazy.sh, scripts/clang-tidy.sh)
_clippy:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo clippy -p kestic-gui --all-targets -- -D warnings
    messages="$(mktemp)"
    trap 'rm -f "$messages"' EXIT
    {
        cargo clippy --workspace --all-targets --features kestic-gui/test-harness --message-format=json-render-diagnostics -- -D warnings
    } > "$messages"
    scripts/clazy.sh - < "$messages"
    scripts/clang-tidy.sh - < "$messages"

_check-file-sizes:
    scripts/check-file-sizes.sh

# Format all Rust code in the workspace
fmt:
    cargo fmt --all

# Refresh the gettext translation template po/kestic.pot from all translatable sources
pot:
    scripts/extract-pot.sh . po/kestic.pot

# Refresh po/kestic.pot and merge into po/de/kestic.po deterministically
po-sync: pot
    scripts/po-sync.sh po/de/kestic.po po/kestic.pot

# Build the Debian package (fast profile). Always build via 'just deb' (never plain 'cargo deb')
# so paths of the build machine stay out of the shipped binary: Rust panic locations (workspace,
# Cargo registry, toolchain sources) and `__FILE__` in C/C++ code are remapped to fixed prefixes,
# so the package neither leaks them nor depends on them. Flags from RUSTFLAGS are kept. The package
# version comes from the Git tags or KESTIC_VERSION, the same one the binary shows
# (build-stamp/src/version.rs), with Debian revision 1. The AppStream metainfo gets the
# screenshots of packaging/screenshots.tsv as assets of that version's release and its release
# entry (build-stamp/src/screenshots.rs, metainfo.rs), then the German texts of the catalog, and
# must pass `appstreamcli validate` without warnings; cargo-deb takes it from the release profile
# directory like the binary.
deb:
    #!/usr/bin/env bash
    set -euo pipefail
    version="$(cargo run --quiet -p kestic-build-stamp)"
    workspace="$(pwd -P)"
    target="$(realpath -m "${CARGO_TARGET_DIR:-target}")"
    cargo_home="${CARGO_HOME:-$HOME/.cargo}"
    rustup_home="${RUSTUP_HOME:-$HOME/.rustup}"
    for dir in "$workspace" "$target" "$cargo_home" "$rustup_home"; do
        if [[ "$dir" =~ [[:space:]] ]]; then
            echo "ERROR: '$dir' contains whitespace; CFLAGS cannot remap it" >&2
            exit 1
        fi
    done
    read -ra rust_flags <<< "${RUSTFLAGS:-}"
    c_flags=()
    for map in "$cargo_home=/cargo" "$rustup_home=/rustup" "$workspace=/kestic" "$target=/kestic/target"; do
        rust_flags+=("--remap-path-prefix=$map")
        c_flags+=("-ffile-prefix-map=$map")
    done
    metainfo_tmp="$(mktemp -d)"
    trap 'rm -rf "$metainfo_tmp"' EXIT
    metainfo="$target/release/net.daester.Kestic.metainfo.xml"
    mkdir -p "$target/release"
    po_stage="$metainfo_tmp/po-stage"
    scripts/po-generate-variants.sh po "$po_stage"
    KESTIC_VERSION="$version" cargo run --quiet -p kestic-build-stamp -- metainfo \
        packaging/net.daester.Kestic.metainfo.xml packaging/screenshots.tsv \
        "$metainfo_tmp/net.daester.Kestic.metainfo.xml"
    msgfmt --xml -d "$po_stage" --template "$metainfo_tmp/net.daester.Kestic.metainfo.xml" \
        -o "$metainfo"
    appstreamcli validate --no-net --explain "$metainfo"
    msgfmt --desktop -d "$po_stage" --template packaging/net.daester.Kestic.desktop \
        -o "$target/release/net.daester.Kestic.desktop"
    msgfmt --desktop -d "$po_stage" --template packaging/net.daester.Kestic.daemon.desktop \
        -o "$target/release/net.daester.Kestic.daemon.desktop"
    msgfmt --desktop -d "$po_stage" --template packaging/kestic.notifyrc \
        -o "$target/release/kestic.notifyrc"
    desktop-file-validate "$target/release/net.daester.Kestic.desktop" \
        "$target/release/net.daester.Kestic.daemon.desktop"
    cargo run --quiet -p kestic-core --example manpage -- "$version" \
        | gzip -n -c > "$target/release/kestic.1.gz"
    cargo run --quiet -p kestic-core --example manpage -- "$version" de \
        | gzip -n -c > "$target/release/kestic.de.1.gz"
    rm -rf "$target/release/docs-html"
    if [ -n "${KESTIC_OFFLINE_DOCS_DIR:-}" ]; then
        mkdir -p "$target/release/docs-html"
        cp -a "$KESTIC_OFFLINE_DOCS_DIR/." "$target/release/docs-html/"
    else
        just site-offline
        cp -a site/dist-offline "$target/release/docs-html"
    fi
    gpg --batch --yes --dearmor \
        -o "$target/release/kestic-archive-keyring.gpg" \
        packaging/apt/kestic-archive-keyring.asc
    KESTIC_VERSION="$version" \
    CARGO_ENCODED_RUSTFLAGS="$(IFS=$'\x1f'; echo "${rust_flags[*]}")" \
    CFLAGS="${CFLAGS:-} ${c_flags[*]}" \
    CXXFLAGS="${CXXFLAGS:-} ${c_flags[*]}" \
        cargo deb -p kestic-gui --fast --deb-version "$version-1"

# Start the main window offscreen (QML smoke) and write a screenshot; builds only the binary
smoke:
    cargo build --bin kestic --features kestic-gui/test-harness
    just _smoke-run

# The test-harness `kestic` and every test binary in one build. Building them together gives
# them the same dependency features (dev-dependencies change them), so the tests reuse the
# binary's crates instead of compiling them, including the C++ code, a second time.
_build-test-harness:
    cargo build --workspace --bins --tests --features kestic-gui/test-harness

# Runs the test-harness `kestic` offscreen; `smoke` or `_build-test-harness` builds it first
_smoke-run:
    #!/usr/bin/env bash
    set -euo pipefail
    tmpdir=$(mktemp -d)
    trap 'rm -rf "$tmpdir"' EXIT
    mkdir -p "$tmpdir"/{home,cfg,data,cache,state,run}
    chmod 700 "$tmpdir/run"
    # Private session bus without service activation (see the fixture): the daemon
    # never lands on the user's real bus, and no portal/ksecretd leaks. The daemon is
    # started and stopped here, so no process outlives the smoke.
    HOME="$tmpdir/home" \
    XDG_CONFIG_HOME="$tmpdir/cfg" \
    XDG_DATA_HOME="$tmpdir/data" \
    XDG_CACHE_HOME="$tmpdir/cache" \
    XDG_STATE_HOME="$tmpdir/state" \
    XDG_RUNTIME_DIR="$tmpdir/run" \
    LC_ALL= \
    LANG=en_US.UTF-8 \
    LANGUAGE=en \
    KESTIC_TEST_NOW=2026-11-16T12:00:00Z \
    QT_QPA_PLATFORM=offscreen \
    dbus-run-session --config-file=test-support/fixtures/private-session-bus.xml -- bash -c '
        ./target/debug/kestic daemon --no-job-view --no-portal-inhibit --suppress-ui-spawn \
            --fake-now 2026-11-16T12:00:00Z --ready-file "$HOME/daemon.ready" &
        daemon=$!
        trap "kill $daemon 2>/dev/null; wait $daemon 2>/dev/null" EXIT
        for _ in $(seq 100); do [ -e "$HOME/daemon.ready" ] && break; sleep 0.1; done
        ./target/debug/kestic --no-autostart --smoke-m1 welcome --smoke-layout wide --smoke-lang en \
            --screenshot target/smoke-artifacts/m0-s06-main.png
    '

# Build binary and .deb package, then run workspace tests
test:
    just _build-test-harness
    just deb
    just _nextest

# Workspace tests: fixtures first (a broken restic template fails once, clearly), then all other
# tests; fixture dirs of this run and of runs older than a day are removed afterwards. Both runs
# use the same package selection and features, so the second one builds nothing new.
_nextest:
    #!/usr/bin/env bash
    set -euo pipefail
    export KESTIC_TEST_FIXTURE_RUN={{fixture_run}}
    trap 'rm -rf "{{fixtures_dir}}/{{fixture_run}}"' EXIT
    if [ -d "{{fixtures_dir}}" ]; then
        find "{{fixtures_dir}}" -mindepth 1 -maxdepth 1 -mtime +0 -exec rm -rf {} +
    fi
    cargo nextest run --workspace --features kestic-gui/test-harness -E 'package(kestic-test-support)'
    cargo nextest run --workspace --features kestic-gui/test-harness -E 'not package(kestic-test-support)'

# Only the tests that read files under docs/spec/ (CI, for pull requests that change only the
# specification; .github/scripts/ci-scope.sh lists them)
_spec-tests:
    #!/usr/bin/env bash
    set -euo pipefail
    tests="$(.github/scripts/ci-scope.sh spec-tests)"
    pkgs=()
    seen=" "
    filter=""
    while read -r package module; do
        if [[ "$seen" != *" $package "* ]]; then
            pkgs+=(-p "$package")
            seen+="$package "
        fi
        term="(package($package) & test(/^$module::/))"
        filter="${filter:+$filter | }$term"
    done <<< "$tests"
    cargo nextest run "${pkgs[@]}" --test it -E "$filter"

# Online and offline site builds plus site/handbook Rust assertions (CI, for site-only PRs)
_site-tests:
    KESTIC_SCREENSHOTS_ALLOW_MISSING=true just site
    just site-offline
    KESTIC_SITE_HTML_DIR=site/dist-offline cargo nextest run -p kestic-core --test it -E 'test(/^spec_docs_and_dbus::/) | test(/^pdeathsig_isolation::/) | test(/^spec_verhalten_sync::/) | test(/^deb_packaging::apt_keyrings_and_scripts::ac_m7_276_6_/) | test(/^deb_packaging::docs_html::/)'

# Packs the test binaries of `_build-test-harness` into a nextest archive (CI)
_nextest-archive archive:
    cargo nextest archive --workspace --features kestic-gui/test-harness --archive-file {{quote(archive)}}

# Runs the tests of a nextest archive that match `filter` (a nextest filterset), optionally only
# one `partition` of them. The archive unpacks into ./target, so it must come from a checkout at
# the same path (CI)
_nextest-from-archive archive filter partition="":
    cargo nextest run --archive-file {{quote(archive)}} --workspace-remap . --extract-to . \
        --extract-overwrite -E {{quote(filter)}} \
        {{ if partition == "" { "" } else { "--partition " + quote(partition) } }}

# Showcase site (site/). Needs pnpm; pnpm provides Node
# itself (devEngines.runtime). Screenshots come from target/smoke-artifacts/,
# so run `just verify` (or the GUI smoke tests) first.

_site-install:
    pnpm --dir site install --frozen-lockfile

# Check and build the showcase site into site/dist/
site: _site-install
    pnpm --dir site build

# Build only the self-contained offline handbook into site/dist-offline/
site-offline: _site-install
    pnpm --dir site build:offline

# Run the showcase site dev server
site-dev: _site-install
    pnpm --dir site dev

# Serve the built showcase site (after `just site`)
site-preview:
    pnpm --dir site preview

# Generate the static HTML screenshot gallery (and optional advisory diff against `baseline`)
gallery baseline="":
    python3 scripts/smoke-gallery.py target/smoke-artifacts {{ if baseline == "" { "" } else { "--baseline " + quote(baseline) } }}

# Generate the mechanical review dossier for `<base>...HEAD`
review-dossier base="origin/next-release":
    scripts/review-dossier.sh {{quote(base)}}
