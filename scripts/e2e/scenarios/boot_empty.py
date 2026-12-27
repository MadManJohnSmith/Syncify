"""Primer arranque con un HOME vacío: la UI pinta y la BD queda migrada al último esquema."""

from e2e import fixtures

TAGS = {"smoke"}


def run(session, app):
    app.wait_for("return document.querySelectorAll('nav a[href]').length > 5", what="barra lateral")
    app.wait_for("return !!document.querySelector('[data-testid=\"setup-checklist\"]')", what="checklist inicial")
    app.settle()
    app.screenshot("first-launch")
    assert not session.onboarding_shown, "el modal de bienvenida no debería abrirse en el primer arranque"
    assert session.db_path.exists(), "la app no creó la BD"
    [(version, failed)] = session.query("SELECT MAX(version), SUM(success = 0) FROM _sqlx_migrations")
    assert version == fixtures.latest_version(), f"esquema en {version}, esperado {fixtures.latest_version()}"
    assert not failed, f"{failed} migraciones marcadas como fallidas"
