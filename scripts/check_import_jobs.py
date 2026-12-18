"""Run after local.py. Exercise recovery in a disposable loopback-only container."""

import hashlib
import imaplib
import json
import ssl
import subprocess
import time
import urllib.request
from uuid import uuid4

import check_local as sandbox
from local import ADMIN, HOST, STATE


def check():
    sandbox.login()
    assert sandbox.request("session")["sandbox"]
    password = json.loads(ADMIN.read_text())["secret"]
    ctx = ssl.create_default_context(cafile=str(STATE / "native/cert.pem"))
    # Connect over loopback with the dedicated sandbox certificate as trust root.
    ctx.check_hostname = False
    with imaplib.IMAP4_SSL("127.0.0.1", 19993, ssl_context=ctx) as conn:
        conn.login(sandbox.address, password)
        for i in range(105):
            raw = f"From: me@example.org\r\nSubject: import {i}\r\n\r\nBody"
            assert conn.append("INBOX", None, None, raw.encode())[0] == "OK"

    def api(path, **body):
        req = urllib.request.Request(
            sandbox.base_url + path,
            json.dumps(body).encode(),
            headers={
                "Cookie": sandbox.cookie,
                "X-Glass-Mail": "1",
                "X-Glass-Identity": sandbox.request("session")["identity"],
                "Content-Type": "application/json",
            },
        )
        with urllib.request.urlopen(req, timeout=30) as response:
            return json.load(response)

    def pull(action, **values):
        return api("sources", action=action, **values)["entries"][0]

    for proto, port in [("imap", 10993), ("pop", 10995)]:
        target = "import_" + proto
        job = pull(
            "add", protocol=proto, host=f"{HOST}:{port}", remote="INBOX",
            local=target, username=sandbox.address, secret=password, once=True,
        )
        for _ in range(120):
            row = pull("list")
            if row["copied"] >= 100:
                break
            assert row["state"] != "retry", row
            time.sleep(0.2)
        assert row["copied"] == 100, row
        assert pull("pause", id=job["id"])["state"] == "paused"
        subprocess.run(["docker", "restart", name], check=True)
        ready()
        assert pull("list")["state"] == "paused"
        pull("resume", id=job["id"])
        for _ in range(50):
            row = pull("list")
            if row["state"] == "complete":
                break
            time.sleep(0.3)
        assert row["state"] == "complete" and row["copied"] == 105, row
        assert sandbox.request("messages?folder=" + target)["total"] == 105
        assert not api("sources", action="remove", id=job["id"])["entries"]
        print(proto, "pause, restart, resume and counts passed")

    host = f"{HOST}:10993"
    box = dict(email="other@example.test", protocol="imap")
    api("mailboxes", action="external", server=host, **box,
        username=sandbox.address, password=password)
    api("folder-mapping", mailboxEmail=box["email"], mailboxProtocol="imap",
        mapping={"sent": "import_imap", "junk": "import_pop"})
    rows = api("mailboxes", action="folders", **box)
    assert [f["name"] for f in rows if f["role"] == "sent"] == ["import_imap"]
    assert [f["name"] for f in rows if f["role"] == "junk"] == ["import_pop"]
    src = dict(host=host, username=sandbox.address, secret=password)
    assert len(api("sources", action="discover", **src)) > 3
    rows = api("sources", action="add", **src, protocol="imap", once=True,
               remote="INBOX", local="INBOX", folders=["Sent", "Drafts"])["entries"]
    assert len(rows) == 2
    for _ in range(40):
        if all(x["state"] == "complete" for x in api("sources", action="list")["entries"]):
            break
        time.sleep(0.3)
    else:
        raise RuntimeError("Multi-folder import did not complete")
    print("IMAP mapping, discovery and multi-folder import passed")


def ready():
    for _ in range(50):
        try:
            with urllib.request.urlopen("http://127.0.0.1:18893/healthz", timeout=2):
                return
        except OSError:
            time.sleep(0.2)
    raise RuntimeError("Sandbox did not start")


if __name__ == "__main__":
    name = "glass-job-check-" + uuid4().hex
    sandbox.base_url = "http://127.0.0.1:18893/api/"
    cert = (STATE / "native/cert.pem").read_text()
    pin = hashlib.sha256(ssl.PEM_cert_to_DER_cert(cert)).hexdigest()
    settings = [
        "GLASS_NATIVE=1", "GLASS_SANDBOX=1", "COOKIE_SECURE=0",
        "GLASS_BOOTSTRAP_EMAIL=" + sandbox.address, "GLASS_ADMINS=" + sandbox.address,
        "MAIL_HOST=" + HOST, "MAIL_CERT_SHA256=" + pin,
        "GLASS_SYNC_KEY_FILE=/run/glass/sync.key", "GLASS_PASSWORD_FILE=/run/glass/password",
        "GLASS_TLS_CERT=/run/glass/cert.pem", "GLASS_TLS_KEY=/run/glass/key.pem",
        "SSL_CERT_FILE=/run/glass/cert.pem", f"IMPORT_HOSTS={HOST}:10993,{HOST}:10995",
    ]
    subprocess.run([
        "docker", "run", "-d", "--rm", "--name", name, "--add-host", HOST + ":127.0.0.1",
        "-v", "glass-native_credentials:/run/glass:ro",
        *["--env=" + s for s in settings],
        "-p", "127.0.0.1:18893:8080", "-p", "127.0.0.1:19993:10993", "glass-dms:local",
    ], check=True)
    try:
        ready()
        check()
    finally:
        subprocess.run(["docker", "stop", name], check=True)
