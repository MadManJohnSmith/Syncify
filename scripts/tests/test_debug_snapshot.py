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


class LyricsClassificationTests(unittest.TestCase):
    def test_word_line_plain_and_empty(self):
        self.assertEqual(SNAP.classify_lyrics("[00:01.00]<00:01.00>Hola <00:01.50>mundo")["kind"], "word-synced")
        self.assertEqual(SNAP.classify_lyrics("[00:01.00]Hola\n[00:02.00]mundo")["kind"], "line-synced")
        self.assertEqual(SNAP.classify_lyrics("Hola\nmundo")["kind"], "plain")
        self.assertEqual(SNAP.classify_lyrics("  ")["kind"], "none")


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
            """
        )
        conn.commit()
        conn.close()

    def tearDown(self):
        self.tmp.cleanup()

    def test_readonly_connection_refuses_writes(self):
        conn = SNAP.open_readonly(self.db)
        with self.assertRaises(sqlite3.Error):
            conn.execute("DELETE FROM accounts")
        conn.close()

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
