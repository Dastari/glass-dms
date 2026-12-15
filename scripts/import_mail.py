"""Copy IMAPS, Maildir++, mbox or EML messages into an existing mailbox."""

import argparse
import getpass
import hashlib
import mailbox
import os
import ssl
from collections import Counter
from contextlib import contextmanager
from datetime import UTC, datetime
from email.parser import BytesHeaderParser
from email.utils import parsedate_to_datetime
from pathlib import Path

from imapclient import IMAPClient
from local import STATE

FLAGS = {"S": b"\\Seen", "R": b"\\Answered", "F": b"\\Flagged", "D": b"\\Draft"}
ALLOWED = set(FLAGS.values())
MARKER = "X-Glass-Import-ID"


@contextmanager
def connect(host, port, user, variable, local=False):
    client = IMAPClient(
        host,
        port=port,
        ssl_context=ssl._create_unverified_context()
        if local
        else ssl.create_default_context(),
        timeout=60,
    )
    try:
        if local:
            der = ssl.PEM_cert_to_DER_cert((STATE / "native" / "cert.pem").read_text())
            if client.socket().getpeercert(binary_form=True) != der:
                raise RuntimeError("Sandbox certificate changed")
        client.login(
            user,
            os.getenv(variable) or getpass.getpass(f"Password for {user} on {host}: "),
        )
        yield client
    finally:
        client.shutdown()


def remote_messages(args):
    with connect(
        args.source_host, args.source_port, args.source_user, "SOURCE_PASSWORD"
    ) as source:
        for attributes, delimiter, folder in source.list_folders():
            if b"\\noselect" in {v.lower() for v in attributes}:
                continue
            source.select_folder(folder, readonly=True)
            name = folder.replace(delimiter.decode(), "/") if delimiter else folder
            for uid in source.search(["ALL"]):
                data = source.fetch(
                    [uid], ["BODY.PEEK[]", "FLAGS", "INTERNALDATE"]
                ).get(uid)
                if data and b"\\Deleted" not in data[b"FLAGS"]:
                    yield (
                        name,
                        data[b"BODY[]"],
                        ALLOWED.intersection(data[b"FLAGS"]),
                        data[b"INTERNALDATE"],
                    )


def files(path):
    if path.is_dir():
        if not (path / "cur").is_dir():
            raise ValueError("Supply the Maildir root containing cur/ and new/")
        for directory in [path, *sorted(path.glob(".*"))]:
            if not (directory / "cur").is_dir():
                continue
            folder = (
                "INBOX" if directory == path else directory.name[1:].replace(".", "/")
            )
            for sub in ("cur", "new"):
                for file in (directory / sub).glob("*"):
                    if file.is_file() and not file.is_symlink():
                        flags = file.name.partition(":2,")[2]
                        if "T" not in flags:
                            yield (
                                folder,
                                file.read_bytes(),
                                [FLAGS[k] for k in flags if k in FLAGS],
                                datetime.fromtimestamp(
                                    file.stat().st_mtime, UTC
                                ),
                            )
    elif path.suffix.lower() == ".eml":
        yield "INBOX", path.read_bytes(), [], None
    else:
        box = mailbox.mbox(path, create=False)
        try:
            for key in box.iterkeys():
                flags = box[key].get_flags()
                if "D" not in flags:
                    yield (
                        "INBOX",
                        box.get_bytes(key),
                        [
                            v
                            for k, v in {
                                "R": b"\\Seen",
                                "A": b"\\Answered",
                                "F": b"\\Flagged",
                            }.items()
                            if k in flags
                        ],
                        None,
                    )
        finally:
            box.close()


def imported_ids(client):
    count = Counter()
    ids = client.search(["ALL"])
    for offset in range(0, len(ids), 250):
        headers = client.fetch(
            ids[offset : offset + 250], ["BODY.PEEK[HEADER.FIELDS (X-Glass-Import-ID)]"]
        )
        for row in headers.values():
            header = row[b"BODY[HEADER.FIELDS (X-GLASS-IMPORT-ID)]"]
            marker = BytesHeaderParser().parsebytes(header).get(MARKER)
            if marker:
                count[marker] += 1
    return count


def copy_mail(client, messages, prefix):
    folders = client.list_folders()
    separator = next((d.decode() for _, d, _ in folders if d), "/")
    known = {f for _, _, f in folders}
    roles = {
        flag.decode().lower(): name for flags, _, name in folders for flag in flags
    }
    defaults = {
        "sent": "\\sent",
        "sent items": "\\sent",
        "trash": "\\trash",
        "deleted items": "\\trash",
        "drafts": "\\drafts",
        "spam": "\\junk",
        "junk": "\\junk",
        "archive": "\\archive",
    }
    copied = skipped = 0
    active = None
    seen = Counter()
    for folder, raw, flags, date in messages:
        name = (
            roles.get(defaults.get(folder.lower()), folder)
            if not prefix
            else prefix + "/" + folder
        )
        name = name.replace("/", separator)
        if active != name:
            if name not in known:
                client.create_folder(name)
                known.add(name)
            client.select_folder(name)
            existing = imported_ids(client)
            active = name
        fingerprint = hashlib.sha256(raw).hexdigest()
        seen[name, fingerprint] += 1
        if existing[fingerprint] >= seen[name, fingerprint]:
            skipped += 1
            continue
        if date is None:
            try:
                date = parsedate_to_datetime(
                    BytesHeaderParser().parsebytes(raw).get("Date", "")
                )
            except (ValueError, TypeError, OverflowError):
                date = None
        client.append(
            name,
            f"{MARKER}: {fingerprint}\r\n".encode() + raw,
            flags=list(flags),
            msg_time=date,
        )
        copied += 1
    print("Imported", copied, "· Already present", skipped)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination")
    parser.add_argument(
        "--target-host", help="TLS hostname. Defaults to the local sandbox."
    )
    parser.add_argument("--target-port", type=int, default=993)
    parser.add_argument("--prefix", default="")
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--path", type=Path)
    source.add_argument("--source-host")
    parser.add_argument("--source-user")
    parser.add_argument("--source-port", type=int, default=993)
    args = parser.parse_args()
    if args.source_host and not args.source_user:
        parser.error("--source-user is required")
    if (
        args.source_host
        and args.source_host == args.target_host
        and args.source_user == args.destination
    ):
        parser.error("Choose distinct source and destination accounts")
    with connect(
        args.target_host or "127.0.0.1",
        args.target_port if args.target_host else 10993,
        args.destination,
        "TARGET_PASSWORD",
        local=not args.target_host,
    ) as target:
        copy_mail(
            target,
            files(args.path) if args.path else remote_messages(args),
            args.prefix,
        )
