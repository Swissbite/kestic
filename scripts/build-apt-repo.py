#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: GPL-3.0-or-later

"""Build and safely unpack the signed Kestic suite-structured APT repository.

Subcommands:
  build   Create pool/, dists/stable/main/{binary-amd64,dep11}/, Release,
          InRelease, Release.gpg, kestic-archive-keyring.gpg, and optional
          apt-repo.tar.gz from a .deb, AppStream metainfo, kestic.svg, and
          GPG signing key.
  unpack  Safely verify (optional SHA256SUMS, gpgv InRelease + Release.gpg,
          Release hashes, Packages .deb hashes) and atomically extract an
          apt-repo.tar.gz into a destination directory. Python stdlib + gpgv only.
"""

from __future__ import annotations

import argparse
import base64
import copy
import ctypes
import email.utils
import gzip
import hashlib
import io
import os
import pathlib
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import xml.etree.ElementTree as ET

XML_NS = "http://www.w3.org/XML/1998/namespace"
REPO_ORIGIN = "kestic-stable"
MAX_TAR_MEMBERS = 256
MAX_TAR_BYTES = 256 * 1024 * 1024
COPY_CHUNK_SIZE = 64 * 1024
REQUIRED_RELEASE_FILES = (
    "main/binary-amd64/Packages",
    "main/binary-amd64/Packages.gz",
    "main/dep11/Components-amd64.yml",
    "main/dep11/Components-amd64.yml.gz",
    "main/dep11/icons-64x64.tar",
    "main/dep11/icons-64x64.tar.gz",
    "main/dep11/icons-128x128.tar",
    "main/dep11/icons-128x128.tar.gz",
)


class RepoError(RuntimeError):
    """Raised when building, verifying, or unpacking the APT repository fails."""


class _RsvgRectangle(ctypes.Structure):
    _fields_ = [
        ("x", ctypes.c_double),
        ("y", ctypes.c_double),
        ("width", ctypes.c_double),
        ("height", ctypes.c_double),
    ]


def render_svg_png(svg_path: pathlib.Path, size: int, out_png: pathlib.Path) -> None:
    """Render an SVG file scaled to `size x size` ARGB32 PNG via system librsvg + libcairo."""
    librsvg = ctypes.CDLL("librsvg-2.so.2")
    libcairo = ctypes.CDLL("libcairo.so.2")
    libgobject = ctypes.CDLL("libgobject-2.0.so.0")

    librsvg.rsvg_handle_new_from_file.argtypes = [ctypes.c_char_p, ctypes.POINTER(ctypes.c_void_p)]
    librsvg.rsvg_handle_new_from_file.restype = ctypes.c_void_p
    librsvg.rsvg_handle_render_document.argtypes = [
        ctypes.c_void_p,
        ctypes.c_void_p,
        ctypes.POINTER(_RsvgRectangle),
        ctypes.POINTER(ctypes.c_void_p),
    ]
    librsvg.rsvg_handle_render_document.restype = ctypes.c_int

    libcairo.cairo_image_surface_create.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_int]
    libcairo.cairo_image_surface_create.restype = ctypes.c_void_p
    libcairo.cairo_create.argtypes = [ctypes.c_void_p]
    libcairo.cairo_create.restype = ctypes.c_void_p
    libcairo.cairo_surface_write_to_png.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
    libcairo.cairo_surface_write_to_png.restype = ctypes.c_int
    libcairo.cairo_destroy.argtypes = [ctypes.c_void_p]
    libcairo.cairo_surface_destroy.argtypes = [ctypes.c_void_p]
    libgobject.g_object_unref.argtypes = [ctypes.c_void_p]

    err = ctypes.c_void_p()
    handle = librsvg.rsvg_handle_new_from_file(os.fsencode(svg_path), ctypes.byref(err))
    if not handle:
        raise RepoError(f"librsvg failed to load {svg_path}")

    surface = libcairo.cairo_image_surface_create(0, size, size)  # CAIRO_FORMAT_ARGB32 = 0
    cr = libcairo.cairo_create(surface)
    try:
        viewport = _RsvgRectangle(0.0, 0.0, float(size), float(size))
        ok = librsvg.rsvg_handle_render_document(handle, cr, ctypes.byref(viewport), ctypes.byref(err))
        if not ok:
            raise RepoError(f"librsvg failed to render {svg_path} at {size}x{size}")
        status = libcairo.cairo_surface_write_to_png(surface, os.fsencode(out_png))
        if status != 0:
            raise RepoError(f"libcairo failed to write {out_png} (status {status})")
    finally:
        libcairo.cairo_destroy(cr)
        libcairo.cairo_surface_destroy(surface)
        libgobject.g_object_unref(handle)

    data = out_png.read_bytes()
    if len(data) < 24 or not data.startswith(b"\x89PNG\r\n\x1a\n"):
        raise RepoError(f"rendered PNG is invalid: {out_png}")
    w, h = struct.unpack(">II", data[16:24])
    if (w, h) != (size, size):
        raise RepoError(f"rendered PNG dimensions {w}x{h} != {size}x{size}")


def write_deterministic_gzip(data: bytes, dest: pathlib.Path) -> None:
    """Write gzip bytes with fixed mtime=0 and no embedded filename."""
    buf = io.BytesIO()
    with gzip.GzipFile(filename="", mode="wb", fileobj=buf, mtime=0) as gz:
        gz.write(data)
    dest.write_bytes(buf.getvalue())


def write_icon_tarball(png_path: pathlib.Path, tar_path: pathlib.Path, tar_gz_path: pathlib.Path) -> None:
    """Pack a single `kestic_kestic.png` entry into deterministic DEP-11 `.tar` and `.tar.gz`."""
    png_bytes = png_path.read_bytes()
    tar_buf = io.BytesIO()
    with tarfile.open(fileobj=tar_buf, mode="w", format=tarfile.GNU_FORMAT) as tf:
        info = tarfile.TarInfo(name="kestic_kestic.png")
        info.size = len(png_bytes)
        info.mode = 0o644
        info.uid = 0
        info.gid = 0
        info.uname = "root"
        info.gname = "root"
        info.mtime = 0
        tf.addfile(info, io.BytesIO(png_bytes))
    tar_bytes = tar_buf.getvalue()
    tar_path.write_bytes(tar_bytes)
    write_deterministic_gzip(tar_bytes, tar_gz_path)


def extract_metainfo_from_deb(deb_path: pathlib.Path) -> str:
    """Extract `/usr/share/metainfo/net.daester.Kestic.metainfo.xml` from a `.deb`."""
    proc = subprocess.run(
        ["dpkg-deb", "--fsys-tarfile", str(deb_path)],
        capture_output=True,
        check=False,
    )
    if proc.returncode != 0:
        raise RepoError(f"dpkg-deb --fsys-tarfile failed: {proc.stderr.decode('utf-8', 'replace')}")
    with tarfile.open(fileobj=io.BytesIO(proc.stdout), mode="r:*") as tf:
        for member in tf.getmembers():
            norm = member.name.lstrip("./")
            if norm == "usr/share/metainfo/net.daester.Kestic.metainfo.xml":
                extracted = tf.extractfile(member)
                if extracted is None:
                    break
                return extracted.read().decode("utf-8")
    raise RepoError(f"AppStream metainfo XML not found in {deb_path}")


def read_deb_field(deb_path: pathlib.Path, field: str) -> str:
    proc = subprocess.run(
        ["dpkg-deb", "--field", str(deb_path), field],
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        raise RepoError(f"dpkg-deb --field {field} failed: {proc.stderr}")
    return proc.stdout.strip()


def markdown_to_paragraphs(md_text: str) -> list[str]:
    """Convert release-highlights Markdown (with optional YAML frontmatter) to plain paragraphs."""
    text = md_text.replace("\r\n", "\n")
    if text.startswith("---\n"):
        end = text.find("\n---\n", 4)
        if end != -1:
            text = text[end + 5 :]
    paragraphs: list[str] = []
    for block in re.split(r"\n\s*\n", text.strip()):
        lines = [line.strip() for line in block.splitlines() if line.strip()]
        if not lines:
            continue
        joined = " ".join(re.sub(r"^(?:#+\s+|[-*]\s+)", "", ln) for ln in lines)
        joined = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", joined)
        joined = re.sub(r"\*\*([^*]+)\*\*", r"\1", joined)
        joined = re.sub(r"__([^_]+)__", r"\1", joined)
        joined = re.sub(r"`([^`]+)`", r"\1", joined)
        joined = re.sub(r"\s+", " ", joined).strip()
        if joined:
            paragraphs.append(joined)
    return paragraphs


def parse_screenshots_tsv(tsv_path: pathlib.Path) -> list[tuple[str, str]]:
    """Parse `packaging/screenshots.tsv` into `(asset_name, caption)` pairs."""
    shots: list[tuple[str, str]] = []
    for raw in tsv_path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        parts = raw.rstrip("\r\n").split("\t")
        if len(parts) != 3:
            raise RepoError(f"malformed screenshots.tsv line: {raw!r}")
        shots.append((parts[0], parts[2]))
    return shots


def normalize_description_for_catalog(component: ET.Element) -> None:
    """Convert MetaInfo `<description>` (per-child xml:lang) into Catalog `<description>` blocks."""
    xml_lang = f"{{{XML_NS}}}lang"
    orig_descs = component.findall("description")
    if len(orig_descs) != 1 or orig_descs[0].get(xml_lang) is not None:
        return
    orig = orig_descs[0]

    langs: list[str | None] = [None]
    for child in orig:
        lang = child.get(xml_lang)
        if lang is not None and lang not in langs:
            langs.append(lang)
        if child.tag in ("ul", "ol"):
            for item in child:
                item_lang = item.get(xml_lang)
                if item_lang is not None and item_lang not in langs:
                    langs.append(item_lang)

    if len(langs) == 1:
        return

    idx = list(component).index(orig)
    component.remove(orig)

    inserted = 0
    for lang in langs:
        desc_attrs = {xml_lang: lang} if lang is not None else {}
        desc_el = ET.Element("description", desc_attrs)
        for child in orig:
            if child.tag in ("ul", "ol"):
                list_el = ET.Element(child.tag)
                for item in child:
                    if item.get(xml_lang) == lang:
                        item_copy = copy.deepcopy(item)
                        item_copy.attrib.pop(xml_lang, None)
                        list_el.append(item_copy)
                if len(list_el) > 0:
                    desc_el.append(list_el)
            elif child.get(xml_lang) == lang:
                child_copy = copy.deepcopy(child)
                child_copy.attrib.pop(xml_lang, None)
                desc_el.append(child_copy)
        if len(desc_el) > 0:
            component.insert(idx + inserted, desc_el)
            inserted += 1


def build_dep11(
    deb_path: pathlib.Path,
    metainfo_path: pathlib.Path | None,
    svg_path: pathlib.Path,
    dep11_dir: pathlib.Path,
    release_notes_path: pathlib.Path | None,
    screenshots_tsv: pathlib.Path | None,
    work_dir: pathlib.Path,
) -> None:
    """Generate DEP-11 Components-amd64.yml.gz and icons-{64x64,128x128}.tar.gz."""
    dep11_dir.mkdir(parents=True, exist_ok=True)
    for size in (64, 128):
        png = work_dir / f"icon-{size}.png"
        render_svg_png(svg_path, size, png)
        write_icon_tarball(
            png,
            dep11_dir / f"icons-{size}x{size}.tar",
            dep11_dir / f"icons-{size}x{size}.tar.gz",
        )

    xml_text = (
        metainfo_path.read_text(encoding="utf-8")
        if metainfo_path is not None
        else extract_metainfo_from_deb(deb_path)
    )
    component = ET.fromstring(xml_text)
    if component.tag != "component":
        raise RepoError(f"expected <component> root, got <{component.tag}>")

    normalize_description_for_catalog(component)

    pkg_name = read_deb_field(deb_path, "Package") or "kestic"
    if component.find("pkgname") is None:
        pkg_el = ET.Element("pkgname")
        pkg_el.text = pkg_name
        component.insert(1, pkg_el)

    existing_cached = {
        (el.get("width"), el.get("height"))
        for el in component.findall("icon")
        if el.get("type") == "cached"
    }
    for size in ("64", "128"):
        if (size, size) not in existing_cached:
            icon_el = ET.SubElement(
                component, "icon", {"type": "cached", "width": size, "height": size}
            )
            icon_el.text = "kestic_kestic.png"

    if component.find("screenshots") is None and screenshots_tsv is not None:
        deb_ver = read_deb_field(deb_path, "Version").removesuffix("-1")
        tag = f"v{deb_ver.replace('~', '-')}"
        shots_el = ET.SubElement(component, "screenshots")
        for idx, (asset_name, caption) in enumerate(parse_screenshots_tsv(screenshots_tsv)):
            shot_attrs = {"type": "default"} if idx == 0 else {}
            shot_el = ET.SubElement(shots_el, "screenshot", shot_attrs)
            cap_el = ET.SubElement(shot_el, "caption")
            cap_el.text = caption
            img_el = ET.SubElement(shot_el, "image", {"type": "source"})
            img_el.text = f"https://github.com/Swissbite/kestic/releases/download/{tag}/{asset_name}"

    for img in component.findall(".//screenshots/screenshot/image"):
        if not img.get("type"):
            img.set("type", "source")

    if release_notes_path is not None:
        paragraphs = markdown_to_paragraphs(release_notes_path.read_text(encoding="utf-8"))
        if paragraphs:
            releases_el = component.find("releases")
            if releases_el is None:
                releases_el = ET.SubElement(component, "releases")
            rel_el = releases_el.find("release")
            if rel_el is None:
                deb_ver = read_deb_field(deb_path, "Version").removesuffix("-1")
                rel_el = ET.SubElement(releases_el, "release", {"version": deb_ver, "date": "2026-01-01"})
            desc_el = rel_el.find("description")
            if desc_el is not None:
                rel_el.remove(desc_el)
            desc_el = ET.SubElement(rel_el, "description")
            for para in paragraphs:
                p_el = ET.SubElement(desc_el, "p")
                p_el.text = para

    catalog = ET.Element("components", {"version": "1.0", "origin": REPO_ORIGIN})
    catalog.append(component)
    catalog_xml = work_dir / "catalog.xml"
    ET.ElementTree(catalog).write(catalog_xml, encoding="utf-8", xml_declaration=True)

    dep11_yml = work_dir / "Components-amd64.yml"
    conv_yml = subprocess.run(
        ["appstreamcli", "convert", "--format", "yaml", str(catalog_xml), str(dep11_yml)],
        capture_output=True,
        text=True,
        check=False,
    )
    if conv_yml.returncode != 0:
        raise RepoError(f"appstreamcli convert (yaml) failed:\n{conv_yml.stdout}{conv_yml.stderr}")

    roundtrip_xml = work_dir / "roundtrip.xml"
    conv_xml = subprocess.run(
        ["appstreamcli", "convert", "--format", "xml", str(dep11_yml), str(roundtrip_xml)],
        capture_output=True,
        text=True,
        check=False,
    )
    if conv_xml.returncode != 0:
        raise RepoError(f"appstreamcli convert (xml) failed:\n{conv_xml.stdout}{conv_xml.stderr}")

    val = subprocess.run(
        ["appstreamcli", "validate", "--no-net", "--no-color", str(roundtrip_xml)],
        capture_output=True,
        text=True,
        check=False,
    )
    report = val.stdout + val.stderr
    bad = [ln for ln in report.splitlines() if ln.startswith(("E:", "W:"))]
    if val.returncode != 0 or bad:
        raise RepoError(f"appstreamcli validate failed:\n{report}")

    yml_bytes = dep11_yml.read_bytes()
    (dep11_dir / "Components-amd64.yml").write_bytes(yml_bytes)
    write_deterministic_gzip(yml_bytes, dep11_dir / "Components-amd64.yml.gz")


def write_release_file(dists_stable: pathlib.Path, suite: str, component: str) -> pathlib.Path:
    """Write `dists/<suite>/Release` with English RFC-2822 UTC Date and SHA256/SHA512 hashes."""
    date_str = email.utils.formatdate(usegmt=True)
    # Normalize `GMT` to `UTC` (both are valid RFC-2822 UTC; Debian Release conventionally uses UTC)
    if date_str.endswith(" GMT"):
        date_str = date_str[:-4] + " UTC"

    sha256_lines: list[str] = []
    sha512_lines: list[str] = []
    for rel in sorted(REQUIRED_RELEASE_FILES):
        file_path = dists_stable / rel
        if not file_path.is_file():
            raise RepoError(f"missing index file for Release: {file_path}")
        data = file_path.read_bytes()
        size = len(data)
        sha256_lines.append(f" {hashlib.sha256(data).hexdigest()} {size:>16d} {rel}")
        sha512_lines.append(f" {hashlib.sha512(data).hexdigest()} {size:>16d} {rel}")

    header = "\n".join(
        [
            "Origin: Kestic",
            "Label: Kestic",
            f"Suite: {suite}",
            f"Codename: {suite}",
            f"Date: {date_str}",
            "Architectures: amd64",
            f"Components: {component}",
            "Description: Official signed APT repository for Kestic",
            "SHA256:",
            *sha256_lines,
            "SHA512:",
            *sha512_lines,
            "",
        ]
    )
    release_path = dists_stable / "Release"
    release_path.write_text(header, encoding="utf-8")
    return release_path


def sign_release(
    dists_stable: pathlib.Path,
    keyring_out: pathlib.Path,
    gpg_key_bytes: bytes,
    passphrase: str,
) -> None:
    """Import GPG key in a short 0700 tempdir, sign InRelease & Release.gpg, export binary keyring."""
    gnupghome = pathlib.Path(tempfile.mkdtemp(prefix="kestic-gpg-", dir="/tmp"))
    try:
        os.chmod(gnupghome, 0o700)
        imp = subprocess.run(
            ["gpg", "--homedir", str(gnupghome), "--batch", "--yes", "--pinentry-mode", "loopback", "--import"],
            input=gpg_key_bytes,
            capture_output=True,
            check=False,
        )
        if imp.returncode != 0:
            raise RepoError("gpg --import failed")

        exp = subprocess.run(
            ["gpg", "--homedir", str(gnupghome), "--batch", "--yes", "--export", "--output", str(keyring_out)],
            capture_output=True,
            check=False,
        )
        if exp.returncode != 0 or not keyring_out.is_file() or keyring_out.stat().st_size == 0:
            raise RepoError("gpg --export failed")
        os.chmod(keyring_out, 0o644)

        release_path = dists_stable / "Release"
        inrelease_path = dists_stable / "InRelease"
        release_gpg_path = dists_stable / "Release.gpg"
        pass_bytes = passphrase.encode("utf-8")

        for extra_args, out_path in (
            (["--clearsign", "--output", str(inrelease_path), str(release_path)], inrelease_path),
            (["--detach-sign", "--armor", "--output", str(release_gpg_path), str(release_path)], release_gpg_path),
        ):
            sign = subprocess.run(
                [
                    "gpg",
                    "--homedir",
                    str(gnupghome),
                    "--batch",
                    "--yes",
                    "--pinentry-mode",
                    "loopback",
                    "--digest-algo",
                    "SHA256",
                    "--passphrase-fd",
                    "0",
                    *extra_args,
                ],
                input=pass_bytes,
                capture_output=True,
                check=False,
            )
            if sign.returncode != 0 or not out_path.is_file():
                raise RepoError(f"gpg signing failed for {out_path.name}")
    finally:
        subprocess.run(
            ["gpgconf", "--homedir", str(gnupghome), "--kill", "gpg-agent"],
            capture_output=True,
            check=False,
        )
        shutil.rmtree(gnupghome, ignore_errors=True)


def pack_repo_tarball(repo_dir: pathlib.Path, tarball_path: pathlib.Path) -> None:
    """Create a deterministic relative-path `apt-repo.tar.gz` (regular files & dirs only)."""
    entries: list[pathlib.Path] = []
    for root, dirs, files in os.walk(repo_dir):
        dirs.sort()
        files.sort()
        root_p = pathlib.Path(root)
        for d in dirs:
            entries.append(root_p / d)
        for f in files:
            entries.append(root_p / f)

    tar_buf = io.BytesIO()
    with tarfile.open(fileobj=tar_buf, mode="w", format=tarfile.GNU_FORMAT) as tf:
        for path in entries:
            if path.is_symlink():
                raise RepoError(f"refusing to pack symlink: {path}")
            rel = path.relative_to(repo_dir).as_posix()
            info = tarfile.TarInfo(name=rel)
            info.uid = 0
            info.gid = 0
            info.uname = "root"
            info.gname = "root"
            info.mtime = 0
            if path.is_dir():
                info.type = tarfile.DIRTYPE
                info.mode = 0o755
                tf.addfile(info)
            elif path.is_file():
                data = path.read_bytes()
                info.type = tarfile.REGTYPE
                info.mode = 0o644
                info.size = len(data)
                tf.addfile(info, io.BytesIO(data))
            else:
                raise RepoError(f"refusing to pack special file: {path}")

    tarball_path.parent.mkdir(parents=True, exist_ok=True)
    write_deterministic_gzip(tar_buf.getvalue(), tarball_path)


def dearmor_openpgp_if_needed(key_bytes: bytes) -> bytes:
    """Return binary OpenPGP keyring bytes from either binary `.gpg` or ASCII-armored `.asc`."""
    if not key_bytes:
        raise RepoError("verify key is empty")
    if not key_bytes.lstrip().startswith(b"-----BEGIN PGP "):
        if (key_bytes[0] & 0x80) == 0:
            raise RepoError("verify key is neither ASCII-armored nor valid binary OpenPGP")
        return key_bytes

    lines = key_bytes.decode("ascii").replace("\r\n", "\n").splitlines()
    saw_begin = False
    in_body = False
    body_lines: list[str] = []
    crc_line: str | None = None
    for line in lines:
        if not saw_begin:
            if line.startswith("-----BEGIN PGP "):
                saw_begin = True
            continue
        if not in_body:
            if line == "":
                in_body = True
            continue
        if line.startswith("-----END PGP "):
            break
        if line.startswith("="):
            crc_line = line[1:].strip()
            continue
        body_lines.append(line.strip())

    raw = base64.b64decode("".join(body_lines), validate=True)
    if crc_line is not None:
        crc = 0xB704CE
        for byte in raw:
            crc ^= byte << 16
            for _ in range(8):
                crc <<= 1
                if crc & 0x1000000:
                    crc ^= 0x1864CFB
        crc &= 0xFFFFFF
        expected = base64.b64encode(crc.to_bytes(3, "big")).decode("ascii")
        if crc_line != expected:
            raise RepoError("ASCII-armored OpenPGP key CRC24 mismatch")
    if not raw or (raw[0] & 0x80) == 0:
        raise RepoError("decoded OpenPGP key is invalid")
    return raw


def validate_safe_relpath(raw: str) -> str:
    """Validate a tarball or Release relative path; reject traversal, absolute paths, and backslashes."""
    if not raw or "\x00" in raw or "\\" in raw:
        raise RepoError(f"unsafe path: {raw!r}")
    if raw.startswith("/"):
        raise RepoError(f"absolute path refused: {raw!r}")
    stripped = raw.rstrip("/")
    if not stripped:
        raise RepoError(f"empty normalized path: {raw!r}")
    parts = stripped.split("/")
    for part in parts:
        if part in ("", ".", ".."):
            raise RepoError(f"path traversal or dot component refused: {raw!r}")
    return "/".join(parts)


def parse_release_hashes(release_text: str) -> tuple[dict[str, tuple[int, str]], dict[str, tuple[int, str]]]:
    """Parse SHA256 and SHA512 sections of a Release file into `{relpath: (size, hex)}`."""
    sections: dict[str, dict[str, tuple[int, str]]] = {"SHA256": {}, "SHA512": {}}
    current: str | None = None
    for line in release_text.splitlines():
        if not line.startswith(" "):
            key = line.rstrip(":")
            current = key if key in sections else None
            continue
        if current is None:
            continue
        parts = line.split()
        if len(parts) != 3:
            raise RepoError(f"malformed Release hash line: {line!r}")
        digest, size_str, rel = parts
        norm = validate_safe_relpath(rel)
        sections[current][norm] = (int(size_str), digest.lower())
    return sections["SHA256"], sections["SHA512"]


def verify_repo_dir(repo_dir: pathlib.Path, verify_key_path: pathlib.Path) -> None:
    """Verify InRelease, Release.gpg, Release hashes, and Packages .deb hashes in `repo_dir`."""
    dists_stable = repo_dir / "dists" / "stable"
    inrelease = dists_stable / "InRelease"
    release = dists_stable / "Release"
    release_gpg = dists_stable / "Release.gpg"
    for req in (inrelease, release, release_gpg):
        if not req.is_file() or req.is_symlink():
            raise RepoError(f"missing required release file: {req}")

    # Reject any unsigned text before BEGIN or after END of the clearsigned InRelease armor.
    inrel_bytes = inrelease.read_bytes()
    try:
        inrel_text = inrel_bytes.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise RepoError("InRelease is not valid UTF-8") from exc
    if not inrel_text.startswith("-----BEGIN PGP SIGNED MESSAGE-----\n"):
        raise RepoError("InRelease has unsigned prefix before PGP armor")
    end_marker = "-----END PGP SIGNATURE-----"
    end_idx = inrel_text.find(end_marker)
    if end_idx == -1:
        raise RepoError("InRelease missing END PGP SIGNATURE marker")
    trailing = inrel_text[end_idx + len(end_marker) :]
    if trailing not in ("", "\n", "\r\n"):
        raise RepoError("InRelease contains unsigned trailing text after PGP armor")

    binary_key = dearmor_openpgp_if_needed(verify_key_path.read_bytes())
    tmp_gnupg = pathlib.Path(tempfile.mkdtemp(prefix="kestic-gpgv-", dir="/tmp"))
    try:
        os.chmod(tmp_gnupg, 0o700)
        keyring = tmp_gnupg / "verify.gpg"
        keyring.write_bytes(binary_key)
        verified_out = tmp_gnupg / "verified-release"

        v_in = subprocess.run(
            [
                "gpgv",
                "--homedir",
                str(tmp_gnupg),
                "--keyring",
                str(keyring),
                "--output",
                str(verified_out),
                str(inrelease),
            ],
            capture_output=True,
            text=True,
            check=False,
        )
        if v_in.returncode != 0:
            raise RepoError(f"gpgv failed on InRelease:\n{v_in.stderr}")

        v_det = subprocess.run(
            [
                "gpgv",
                "--homedir",
                str(tmp_gnupg),
                "--keyring",
                str(keyring),
                str(release_gpg),
                str(release),
            ],
            capture_output=True,
            text=True,
            check=False,
        )
        if v_det.returncode != 0:
            raise RepoError(f"gpgv failed on Release.gpg:\n{v_det.stderr}")

        release_bytes = release.read_bytes()
        if verified_out.read_bytes() != release_bytes:
            raise RepoError("InRelease signed payload does not match Release byte-for-byte")
    finally:
        shutil.rmtree(tmp_gnupg, ignore_errors=True)

    sha256_map, sha512_map = parse_release_hashes(release_bytes.decode("utf-8"))
    for req_rel in REQUIRED_RELEASE_FILES:
        if req_rel not in sha256_map or req_rel not in sha512_map:
            raise RepoError(f"Release missing required hash entry: {req_rel}")

    for algo, mapping in (("sha256", sha256_map), ("sha512", sha512_map)):
        for rel, (expected_size, expected_hex) in mapping.items():
            target = dists_stable / rel
            if not target.is_file() or target.is_symlink():
                raise RepoError(f"Release references missing file: {rel}")
            data = target.read_bytes()
            if len(data) != expected_size:
                raise RepoError(f"size mismatch for {rel}: {len(data)} != {expected_size}")
            actual = hashlib.new(algo, data).hexdigest()
            if actual != expected_hex:
                raise RepoError(f"{algo} mismatch for {rel}")

    packages_path = dists_stable / "main/binary-amd64/Packages"
    packages_gz_path = dists_stable / "main/binary-amd64/Packages.gz"
    packages_bytes = packages_path.read_bytes()
    if gzip.decompress(packages_gz_path.read_bytes()) != packages_bytes:
        raise RepoError("Packages.gz content does not match Packages")

    for gz_rel in (
        "main/dep11/Components-amd64.yml.gz",
        "main/dep11/icons-64x64.tar.gz",
        "main/dep11/icons-128x128.tar.gz",
    ):
        plain_rel = gz_rel.removesuffix(".gz")
        if gzip.decompress((dists_stable / gz_rel).read_bytes()) != (dists_stable / plain_rel).read_bytes():
            raise RepoError(f"{gz_rel} content does not match {plain_rel}")

    keyring_file = repo_dir / "kestic-archive-keyring.gpg"
    if not keyring_file.is_file() or keyring_file.is_symlink():
        raise RepoError("missing kestic-archive-keyring.gpg in repository")
    if keyring_file.read_bytes() != binary_key:
        raise RepoError("kestic-archive-keyring.gpg does not match verify key")

    allowed_files: set[str] = {
        "dists/stable/Release",
        "dists/stable/InRelease",
        "dists/stable/Release.gpg",
        "kestic-archive-keyring.gpg",
    }
    for rel in sha256_map:
        allowed_files.add(f"dists/stable/{rel}")

    stanzas = [s for s in packages_bytes.decode("utf-8").split("\n\n") if s.strip()]
    if not stanzas:
        raise RepoError("Packages contains no package stanzas")
    for stanza in stanzas:
        fields: dict[str, str] = {}
        for line in stanza.splitlines():
            if ": " in line and not line.startswith(" "):
                k, v = line.split(": ", 1)
                fields[k] = v.strip()
        filename = validate_safe_relpath(fields.get("Filename", ""))
        if not filename.startswith("pool/"):
            raise RepoError(f"unexpected package Filename outside pool/: {filename}")
        deb_file = repo_dir / filename
        if not deb_file.is_file() or deb_file.is_symlink():
            raise RepoError(f"Packages references missing .deb: {filename}")
        deb_bytes = deb_file.read_bytes()
        expected_size = int(fields.get("Size", "-1"))
        expected_sha = fields.get("SHA256", "").lower()
        if len(deb_bytes) != expected_size:
            raise RepoError(f".deb size mismatch for {filename}")
        if hashlib.sha256(deb_bytes).hexdigest() != expected_sha:
            raise RepoError(f".deb SHA256 mismatch for {filename}")
        allowed_files.add(filename)

    for walk_root, dirs, files in os.walk(repo_dir):
        walk_p = pathlib.Path(walk_root)
        for d in dirs:
            if (walk_p / d).is_symlink():
                raise RepoError(f"unexpected symlink directory in repository: {d}")
        for f in files:
            fpath = walk_p / f
            if fpath.is_symlink():
                raise RepoError(f"unexpected symlink file in repository: {f}")
            rel = fpath.relative_to(repo_dir).as_posix()
            if rel not in allowed_files:
                raise RepoError(f"unexpected unverified file in repository: {rel}")


def verify_sha256sums_entry(tarball: pathlib.Path, sha256sums: pathlib.Path) -> None:
    """Verify `tarball` against its exact entry in `SHA256SUMS`."""
    expected_name = tarball.name
    actual_sha = hashlib.sha256(tarball.read_bytes()).hexdigest()
    matches: list[str] = []
    for raw in sha256sums.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line:
            continue
        match = re.match(r"^([0-9a-fA-F]{64}) [ *](.+)$", line)
        if not match:
            raise RepoError(f"malformed SHA256SUMS line: {raw!r}")
        digest, name = match.group(1).lower(), match.group(2)
        if name == expected_name:
            matches.append(digest)
    if len(matches) != 1:
        raise RepoError(f"SHA256SUMS must list {expected_name} exactly once (found {len(matches)})")
    if matches[0] != actual_sha:
        raise RepoError(f"SHA256SUMS mismatch for {expected_name}")


def unpack_apt_repo(
    tarball: pathlib.Path,
    dest: pathlib.Path,
    verify_key: pathlib.Path,
    sha256sums: pathlib.Path | None = None,
    max_bytes: int = MAX_TAR_BYTES,
    max_members: int = MAX_TAR_MEMBERS,
) -> None:
    """Safely verify and atomically extract `apt-repo.tar.gz` into `dest`."""
    dest_abs = pathlib.Path(os.path.abspath(dest))
    for ancestor in (dest_abs, *dest_abs.parents):
        if os.path.islink(ancestor):
            raise RepoError(f"refusing symlink in destination path: {ancestor}")
    if dest_abs.exists() and not dest_abs.is_dir():
        raise RepoError(f"refusing to overwrite non-directory destination: {dest_abs}")
    if sha256sums is not None:
        verify_sha256sums_entry(tarball, sha256sums)

    dest_abs.parent.mkdir(parents=True, exist_ok=True)
    if os.path.islink(dest_abs.parent):
        raise RepoError(f"refusing symlinked destination parent: {dest_abs.parent}")

    stage = pathlib.Path(tempfile.mkdtemp(prefix=".apt-unpack-", dir=str(dest_abs.parent)))
    os.chmod(stage, 0o755)
    try:
        seen_paths: set[str] = set()
        total_bytes = 0
        member_count = 0
        with tarfile.open(tarball, mode="r:gz") as tf:
            for member in tf:
                member_count += 1
                if member_count > max_members:
                    raise RepoError(f"archive exceeds max member limit ({max_members})")
                if not (member.isreg() or member.isdir()):
                    raise RepoError(f"refusing unsupported tar entry type for {member.name!r}")
                if (member.mode & 0o6000) != 0:
                    raise RepoError(f"refusing setuid/setgid mode on {member.name!r}")
                norm = validate_safe_relpath(member.name)
                if norm in seen_paths:
                    raise RepoError(f"duplicate tar entry refused: {norm!r}")
                seen_paths.add(norm)

                target = stage / norm
                if member.isdir():
                    target.mkdir(parents=True, exist_ok=True)
                    os.chmod(target, 0o755)
                    continue

                target.parent.mkdir(parents=True, exist_ok=True)
                src = tf.extractfile(member)
                if src is None:
                    raise RepoError(f"could not read regular tar entry: {norm!r}")
                with src, open(target, "wb") as out:
                    while True:
                        chunk = src.read(COPY_CHUNK_SIZE)
                        if not chunk:
                            break
                        total_bytes += len(chunk)
                        if total_bytes > max_bytes:
                            raise RepoError(f"archive exceeds max decompressed size ({max_bytes} bytes)")
                        out.write(chunk)
                os.chmod(target, 0o644)

        for walk_root, dirs, _files in os.walk(stage):
            os.chmod(walk_root, 0o755)
            for d in dirs:
                os.chmod(pathlib.Path(walk_root) / d, 0o755)

        verify_repo_dir(stage, verify_key)

        backup: pathlib.Path | None = None
        if dest_abs.exists():
            backup = dest_abs.parent / f".apt-backup-{os.getpid()}"
            if backup.exists():
                shutil.rmtree(backup)
            os.rename(dest_abs, backup)
        try:
            os.rename(stage, dest_abs)
        except Exception:
            if backup is not None and backup.exists() and not dest_abs.exists():
                os.rename(backup, dest_abs)
            raise
        if backup is not None and backup.exists():
            shutil.rmtree(backup)
    finally:
        if stage.exists():
            shutil.rmtree(stage, ignore_errors=True)


def cmd_build(args: argparse.Namespace) -> None:
    deb_path = pathlib.Path(args.deb).resolve()
    output_dir = pathlib.Path(args.output).resolve()
    svg_path = pathlib.Path(args.svg).resolve()
    metainfo_path = pathlib.Path(args.metainfo).resolve() if args.metainfo else None
    notes_path = pathlib.Path(args.release_notes).resolve() if args.release_notes else None
    shots_tsv = pathlib.Path(args.screenshots_tsv).resolve() if args.screenshots_tsv else None
    tarball_path = pathlib.Path(args.tarball).resolve() if args.tarball else None

    if args.gpg_key_env:
        key_text = os.environ.get(args.gpg_key_env, "")
        if not key_text:
            raise RepoError(f"environment variable {args.gpg_key_env} is empty or unset")
        gpg_key_bytes = key_text.encode("utf-8")
    elif args.gpg_key:
        gpg_key_bytes = pathlib.Path(args.gpg_key).read_bytes()
    else:
        raise RepoError("either --gpg-key or --gpg-key-env is required")

    passphrase = os.environ.get(args.gpg_passphrase_env, "") if args.gpg_passphrase_env else ""

    if output_dir.exists():
        shutil.rmtree(output_dir)
    pool_dir = output_dir / "pool" / "main" / "k" / "kestic"
    bin_dir = output_dir / "dists" / "stable" / "main" / "binary-amd64"
    dep11_dir = output_dir / "dists" / "stable" / "main" / "dep11"
    dists_stable = output_dir / "dists" / "stable"
    for d in (pool_dir, bin_dir, dep11_dir):
        d.mkdir(parents=True, exist_ok=True)

    shutil.copy2(deb_path, pool_dir / deb_path.name)
    os.chmod(pool_dir / deb_path.name, 0o644)

    scan = subprocess.run(
        ["dpkg-scanpackages", "--multiversion", "pool/main"],
        cwd=output_dir,
        capture_output=True,
        check=False,
    )
    if scan.returncode != 0:
        raise RepoError(f"dpkg-scanpackages failed:\n{scan.stderr.decode('utf-8', 'replace')}")
    packages_bytes = scan.stdout
    (bin_dir / "Packages").write_bytes(packages_bytes)
    write_deterministic_gzip(packages_bytes, bin_dir / "Packages.gz")

    with tempfile.TemporaryDirectory(prefix="kestic-apt-work-") as work_str:
        build_dep11(
            deb_path=deb_path,
            metainfo_path=metainfo_path,
            svg_path=svg_path,
            dep11_dir=dep11_dir,
            release_notes_path=notes_path,
            screenshots_tsv=shots_tsv,
            work_dir=pathlib.Path(work_str),
        )

    write_release_file(dists_stable, suite="stable", component="main")
    keyring_out = output_dir / "kestic-archive-keyring.gpg"
    sign_release(dists_stable, keyring_out, gpg_key_bytes, passphrase)
    verify_repo_dir(output_dir, keyring_out)

    if tarball_path is not None:
        pack_repo_tarball(output_dir, tarball_path)


def cmd_unpack(args: argparse.Namespace) -> None:
    unpack_apt_repo(
        tarball=pathlib.Path(args.tarball).resolve(),
        dest=pathlib.Path(args.dest),
        verify_key=pathlib.Path(args.verify_key).resolve(),
        sha256sums=pathlib.Path(args.sha256sums).resolve() if args.sha256sums else None,
        max_bytes=args.max_bytes,
        max_members=args.max_members,
    )


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Build or safely unpack the Kestic APT repository.")
    sub = parser.add_subparsers(dest="command", required=True)

    p_build = sub.add_parser("build", help="Build and sign the suite-structured APT repository.")
    p_build.add_argument("--deb", required=True, help="Path to kestic_*_amd64.deb")
    p_build.add_argument("--output", required=True, help="Output directory for the APT repository")
    p_build.add_argument("--svg", required=True, help="Path to kestic.svg")
    p_build.add_argument("--metainfo", help="Optional explicit AppStream metainfo XML")
    p_build.add_argument("--release-notes", help="Optional Markdown release highlights file")
    p_build.add_argument("--screenshots-tsv", help="Optional screenshots.tsv fallback when metainfo has none")
    p_build.add_argument("--gpg-key", help="Path to GPG private key (ASCII-armored or binary)")
    p_build.add_argument("--gpg-key-env", help="Env var holding ASCII-armored GPG private key")
    p_build.add_argument("--gpg-passphrase-env", help="Env var holding GPG key passphrase")
    p_build.add_argument("--tarball", help="Optional output path for apt-repo.tar.gz")
    p_build.set_defaults(func=cmd_build)

    p_unpack = sub.add_parser("unpack", help="Verify and safely unpack apt-repo.tar.gz.")
    p_unpack.add_argument("--tarball", required=True, help="Path to apt-repo.tar.gz")
    p_unpack.add_argument("--dest", required=True, help="Destination directory (must not be a symlink)")
    p_unpack.add_argument("--verify-key", required=True, help="Public key (.asc or .gpg) to verify signatures")
    p_unpack.add_argument("--sha256sums", help="Optional SHA256SUMS file to verify tarball before unpack")
    p_unpack.add_argument("--max-bytes", type=int, default=MAX_TAR_BYTES)
    p_unpack.add_argument("--max-members", type=int, default=MAX_TAR_MEMBERS)
    p_unpack.set_defaults(func=cmd_unpack)
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        args.func(args)
    except RepoError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
