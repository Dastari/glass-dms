"""Check IMAP date paging against a throwaway folder in the loopback sandbox."""

import imaplib
import json
import ssl
from uuid import uuid4

import check_local


def main():
    check_local.login()
    credentials = json.loads(check_local.ADMIN.read_text())
    folder = "Window-" + uuid4().hex
    with imaplib.IMAP4_SSL(
        "127.0.0.1", 10993, ssl_context=ssl._create_unverified_context()
    ) as client:
        client.login(check_local.address, credentials["secret"])
        assert client.create(folder)[0] == "OK"
        try:
            for n in range(53):
                message = f"From: sender@glass.test\r\nSubject: Row {n}\r\n\r\nExample\r\n"
                assert client.append(folder, None, None, message.encode())[0] == "OK"
            for order in ("newest", "oldest"):
                subjects = []
                for index in range(2):
                    page = check_local.request(
                        f"messages?folder={folder}&view=all&sort={order}&page={index}"
                    )
                    assert page["total"] == 53
                    subjects.extend(item["subject"] for item in page["items"])
                expected = [f"Row {n}" for n in range(53)]
                if order == "newest":
                    expected.reverse()
                assert subjects == expected
            print("Native IMAP first and partial final pages passed in both orders")
        finally:
            assert client.delete(folder)[0] == "OK"


if __name__ == "__main__":
    main()
