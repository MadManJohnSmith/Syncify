"""BD corrupta al arrancar: la app no se cae en silencio; arranca o explica el problema en pantalla, y no destruye el fichero dañado (queda para recuperarlo)."""

TAGS = {"failures"}
PLATFORMS = {"linux"}  # sin HOME desechable en Windows
KNOWN_ISSUE = "#559"


def seed(session):
    from e2e import fixtures
    fixtures.build_db(session.db_path)
    data = bytearray(session.db_path.read_bytes())
    # Páginas 3-6 (de 4096 bytes) con basura: el esquema queda dañado, la cabecera no.
    for i in range(4096 * 2, 4096 * 6):
        data[i] = (i * 31) & 0xFF
    session.db_path.write_bytes(bytes(data))
    session.corrupt_size = len(data)


def run(session, app):
    text = app.text().lower()
    (app.artifacts / "screen.txt").write_text(text, encoding="utf-8")
    app.screenshot("corrupt-db")
    assert session.app_running(), "la app terminó con la BD corrupta"
    survivors = [p for p in session.data_dir.iterdir() if p.name.startswith("syncify.db")]
    assert any(p.stat().st_size >= session.corrupt_size for p in survivors) or any(
        "corrupt" in p.name or "backup" in p.name or "bak" in p.name for p in session.data_dir.rglob("*")), (
        f"el fichero dañado no se conservó: {[p.name for p in survivors]}")
