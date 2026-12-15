"""Restart only the private loopback sandbox and verify session continuity."""
import subprocess
import time
from urllib.error import HTTPError, URLError

import check_local as client

client.login()
before = client.request("session")
assert before["sandbox"] and before["native"]
cookie = client.cookie
subprocess.run(["docker", "restart", "glass-native-webmail-1"], check=True)
for attempt in range(30):
    try:
        after = client.request("session")
        break
    except HTTPError:
        raise
    except (URLError, ConnectionError):
        time.sleep(1)
else:
    raise RuntimeError("Sandbox failed to restart")
assert before["identity"] == after["identity"]
assert before["mailboxes"] == after["mailboxes"]
assert client.request("messages?folder=INBOX")["generation"]
client.request("logout", {})
client.cookie = cookie
try:
    client.request("session")
except HTTPError as e:
    assert e.code == 401
else:
    raise AssertionError("Revoked cookie accepted")
print("Container restart, restored identity, inbox read and logout revocation passed")
