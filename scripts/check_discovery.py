"""Verify Glass DMS client setup using a fictitious mailbox and no credentials."""

import argparse
import plistlib
import urllib.parse
import urllib.request
from xml.etree import ElementTree

from check_public_mail import fqdn


def check(domain, host, *, local=None, pop=False):
    address = "setup-check@" + domain
    config = local or "https://autoconfig." + domain
    outlook = local or "https://autodiscover." + domain

    def fetch(url, body=None, content="text/xml"):
        request = urllib.request.Request(url, body, {"Content-Type": content})
        with urllib.request.urlopen(request, timeout=10) as response:
            assert response.geturl() == url, "Unexpected redirect"
            data = response.read(65536)
            assert len(data) < 65536
            return data, response.headers

    for path in ["/mail/config-v1.1.xml", "/.well-known/autoconfig/mail/config-v1.1.xml"]:
        data, _ = fetch(config + path + "?emailaddress=" + urllib.parse.quote(address))
        provider = ElementTree.fromstring(data).find("emailProvider")
        assert provider is not None and provider.findtext("domain") == domain
        incoming = [("imap", "993", "SSL")]
        if pop:
            incoming.append(("pop3", "995", "SSL"))
        for tag, expected in [
            ("incomingServer", incoming),
            ("outgoingServer", [("smtp", "465", "SSL"), ("smtp", "587", "STARTTLS")]),
        ]:
            servers = provider.findall(tag)
            assert [(s.get("type"), s.findtext("port"), s.findtext("socketType"))
                    for s in servers] == expected, path
            for server in servers:
                assert server.findtext("hostname") == host
                assert server.findtext("username") == "%EMAILADDRESS%"
        print("PASS", path)

    body = f"""<Autodiscover xmlns="http://schemas.microsoft.com/exchange/autodiscover/outlook/requestschema/2006">
    <Request><EMailAddress>{address}</EMailAddress>
    <AcceptableResponseSchema>http://schemas.microsoft.com/exchange/autodiscover/outlook/responseschema/2006a</AcceptableResponseSchema>
    </Request></Autodiscover>""".encode()
    for path in ["/autodiscover/autodiscover.xml", "/Autodiscover/Autodiscover.xml"]:
        data, _ = fetch(outlook + path, body)
        protocols = ElementTree.fromstring(data).findall(".//{*}Protocol")
        expected = {"IMAP": "993", "SMTP": "465"}
        if pop:
            expected["POP3"] = "995"
        assert {p.findtext("{*}Type"): p.findtext("{*}Port") for p in protocols} == expected
        for protocol in protocols:
            assert protocol.findtext("{*}Server") == host
            assert protocol.findtext("{*}LoginName") == address
            assert protocol.findtext("{*}SSL") == "on"
            assert protocol.findtext("{*}AuthRequired") == "on"
        print("PASS", path)

    data, headers = fetch(
        config + "/email.mobileconfig",
        urllib.parse.urlencode({"email": address}).encode(),
        "application/x-www-form-urlencoded",
    )
    assert headers.get_content_type() == "application/x-apple-aspen-config"
    assert "no-store" in headers["Cache-Control"]
    profile = plistlib.loads(data)
    assert profile["PayloadType"] == "Configuration"
    (mail,) = profile["PayloadContent"]
    assert mail["PayloadType"] == "com.apple.mail.managed"
    assert mail["EmailAddress"] == address and mail["EmailAccountType"] == "EmailTypeIMAP"
    assert mail["OutgoingPasswordSameAsIncomingPassword"] is True
    for direction, port in [("Incoming", 993), ("Outgoing", 465)]:
        prefix = direction + "MailServer"
        assert mail[prefix + "HostName"] == host
        assert mail[prefix + "PortNumber"] == port
        assert mail[prefix + "UseSSL"] is True
        assert mail[prefix + "Username"] == address
        assert mail[prefix + "Authentication"] == "EmailAuthPassword"
        assert direction + "Password" not in mail
    print("PASS Apple Mail profile")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--domain", type=fqdn, required=True)
    parser.add_argument("--host", type=fqdn, required=True)
    parser.add_argument("--pop", action="store_true")
    args = parser.parse_args()
    check(args.domain, args.host, pop=args.pop)
