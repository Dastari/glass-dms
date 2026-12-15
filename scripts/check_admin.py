"""Provision and remove a random domain and mailbox in the loopback sandbox."""

import json
import os
import secrets
import time
import urllib.error
import urllib.request
from email.message import EmailMessage
from email.policy import SMTP
from uuid import uuid4

import check_local
from check_local import login, request


def main():
    if os.getenv("GLASS_ADMIN_URL"):
        raise SystemExit("This check is only for the local sandbox.")
    login()
    session = request("session")

    def admin(action, endpoint="admin", **data):
        req = urllib.request.Request(
            check_local.base_url + endpoint,
            json.dumps(dict(action=action, **data)).encode(),
            headers={
                "Cookie": check_local.cookie,
                "X-Glass-Mail": "1",
                "X-Glass-Identity": session["identity"],
                "Content-Type": "application/json",
            },
        )
        with urllib.request.urlopen(req, timeout=45) as r:
            return json.load(r)

    domain = "admin-" + uuid4().hex + ".test"
    addr = "réader@" + domain
    pwd = secrets.token_urlsafe(22)
    assert session["admin"]
    assert admin("summary")["host"] == "mail.glass.test"
    assert not admin("summary")["setupComplete"]
    admin("setup-complete")
    assert admin("summary")["setupComplete"]
    admin("alias-add", id=session["email"], address="ops@glass.test")
    admin("alias-remove", id=session["email"], alias="ops@glass.test")
    keys = [
        "GODADDY_PAT",
        "CLOUDFLARE_API_TOKEN",
        "SMTP2GO_API_KEY",
        "SMTP2GO_USERNAME",
        "SMTP2GO_PASSWORD",
        "OPENAI_API_KEY",
        "TYPESAFE_API_KEY",
    ]
    secrets_by_name = {key: secrets.token_urlsafe(26) for key in keys}
    admin(
        "settings-save",
        values={
            **secrets_by_name,
            "GLASS_OUTBOUND": "0",
            "IMPORT_HOSTS": "mail.source.test",
        },
    )
    state = admin("summary")
    assert not state["outbound"] and state["importHosts"] == ["mail.source.test"]
    assert all(
        state["credentials"][key] and secrets_by_name[key] not in json.dumps(state)
        for key in keys
    )
    for provider in ("godaddy", "cloudflare", "off"):
        admin("settings-save", values={"ACME_PROVIDER": provider})
        assert admin("summary")["acme"]["provider"] == provider
    admin("settings-save", values={**{key: "" for key in keys}, "IMPORT_HOSTS": None})
    assert not any(admin("summary")["credentials"].values())
    admin(
        "save",
        endpoint="preferences",
        appearance={"mode": "dark", "palette": "emerald"},
    )
    assert admin("get", endpoint="preferences")["appearance"]["palette"] == "emerald"
    print(
        "Encrypted delivery overrides, key redaction, clearing and account preferences passed"
    )
    admin("domain-add", domain=domain)
    d = next(x for x in admin("summary")["domains"] if x["name"] == domain)
    print("added domain", d["dkim"])
    admin("domain-state", domain=domain, enabled=False)
    admin("domain-state", domain=domain, enabled=True)
    admin(
        "account-add",
        address=addr,
        description="Test user",
        password=pwd,
        quota=12345678,
    )

    def account():
        return next(x for x in admin("summary")["accounts"] if x["address"] == addr)

    aid = account()["id"]
    assert account()["quota"] == 12345678
    admin("account-role", id=aid, admin=True)
    assert account()["role"] == "Admin"
    acting_password = json.loads(check_local.ADMIN.read_text())["secret"]
    for target, supplied in [
        (aid, "wrong-password"),
        (session["email"], acting_password),
    ]:
        try:
            admin("password", id=target, password=pwd, currentPassword=supplied)
            raise AssertionError("Unsafe password reset succeeded")
        except urllib.error.HTTPError as exc:
            assert exc.code == 403
    pwd = secrets.token_urlsafe(22)
    admin("password", id=aid, password=pwd, currentPassword=acting_password)
    assert account()["role"] == "Admin"
    actor_cookie = check_local.cookie
    check_local.cookie = ""
    request("login", {"email": addr, "password": pwd})
    target_cookie = check_local.cookie
    check_local.cookie = actor_cookie
    print("Administrator reset, reauthentication and sign-in passed")
    admin("account-role", id=aid, admin=False)
    assert account()["role"] == "User"
    print("Administrator grant and revocation passed")
    admin("redirect", id=aid, address=session["email"])
    assert account()["redirect"] == session["email"]
    admin("redirect", id=aid, address="")
    assert account()["redirect"] is None
    admin("account-edit", id=aid, description="Test", quota=23456789)
    assert account()["quota"] == 23456789
    print("quota passed")
    admin("alias-add", id=aid, address="alias@" + domain)
    alias = account()["aliases"][0]
    admin("alias-remove", id=aid, alias=alias["id"])
    assert not account()["aliases"]
    print("aliases passed")
    pwd = secrets.token_urlsafe(22)
    admin("password", id=aid, password=pwd, currentPassword=acting_password)
    check_local.cookie = target_cookie
    try:
        request("session")
        raise AssertionError("Session survived administrator reset")
    except urllib.error.HTTPError as exc:
        assert exc.code == 401
    finally:
        check_local.cookie = actor_cookie
    msg = EmailMessage(policy=SMTP)
    msg["From"] = "test@glass.test"
    msg["To"] = addr
    msg["Subject"] = "Import check"
    msg.set_content("Test body")
    boundary = uuid4().hex

    def run_import():
        parts = []
        for k, v in {
            "action": "import",
            "folder": "Imported",
            "address": addr,
            "password": pwd,
        }.items():
            parts.append(
                f'--{boundary}\r\nContent-Disposition: form-data; name="{k}"\r\n\r\n{v}\r\n'.encode()
            )
        parts.append(
            f'--{boundary}\r\nContent-Disposition: form-data; name="files"; filename="test.eml"\r\nContent-Type: message/rfc822\r\n\r\n'.encode()
            + msg.as_bytes()
            + f"\r\n--{boundary}--\r\n".encode()
        )
        req = urllib.request.Request(
            check_local.base_url + "admin",
            b"".join(parts),
            headers={
                "Cookie": check_local.cookie,
                "X-Glass-Mail": "1",
                "X-Glass-Identity": session["identity"],
                "Content-Type": "multipart/form-data; boundary=" + boundary,
            },
        )
        with urllib.request.urlopen(req) as resp:
            return json.load(resp)

    assert run_import()["copied"] == 1
    assert run_import()["skipped"] == 1
    print("repeated import passed")

    def pull(action, **data):
        return admin(action, endpoint="sources", **data)["entries"]

    source = pull(
        "add",
        host="mail.glass.test:10993",
        username=addr,
        secret=pwd,
        remote="Imported",
        local="Synced",
    )[0]
    assert "secret" not in source
    for attempt in range(2):
        if attempt:
            pull("sync", id=source["id"])
        for _ in range(40):
            row = pull("list")[0]
            assert not row["error"], "IMAP retrieval failed"
            if not row["queued"]:
                break
            time.sleep(0.25)
        assert row["last"] and (not row["queued"])
        synced = request("messages?folder=Synced")
        assert synced["total"] == 1 and synced["items"][0]["subject"] == "Import check"
    assert pull("remove", id=source["id"]) == []
    assert request("messages?folder=Synced")["total"] == 1
    print("Scheduled IMAP retrieval, deduplication and local retention passed")
    linked = {"endpoint": "mailboxes", "email": addr, "protocol": "imap"}
    admin("add", password=pwd, **linked)
    try:
        login()
        session.update(request("session"))
        assert any(m["email"] == addr for m in session["mailboxes"])
        msg = {
            "From": addr,
            "fromProtocol": "imap",
            "To": check_local.address,
            "Bcc": addr,
            "Subject": "Linked sender " + uuid4().hex,
            "body": "text",
            "html": "<p><strong>text</strong></p>",
            "id": uuid4().hex,
        }
        request("send", msg)
        ref = check_local.wait_for_message(msg["Subject"])
        detail = request("message?" + urllib.parse.urlencode(ref))
        assert detail["sender"] == addr and (not detail["bcc"]) and detail["html"]
        admin("switch", **linked)
        session.update(request("session"))
        assert session["email"] == addr and (not session["admin"])
        assert session["primaryEmail"] == check_local.address
        assert admin("get", endpoint="preferences")["appearance"]["mode"] == "dark"
        admin(
            "save",
            endpoint="mailbox-settings",
            displayName="Example Reader",
            replyTo="reply@glass.test",
            signature="Local signature",
        )
        assert request("session")["settings"]["signature"] == "Local signature"
        assert request("messages?folder=Imported")["total"] == 1
        check_local.wait_for_message(msg["Subject"])
    finally:
        session.update(request("session"))
        admin("remove", **linked)
        session.update(request("session"))
    assert session["admin"] and session["email"] == check_local.address
    try:
        request("send", dict(msg, id=uuid4().hex))
        raise AssertionError("Unlinked mailbox was permitted to send")
    except urllib.error.HTTPError as e:
        assert e.code == 403
    source = pull(
        "add",
        protocol="pop",
        host="mail.glass.test:10995",
        username=addr,
        secret=pwd,
        local="Copies",
    )[0]
    assert source["protocol"] == "pop" and "secret" not in source
    for attempt in range(2):
        if attempt:
            pull("sync", id=source["id"])
        for _ in range(50):
            row = pull("list")[0]
            assert not row["error"], "POP retrieval failed"
            if not row["queued"]:
                break
            time.sleep(0.25)
        assert row["last"] and (not row["queued"])
        copied = request("messages?folder=Copies")
        assert sum(m["subject"] == msg["Subject"] for m in copied["items"]) == 1
    assert pull("remove", id=source["id"]) == []
    assert request("messages?folder=Copies")["total"] == copied["total"]
    print("Scheduled POP retrieval, deduplication and local retention passed")
    assert request("session")["settings"]["signature"] == ""
    print("Linked mailbox persistence, From, Bcc, switching and removal passed")
    request("logout", {})
    request("login", {"email": addr, "password": pwd, "protocol": "imap"})
    session.update(request("session"))
    assert not session["admin"]
    assert session["settings"]["displayName"] == "Example Reader"
    assert admin("get", endpoint="preferences")["appearance"] is None
    check_local.wait_for_message(msg["Subject"])
    query = urllib.parse.urlencode(
        {"identity": session["identity"], "folder": "Imported"}
    )
    with urllib.request.urlopen(
        urllib.request.Request(
            check_local.base_url + "mailbox-export?" + query,
            headers={"Cookie": check_local.cookie},
        )
    ) as resp:
        assert b"Subject: Import check" in resp.read()
    print("User isolation, linked profile and mailbox export passed")
    try:
        admin("summary")
        raise AssertionError("unexpected admin")
    except urllib.error.HTTPError as e:
        assert e.code == 403
    assert request("messages?folder=Imported")["items"][0]["subject"] == "Import check"
    request("logout", {})
    print("ordinary mailbox, admin denial & imported folder passed")
    request("login", {"email": addr, "password": pwd})
    session.update(request("session"))
    secondary = {"email": addr, "protocol": "pop", "endpoint": "mailboxes"}
    admin("add", password=pwd, **secondary)
    updated = secrets.token_urlsafe(24)
    admin("password", endpoint="preferences", currentPassword=pwd, password=updated)
    try:
        request("session")
        raise AssertionError("Session survived password change")
    except urllib.error.HTTPError as exc:
        assert exc.code == 401
    request("login", {"email": addr, "password": updated})
    session.update(request("session"))
    admin("switch", **secondary)
    assert request("session")["protocol"] == "pop"
    request("logout", {})
    print("Password update, session revocation and linked credential rotation passed")


if __name__ == "__main__":
    import runpy

    runpy.run_module("check_native_admin", run_name="__main__")
