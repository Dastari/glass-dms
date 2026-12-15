"""Exercise administrative changes on a disposable native server."""

import base64
import hashlib
import json
import os
import secrets
import smtplib
import ssl
import subprocess
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from uuid import uuid4

import check_admin
import check_local
from local import STATE


def check_mailbox_ownership(smtp_port):
    request = check_local.request
    check_local.login()
    admin_cookie = check_local.cookie
    admin_id = request("session")["identity"]

    def admin(action, **values):
        req = urllib.request.Request(
            check_local.base_url + "admin",
            json.dumps(dict(action=action, **values)).encode(),
            headers={
                "Cookie": admin_cookie,
                "X-Glass-Mail": "1",
                "X-Glass-Identity": admin_id,
                "Content-Type": "application/json",
            },
        )
        with urllib.request.urlopen(req, timeout=30) as response:
            return json.load(response)

    def denied(status, path, fields):
        try:
            request(path, fields)
        except urllib.error.HTTPError as exc:
            assert exc.code == status, (path, exc.code)
        else:
            raise AssertionError("Unexpected success at " + path)

    def mailbox(action, email, **values):
        return request(
            "mailboxes", dict(action=action, email=email, protocol="imap", **values)
        )

    domain = "owned-" + uuid4().hex + ".test"
    login = uuid4().hex + "@outside.test"
    first = "work@" + domain
    second = "personal@" + domain
    user_secret = secrets.token_urlsafe(24)
    mailbox_secret = secrets.token_urlsafe(24)
    admin("domain-add", domain=domain)
    admin("login-add", address=login, password=user_secret, domains=[domain])
    check_local.cookie = ""
    request("login", {"email": login, "password": user_secret})
    session = request("session")
    assert session["protocol"] == "account" and not session["mailboxes"]
    assert session["domains"] == [domain] and not session["admin"]
    # Verify consent URLs and session binding locally. No real provider
    # requests or user credentials are needed to exercise cancellation.
    origin = check_local.base_url.removesuffix("/api/")
    redirect = origin + "/api/oauth-callback"
    client_secret = secrets.token_urlsafe(32)
    values = {
        "GOOGLE_CLIENT_ID": "fake-google-id",
        "GOOGLE_CLIENT_SECRET": client_secret,
        "MICROSOFT_CLIENT_ID": "fake-microsoft-id",
        "MICROSOFT_CLIENT_SECRET": client_secret,
        "OAUTH_REDIRECT_URI": redirect,
    }
    admin("settings-save", values=values)
    assert request("session")["oauth"] == ["google", "microsoft"]
    for provider, host, protocol in (
        ("google", "accounts.google.com", "imap"),
        ("microsoft", "login.microsoftonline.com", "pop"),
    ):
        data = {
            "action": "oauth",
            "provider": provider,
            "email": login,
            "protocol": protocol,
        }
        denied(400, "mailboxes", data)  # Missing origin
        req = urllib.request.Request(
            check_local.base_url + "mailboxes",
            json.dumps(data).encode(),
            headers={
                "Cookie": check_local.cookie,
                "X-Glass-Identity": session["identity"],
                "Origin": origin,
                "Content-Type": "application/json",
                "X-Glass-Mail": "1",
            },
        )
        with urllib.request.urlopen(req, timeout=10) as response:
            url = json.load(response)["url"]
        assert client_secret not in url
        endpoint = urllib.parse.urlsplit(url)
        assert endpoint.scheme == "https" and endpoint.netloc == host
        args = urllib.parse.parse_qs(endpoint.query)
        assert args["redirect_uri"] == [redirect] and args["login_hint"] == [login]
        assert args["code_challenge_method"] == ["S256"] and "code_verifier" not in args
        cancel = {"state": args["state"][0]}
        user_cookie = check_local.cookie
        check_local.cookie = admin_cookie
        denied(403, "oauth-finish", cancel)
        check_local.cookie = user_cookie
        denied(400, "oauth-finish", cancel)
        denied(403, "oauth-finish", cancel)
    admin("settings-save", values=dict.fromkeys(values))
    assert request("session")["mailboxes"] == []
    print(
        "OAuth provider configuration, PKCE, session binding, cancellation and replay passed"
    )
    denied(
        400,
        "mailboxes",
        {
            "action": "create",
            "email": "blocked@glass.test",
            "protocol": "imap",
            "password": mailbox_secret,
        },
    )
    for address in (first, second):
        mailbox("create", address, password=mailbox_secret)
    denied(401, "login", {"email": first, "password": mailbox_secret})
    mailbox("switch", first)
    assert any(f["name"] == "Archive" for f in mailbox("folders", second))
    # A settings dialog for a linked mailbox must never alter the active one.
    target_settings = {"mailboxEmail": second, "mailboxProtocol": "imap"}

    def route(action="routing", address="", target=second):
        return request(
            "mailbox-settings",
            {
                "action": action,
                "address": address,
                "mailboxEmail": target,
                "mailboxProtocol": "imap",
            },
        )

    alias = "orders@" + second.split("@")[1]
    assert first in route()["targets"]
    assert alias in route("alias-add", alias)["aliases"]
    assert route("forward", first)["forward"] == first
    for action, address, target, status in [
        ("forward", second, first, 400),
        ("forward", "outside@example.org", second, 403),
        ("alias-add", "orders@glass.test", second, 400),
        ("alias-add", first, second, 409),
        ("alias-remove", alias, first, 404),
    ]:
        denied(
            status,
            "mailbox-settings",
            {
                "action": action,
                "address": address,
                "mailboxEmail": target,
                "mailboxProtocol": "imap",
            },
        )
    assert route("forward")["forward"] is None
    assert not route("alias-remove", alias)["aliases"]
    # Use the non-admin session to upload a 16px PNG for the inactive mailbox.
    boundary = uuid4().hex
    logo = dict(domain="sender.example", **target_settings)
    payload = b"".join(
        f'--{boundary}\r\nContent-Disposition: form-data; name="{key}"\r\n\r\n{value}\r\n'.encode()
        for key, value in dict(action="brand-set", **logo).items()
    )
    payload += (
        f'--{boundary}\r\nContent-Disposition: form-data; name="files"; filename="logo.png"\r\nContent-Type: image/png\r\n\r\n'.encode()
        + base64.b64decode(
            "iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAAAAAA6mKC9AAAADUlEQVR4nGNgGAXIAAABEAABoJMRpQAAAABJRU5ErkJggg=="
        )
        + f"\r\n--{boundary}--\r\n".encode()
    )
    upload = urllib.request.Request(
        check_local.base_url + "mailbox-settings",
        payload,
        headers={
            "Cookie": check_local.cookie,
            "X-Glass-Mail": "1",
            "X-Glass-Identity": request("session")["identity"],
            "Content-Type": f"multipart/form-data; boundary={boundary}",
        },
    )
    with urllib.request.urlopen(upload, timeout=30) as response:
        assert json.load(response)["ok"]
    assert request(
        "mailbox-settings", dict(action="brand-list", **target_settings)
    ) == ["sender.example"]
    assert request("mailbox-settings", dict(action="brand-get", **logo)).startswith(
        "iVBOR"
    )
    assert request("mailbox-settings", {"action": "brand-list"}) == []
    denied(
        403,
        "mailbox-settings",
        dict(logo, action="brand-remove", mailboxEmail="admin@glass.test"),
    )
    request("mailbox-settings", dict(action="brand-remove", **logo))
    assert (
        request("mailbox-settings", dict(action="brand-list", **target_settings)) == []
    )
    print("Mailbox-scoped sender logo upload, preview, isolation and removal passed")
    profile = {
        "action": "save",
        "displayName": "Second mailbox",
        "replyTo": "",
        "signature": "",
    }
    request("mailbox-settings", dict(profile, **target_settings))
    assert (
        request("mailbox-settings", dict(action="profile", **target_settings))[
            "displayName"
        ]
        == "Second mailbox"
    )
    assert request("session")["email"] == first
    assert not request("session")["settings"]["displayName"]
    denied(403, "mailbox-settings", dict(profile, mailboxEmail=second))
    denied(
        403,
        "mailbox-settings",
        dict(profile, mailboxEmail="admin@glass.test", mailboxProtocol="imap"),
    )
    denied(
        403,
        "sources",
        {"action": "list", "mailboxEmail": second, "mailboxProtocol": "pop"},
    )
    assert request("sources", dict(action="list", **target_settings))["entries"] == []
    assert any(
        row["value"] == "INBOX"
        for row in request(
            "mailbox-settings", dict(action="folders", **target_settings)
        )
    )
    print(
        "Linked mailbox configuration scope, access checks and inactive profile passed"
    )
    subject = "Cross-mailbox " + uuid4().hex
    msg = {
        "From": first,
        "fromProtocol": "imap",
        "To": first,
        "Subject": subject,
        "body": "test message",
        "id": uuid4().hex,
    }
    request("send", msg)
    ref = check_local.wait_for_message(subject)
    args = {"folder": "INBOX", "generation": ref["generation"], "ids": [ref["id"]]}
    mailbox("transfer", second, copy=True, dest="Archive", **args)
    assert request("messages?folder=INBOX")["total"] == 1
    mailbox("transfer", second, copy=False, dest="INBOX", **args)
    assert request("messages?folder=INBOX")["total"] == 0
    mailbox("switch", second)
    for folder in ("INBOX", "Archive"):
        assert request("messages?folder=" + folder)["items"][0]["subject"] == subject

    assert request("vip", {"address": first.upper(), "enabled": True}) == [first]
    vip = request("smart?view=vip&q=test%20message&sort=oldest")
    assert vip["generation"] == "smart" and vip["total"] == 2
    references = {
        json.loads(row["id"])[0]: json.loads(row["id"]) for row in vip["items"]
    }
    assert set(references) == {"INBOX", "Archive"}
    assert all(not row["seen"] and row["decisions"] == [] for row in vip["items"])
    folder, generation, uid = references["Archive"]
    target = {"folder": folder, "generation": generation, "id": uid}
    request("action", dict(target, action="flag"))
    flagged = request("smart?view=flagged")
    assert flagged["total"] == 1
    assert json.loads(flagged["items"][0]["id"]) == references["Archive"]
    assert request("messages?folder=Archive")["items"][0]["seen"] is False
    assert request("smart?view=counts") == {"flagged": 1, "vip": 2}
    request("action", dict(target, action="read"))
    assert request("smart?view=counts") == {"flagged": 1, "vip": 1}
    request("action", dict(target, action="unread"))
    request("action", dict(target, action="unflag"))
    assert request("smart?view=counts") == {"flagged": 0, "vip": 2}
    assert request("smart?view=flagged")["total"] == 0
    assert request("vip", {"address": first, "enabled": False}) == []
    print(
        "Cross-folder VIP and Flagged views, body search, stable source IDs and unread state passed"
    )

    # Only the disposable second mailbox is touched.
    assert request("messages?folder=Junk")["total"] == 0
    assert request("messages?folder=Trash")["total"] == 0
    assert request("folders", {"folder": "INBOX", "action": "cleanup"})["moved"] == 0
    request("action", dict(target, action="copy", dest="Junk"))
    emptied = request("folders", {"folder": "Junk", "action": "empty"})
    assert emptied["moved"] == 1 and emptied["dest"] == "Trash"
    assert request("messages?folder=Junk")["total"] == 0
    assert request("messages?folder=Trash")["items"][0]["subject"] == subject
    request("action", dict(target, action="copy", dest="Junk"))
    request("folders", {"folder": "Junk", "action": "empty-bypass"})
    assert request("messages?folder=Junk")["total"] == 0
    assert request("messages?folder=Trash")["total"] == 1
    for name in ("Trash/A", "Trash/A/B", "Trashcan"):
        request("folders", {"action": "create", "name": name})
        request("action", dict(target, action="copy", dest=name))
    request("folders", {"folder": "Trash", "action": "empty"})
    remaining = {row["name"] for row in request("folders")}
    assert {"Trash", "Trashcan"} <= remaining
    assert not {"Trash/A", "Trash/A/B"} & remaining
    assert request("messages?folder=Trashcan")["total"] == 1
    request("folders", {"action": "delete", "folder": "Trashcan"})
    assert request("messages?folder=Trash")["total"] == 0
    denied(403, "folders", {"folder": "INBOX", "action": "empty-bypass"})
    print("Junk to Trash, bypass, permanent empty and Inbox protection passed")

    # The existing login address and IMAP identity can match. The disposable
    # server stands in for an approved provider with a separate username.
    mailbox(
        "external",
        login,
        server="mail.glass.test:10993",
        username=second,
        password=mailbox_secret,
    )
    mailbox("switch", login)
    assert request("session")["remote"]
    external = request("messages?folder=INBOX")
    assert external["items"][0]["subject"] == subject
    mailbox(
        "transfer",
        first,
        copy=True,
        dest="Archive",
        folder="INBOX",
        generation=external["generation"],
        ids=[external["items"][0]["id"]],
    )
    mailbox("switch", first)
    assert request("messages?folder=Archive")["items"][0]["subject"] == subject
    mailbox("switch", second)

    rules = {
        "action": "save",
        "moveBlocked": True,
        "moveSpam": True,
        "deleteBlocked": False,
    }
    off = dict(rules, moveBlocked=False, moveSpam=False)
    denied(400, "behaviour", dict(rules, deleteBlocked=True))
    denied(
        403,
        "behaviour",
        {
            "action": "get",
            "mailboxEmail": "admin@glass.test",
            "mailboxProtocol": "imap",
        },
    )

    def block(enabled, shared):
        return request(
            "behaviour",
            {
                "action": "block" if enabled else "unblock",
                "address": first.upper(),
                "global": shared,
            },
        )

    def check_delivery(label, expected):
        request("send", dict(msg, To=second, Subject=label, id=uuid4().hex))
        for _ in range(20):
            inbox = request("messages?folder=INBOX")
            junk = request("messages?folder=Junk")
            if junk["total"] == expected and inbox["total"] == 1:
                break
            time.sleep(0.15)
        assert inbox["total"] == 1 and inbox["items"][0]["subject"] == subject
        assert junk["total"] == expected
        assert (label in [item["subject"] for item in junk["items"]]) == (
            label != "Drop"
        )

    mailbox("switch", login)
    block(True, False)
    request("behaviour", rules)
    check_delivery("Remote", 1)
    request("behaviour", off)
    block(False, False)

    # Exercise real UID STORE/COPY/MOVE through the external IMAP connection.
    custom = {
        "name": "Remote game store",
        "match": "all",
        "enabled": True,
        "conditions": [{"field": "subject", "op": "contains", "value": "game sale"}],
        "question": "",
        "branches": [
            {
                "answer": "",
                "threshold": 0,
                "actions": [
                    {"kind": "flag", "folder": ""},
                    {"kind": "read", "folder": ""},
                    {"kind": "copy", "folder": "Archive"},
                    {"kind": "junk", "folder": ""},
                ],
            }
        ],
    }

    def check_custom(label, expected):
        remote = request("behaviour", {"action": "get"})
        saved = request(
            "behaviour",
            {"action": "rules", "revision": remote["revision"], "rules": [custom]},
        )
        denied(
            409,
            "behaviour",
            {"action": "rules", "rules": [], "revision": remote["revision"]},
        )
        check_delivery("Game Sale", expected)
        for folder in ("Junk", "Archive"):
            result = request("messages?folder=" + folder)
            hits = [m for m in result["items"] if m["subject"] == "Game Sale"]
            assert len(hits) == 1 and hits[0]["seen"] and hits[0]["flagged"]
            if folder == "Archive":
                plan = request("process-plan", {"mode": "rules", "folder": folder})
                group = plan["groups"][0]
                assert hits[0]["id"] in group["ids"]
                run = {
                    "mode": "rules",
                    "folder": folder,
                    "generation": group["generation"],
                    "id": hits[0]["id"],
                    "revision": plan["revision"],
                }
                denied(409, "process", {**run, "revision": "stale"})
                assert request("process", run)["matched"]
                assert not any(
                    m["subject"] == "Game Sale"
                    for m in request("messages?folder=Archive")["items"]
                )
                folder = "Junk"
                result = request("messages?folder=Junk")
                hits = [m for m in result["items"] if m["subject"] == "Game Sale"]
                assert len(hits) == 1 and hits[0]["seen"] and hits[0]["flagged"]
            request(
                "action",
                {
                    "action": "delete",
                    "folder": folder,
                    "id": hits[0]["id"],
                    "generation": result["generation"],
                },
            )
        request(
            "behaviour", {"action": "rules", "revision": saved["revision"], "rules": []}
        )
        print(label, "rule flag, read, copy and move passed")

    check_custom("Remote IMAP", 2)

    def cross_rule(label, source_proto="imap", target=first, target_proto="imap"):
        source_email = request("session")["email"]
        incoming = first if source_email == first else second
        subject_line = "Transfer " + label
        target_pair = {"mailbox": target, "protocol": target_proto}
        actions = [
            {"kind": "read", "folder": ""},
            {"kind": "flag", "folder": ""},
            {"kind": "copy", "folder": "Archive", **target_pair},
            {"kind": "move", "folder": "Junk", **target_pair},
        ]
        rule = dict(
            custom,
            conditions=[{"field": "subject", "op": "equals", "value": subject_line}],
            branches=[{"answer": "", "threshold": 0, "actions": actions}],
        )
        before = request("behaviour", {"action": "get"})
        payload = {"action": "rules", "rules": [rule], "revision": before["revision"]}
        saved = request("behaviour", payload)
        request("send", dict(msg, To=incoming, Subject=subject_line, id=uuid4().hex))
        for _ in range(45):
            inbox = request("messages?folder=INBOX")
            if all(m["subject"] != subject_line for m in inbox["items"]):
                break
            time.sleep(0.15)
        else:
            raise AssertionError(label + " move was not applied")
        request(
            "behaviour", {"action": "rules", "revision": saved["revision"], "rules": []}
        )
        request(
            "mailboxes", {"action": "switch", "email": target, "protocol": target_proto}
        )
        for folder in ("Archive", "Junk"):
            page = request("messages?folder=" + folder)
            hits = [m for m in page["items"] if m["subject"] == subject_line]
            assert len(hits) == 1 and hits[0]["seen"] and hits[0]["flagged"], (
                label,
                folder,
            )
            request(
                "action",
                {
                    "action": "delete",
                    "folder": folder,
                    "id": hits[0]["id"],
                    "generation": page["generation"],
                },
            )
        request(
            "mailboxes",
            {"action": "switch", "email": source_email, "protocol": source_proto},
        )
        print("Cross-mailbox rule", label, "passed")

    cross_rule("linked IMAP to hosted")
    block(True, True)
    mailbox("switch", second)
    assert request("behaviour", rules)["blocked"] == [
        {"address": first, "global": True}
    ]
    check_delivery("Hosted", 2)
    request("behaviour", dict(off, deleteBlocked=True))
    check_delivery("Drop", 2)
    request("behaviour", off)
    block(False, True)
    request("folders", {"folder": "Junk", "action": "empty-bypass"})
    print("Scoped blocking, remote IMAP, hosted Junk and silent discard passed")

    check_custom("Hosted", 1)
    cross_rule("hosted to hosted")
    stats = request("behaviour", {"action": "usage"})
    assert stats["bytes"] > 0 and stats["messages"] >= 2
    report = admin("activity", q=second)
    assert report["total"] > 0 and any(
        x["event"] == "SMTP received" for x in report["events"]
    )
    assert any(
        x["email"] == second and x["bytes"] == stats["bytes"]
        for x in report["mailboxes"]
    )
    assert subject not in json.dumps(report)
    safe = {"action": "trust", "address": "EXAMPLE.ORG", "global": True}
    assert {"address": "example.org", "global": True} in request("behaviour", safe)[
        "safe"
    ]
    mailbox("switch", first)
    assert request("behaviour", {"action": "get"})["safe"]
    request("behaviour", dict(safe, action="untrust"))
    cross_rule("hosted to linked IMAP", target=login)
    mailbox("switch", second)
    # The same sign-in can also own a POP cache for the same address.
    pop_link = {"email": login, "protocol": "pop"}
    request(
        "mailboxes",
        dict(
            pop_link,
            action="external",
            username=second,
            server="mail.glass.test:10995",
            password=mailbox_secret,
        ),
    )
    request("mailboxes", dict(pop_link, action="switch"))
    assert request("messages?folder=INBOX")["items"][0]["subject"] == subject
    assert request("messages?folder=INBOX")["total"] == 1
    # Exercise registration against both hosted accounts and both external
    # protocols. Unsubscribe before any further mail enters the sandbox.
    key = request("push", {"action": "key"})["key"]
    assert len(base64.urlsafe_b64decode(key + "=")) == 65
    subscription = {
        "endpoint": "https://fcm.googleapis.com/fcm/send/" + uuid4().hex,
        "keys": {"auth": secrets.token_urlsafe(16), "p256dh": key},
    }
    assert (
        request("push", {"action": "subscribe", "subscription": subscription})["count"]
        == 4
    )
    request("push", {"action": "unsubscribe"})
    print("All-mailbox push registration and removal passed")
    block(True, False)
    request("behaviour", rules)
    check_delivery("POP local Junk", 1)
    request("behaviour", dict(off, deleteBlocked=True))
    check_delivery("Drop", 1)
    request("behaviour", off)
    block(False, False)
    check_custom("POP", 2)
    cross_rule("POP to hosted", source_proto="pop")
    mailbox("switch", first)
    cross_rule("hosted to POP", target=login, target_proto="pop")
    request("mailboxes", dict(pop_link, action="switch"))
    assert request("messages?folder=INBOX")["total"] == 1
    mailbox("switch", second)
    upstream = request("messages?folder=INBOX")
    assert {i["subject"] for i in upstream["items"]} == {
        subject,
        "POP local Junk",
        "Transfer POP to hosted",
        "Game Sale",
        "Drop",
    }
    for item in upstream["items"]:
        if item["subject"] != subject:
            request(
                "action",
                {
                    "action": "move",
                    "folder": "INBOX",
                    "generation": upstream["generation"],
                    "id": item["id"],
                    "dest": "Junk",
                },
            )
    request("folders", {"folder": "Junk", "action": "empty-bypass"})
    request("mailboxes", dict(pop_link, action="switch"))
    print("POP filtering and upstream retention passed")
    new_password = secrets.token_urlsafe(24)
    request(
        "preferences",
        {
            "action": "password",
            "currentPassword": user_secret,
            "password": new_password,
        },
    )
    check_local.cookie = ""
    request("login", {"email": login, "password": new_password})
    mailbox("switch", login)
    assert request("messages?folder=INBOX")["items"][0]["subject"] == subject
    request("mailboxes", dict(pop_link, action="switch"))
    assert request("messages?folder=INBOX")["total"] == 1
    request("mailboxes", dict(pop_link, action="remove"))
    mailbox("switch", second)
    print("Same-address IMAP and POP3, independent password rotation and unlink passed")

    def recipient_status():
        with smtplib.SMTP("127.0.0.1", smtp_port, timeout=10) as smtp:
            assert smtp.ehlo("client.test")[0] == 250
            assert smtp.mail("sender@outside.test")[0] == 250
            return smtp.rcpt(second)[0]

    assert recipient_status() == 250
    admin("user-domains", id=login, domains=[])
    assert recipient_status() == 550
    session = request("session")
    assert not session["domains"]
    disabled = {m["email"] for m in session["mailboxes"] if m["disabled"]}
    assert disabled == {first, second}
    assert request("messages?folder=INBOX")["items"][0]["subject"] == subject
    denied(403, "send", dict(msg, From=second, id=uuid4().hex))
    admin("user-domains", id=login, domains=[domain])
    assert recipient_status() == 250
    if os.environ.get("GLASS_TEST_BROWSER") == "1":
        subprocess.run(
            ["node", str(Path(__file__).resolve().parents[1] / "tests/linked.mjs")],
            input=json.dumps(
                {
                    "url": check_local.base_url.removesuffix("api/"),
                    "token": check_local.cookie.split("=", 1)[1],
                    "target": first,
                    "subject": subject,
                }
            ),
            text=True,
            check=True,
        )
    admin("account-disable", id=login)
    assert recipient_status() == 550
    denied(401, "session", None)
    denied(401, "login", {"email": login, "password": new_password})
    admin("account-enable", id=login)
    assert recipient_status() == 250
    request("login", {"email": login, "password": new_password})
    mailbox("switch", first)
    assert request("messages?folder=Archive")["items"][0]["subject"] == subject
    for target, typed, code in [
        (first, "wrong", 400),
        (login, login, 409),
        ("admin@glass.test", "admin@glass.test", 403),
    ]:
        try:
            admin("account-delete", id=target, confirm=typed)
        except urllib.error.HTTPError as e:
            assert e.code == code, (target, e.code)
        else:
            raise AssertionError("Unexpected deletion")
    for target in (first, second, login):
        admin("account-delete", id=target, confirm=target)
    assert recipient_status() == 550
    denied(401, "session", None)
    admin("login-add", address=login, password=new_password, domains=[domain])
    request("login", {"email": login, "password": new_password})
    assert not request("session")["mailboxes"]
    mailbox("create", first, password=mailbox_secret)
    mailbox("switch", first)
    assert not request("messages?folder=Archive")["items"]
    print(
        "Account suspension, reactivation, deletion protection and fresh storage passed"
    )
    request("logout", {})
    print(
        "Independent login, scoped mailboxes, external IMAP, copy, move and revocation passed"
    )


name = "glass-admin-check-" + uuid4().hex
pin = hashlib.sha256(
    ssl.PEM_cert_to_DER_cert((STATE / "native" / "cert.pem").read_text())
).hexdigest()
subprocess.run(
    [
        "docker",
        "run",
        "--rm",
        "-d",
        "--name",
        name,
        "-p",
        "127.0.0.1::8080",
        "-p",
        "127.0.0.1::10025",
        "--tmpfs",
        "/data:uid=10001,mode=700",
        "-v",
        "glass-native_credentials:/run/glass:ro",
        "-e",
        "GLASS_NATIVE=1",
        "--add-host",
        "mail.glass.test:127.0.0.1",
        "-e",
        "IMPORT_HOSTS=mail.glass.test:10993,mail.glass.test:10995",
        "-e",
        "SSL_CERT_FILE=/run/glass/cert.pem",
        "-e",
        "GLASS_SYNC_KEY_FILE=/run/glass/sync.key",
        "-e",
        "GLASS_ADMINS=admin@glass.test",
        "-e",
        "GLASS_BOOTSTRAP_EMAIL=admin@glass.test",
        "-e",
        "GLASS_PASSWORD_FILE=/run/glass/password",
        "-e",
        "GLASS_TLS_CERT=/run/glass/cert.pem",
        "-e",
        "GLASS_TLS_KEY=/run/glass/key.pem",
        "-e",
        "MAIL_HOST=mail.glass.test",
        "-e",
        "MAIL_CERT_SHA256=" + pin,
        "glass-dms:local",
    ],
    check=True,
    stdout=subprocess.PIPE,
)
try:
    address = subprocess.check_output(
        ["docker", "port", name, "8080/tcp"], text=True
    ).strip()
    assert address.startswith("127.0.0.1:")
    check_local.base_url = "http://" + address + "/api/"
    for _ in range(60):
        try:
            with urllib.request.urlopen(
                "http://" + address + "/healthz", timeout=2
            ) as res:
                if res.status == 200:
                    break
        except OSError:
            time.sleep(0.25)
    else:
        raise RuntimeError("Native test container failed to start")
    check_admin.main()
    inbound = subprocess.check_output(
        ["docker", "port", name, "10025/tcp"], text=True
    ).strip()
    assert inbound.startswith("127.0.0.1:")
    check_mailbox_ownership(int(inbound.rsplit(":", 1)[1]))
finally:
    subprocess.run(
        ["docker", "stop", "-t", "1", name], check=True, stdout=subprocess.PIPE
    )
