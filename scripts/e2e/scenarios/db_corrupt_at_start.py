"""BD corrupta al arrancar: no hay panic, se explica en pantalla con la ruta, y el fichero dañado se conserva intacto (#559)."""

import hashlib
import subprocess
import time

TAGS = {"failures"}
PLATFORMS = {"linux"}  # sin HOME desechable en Windows
# El diálogo nativo se muestra antes de crear Tauri, así que no hay puente
# e2e que manejar: se observan el proceso, su log y los ficheros.
UNBRIDGED = True


def seed(session):
    from e2e import fixtures

    fixtures.build_db(session.db_path)
    data = bytearray(session.db_path.read_bytes())
    # Páginas 3-6 (de 4096 bytes) con basura: el esquema queda dañado, la cabecera no.
    for i in range(4096 * 2, 4096 * 6):
        data[i] = (i * 31) & 0xFF
    session.db_path.write_bytes(bytes(data))
    session.corrupt_size = len(data)
    session.corrupt_hash = hashlib.sha256(bytes(data)).hexdigest()


def run(session, app):
    assert app is None, "el arranque de este escenario no debe tener puente"
    try:
        deadline = time.monotonic() + 30
        log = ""
        while time.monotonic() < deadline:
            log = session.terminal_log.read_text(encoding="utf-8", errors="replace")
            if "base de datos está dañada" in log.lower():
                break
            if not session.app_running():
                break
            time.sleep(0.2)

        assert session.app_running(), f"la app terminó con la BD corrupta; log:\n{log[-2000:]}"
        assert "base de datos está dañada" in log.lower(), (
            f"no se avisó de la BD dañada; log:\n{log[-2000:]}")
        assert str(session.db_path) in log, "el aviso debe incluir la ruta de la base de datos"
        assert "panicked at" not in log, "el arranque no puede hacer panic"

        # El diálogo nativo no se puede pulsar desde el puente; se espera a
        # que GTK lo mapee y queda la captura de la pantalla X para revisarlo.
        time.sleep(2)
        subprocess.run(
            ["import", "-window", "root",
             str(session.config.artifacts / "corrupt-db-dialog.png")],
            env=session.base_env(), check=False, capture_output=True,
        )

        survivors = [p for p in session.data_dir.iterdir() if p.name.startswith("syncify.db")]
        intact = [
            p for p in survivors
            if p.is_file()
            and p.stat().st_size == session.corrupt_size
            and hashlib.sha256(p.read_bytes()).hexdigest() == session.corrupt_hash
        ]
        assert intact, (
            "el fichero dañado no se conservó intacto: "
            f"{[(p.name, p.stat().st_size) for p in survivors]}")
    finally:
        session.kill_app()
