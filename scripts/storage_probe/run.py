"""Compile an isolated SQLCipher experiment without changing Glass Mail's dependencies."""

import os
import shutil
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
SERVER = HERE.parents[1] / "server"

with tempfile.TemporaryDirectory(prefix="glass-sqlcipher-") as folder:
    root = Path(folder)
    manifest = (SERVER / "Cargo.toml").read_text()
    assert "bundled-sqlcipher" in manifest
    (root / "Cargo.toml").write_text(
        manifest.replace('name="glass-dms"', 'name="glass-storage-probe"')
    )
    (root / "vendor").symlink_to(SERVER / "vendor", target_is_directory=True)
    shutil.copyfile(SERVER / "Cargo.lock", root / "Cargo.lock")
    (root / "src").mkdir()
    shutil.copyfile(HERE / "main.rs", root / "src/main.rs")
    subprocess.run(
        ["cargo", "run", "--target-dir", str(SERVER / "target")],
        cwd=root,
        env={**os.environ, "RUSTUP_TOOLCHAIN": "1.97.1"},
        check=True,
    )
