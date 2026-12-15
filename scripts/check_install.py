"""Exercise the installer on disposable projects. Never modify an existing project."""

import json
import os
import secrets
import socket
import subprocess
import tempfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
INSTALL = ROOT / "install.sh"


def run(*args, env=None, fail=None):
    result = subprocess.run(args, check=False, text=True, env=env, capture_output=True)
    if fail is not None:
        assert result.returncode and fail in result.stderr, result.stderr[-1000:]
    elif result.returncode:
        raise RuntimeError(result.stderr[-1000:])
    return result.stdout.strip()


def free_ports():
    for _ in range(100):
        first = 14000 + secrets.randbelow(13000)
        sockets = [socket.socket() for _ in range(9)]
        try:
            for i, sock in enumerate(sockets):
                sock.bind(("127.0.0.1", first + i))
            return first
        except OSError:
            continue
        finally:
            for sock in sockets:
                sock.close()
    raise RuntimeError("No free port range")


def check_install(parent, mode):
    project = "glass-check-" + secrets.token_hex(8)
    target = parent / project
    port = free_ports()
    args = [
        INSTALL,
        target,
        "--project",
        project,
        "--host",
        "mail.trial.test",
        "--mode",
        mode,
        "--web-port",
        str(port),
    ]
    if mode == "native":
        args.extend(["--admin", "admin@trial.test", "--mail-port", str(port + 1)])
    with socket.socket() as busy:
        busy.bind(("127.0.0.1", port))
        run(*args, "--check", fail="unavailable")
    run(*args, "--check")
    assert not target.exists()
    run(*args, "--check", "--image", "unsafe:latest", fail="Pin --image")
    env = dict(
        os.environ,
        GLASS_OUTBOUND="1",
        MAIL_BIND="0.0.0.0",
        SMTP2GO_API_KEY="ignored",
        GLASS_ADMINS="someone@trial.test",
    )
    compose = target / "compose"
    try:
        run(*args, env=env)
        state = json.loads((target / "state.json").read_text())
        key = target / "keys/sync.key"
        original = key.read_bytes()
        assert len(original) == 32
        assert all(not f.stat().st_mode & 0o077 for f in [target, *target.rglob("*")])
        config = json.loads(
            run(compose, "--profile", "setup", "config", "--format", "json", env=env)
        )
        web = config["services"]["webmail"]
        assert (
            web["image"] == config["services"]["provision"]["image"] == state["image"]
        )
        assert not web["environment"]["SMTP2GO_API_KEY"]
        assert not web["environment"]["GLASS_ADMINS"]
        assert all(p["host_ip"] == "127.0.0.1" for p in web["ports"])
        assert len(web["ports"]) == (9 if mode == "native" else 1)
        if mode == "native":
            assert web["environment"]["GLASS_OUTBOUND"] == "0"
            data = {
                "email": "admin@trial.test",
                "password": (target / "keys/password").read_text(),
            }
            req = urllib.request.Request(
                f"http://127.0.0.1:{port}/api/login",
                json.dumps(data).encode(),
                {"X-Glass-Mail": "1", "Content-Type": "application/json"},
            )
            with urllib.request.urlopen(req, timeout=10) as response:
                assert (
                    response.status == 200
                    and "secure" in response.headers["Set-Cookie"].lower()
                )
        else:
            assert not (target / "keys/password").exists()
        run(INSTALL, target, "--resume", fail="Installation complete")
        # Simulate interruption after provision. Keep the named volumes.
        run(compose, "down")
        run(*args, "--check", fail="unrelated volume")
        (target / "installed").unlink()
        key.write_bytes(secrets.token_bytes(32))
        run(INSTALL, target, "--resume", fail="sync.key")
        key.write_bytes(original)
        run(INSTALL, target, "--resume")
        assert key.read_bytes() == original and (target / "installed").exists()
        print(
            mode,
            "preflight, startup, isolation, key refusal and resume passed",
            flush=True,
        )
    finally:
        if compose.exists() and (target / "state.json").exists():
            run(compose, "down", "--volumes")


def check_signature(parent):
    repo = parent / "origin"
    run("git", "init", "-q", repo)
    git = ["git", "-C", repo]
    key = parent / "signer"
    run("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", key)
    signers = parent / "allowed"
    signers.write_text(
        'test@example.test namespaces="git" ' + key.with_suffix(".pub").read_text()
    )
    for name, value in [
        ("user.name", "Test"),
        ("user.email", "test@example.test"),
        ("user.signingkey", key),
        ("gpg.format", "ssh"),
    ]:
        run(*git, "config", name, value)
    (repo / "scripts").mkdir()
    (repo / "scripts/install.py").write_text("print('verified fixture')")
    run(*git, "add", "scripts")
    run(*git, "commit", "-qm", "installer fixture")
    run(*git, "tag", "-s", "v1.0.0", "-m", "test")
    run(*git, "update-ref", "refs/tags/v2.0.0", "refs/tags/v1.0.0")
    env = dict(
        os.environ,
        GIT_CONFIG_COUNT="1",
        GIT_CONFIG_KEY_0=f"url.file://{repo}.insteadOf",
        GIT_CONFIG_VALUE_0="https://github.com/Dastari/glass-dms.git",
    )
    assert run(INSTALL, "--release", "v1.0.0", signers, env=env) == "verified fixture"
    run(INSTALL, "--release", "v2.0.0", signers, env=env, fail="requested version")
    signers.write_text("# no trusted keys\n")
    run(INSTALL, "--release", "v1.0.0", signers, env=env, fail="")
    print("Signed release, renamed tag and untrusted signer checks passed", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as work:
        parent = Path(work)
        check_signature(parent)
        for mode in ("native", "provider"):
            check_install(parent, mode)
