#!/usr/bin/env python3
"""Certbot DNS-01 hook for one dedicated GoDaddy challenge name."""

import json
import os
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def record_path(zone, hostname):
    if not all(
        re.fullmatch(r"[a-z0-9-]+(?:\.[a-z0-9-]+)+", n) for n in (zone, hostname)
    ):
        raise ValueError("Expected ASCII domain names")
    if hostname != zone and not hostname.endswith("." + zone):
        raise ValueError("Challenge outside configured zone")
    label = ("_acme-challenge." + hostname).removesuffix("." + zone)
    return f"https://api.godaddy.com/v1/domains/{zone}/records/TXT/{label}"


def authorization(text):
    credentials = text.strip().splitlines()
    if not all(
        v and v.isascii() and v.isprintable() and not any(c.isspace() for c in v)
        for v in credentials
    ):
        raise ValueError("Invalid GoDaddy credentials")
    if len(credentials) == 1:
        return "Bearer " + credentials[0]
    if len(credentials) == 2:
        return "sso-key " + ":".join(credentials)
    raise ValueError("Expected a GoDaddy PAT or two classic credential lines")


def api(method, body=None):
    auth = authorization(Path("/run/provider").read_text())
    url = record_path(os.environ["DNS_ZONE"], os.environ["MAIL_NAME"])
    req = urllib.request.Request(
        url,
        method=method,
        data=json.dumps(body).encode() if body else None,
        headers={
            "Authorization": auth,
            "Content-Type": "application/json",
            "Accept": "application/json",
        },
    )
    try:
        with urllib.request.build_opener(NoRedirect).open(req, timeout=25) as res:
            if method == "GET":
                rows = json.load(res)
                if not isinstance(rows, list):
                    raise ValueError("Unexpected DNS response")
                return [r["data"] for r in rows]
    except urllib.error.HTTPError as e:
        raise RuntimeError(f"GoDaddy DNS {method} failed (HTTP {e.code})") from None


def visible(name, token):
    query = urllib.parse.urlencode({"name": "_acme-challenge." + name, "type": "TXT"})
    try:
        for resolver in (
            "https://dns.google/resolve",
            "https://cloudflare-dns.com/dns-query",
        ):
            request = urllib.request.Request(
                resolver + "?" + query, headers={"Accept": "application/dns-json"}
            )
            with urllib.request.urlopen(request, timeout=10) as res:
                if not any(
                    item["type"] == 16 and item["data"].strip('"') == token
                    for item in json.load(res).get("Answer", [])
                ):
                    return False
        return True
    except (OSError, ValueError):
        return False


def hook(action):
    name = os.environ["MAIL_NAME"]
    if action == "check":
        api("GET")
        return
    token = os.environ["CERTBOT_VALIDATION"]
    if (
        os.getenv("CERTBOT_IDENTIFIER") or os.getenv("CERTBOT_DOMAIN")
    ) != name or not re.fullmatch("[a-zA-Z0-9_-]{43}", token):
        raise ValueError("Unexpected ACME challenge")
    rows = api("GET")
    if action == "cleanup":
        if rows == [token]:
            api("DELETE")
        elif token in rows:
            raise RuntimeError(
                "Shared challenge detected. Review the TXT records manually."
            )
        return
    if action != "auth" or (rows and rows != [token]):
        raise RuntimeError("Challenge TXT already in use. Refusing to overwrite it.")
    if not rows:
        api("PUT", [{"data": token, "ttl": 600}])
    # Allow authoritative replicas to converge before priming recursive caches.
    time.sleep(90)
    until = time.monotonic() + 900
    while time.monotonic() < until:
        time.sleep(15)
        if visible(name, token):
            return
    raise RuntimeError("DNS propagation timed out")


if __name__ == "__main__":
    hook(sys.argv[1])
