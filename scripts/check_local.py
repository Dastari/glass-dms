"""Exercise only the loopback Glass Mail sandbox created by local.py."""

import json
import smtplib
import ssl
import time
import urllib.parse
import urllib.request
from uuid import uuid4
from xml.etree import ElementTree

from local import ADMIN

base_url = "http://127.0.0.1:8890/api/"
cookie = ""
address = "admin@glass.test"


def request(path, fields=None, form=False):
    global cookie
    body = None
    if fields is not None:
        body = (
            urllib.parse.urlencode(fields).encode()
            if form
            else json.dumps(fields).encode()
        )
    headers = {
        "Cookie": cookie,
        "X-Glass-Mail": "1",
        "Content-Type": "application/x-www-form-urlencoded"
        if form
        else "application/json",
    }
    if path in (
        "process",
        "process-plan",
        "push",
        "mailboxes",
        "preferences",
        "mailbox-settings",
        "sources",
        "behaviour",
    ):
        headers["X-Glass-Identity"] = request("session")["identity"]
    req = urllib.request.Request(base_url + path, body, headers)
    with urllib.request.urlopen(req, timeout=30) as response:
        if response.headers.get("Set-Cookie"):
            cookie = response.headers["Set-Cookie"].split(";")[0]
        return json.load(response)


def login():
    credentials = json.loads(ADMIN.read_text())
    assert credentials["username"] == address
    request(
        "login",
        {"email": address, "password": credentials["secret"]},
    )


def wait_for_message(subject):
    for _ in range(30):
        result = request("messages?folder=INBOX")
        for item in result["items"]:
            if item["subject"] == subject:
                return {
                    "folder": "INBOX",
                    "generation": result["generation"],
                    "id": item["id"],
                }
        time.sleep(1)
    raise RuntimeError("Local message did not arrive")


def folder_checks(ref):
    source = "A & B " + uuid4().hex[:10]
    renamed = "Résumé " + uuid4().hex[:10]

    def action(op, folder, name=""):
        return request("folders", {"action": op, "folder": folder, "name": name})

    def rows(folder):
        return request("messages?" + urllib.parse.urlencode({"folder": folder}))

    action("create", "", source)
    owned = {source, source + "/Child", renamed, renamed + "/Child"}
    try:
        action("create", "", source + "/Child")
        request("action", {**ref, "action": "copy", "dest": source})
        assert rows(source)["total"] == 1
        assert action("status", source)["total"] == 1
        if ref["generation"] != "pop":
            action("subscribe", source)
            assert next(f for f in request("folders") if f["name"] == source)[
                "subscribed"
            ]
            action("unsubscribe", source)
            assert not next(f for f in request("folders") if f["name"] == source)[
                "subscribed"
            ]
        action("rename", source, renamed)
        assert any(f["name"] == renamed + "/Child" for f in request("folders"))
        for op in ["unread", "read"]:
            action(op, renamed)
            assert rows(renamed)["items"][0]["seen"] == (op == "read")
        result = rows(renamed)
        request(
            "action",
            {
                "folder": renamed,
                "generation": result["generation"],
                "id": result["items"][0]["id"],
                "action": "move",
                "dest": renamed + "/Child",
            },
        )
        assert rows(renamed)["total"] == 0
        assert rows(renamed + "/Child")["total"] == 1
        action("empty", renamed + "/Child")
        assert rows(renamed + "/Child")["total"] == 0
    finally:
        for name in sorted(
            owned & {f["name"] for f in request("folders")}, key=len, reverse=True
        ):
            action("delete", name)
    print(
        "Folder status, hierarchy, Unicode, copy, rename, flags, move and empty passed"
    )


def discovery():
    context = ssl._create_unverified_context()
    url = "https://127.0.0.1:10443"
    for path in [
        "/mail/config-v1.1.xml",
        "/.well-known/autoconfig/mail/config-v1.1.xml",
    ]:
        with urllib.request.urlopen(
            url + path + "?emailaddress=" + address, context=context, timeout=10
        ) as response:
            document = ElementTree.parse(response)
            assert (
                document.find(".//incomingServer[@type='imap']/hostname").text
                == "mail.glass.test"
            )
    xml = b"""<Autodiscover xmlns="http://schemas.microsoft.com/exchange/autodiscover/outlook/requestschema/2006">
    <Request><EMailAddress>admin@glass.test</EMailAddress>
    <AcceptableResponseSchema>http://schemas.microsoft.com/exchange/autodiscover/outlook/responseschema/2006a</AcceptableResponseSchema>
    </Request></Autodiscover>"""
    req = urllib.request.Request(
        url + "/autodiscover/autodiscover.xml", xml, {"Content-Type": "text/xml"}
    )
    with urllib.request.urlopen(req, context=context, timeout=10) as response:
        doc = ElementTree.parse(response)
        assert {"IMAP", "SMTP"} <= {n.text for n in doc.findall(".//{*}Type")}


if __name__ == "__main__":
    discovery()
    with smtplib.SMTP("127.0.0.1", 10025, timeout=15) as smtp:
        smtp.ehlo("mail.sender.test")
        assert smtp.mail("sender@sender.test")[0] == 250
        assert smtp.rcpt("stranger@outside.test")[0] >= 500
        assert smtp.rcpt(address)[0] == 250
        smtp.rset()
    login()
    draft_id = uuid4().hex
    subject = "Local delivery check " + draft_id[:8]
    form = {
        "id": draft_id,
        "To": address,
        "Subject": subject,
        "body": "Hello from Glass Mail.",
    }
    assert not request("send", form, True)["warning"]
    assert "already sent" in request("send", form, True)["warning"]
    ref = wait_for_message(subject)
    assert "Glass Mail" in request("message?" + urllib.parse.urlencode(ref))["body"]
    download = urllib.request.Request(
        "http://127.0.0.1:8890/api/download?" + urllib.parse.urlencode(ref),
        headers={"Cookie": cookie},
    )
    with urllib.request.urlopen(download, timeout=10) as original:
        assert b"dkim-signature:" in original.read().lower()
    folder_checks(ref)
    request("action", {**ref, "action": "flag"})
    assert any(
        item["id"] == ref["id"]
        for item in request("messages?folder=INBOX&view=flagged")["items"]
    )
    link = {"email": address, "protocol": "pop"}
    new = not any(
        m["email"] == address and m["protocol"] == "pop"
        for m in request("session")["mailboxes"]
    )
    if new:
        request(
            "mailboxes",
            dict(link, action="add", password=json.loads(ADMIN.read_text())["secret"]),
        )
    try:
        request("mailboxes", dict(link, action="switch"))
        assert request("session")["protocol"] == "pop"
        folder_checks(wait_for_message(subject))
    finally:
        if new:
            request("mailboxes", dict(link, action="remove"))
        request("logout", {})
    print(
        "Autoconfig, Autodiscover, SMTP, retry protection, IMAP flags and POP3 passed."
    )
