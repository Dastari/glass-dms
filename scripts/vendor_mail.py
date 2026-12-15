"""Reproduce the six manifest-only dependency patches from pinned crates.io archives."""

import hashlib
import io
import re
import tarfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1] / "server" / "vendor"
PINS = {
    "async-graphql-7.2.1": "1057a9f7ccf2404d94571dec3451ade1cb524790df6f1ada0d19c2a49f6b0f40",
    "imap-3.0.0-alpha.15": "25b81eb9a89c9a40e9d6c670d9b3c4cda734573592bd49b7cd906152c95d9af2",
    "imap-codec-2.0.0-alpha.10": "46448c53bb742528ca2ad03786bb11fe0327433ebeb978f208e6b9303513558c",
    "imap-types-2.0.0-alpha.8": "e481cf9ab998eeea7b4c6b0b638ca21751402340fbaa3932fca5576b4b95a819",
    "sqlx-0.8.6": "1fefb893899429669dcdd979aff487bd78f4064e5e7907e4269081e0ef7d97dc",
    "sqlx-sqlite-0.8.6": "c2d12fe70b2c1b4401038055f90f151b78208de1f9f89a7dbfd41587a10c3eea",
}


def manifest(name, s):
    # Keep the library target only. The original tests, examples and benches are not shipped.
    s = re.sub(r"(?ms)^\[\[(?:test|bench|example)\]\].*?(?=^\[|\Z)", "", s)
    if name.startswith("imap"):
        s = re.sub(
            r'(?m)^\[dependencies.chrono\]\nversion = "[^"]+"',
            '[dependencies.chrono]\npackage = "sad-chrono"\nversion = "0.5.2"',
            s,
        )
    if name == "async-graphql":
        s = s.replace(
            '[dependencies.lru]\nversion = "0.16.2"',
            '[dependencies.lru]\nversion = "0.18.2"',
        )
    if name == "sqlx-sqlite":
        s = s.replace(
            '[dependencies.libsqlite3-sys]\nversion = "0.30.1"',
            '[dependencies.libsqlite3-sys]\nversion = "0.41"',
        )
    if name == "sqlx":
        # No procedural SQL macros or other drivers in our SQLite-only build.
        s = re.sub(
            r"(?ms)^\[dependencies.sqlx-(?:mysql|postgres|macros)\].*?(?=^\[)", "", s
        )
        s = re.sub(r'"sqlx-(?:mysql|postgres|macros)[^"]*",?', "", s)
    return s


for archive, sha in PINS.items():
    name = re.split(r"-[0-9]", archive, 1)[0]
    cache = next(
        (Path.home() / ".cargo/registry/cache").glob(f"index*/{archive}.crate"), None
    )
    data = (
        cache.read_bytes()
        if cache
        else urllib.request.urlopen(
            f"https://static.crates.io/crates/{name}/{archive}.crate", timeout=45
        ).read()
    )
    if hashlib.sha256(data).hexdigest() != sha:
        raise ValueError(archive)
    with tarfile.open(fileobj=io.BytesIO(data)) as package:
        for member in package:
            if not member.isfile():
                continue
            path = Path(member.name).relative_to(archive)
            if ".." in path.parts:
                raise ValueError(path)
            if path.parts[0] != "src" and str(path) not in {
                "README.md",
                "LICENSE-APACHE",
                "LICENSE-MIT",
                "Cargo.toml",
            }:
                continue
            out = ROOT / name / path
            out.parent.mkdir(parents=True, exist_ok=True)
            content = package.extractfile(member).read()
            if path.name == "Cargo.toml":
                content = manifest(name, content.decode()).encode()
            out.write_bytes(content)
