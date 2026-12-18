"""Exercise scoped device access in the loopback native sandbox."""
from base64 import b64encode
import json
from urllib.request import Request, urlopen
from urllib.error import HTTPError
from uuid import uuid4
from xml.etree import ElementTree as ET

import check_local as local


def test():
    local.login()
    identity = local.request("session")["identity"]
    base = "http://127.0.0.1:8890"

    def web(op, **fields):
        req = Request(base + "/api/" + op, json.dumps(fields).encode(),
                      {"Content-Type": "application/json", "X-Glass-Identity": identity,
                       "Cookie": local.cookie, "X-Glass-Mail": "1"})
        with urlopen(req, timeout=10) as reply:
            return json.load(reply)

    for kind, scope, folder, other in [
        ("event", "CalDAV", "calendars", "addressbooks"),
        ("contact", "CardDAV", "addressbooks", "calendars")
    ]:
        uid = str(uuid4())
        credential = web("preferences", action="app-password-create", email=local.address,
                         currentPassword=json.loads(local.ADMIN.read_text())["secret"],
                         label=uid, **{scope: True})
        auth = b64encode((local.address + ":" + credential["secret"]).encode()).decode()

        def dav(method, path, status, data="", **headers):
            req = Request(base + "/dav/" + path, data.encode() if data else None,
                          {"Authorization": "Basic " + auth, **headers}, method=method)
            try:
                reply = urlopen(req, timeout=10)
            except HTTPError as e:
                reply = e
            with reply:
                assert reply.code == status, (method, path, reply.code)
                return reply.read().decode(), reply.headers.get("ETag")

        device = next(i for i in web("preferences", action="app-passwords")["devices"]
                      if i["label"] == uid)
        try:
            root = ET.fromstring(dav("PROPFIND", "", 207, Depth="1")[0])
            assert root.find(".//{DAV:}current-user-principal/{DAV:}href") is not None
            dav("PROPFIND", other + "/default/", 404)
            collection = folder + "/default/"
            path = collection + uid + (".ics" if kind == "event" else ".vcf")
            if kind == "event":
                data = f"BEGIN:VCALENDAR\nVERSION:2.0\nBEGIN:VEVENT\nUID:{uid}\nSUMMARY:One & two\nDTSTART:20261101T093000Z\nDTEND:20261101T103000Z\nEND:VEVENT\nEND:VCALENDAR\n"
                ns, report, prop = "urn:ietf:params:xml:ns:caldav", "calendar", "calendar-data"
            else:
                data = f"BEGIN:VCARD\nVERSION:3.0\nUID:{uid}\nFN:One & two\nEMAIL:a@example.test\nEND:VCARD\n"
                ns, report, prop = "urn:ietf:params:xml:ns:carddav", "addressbook", "address-data"
            data = data.replace("\n", "\r\n")
            def sync(token="", status=207):
                report_body = f'<d:sync-collection xmlns:d="DAV:"><d:sync-token>{token}</d:sync-token><d:sync-level>1</d:sync-level><d:prop><d:getetag/></d:prop></d:sync-collection>'
                doc = ET.fromstring(dav("REPORT", collection, status, report_body)[0])
                return doc.findtext("{DAV:}sync-token"), doc.findall("{DAV:}response")

            sync("invalid", 403)
            initial, _ = sync()
            assert initial
            _, etag = dav("PUT", path, 201, data, **{"If-None-Match": "*"})
            token, changed = sync(initial)
            assert token != initial and len(changed) == 1
            assert changed[0].findtext("{DAV:}href") == "/dav/" + path
            assert sync(token) == (token, [])
            assert etag and dav("GET", path, 200)[0] == data
            dav("PUT", path, 412, data, **{"If-None-Match": "*"})
            dav("DELETE", path, 412, **{"If-Match": '"stale"'})
            for mode in ["multiget", "query"]:
                href = f"<d:href>/dav/{path}</d:href>" if mode == "multiget" else ""
                body = f'<m:{report}-{mode} xmlns:m="{ns}" xmlns:d="DAV:"><d:prop><d:getetag/><m:{prop}/></d:prop>{href}</m:{report}-{mode}>'
                result = ET.fromstring(dav("REPORT", collection, 207, body)[0])
                assert data in [p.text for p in result.iter("{"+ns+"}"+prop)]
            items = web("organizer", kind=kind, action="list")
            item = next(i for i in items if i["id"] == uid)
            assert item["davRaw"] == data and item["davTag"] == etag
            new = {"id": uid, "name": "Updated", "start": "2026-11-01T09:30", "end": "2026-11-01T10:30"}
            web("organizer", action="save", kind=kind, items=[new], tag=etag,
                raw=data.replace("One & two", "Updated"))
            text, tag = dav("GET", path, 200)
            assert "Updated" in text and tag != etag
            dav("DELETE", path, 204, **{"If-Match": tag})
            _, removed = sync(token)
            assert len(removed) == 1 and "404" in removed[0].findtext("{DAV:}status")
            assert all(i["id"] != uid for i in web("organizer", action="list", kind=kind))
        finally:
            web("preferences", action="app-password-revoke", id=device["id"])
        dav("PROPFIND", "", 401)
        auth = b64encode((local.address + ":" + json.loads(local.ADMIN.read_text())["secret"]).encode()).decode()
        dav("PROPFIND", collection, 207, Depth="0")
        if kind == "event":
            # Check Glass-created categories in the actual calendar served to devices.
            new["group"] = "Household"
            rows = web("organizer", action="save", kind=kind, items=[new])
            item = next(i for i in rows if i["id"] == uid)
            try:
                report_body = f'<c:calendar-query xmlns:c="{ns}" xmlns:d="DAV:"><d:prop><c:calendar-data/></d:prop></c:calendar-query>'
                report_xml = dav("REPORT", collection, 207, report_body)[0]
                assert "CATEGORIES:Household" in report_xml
            finally:
                web("organizer", action="delete", kind=kind, id=uid, tag=item["davTag"])
        try:
            web("dav", action="endpoint", kind=kind)
            raise AssertionError("hosted mailbox accepted external discovery")
        except HTTPError as e:
            assert e.code == 400
        print(scope, "discovery, scope, round trip, conflicts and revocation passed")


if __name__ == "__main__":
    test()
