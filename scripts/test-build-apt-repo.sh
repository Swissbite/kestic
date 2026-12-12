#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Fast unit/integration checks for scripts/build-apt-repo.py (AC-M7-276-3, AC-M7-276-5):
# builds a synthetic minimal .deb, runs `build` + `unpack` with a disposable GPG key,
# and verifies every malicious tarball / tamper / traversal / bomb / signature rejection case.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd -- "$here/.." && pwd)"
builder="$root/scripts/build-apt-repo.py"

tmp="$(mktemp -d /tmp/kestic-apt-test-XXXXXX)"
trap 'rm -rf "$tmp"' EXIT

# Build a minimal valid .deb containing metainfo XML
pkg="$tmp/pkg"
mkdir -p "$pkg/DEBIAN" "$pkg/usr/share/metainfo"
cat > "$pkg/DEBIAN/control" <<'EOF'
Package: kestic
Version: 0.7.0-1
Architecture: amd64
Maintainer: David Däster <david@daester.net>
Homepage: https://swissbite.github.io/kestic/
Description: Native KDE Plasma backup manager powered by restic
 Kestic makes restic backups easy.
EOF
sed 's#</component>#  <releases><release version="0.7.0" date="2026-12-09"/></releases>\n</component>#' \
    "$root/packaging/net.daester.Kestic.metainfo.xml" \
    > "$pkg/usr/share/metainfo/net.daester.Kestic.metainfo.xml"
deb="$tmp/kestic_0.7.0-1_amd64.deb"
dpkg-deb --build --root-owner-group "$pkg" "$deb" >/dev/null

# Disposable Ed25519 signing key with special-character passphrase
gnupg="$tmp/gnupg"
mkdir -p "$gnupg"
chmod 700 "$gnupg"
pass='p@ss "quoted" & $1!'
gpg --homedir "$gnupg" --batch --pinentry-mode loopback --gen-key <<EOF >/dev/null 2>&1
Key-Type: eddsa
Key-Curve: ed25519
Key-Usage: sign
Name-Real: Kestic Test Key
Name-Email: test@example.invalid
Expire-Date: 0
Passphrase: $pass
%commit
EOF
printf '%s' "$pass" | gpg --homedir "$gnupg" --batch --yes --pinentry-mode loopback --passphrase-fd 0 \
    --armor --export-secret-keys -o "$tmp/sec.asc" >/dev/null 2>&1
gpg --homedir "$gnupg" --batch --yes --armor --export -o "$tmp/pub.asc" >/dev/null 2>&1
gpg --homedir "$gnupg" --batch --yes --export -o "$tmp/pub.gpg" >/dev/null 2>&1
gpgconf --homedir "$gnupg" --kill gpg-agent >/dev/null 2>&1 || true

# Build repo + tarball via env key & passphrase
export TEST_KEY_DATA
TEST_KEY_DATA="$(cat "$tmp/sec.asc")"
export TEST_KEY_PASS="$pass"
python3 "$builder" build \
    --deb "$deb" \
    --output "$tmp/repo" \
    --svg "$root/packaging/icons/hicolor/scalable/apps/kestic.svg" \
    --screenshots-tsv "$root/packaging/screenshots.tsv" \
    --gpg-key-env TEST_KEY_DATA \
    --gpg-passphrase-env TEST_KEY_PASS \
    --tarball "$tmp/apt-repo.tar.gz"

# Run adversarial unpack tests in Python (stdlib only)
python3 - "$builder" "$tmp" "$tmp/repo" "$tmp/apt-repo.tar.gz" "$tmp/pub.asc" "$tmp/pub.gpg" <<'PY'
import gzip, io, os, pathlib, shutil, subprocess, sys, tarfile

builder, tmp_s, repo_s, good_tar_s, pub_asc_s, pub_gpg_s = sys.argv[1:7]
tmp = pathlib.Path(tmp_s)
repo = pathlib.Path(repo_s)
good_tar = pathlib.Path(good_tar_s)

def run_unpack(tar_path: pathlib.Path, dest: pathlib.Path, key: str, extra: list[str] = ()) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["python3", builder, "unpack", "--tarball", str(tar_path), "--dest", str(dest), "--verify-key", key, *extra],
        capture_output=True,
        text=True,
    )

def make_tar(path: pathlib.Path, entries: list[tuple[tarfile.TarInfo, bytes | None]]) -> pathlib.Path:
    with tarfile.open(path, "w:gz") as tf:
        for info, data in entries:
            if data is not None:
                info.size = len(data)
                tf.addfile(info, io.BytesIO(data))
            else:
                tf.addfile(info)
    return path

def clone_repo_tar(name: str, mutate) -> pathlib.Path:
    work = tmp / f"clone-{name}"
    shutil.copytree(repo, work)
    mutate(work)
    out = tmp / f"{name}.tar.gz"
    with tarfile.open(out, "w:gz") as tf:
        for p in sorted(work.rglob("*")):
            rel = p.relative_to(work).as_posix()
            tf.add(p, arcname=rel, recursive=False)
    return out

# 1. Valid unpack with both .asc and .gpg keys
for tag, key in (("asc", pub_asc_s), ("gpg", pub_gpg_s)):
    dest = tmp / f"ok-{tag}"
    res = run_unpack(good_tar, dest, key)
    assert res.returncode == 0, f"valid unpack ({tag}) failed: {res.stderr}"
    assert (dest / "dists/stable/InRelease").is_file()

# Prepare pre-existing destination with sentinel that must survive every failure
preserved = tmp / "preserved"
preserved.mkdir()
sentinel = preserved / "keep.txt"
sentinel.write_text("still-here\n", encoding="utf-8")

def assert_rejected(label: str, tar_path: pathlib.Path, extra: list[str] = ()) -> None:
    res = run_unpack(tar_path, preserved, pub_gpg_s, extra)
    assert res.returncode != 0, f"{label} was unexpectedly accepted"
    assert sentinel.read_text(encoding="utf-8") == "still-here\n", f"{label} damaged preserved dest"

# 2. Malicious tar member paths & types
def reg(name: str, data: bytes = b"x", mode: int = 0o644) -> tuple[tarfile.TarInfo, bytes]:
    ti = tarfile.TarInfo(name=name)
    ti.mode = mode
    return ti, data

sym = tarfile.TarInfo(name="dists/link")
sym.type = tarfile.SYMTYPE
sym.linkname = "/etc/passwd"

hard = tarfile.TarInfo(name="dists/hard")
hard.type = tarfile.LNKTYPE
hard.linkname = "dists/stable/Release"

fifo = tarfile.TarInfo(name="dists/pipe")
fifo.type = tarfile.FIFOTYPE

for label, entries in [
    ("dotdot-root", [reg("../escape.txt")]),
    ("dotdot-mid", [reg("a/../../escape.txt")]),
    ("abs-path", [reg("/tmp/abs-escape.txt")]),
    ("backslash", [reg("dists\\evil.txt")]),
    ("symlink", [(sym, None)]),
    ("hardlink", [(hard, None)]),
    ("fifo", [(fifo, None)]),
    ("duplicate", [reg("dists/a"), reg("dists/a")]),
    ("setuid", [reg("dists/suid", mode=0o4755)]),
]:
    assert_rejected(label, make_tar(tmp / f"bad-{label}.tar.gz", entries))

# 3. Decompressed size bomb guard (--max-bytes 1024)
assert_rejected("size-bomb", make_tar(tmp / "bomb.tar.gz", [reg("dists/big", b"A" * 4096)]), ["--max-bytes", "1024"])

# 4. Semantic & cryptographic integrity attacks on cloned signed repos
assert_rejected(
    "inrelease-vs-release-mismatch",
    clone_repo_tar("mismatch", lambda w: (w / "dists/stable/Release").write_bytes((w / "dists/stable/Release").read_bytes() + b"\n")),
)
assert_rejected(
    "unsigned-trailing-text",
    clone_repo_tar("trailing", lambda w: (w / "dists/stable/InRelease").write_bytes((w / "dists/stable/InRelease").read_bytes() + b"extra unsigned\n")),
)
assert_rejected(
    "unsigned-prefix-text",
    clone_repo_tar("prefix", lambda w: (w / "dists/stable/InRelease").write_bytes(b"prefix\n" + (w / "dists/stable/InRelease").read_bytes())),
)
assert_rejected(
    "tampered-packages-gz",
    clone_repo_tar("bad-pkg-gz", lambda w: (w / "dists/stable/main/binary-amd64/Packages.gz").write_bytes(gzip.compress(b"tampered"))),
)
assert_rejected(
    "missing-deb",
    clone_repo_tar("no-deb", lambda w: shutil.rmtree(w / "pool")),
)
assert_rejected(
    "tampered-keyring",
    clone_repo_tar("bad-keyring", lambda w: (w / "kestic-archive-keyring.gpg").write_bytes(b"\x99\x01rogue-key")),
)
assert_rejected(
    "unlisted-extra-file",
    clone_repo_tar("extra-file", lambda w: (w / "evil.txt").write_text("rogue\n", encoding="utf-8")),
)
assert_rejected(
    "unlisted-extra-deb",
    clone_repo_tar("extra-deb", lambda w: (w / "pool/main/k/kestic/evil.deb").write_bytes(b"evil")),
)

# 5. Valid tarball without explicit DIRTYPE entries under umask 077 still yields 0755 dirs
files_only = tmp / "files-only.tar.gz"
with tarfile.open(files_only, "w:gz") as tf:
    for p in sorted(repo.rglob("*")):
        if p.is_file():
            tf.add(p, arcname=p.relative_to(repo).as_posix(), recursive=False)
old_umask = os.umask(0o077)
try:
    dest_umask = tmp / "ok-umask"
    res = run_unpack(files_only, dest_umask, pub_gpg_s)
    assert res.returncode == 0, f"files-only unpack under umask 077 failed: {res.stderr}"
    assert (dest_umask / "dists/stable").stat().st_mode & 0o777 == 0o755
finally:
    os.umask(old_umask)

print("test-build-apt-repo: all checks passed")
PY
