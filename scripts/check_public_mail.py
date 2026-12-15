"""Check one owned Glass DMS mail exchange from an independent network."""

import argparse
import concurrent.futures
import ipaddress
import json
import re
import socket
import ssl
import sys
import urllib.parse
import urllib.request

SERVICES = {
    25: "MX",
    465: "Submission",
    587: "Submission",
    993: "IMAP",
    995: "POP3",
    143: "IMAP",
    110: "POP3",
}
TIMEOUT = 8


def fqdn(value):
    name = value.removesuffix(".").encode("idna").decode().lower()
    if (
        len(name) > 253
        or "." not in name
        or name.split(".")[-1].isdigit()
        or not all(
            re.fullmatch("[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?", label)
            for label in name.split(".")
        )
    ):
        raise ValueError("Expected a fully qualified DNS name")
    return name


def dns(name, kind):
    query = urllib.parse.urlencode({"name": name, "type": kind})
    with urllib.request.urlopen(
        "https://dns.google/resolve?" + query, timeout=TIMEOUT
    ) as response:
        data = json.load(response)
    if data["Status"] != 0:
        raise ValueError(f"{name} DNS failure ({data['Status']})")
    return [
        r["data"]
        for r in data.get("Answer", [])
        if r["type"] == kind and r["name"].rstrip(".").lower() == name
    ]


def addresses(domain, host):
    records = dns(domain, 15)
    if not records:
        raise ValueError("No explicit MX record. Check the hosted domain.")
    targets = set()
    for record in records:
        priority, target = record.split()
        if target == ".":
            raise ValueError("Null MX declares that this domain does not accept mail")
        target = fqdn(target)
        print("MX", int(priority), target)
        targets.add(target)
    if host not in targets:
        raise ValueError("Expected server is absent from public MX records")
    if len(targets) > 1:
        print("Only checking", host, "· repeat with each other MX you operate")
    ips = [ipaddress.ip_address(v) for kind in (1, 28) for v in dns(host, kind)]
    if not ips or any(
        not ip.is_global
        or ip.is_multicast
        or ip.is_reserved
        or getattr(ip, "ipv4_mapped", None)
        for ip in ips
    ):
        raise ValueError("Expected public A/AAAA records directly on the MX hostname")
    return ips


def expect(sock, prefix):
    # Avoid buffering across the STARTTLS boundary.
    line = b""
    while not line.endswith(b"\n") and len(line) < 2048:
        byte = sock.recv(1)
        if not byte:
            break
        line += byte
    if not line.upper().startswith(prefix) or not line.endswith(b"\n"):
        raise ValueError("Unexpected or missing protocol response")
    return line.upper()


def probe(host, ip, port):
    stage = "TCP"
    label = f"{ip} {SERVICES[port]} {port}"
    try:
        ctx = ssl.create_default_context()
        with socket.create_connection((str(ip), port), timeout=TIMEOUT) as raw:
            sock = raw
            if port in (465, 993, 995):
                stage = "TLS"
                sock = ctx.wrap_socket(raw, server_hostname=host)
            with sock:
                stage = "greeting"
                if port in (25, 465, 587):
                    for _ in range(32):
                        if expect(sock, b"220")[3:4] == b" ":
                            break
                    else:
                        raise ValueError("Invalid greeting")
                    stage = "EHLO"
                    sock.sendall(b"EHLO check.invalid\r\n")
                    starttls = False
                    for _ in range(64):
                        reply = expect(sock, b"250")
                        starttls |= reply[4:].strip() == b"STARTTLS"
                        if reply[3:4] == b" ":
                            break
                    else:
                        raise ValueError("Invalid EHLO")
                    if port != 465:
                        stage = "STARTTLS"
                        if not starttls:
                            raise ValueError("Not advertised")
                        sock.sendall(b"STARTTLS\r\n")
                        expect(sock, b"220 ")
                elif port in (143, 993):
                    expect(sock, b"* OK")
                    if port == 143:
                        stage = "STARTTLS"
                        sock.sendall(b"a STARTTLS\r\n")
                        expect(sock, b"A OK")
                else:
                    expect(sock, b"+OK")
                    if port == 110:
                        stage = "STLS"
                        sock.sendall(b"STLS\r\n")
                        expect(sock, b"+OK")
                if sock is raw:
                    stage = "TLS"
                    with ctx.wrap_socket(sock, server_hostname=host) as secure:
                        version = secure.version()
                else:
                    version = sock.version()
        return True, f"PASS {label} · {version}"
    except (OSError, ValueError) as exc:
        return False, f"FAIL {label} · {stage} · {exc}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--domain", required=True, type=fqdn)
    parser.add_argument(
        "--host", required=True, type=fqdn, help="Your expected public MX hostname"
    )
    parser.add_argument(
        "--services",
        default="25,465,587,993",
        help="Comma-separated expected services from 25,465,587,993,995,143,110",
    )
    args = parser.parse_args()
    ports = set(args.services.split(","))
    if not ports <= set(map(str, SERVICES)):
        parser.error("Unsupported mail service")
    try:
        ips = addresses(args.domain, args.host)
    except (OSError, ValueError, KeyError) as exc:
        print("DNS check failed:", exc, file=sys.stderr)
        return 1
    with concurrent.futures.ThreadPoolExecutor(max_workers=6) as pool:
        jobs = [
            pool.submit(probe, args.host, ip, p)
            for ip in ips
            for p in SERVICES
            if str(p) in ports
        ]
        results = [job.result() for job in jobs]
    for _, message in results:
        print(message)
    print(
        "This tests connectivity from this network only. No login or mail delivery attempted."
    )
    return int(any(not ok for ok, _ in results))


if __name__ == "__main__":
    sys.exit(main())
