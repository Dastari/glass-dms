"""Run the private Glass DMS sandbox with local TLS and persistent volumes."""

import hashlib
import json
import os
import secrets
import ssl
import subprocess

from local import ADMIN, HOST, ROOT, STATE


def main():
    os.umask(0o077)
    keys = STATE / "native"
    keys.mkdir(parents=True, exist_ok=True)
    if not ADMIN.exists():
        ADMIN.write_text(
            json.dumps(
                {"username": "admin@glass.test", "secret": secrets.token_urlsafe(32)}
            )
        )
    credentials = json.loads(ADMIN.read_text())
    assert credentials["username"] == "admin@glass.test"
    (keys / "password").write_text(credentials["secret"])
    if not (keys / "sync.key").exists():
        (keys / "sync.key").write_bytes(secrets.token_bytes(32))
    cert = keys / "cert.pem"
    if not cert.exists():
        subprocess.run(
            [
                "openssl",
                "req",
                "-x509",
                "-nodes",
                "-newkey",
                "rsa:3072",
                "-days",
                "365",
                "-subj",
                "/CN=" + HOST,
                "-addext",
                "subjectAltName=DNS:" + HOST,
                "-keyout",
                keys / "key.pem",
                "-out",
                cert,
            ],
            check=True,
            stderr=subprocess.PIPE,
        )
    pin = hashlib.sha256(ssl.PEM_cert_to_DER_cert(cert.read_text())).hexdigest()
    env = dict(
        os.environ,
        MAIL_HOST=HOST,
        GLASS_ADMINS=credentials["username"],
        GLASS_BOOTSTRAP_EMAIL=credentials["username"],
        GLASS_KEYS=str(keys),
        MAIL_CERT_SHA256=pin,
        GLASS_OUTBOUND="0",
        GLASS_SANDBOX="1",
        COOKIE_SECURE="0",
        MAIL_BIND="127.0.0.1",
        IMAP_STARTTLS_PORT="10143",
        POP_STARTTLS_PORT="10110",
        MX_PORT="10025",
        IMAPS_PORT="10993",
        SUBMISSIONS_PORT="10465",
        SUBMISSION_PORT="10587",
        POP3S_PORT="10995",
        DISCOVERY_PORT="10443",
        WEB_PORT="8890",
        SMTP2GO_PASSWORD="",
        SMTP2GO_USERNAME="",
        SMTP2GO_API_KEY="",
    )

    def run(*args):
        subprocess.run(
            [
                "docker",
                "compose",
                "--env-file",
                "/dev/null",
                "-p",
                "glass-native",
                "-f",
                "compose.yaml",
                "-f",
                "compose.native.yaml",
                *args,
            ],
            check=True,
            cwd=ROOT,
            env=env,
        )

    run("build", "webmail")
    run("run", "--rm", "--no-deps", "provision")
    run("up", "-d", "--wait", "--force-recreate", "webmail")
    print("Native Glass Mail is running at http://localhost:8890")


if __name__ == "__main__":
    main()
