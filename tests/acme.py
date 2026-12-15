"""Offline challenge scope, ownership and cleanup checks."""

import io
import json
import os
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "deploy/acme"))
import godaddy

TOKEN = "a" * 43


@patch.dict(
    os.environ,
    MAIL_NAME="mail.example.org",
    CERTBOT_IDENTIFIER="mail.example.org",
    CERTBOT_VALIDATION=TOKEN,
)
class Challenge(unittest.TestCase):
    def test_personal_access_token(self):
        self.assertEqual(godaddy.authorization("example-pat\n"), "Bearer example-pat")

    @patch("godaddy.urllib.request.urlopen")
    def test_both_resolvers_must_see_the_challenge(self, fetch):
        def answer(data):
            return io.BytesIO(
                json.dumps({"Answer": [{"type": 16, "data": data}]}).encode()
            )

        fetch.side_effect = [answer(TOKEN), answer("old"), answer(TOKEN), answer(TOKEN)]
        self.assertFalse(godaddy.visible("mail.example.org", TOKEN))
        self.assertTrue(godaddy.visible("mail.example.org", TOKEN))
        self.assertEqual(
            [call.args[0].host for call in fetch.call_args_list[:2]],
            ["dns.google", "cloudflare-dns.com"],
        )

    def test_names(self):
        url = godaddy.record_path("example.org", "mail.example.org")
        self.assertTrue(url.endswith("/example.org/records/TXT/_acme-challenge.mail"))
        self.assertTrue(
            godaddy.record_path("example.org", "example.org").endswith(
                "/TXT/_acme-challenge"
            )
        )
        with self.assertRaises(ValueError):
            godaddy.record_path("example.org", "badexample.org")

    @patch("godaddy.time.sleep")
    @patch("godaddy.visible", return_value=True)
    @patch("godaddy.api", return_value=[])
    def test_create(self, api, visible, _sleep):
        godaddy.hook("auth")
        api.assert_called_with("PUT", [{"data": TOKEN, "ttl": 600}])
        visible.assert_called_once_with("mail.example.org", TOKEN)

    @patch("godaddy.api", return_value=["unrelated"])
    def test_conflict(self, api):
        with self.assertRaises(RuntimeError):
            godaddy.hook("auth")
        godaddy.hook("cleanup")
        self.assertEqual([c.args for c in api.call_args_list], [("GET",), ("GET",)])

    @patch("godaddy.api", return_value=[TOKEN, "unrelated"])
    def test_shared(self, api):
        with self.assertRaises(RuntimeError):
            godaddy.hook("cleanup")
        api.assert_called_once_with("GET")

    @patch("godaddy.api", return_value=[TOKEN])
    def test_cleanup(self, api):
        godaddy.hook("cleanup")
        api.assert_called_with("DELETE")

    @patch("godaddy.api")
    def test_unexpected_domain(self, api):
        with (
            patch.dict(os.environ, CERTBOT_IDENTIFIER="other.example.org"),
            self.assertRaises(ValueError),
        ):
            godaddy.hook("auth")
        api.assert_not_called()


if __name__ == "__main__":
    unittest.main()
