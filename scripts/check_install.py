"""Exercise the installer on disposable projects. Never modify an existing project."""

import imaplib
import json
import os
import poplib
import secrets
import shutil
import smtplib
import socket
import ssl
import subprocess
import tempfile
import urllib.error
import urllib.request
from pathlib import Path
from check_discovery import check as check_discovery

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


def check_devices(target, state, port, data, cookie):
    headers = {
        "X-Glass-Mail": "1",
        "Content-Type": "application/json",
        "Cookie": cookie,
    }

    def api(path, body=None, status=200):
        req = urllib.request.Request(
            f"http://127.0.0.1:{port}/api/{path}",
            json.dumps(body).encode() if body else None,
            headers,
        )
        try:
            with urllib.request.urlopen(req, timeout=15) as response:
                assert response.status == status
                return json.load(response)
        except urllib.error.HTTPError as e:
            if e.code != status:
                raise

    headers["X-Glass-Identity"] = api("session")["identity"]
    email = data["email"]
    create = {
        "action": "app-password-create",
        "email": email,
        "label": "Phone",
        "currentPassword": data["password"],
        "IMAP": True,
    }
    api("preferences", {**create, "currentPassword": "incorrect"}, 403)
    api("preferences", {**create, "email": "other@trial.test"}, 403)
    key = api("preferences", create)["secret"]
    api("login", {"email": email, "password": key}, 401)
    context = ssl.create_default_context(cafile=str(target / "keys/cert.pem"))
    context.check_hostname = False
    ports = state["ports"]
    pop = poplib.POP3_SSL("127.0.0.1", ports["POP3S_PORT"], context=context, timeout=10)
    pop.user(email)
    try:
        pop.pass_(key)
        raise AssertionError("IMAP secret accepted on POP3")
    except poplib.error_proto:
        pop.quit()
    client = imaplib.IMAP4_SSL(
        "127.0.0.1", ports["IMAPS_PORT"], ssl_context=context, timeout=10
    )
    client.login(email, key)
    listing = api("preferences", {"action": "app-passwords"})
    (device,) = listing["devices"]
    assert key not in json.dumps(listing) and device["lastProtocol"] == "IMAP"
    api("preferences", {"action": "app-password-revoke", "id": device["id"]})
    try:
        assert client.noop()[0] != "OK"
    except (imaplib.IMAP4.abort, OSError):
        pass
    finally:
        client.shutdown()
    other = api("preferences", {**create, "IMAP": False, "POP3": True, "SMTP": True})[
        "secret"
    ]
    pop = poplib.POP3_SSL("127.0.0.1", ports["POP3S_PORT"], context=context, timeout=10)
    pop.user(email)
    pop.pass_(other)
    pop.quit()
    with smtplib.SMTP_SSL(
        "127.0.0.1", ports["SUBMISSIONS_PORT"], context=context, timeout=10
    ) as smtp:
        smtp.login(email, other)
    (device,) = api("preferences", {"action": "app-passwords"})["devices"]
    api("preferences", {"action": "app-password-revoke", "id": device["id"]})
    print("Scoped app passwords, web isolation and live revocation passed", flush=True)


def recovery(target, state):
    """Restore the encrypted archive and separately saved key to new volumes."""
    compose = target / "compose"
    keys = target / "keys"
    msg = (
        b"From: admin@trial.test\r\nTo: admin@trial.test\r\n"
        b"Subject: Recovery\r\nMessage-ID: <recovery@trial.test>\r\n\r\nSample body.\r\n"
    )

    def inspect(seed):
        context = ssl.create_default_context(cafile=str(keys / "cert.pem"))
        # The isolated listener uses a loopback IP and a certificate for mail.trial.test.
        context.check_hostname = False
        with imaplib.IMAP4_SSL(
            "127.0.0.1", state["ports"]["IMAPS_PORT"], ssl_context=context, timeout=10
        ) as client:
            client.login(state["admin"], (keys / "password").read_text())
            if seed:
                assert client.create("Recovery")[0] == "OK"
                assert (
                    client.append("Recovery", r"(\Flagged \Seen)", None, msg)[0] == "OK"
                )
            assert client.select("Recovery")[1] == [b"1"]
            flags = client.fetch("1", "(UID FLAGS)")[1][0]
            assert b"UID 1 " in flags and b"\\Flagged" in flags and b"\\Seen" in flags
            assert client.fetch("1", "(BODY.PEEK[])")[1][0][1] == msg

    inspect(True)
    run(compose, "down")
    image = state["image"]
    project = state["project"]
    archive = subprocess.check_output(
        [
            "docker",
            "run",
            "--rm",
            "--network",
            "none",
            "-v",
            project + "_mail:/data:ro",
            image,
            "tar",
            "-C",
            "/data",
            "-cf",
            "-",
            ".",
        ]
    )
    assert msg not in archive
    saved = target / "recovery-keys"
    shutil.copytree(keys, saved)
    overlay = target / "recovery.json"
    overlay.write_text(
        json.dumps(
            {
                "volumes": {
                    k: {"name": project + "_restored_" + k}
                    for k in ("mail", "credentials")
                },
                "services": {"provision": {"volumes": [str(saved) + ":/input:ro"]}},
            }
        )
    )
    restore = [compose, "-f", overlay]
    try:
        run(*restore, "run", "--rm", "--no-deps", "provision")
        subprocess.run(
            [
                *restore,
                "run",
                "--rm",
                "--no-deps",
                "-T",
                "webmail",
                "tar",
                "-C",
                "/data",
                "-xf",
                "-",
            ],
            check=True,
            input=archive,
        )
        for op in ("--verify-storage", "--revoke-sessions"):
            run(*restore, "run", "--rm", "--no-deps", "webmail", "/app/glass-dms", op)
        run(
            *restore,
            "up",
            "--no-build",
            "--wait",
            "--wait-timeout",
            "90",
            "-d",
            "webmail",
        )
        inspect(False)
        print(
            "Offline recovery to fresh volumes preserved IMAP folder, UID, flags and bytes",
            flush=True,
        )
    finally:
        run(*restore, "down", "--volumes")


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
            check_discovery("trial.test", "mail.trial.test", local=f"http://127.0.0.1:{port}")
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
                cookie = response.headers["Set-Cookie"].split(";")[0]
            check_devices(target, state, port, data, cookie)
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
        if mode == "native":
            recovery(target, state)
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
