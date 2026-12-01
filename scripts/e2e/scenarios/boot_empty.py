"""Primer arranque con un HOME vacío: la UI pinta y la BD queda migrada al último esquema."""

import sqlite3

from e2e import fixtures

TAGS = {"smoke"}


def run(session, app):
    app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral")
    app.settle()
    app.screenshot("first-launch")
    assert session.db_path.exists(), "la app no creó la BD"
    with sqlite3.connect(f"file:{session.db_path}?mode=ro", uri=True) as conn:
        version, failed = conn.execute(
            "SELECT MAX(version), SUM(success = 0) FROM _sqlx_migrations"
        ).fetchone()
    assert version == fixtures.latest_version(), f"esquema en {version}, esperado {fixtures.latest_version()}"
    assert not failed, f"{failed} migraciones marcadas como fallidas"
