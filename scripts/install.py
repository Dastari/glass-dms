#!/usr/bin/env python3
"""Install an isolated, loopback-only Glass DMS Compose project on Linux."""

import argparse
import fcntl
import hashlib
import json
import os
import re
import secrets
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LABEL = "net.glass-dms.install"
# Native listener ports are exposed at these offsets from the first mail port.
MAIL_PORTS = [
    "MX_PORT",
    "SUBMISSIONS_PORT",
    "SUBMISSION_PORT",
    "IMAPS_PORT",
    "IMAP_STARTTLS_PORT",
    "POP3S_PORT",
    "POP_STARTTLS_PORT",
    "DISCOVERY_PORT",
]


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def run(*args, capture=False):
    return subprocess.run(
        args, check=True, text=True, stdout=subprocess.PIPE if capture else None
    ).stdout


def read(*args):
    return run(*args, capture=True).strip()


def hostname(value):
    labels = value.lower().split(".")
    require(
        len(value) <= 253
        and len(labels) >= 2
        and not labels[-1].isdigit()
        and all(re.fullmatch("[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?", x) for x in labels),
        "Expected a fully qualified ASCII hostname",
    )
    return value.lower()


def validate(args):
    require(args.mode and args.host, "Specify --mode and --host")
    args.host = hostname(args.host)
    require(
        re.fullmatch("[a-z0-9][a-z0-9_-]{0,47}", args.project), "Invalid project name"
    )
    if args.mode == "native":
        local, _, domain = (args.admin or "").partition("@")
        require(
            re.fullmatch(r"[A-Za-z0-9_+-]+(?:\.[A-Za-z0-9_+-]+)*", local)
            and len(local) <= 64
            and len(args.admin) <= 254,
            "Invalid --admin address",
        )
        args.admin = local.lower() + "@" + hostname(domain)
    else:
        require(
            not args.admin and args.mail_port is None,
            "Provider mode has no local administrator or mail ports",
        )
    if args.image:
        require(
            re.fullmatch(r"[a-z0-9][a-z0-9./:_-]*@sha256:[0-9a-f]{64}", args.image),
            "Pin --image to a trusted repository@sha256:digest",
        )
    ports = {"WEB_PORT": args.web_port}
    if args.mode == "native":
        start = 12025 if args.mail_port is None else args.mail_port
        ports.update({name: start + i for i, name in enumerate(MAIL_PORTS)})
    require(
        len(set(ports.values())) == len(ports)
        and all(1024 <= p <= 65535 for p in ports.values()),
        "Ports must be unique and in 1024–65535",
    )
    return ports


def preflight(parent, build):
    require(sys.platform == "linux", "Use a Linux host")
    require(
        os.access(parent, os.W_OK | os.X_OK), "Installation parent must be writable"
    )
    require(
        shutil.disk_usage(parent).free >= 1024**3,
        "Less than 1 GiB free at install location",
    )
    require(
        not any(
            os.environ.get(key)
            for key in ("DOCKER_HOST", "DOCKER_CONTEXT", "DOCKER_CONFIG")
        ),
        "Use a local Docker daemon",
    )
    endpoint = read("docker", "context", "inspect", "-f", "{{.Endpoints.docker.Host}}")
    require(endpoint.startswith("unix://"), "Use a local Docker context")
    version = read("docker", "compose", "version", "--short").lstrip("v")
    require(
        tuple(map(int, version.split(".")[:2])) >= (2, 24),
        "Install Compose 2.24 or newer",
    )
    platform = read("docker", "info", "-f", "{{.OSType}}/{{.Architecture}}")
    require(
        platform in ("linux/x86_64", "linux/amd64", "linux/aarch64", "linux/arm64"),
        f"Unsupported Docker platform {platform}",
    )
    if build:
        run("docker", "buildx", "version", capture=True)
    print(f"Docker {platform}, Compose {version}", flush=True)


def resources(project, token=None):
    for kind, cmd in [
        ("container", ["ps", "-a"]),
        ("volume", ["volume", "ls"]),
        ("network", ["network", "ls"]),
    ]:
        names = read(
            "docker",
            *cmd,
            "--filter",
            "label=com.docker.compose.project=" + project,
            "--format",
            "{{.ID}}" if kind != "volume" else "{{.Name}}",
        ).splitlines()
        for name in names:
            labels = json.loads(read("docker", kind, "inspect", name))[0]
            if kind == "container":
                labels = labels["Config"]
            require(
                token and (labels.get("Labels") or {}).get(LABEL) == token,
                f"Project already has an unrelated {kind}. Choose another --project.",
            )
    # Also catch manually created volumes without Compose labels.
    volumes = set(read("docker", "volume", "ls", "-q").splitlines())
    for suffix in ("credentials", "cache", "mail"):
        name = project + "_" + suffix
        if name in volumes:
            labels = json.loads(read("docker", "volume", "inspect", name))[0]["Labels"]
            require(
                token and (labels or {}).get(LABEL) == token,
                f"Refusing existing volume {name}",
            )


def check_ports(ports):
    for name, port in ports.items():
        with socket.socket() as sock:
            # A just-stopped server may still have TIME_WAIT sockets.
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            try:
                sock.bind(("127.0.0.1", port))
                sock.listen(1)
            except OSError as error:
                raise ValueError(f"{name} port {port} unavailable: {error}") from error


def prepare(directory, args, ports):
    keys = directory / "keys"
    keys.mkdir()
    (keys / "sync.key").write_bytes(secrets.token_bytes(32))
    config = dict(ports, MAIL_HOST=args.host, GLASS_KEYS="./keys", COOKIE_SECURE=1)
    shutil.copyfile(ROOT / "compose.yaml", directory / "compose.yaml")
    if args.mode == "native":
        shutil.copyfile(ROOT / "compose.native.yaml", directory / "compose.native.yaml")
        (keys / "password").write_text(secrets.token_urlsafe(32))
        run(
            "openssl",
            "req",
            "-x509",
            "-newkey",
            "rsa:3072",
            "-nodes",
            "-days",
            "30",
            "-subj",
            "/CN=" + args.host,
            "-addext",
            "subjectAltName=DNS:" + args.host,
            "-keyout",
            keys / "key.pem",
            "-out",
            keys / "cert.pem",
        )
        der = subprocess.check_output(
            ["openssl", "x509", "-in", keys / "cert.pem", "-outform", "DER"]
        )
        config.update(
            GLASS_BOOTSTRAP_EMAIL=args.admin,
            GLASS_OUTBOUND=0,
            MAIL_BIND="127.0.0.1",
            MAIL_CERT_SHA256=hashlib.sha256(der).hexdigest(),
        )
    (directory / ".env").write_text("".join(f"{k}={v}\n" for k, v in config.items()))
    image = args.image or "glass-dms:install-" + secrets.token_hex(8)
    if args.image:
        run("docker", "pull", image)
    else:
        run("docker", "build", "-t", image, ROOT)
    image_id = read("docker", "image", "inspect", "-f", "{{.Id}}", image)
    token = secrets.token_hex(16)
    labels = {"labels": {LABEL: token}}
    overlay = {
        "services": {
            s: dict(labels, image=image_id, pull_policy="never")
            for s in ("provision", "webmail")
        },
        "networks": {"default": labels},
        "volumes": {
            s: labels
            for s in (
                ["credentials", "cache", "mail"]
                if args.mode == "native"
                else ["credentials", "cache"]
            )
        },
    }
    (directory / "install.json").write_text(json.dumps(overlay, indent=2))
    # Keep the private project manageable after a temporary source checkout is removed.
    runner = directory / "compose"
    runner.write_text(
        """#!/bin/sh
set -eu
cd "$(dirname "$0")"
exec env -i PATH="$PATH" HOME="$HOME" XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-}" docker compose --env-file .env -p """
        + args.project
        + " -f compose.yaml"
        + (" -f compose.native.yaml" if args.mode == "native" else "")
        + ' -f install.json "$@"\n'
    )
    runner.chmod(0o700)
    state = {
        "daemon": read("docker", "info", "-f", "{{.ID}}"),
        "token": token,
        "project": args.project,
        "mode": args.mode,
        "admin": args.admin,
        "ports": ports,
        "image": image_id,
        "files": {},
    }
    for path in directory.rglob("*"):
        if path.is_file():
            state["files"][str(path.relative_to(directory))] = hashlib.sha256(
                path.read_bytes()
            ).hexdigest()
    (directory / "state.json").write_text(json.dumps(state, indent=2))


def start(directory):
    require(
        not (directory / "installed").exists(),
        "Installation complete. Use Compose to manage it.",
    )
    state = json.loads((directory / "state.json").read_text())
    for name, digest in state["files"].items():
        file = directory / name
        require(
            file.is_file()
            and not file.is_symlink()
            and not file.stat().st_mode & 0o077
            and hashlib.sha256(file.read_bytes()).hexdigest() == digest,
            f"Missing, modified or exposed {name}. Restore the original before resuming.",
        )
    project = state["project"]
    resources(project, state["token"])
    require(
        state["daemon"] == read("docker", "info", "-f", "{{.ID}}"),
        "Docker daemon changed",
    )

    def compose(*args, capture=False):
        return run(directory / "compose", *args, capture=capture)

    compose("--profile", "setup", "config", "-q")
    if not compose("ps", "-q", "webmail", capture=True).strip():
        check_ports(state["ports"])
        compose("run", "--rm", "--no-deps", "provision")
    compose(
        "up",
        "--no-build",
        "--pull",
        "never",
        "-d",
        "--wait",
        "--wait-timeout",
        "90",
        "webmail",
    )
    compose("exec", "-T", "webmail", "/app/glass-dms", "--verify-storage")
    if state["admin"]:
        compose(
            "exec",
            "-T",
            "webmail",
            "/app/glass-dms",
            "--check-recipient",
            state["admin"],
        )
    (directory / "installed").touch()
    print(f"Ready on 127.0.0.1:{state['ports']['WEB_PORT']}. Configure an HTTPS proxy.")
    if state["admin"]:
        print(
            f"Sign in as {state['admin']} using {directory}/keys/password and open /admin."
        )
        print(
            "Replace the temporary 30-day certificate before public use. External sending is off."
        )
    print(f"Back up {directory}/keys/sync.key separately. Keep it private.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--project", default="glass-dms")
    parser.add_argument("--mode", choices=["native", "provider"])
    parser.add_argument("--host")
    parser.add_argument("--admin")
    parser.add_argument("--web-port", type=int, default=8890)
    parser.add_argument(
        "--mail-port", type=int, help="First of eight consecutive native ports"
    )
    parser.add_argument(
        "--image", help="Trusted digest reference, otherwise build from source"
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="Preflight only")
    mode.add_argument(
        "--resume", action="store_true", help="Continue an interrupted install"
    )
    args = parser.parse_args()
    os.umask(0o077)
    directory = args.directory.absolute()
    require(not any(c in str(directory) for c in "\n\r:$"), "Invalid directory path")
    require(
        not directory.is_symlink() and not directory.resolve().is_relative_to(ROOT),
        "Use a private installation directory outside the checkout",
    )
    parent = directory.parent.resolve(strict=True)
    preflight(parent, not args.image and not args.resume)
    if args.resume:
        info = directory.stat()
        require(
            stat.S_ISDIR(info.st_mode)
            and info.st_uid == os.getuid()
            and not info.st_mode & 0o077,
            "Expected a private directory owned by the installer user",
        )
    else:
        ports = validate(args)
        resources(args.project)
        check_ports(ports)
        require(
            not directory.exists(),
            "Destination must not exist. Use --resume for an interrupted install.",
        )
        if args.mode == "native":
            run("openssl", "version", capture=True)
        print(
            f"Preflight passed for {args.mode} project {args.project}. Loopback ports {list(ports.values())}"
        )
        if args.check:
            return
        with tempfile.TemporaryDirectory(dir=parent) as tmp:
            prepare(Path(tmp), args, ports)
            os.rename(tmp, directory)
    for path in (directory / "keys", directory / "state.json"):
        require(
            not path.is_symlink()
            and path.stat().st_uid == os.getuid()
            and not path.stat().st_mode & 0o077,
            f"Unsafe permissions on {path}",
        )
    with (directory / "state.json").open() as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        start(directory)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        sys.exit(f"Installation stopped. {exc}")
