"""Opt-in native Compose upgrades from SSH-signed, stable Glass DMS releases."""

import argparse
import fcntl
import json
import os
import re
import subprocess
import tempfile
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REPO = "Dastari/glass-dms"


def run(*args):
    return subprocess.check_output(args, text=True).strip()


def version(tag):
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
        raise ValueError("Expected a stable vX.Y.Z release")
    return tuple(map(int, tag[1:].split(".")))


def candidate(tag, signers):
    version(tag)
    if not signers.is_file():
        raise RuntimeError("Configure trusted release SSH signers first")
    with tempfile.TemporaryDirectory() as directory:
        run("git", "init", "-q", directory)
        git = ("git", "-C", directory)
        ref = "refs/tags/" + tag
        run(
            *git,
            "fetch",
            "-q",
            "--depth=1",
            "--no-tags",
            f"https://github.com/{REPO}.git",
            f"{ref}:{ref}",
        )
        signed = run(*git, "cat-file", "tag", ref)
        headers = signed.split("\n\n", 1)[0].splitlines()
        if (
            f"tag {tag}" not in headers
            or "type commit" not in headers
            or not signed.endswith("-----END SSH SIGNATURE-----")
            or signed.count("-----BEGIN ") != 1
            or "\n-----BEGIN SSH SIGNATURE-----\n" not in signed
        ):
            raise RuntimeError("Requires an SSH-signed annotated release tag")
        run(
            *git,
            "-c",
            "gpg.ssh.allowedSignersFile=" + str(signers.resolve()),
            "-c",
            "gpg.minTrustLevel=fully",
            "verify-tag",
            ref,
        )
        run(*git, "checkout", "-q", "--detach", ref)
        image = "glass-dms:" + tag
        subprocess.run(
            ["docker", "build", "--pull", "-t", image, directory], check=True
        )
        return run("docker", "image", "inspect", "-f", "{{.Id}}", image)


def write(path, value):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(value))
    tmp.replace(path)


def deploy(compose, directory, previous, image, tag):
    overlay = directory / "release.json"
    # A local tag keeps the rollback image reachable through normal image pruning.
    run("docker", "tag", previous["image"], "glass-dms:rollback-" + directory.name)

    def start(target):
        write(overlay, {"services": {"webmail": {"image": target}}})
        subprocess.run(
            [
                *compose,
                "-f",
                overlay,
                "up",
                "-d",
                "--no-build",
                "--pull",
                "never",
                "--wait",
                "--wait-timeout",
                "120",
                "--force-recreate",
                "webmail",
            ],
            check=True,
        )

    write(directory / "previous.json", previous)
    try:
        start(image)
    except BaseException:
        (directory / "paused").touch()
        start(previous["image"])
        raise
    write(directory / "current.json", {"image": image, "tag": tag})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["check", "update", "rollback"])
    parser.add_argument("--project", required=True)
    args = parser.parse_args()
    if not re.fullmatch("[a-z0-9][a-z0-9_-]{0,60}", args.project):
        parser.error("Invalid Compose project")
    os.chdir(ROOT)
    os.umask(0o077)
    directory = ROOT / ".releases" / args.project
    directory.mkdir(exist_ok=True, parents=True)
    lock = (directory / "lock").open("a")
    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    compose = (
        "docker",
        "compose",
        "-p",
        args.project,
        "-f",
        "compose.yaml",
        "-f",
        "compose.native.yaml",
    )
    if (directory / "acme").exists():
        compose += ("-f", "compose.acme.yaml")
    container = run(*compose, "ps", "-q", "webmail")
    if not container:
        raise RuntimeError("Start the native deployment first")
    image = run("docker", "inspect", "-f", "{{.Image}}", container)
    current = directory / "current.json"
    previous = (
        json.loads(current.read_text())
        if current.exists()
        else {"tag": None, "image": image}
    )
    if previous["image"] != image:
        raise RuntimeError(
            "Running image differs from recorded deployment. Review manually."
        )
    paused = directory / "paused"
    if args.action == "rollback":
        restore = json.loads((directory / "previous.json").read_text())
        paused.touch()
        deploy(compose, directory, previous, restore["image"], restore["tag"])
        return
    try:
        with urllib.request.urlopen(
            f"https://api.github.com/repos/{REPO}/releases/latest", timeout=20
        ) as response:
            release = json.load(response)
    except urllib.error.HTTPError as e:
        if e.code != 404:
            raise
        print("No published stable release found")
        return
    if release["draft"] or release["prerelease"]:
        raise RuntimeError("Expected a published stable release")
    tag = release["tag_name"]
    print("Current", previous["tag"] or image, "Latest", tag)
    if previous["tag"] and version(tag) <= version(previous["tag"]):
        return
    version(tag)
    if args.action == "check" or paused.exists():
        print("No changes applied")
        return
    new = candidate(tag, directory / "allowed_signers")
    deploy(compose, directory, previous, new, tag)


if __name__ == "__main__":
    main()
