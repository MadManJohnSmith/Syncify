"""Tests de scripts/debug_snapshot.py (instantánea de diagnóstico para agentes).

La instantánea lee datos personales del usuario: lo que se prueba aquí es que
nada identificable sale sin redactar, que la BD se abre en solo lectura, que
un esquema distinto no la rompe y que el tipo de letra se clasifica bien.
Todo sobre fixtures en un directorio temporal; sin red.
"""

import importlib.util
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]


def _load():
    spec = importlib.util.spec_from_file_location("debug_snapshot", REPO_ROOT / "scripts" / "debug_snapshot.py")
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


SNAP = _load()


class RedactionTests(unittest.TestCase):
    def test_emails_tokens_jwts_and_signed_urls_are_removed(self):
        text = (
            "account=someone@example.com access_token=abc123 sp_dc: xyz "
            "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.c2lnbmF0dXJlLXRlc3Q "
            "url=https://cdn.example.com/a.flac?token=secret&expires=1"
        )
        out = SNAP.redact(text)
        for leaked in ("someone@example.com", "abc123", "xyz", "eyJhbGci", "secret&expires"):
            self.assertNotIn(leaked, out)
        self.assertIn("<email:", out)
        self.assertIn("https://cdn.example.com/a.flac?[query-redactada]", out)

    def test_short_opaque_bearer_and_basic_credentials_are_removed(self):
        for header in ("Authorization: Bearer opaque123", "authorization: Basic dXNlcjpwYXNz"):
            out = SNAP.redact(header)
            self.assertNotIn("opaque123", out)
            self.assertNotIn("dXNlcjpwYXNz", out)
            self.assertIn("[redactado]", out)
        self.assertEqual(SNAP.redact("sp_dc: xyz"), "sp_dc: [redactado]")

    def test_api_keys_and_provider_tokens_are_removed(self):
        # #668: claves de API y tokens de proveedor por nombre, también cortos.
        for line in (
            "lastfm_api_key=k1k1k1",
            "api_key: k1k1k1",
            "ACOUSTID_API_KEY=k1k1k1",
            "acoustid_key=k1k1k1",
            '"oauth_token": "k1k1k1"',
            "music_user_token=k1k1k1",
        ):
            out = SNAP.redact(line)
            self.assertNotIn("k1k1k1", out, line)
            self.assertIn("[redactado]", out, line)

    def test_json_reports_redact_free_text_and_keep_numbers(self):
        report = {
            "queue_recent": [
                {
                    "id": 7,
                    "last_error": "GET https://api.example.com/t?sessionId=abc failed for user@x.com",
                }
            ],
            "counts": {"accounts": 3},
        }
        out = SNAP.redact_deep(report)
        text = str(out)
        self.assertNotIn("user@x.com", text)
        self.assertNotIn("sessionId=abc", text)
        self.assertEqual(out["queue_recent"][0]["id"], 7)
        self.assertEqual(out["counts"]["accounts"], 3)

    def test_account_rows_hide_secrets_and_identity(self):
        rows = SNAP.mask_identity_rows(
            [{"id": 1, "email": "x@y.z", "credentials": "{...}", "last_auth_error": None, "state": "active"}]
        )
        self.assertEqual(rows[0]["credentials"], "[redactado]")
        self.assertNotIn("x@y.z", rows[0]["email"])
        self.assertEqual(rows[0]["state"], "active")


class DatabaseTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.db = Path(self.tmp.name) / "syncify.db"
        conn = sqlite3.connect(self.db)
        conn.executescript(
            """
            CREATE TABLE accounts (id INTEGER PRIMARY KEY, email TEXT, credentials TEXT NOT NULL,
                                   service_name TEXT, state TEXT);
            CREATE TABLE health (id INTEGER PRIMARY KEY, token_valid INTEGER NOT NULL);
            INSERT INTO accounts (email, credentials, service_name, state)
                VALUES ('someone@example.com', '{"access_token":"abc"}', 'tidal', 'active');
            INSERT INTO health (token_valid) VALUES (1);
            CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            INSERT INTO settings (key, value) VALUES ('lastfm_api_key', 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa');
            INSERT INTO settings (key, value) VALUES ('lyrics_source_musixmatch_usertoken', 'mxm-user-token');
            INSERT INTO settings (key, value) VALUES ('theme', 'dark');
            """
        )
        conn.commit()
        conn.close()

    def tearDown(self):
        self.tmp.cleanup()

    def test_collect_db_tolerates_a_different_schema(self):
        report = SNAP.collect_db(self.db)
        self.assertEqual(report["counts"]["accounts"], 1)
        self.assertEqual(report["accounts"][0]["service_name"], "tidal")
        self.assertNotIn("someone@example.com", str(report["accounts"]))
        # Tablas que este esquema no tiene: error descrito, no excepción.
        self.assertTrue(report["queue_by_status"][0]["error"].startswith("OperationalError"))

    def test_redacted_copy_clears_secrets_even_when_not_null(self):
        target = Path(self.tmp.name) / "copy.db"
        result = SNAP.copy_db_redacted(self.db, target)
        conn = sqlite3.connect(target)
        email, credentials = conn.execute("SELECT email, credentials FROM accounts").fetchone()
        conn.close()
        self.assertNotIn("someone", email)
        self.assertNotIn("abc", credentials)
        self.assertIn("accounts.credentials", result["redacted_columns"])
        # El origen queda intacto.
        conn = sqlite3.connect(self.db)
        self.assertEqual(conn.execute("SELECT email FROM accounts").fetchone()[0], "someone@example.com")
        conn.close()


    def test_redacted_copy_clears_secret_values_of_key_value_settings(self):
        # #668: el secreto está en settings.value, columna sin nombre de secreto.
        target = Path(self.tmp.name) / "copy.db"
        result = SNAP.copy_db_redacted(self.db, target)
        conn = sqlite3.connect(target)
        values = dict(conn.execute("SELECT key, value FROM settings"))
        conn.close()
        self.assertNotIn("a" * 32, values["lastfm_api_key"])
        self.assertNotIn("mxm-user-token", values["lyrics_source_musixmatch_usertoken"])
        self.assertEqual(values["theme"], "dark")
        self.assertIn("settings.value[lastfm_api_key]", result["redacted_columns"])
        conn = sqlite3.connect(self.db)
        self.assertEqual(
            conn.execute("SELECT value FROM settings WHERE key = 'lastfm_api_key'").fetchone()[0], "a" * 32
        )
        conn.close()


class JsonReportTests(unittest.TestCase):
    """La instantánea completa: `db.json` sale redactado, no solo `db.md`."""

    def test_db_json_does_not_carry_emails_or_signed_urls_from_queue_errors(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            data = root / "data"
            empty = root / "empty"
            data.mkdir()
            empty.mkdir()
            conn = sqlite3.connect(data / "syncify.db")
            conn.executescript(
                """
                CREATE TABLE download_queue (id INTEGER PRIMARY KEY, status TEXT, failure_class TEXT,
                                             last_error TEXT, error_message TEXT);
                INSERT INTO download_queue (status, failure_class, last_error) VALUES
                    ('failed', 'network',
                     'GET https://api.example.com/t?sessionId=abc123 failed for user@x.com');
                """
            )
            conn.commit()
            conn.close()

            out = root / "out"
            SNAP.main([
                "--data-dir", str(data), "--log-dir", str(empty), "--media-dir", str(empty),
                "--out", str(out),
            ])

            text = (out / "db.json").read_text(encoding="utf-8")
            self.assertIn("network", text)
            self.assertNotIn("user@x.com", text)
            self.assertNotIn("sessionId=abc123", text)
            self.assertIn("<email:", text)


if __name__ == "__main__":
    unittest.main()
