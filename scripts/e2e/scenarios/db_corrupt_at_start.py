"""BD corrupta al arrancar: el diálogo nativo funciona para «Salir» y «Empezar de cero», conservando la copia dañada intacta (#559)."""

import hashlib
import shutil
import sqlite3
import subprocess
import time
from contextlib import closing
from pathlib import Path

from e2e.x11 import XK_ESCAPE, XK_SPACE, send_keys_to_window, wait_dialog_window

TAGS = {"failures"}
PLATFORMS = {"linux"}  # sin HOME desechable en Windows
# El diálogo nativo se muestra antes de crear Tauri, así que el arranque inicial
# no puede esperar al puente: este escenario conduce el diálogo vía X11/XTest y
# ejercita ambas decisiones en sesiones sembradas independientes.
UNBRIDGED = True


def _seed_corrupt_db(db_path: Path) -> tuple[int, str]:
    from e2e import fixtures

    fixtures.build_db(db_path)
    data = bytearray(db_path.read_bytes())
    # Páginas 3-6 (de 4096 bytes) con basura: el esquema queda dañado, la cabecera no.
    for i in range(4096 * 2, 4096 * 6):
        data[i] = (i * 31) & 0xFF
    raw = bytes(data)
    db_path.write_bytes(raw)
    return len(raw), hashlib.sha256(raw).hexdigest()


def _wait_corrupt_dialog_ready(session) -> tuple[str, int]:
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
        f"no se avisó de la BD dañada; log:\n{log[-2000:]}"
    )
    assert str(session.db_path) in log, "el aviso debe incluir la ruta de la base de datos"
    assert "panicked at" not in log, "el arranque no puede hacer panic"
    assert session._display, "la sesión debe tener Xvfb activo"
    dialog_win = wait_dialog_window(session._display, "base de datos dañada")
    return log, dialog_win


def _capture_root(session, path):
    """Captura el Xvfb entero con ImageMagick si está instalado.

    El PNG es un artefacto para quien revise el diálogo, no una comprobación: sin
    `import` (el runner de CI no lo trae) el escenario sigue y no falla.
    """
    if shutil.which("import") is None:
        return False
    subprocess.run(
        ["import", "-window", "root", str(path)],
        env=session.base_env(), check=False, capture_output=True,
    )
    return True


def seed(session):
    session.corrupt_size, session.corrupt_hash = _seed_corrupt_db(session.db_path)


def run(session, app):
    from e2e.client import App, Bridge
    from e2e.runner import log_errors
    from e2e.session import Session, SessionConfig

    assert app is None, "el arranque de este escenario no debe tener puente"

    # ── Caso 1: elegir «Salir» en el diálogo ────────────────────────────
    # La app debe salir con código 0 y dejar intacta la BD dañada (sin copias).
    _, dialog_win = _wait_corrupt_dialog_ready(session)
    _capture_root(session, session.config.artifacts / "corrupt-db-dialog.png")
    send_keys_to_window(session._display, dialog_win, [XK_ESCAPE])
    exit_code = session.wait_exit(timeout=15)
    quit_log = session.terminal_log.read_text(encoding="utf-8", errors="replace")
    assert exit_code == 0, f"«Salir» debe terminar con código 0 (obtenido {exit_code}); log:\n{quit_log[-2000:]}"
    assert "se cierra sin tocar la base de datos dañada" in quit_log.lower(), (
        f"no se registró el cierre tras «Salir»; log:\n{quit_log[-2000:]}"
    )
    assert "panicked at" not in quit_log, "«Salir» no puede hacer panic"

    assert session.db_path.is_file(), "«Salir» no debe mover ni borrar la BD dañada"
    assert session.db_path.stat().st_size == session.corrupt_size
    assert hashlib.sha256(session.db_path.read_bytes()).hexdigest() == session.corrupt_hash
    damaged_copies = [p for p in session.data_dir.iterdir() if ".damaged-" in p.name]
    assert not damaged_copies, f"«Salir» no debe crear copias fechadas: {damaged_copies}"

    # ── Caso 2: elegir «Empezar con una base de datos nueva» en otra sesión ─
    # La copia dañada debe conservarse byte a byte y la app arranca con una BD nueva.
    fresh_artifacts = session.config.artifacts / "start-fresh"
    fresh_root = session.root / "start-fresh"
    fresh_port_file = fresh_root / "bridge.port"
    fresh_session = Session(
        SessionConfig(
            binary=session.config.binary,
            artifacts=fresh_artifacts,
            root=fresh_root,
            size=session.config.size,
            rust_log=session.config.rust_log,
            env=dict(session.config.env),
        )
    )
    try:
        fresh_session.prepare()
        corrupt_size, corrupt_hash = _seed_corrupt_db(fresh_session.db_path)
        fresh_session.config.env.update({
            "SYNCIFY_E2E_TOKEN": fresh_session._token,
            "SYNCIFY_E2E_PORT_FILE": str(fresh_port_file),
        })
        fresh_session.start_unbridged()

        _, fresh_dialog_win = _wait_corrupt_dialog_ready(fresh_session)
        # El primer botón añadido al diálogo GTK es «Empezar con una base de
        # datos nueva» y recibe el foco inicial; Espacio/Return lo activa.
        send_keys_to_window(fresh_session._display, fresh_dialog_win, [XK_SPACE])

        # Esperar a que la app continúe el arranque tras renombrar y abra el puente.
        deadline = time.monotonic() + fresh_session.config.boot_timeout
        while not fresh_port_file.exists() or not fresh_port_file.read_text().strip():
            if not fresh_session.app_running():
                fresh_log = fresh_session.terminal_log.read_text(encoding="utf-8", errors="replace")
                raise AssertionError(
                    f"la app terminó tras elegir empezar de cero; log:\n{fresh_log[-2000:]}"
                )
            if time.monotonic() > deadline:
                fresh_log = fresh_session.terminal_log.read_text(encoding="utf-8", errors="replace")
                raise AssertionError(
                    f"la app no llegó a abrir el puente tras empezar de cero; log:\n{fresh_log[-2000:]}"
                )
            time.sleep(0.2)

        fresh_session._bridge = Bridge(int(fresh_port_file.read_text()), fresh_session._token)
        fresh_session.app = App(fresh_session._bridge, fresh_artifacts)
        fresh_session._wait_ready(deadline)

        # Copia dañada preservada byte a byte.
        backups = [
            p for p in fresh_session.data_dir.iterdir()
            if p.is_file() and p.name.startswith("syncify.db.damaged-")
        ]
        assert len(backups) == 1, f"debe existir exactamente una copia fechada: {backups}"
        backup = backups[0]
        assert backup.stat().st_size == corrupt_size
        assert hashlib.sha256(backup.read_bytes()).hexdigest() == corrupt_hash, (
            "la copia fechada de la BD dañada no coincide byte a byte con el original"
        )

        # Nueva BD sana en la ruta principal con migraciones aplicadas.
        assert fresh_session.db_path.is_file(), "debe haberse creado una BD nueva"
        assert hashlib.sha256(fresh_session.db_path.read_bytes()).hexdigest() != corrupt_hash
        with closing(sqlite3.connect(f"file:{fresh_session.db_path}?mode=ro", uri=True)) as conn:
            check = conn.execute("PRAGMA quick_check").fetchall()
            assert check == [("ok",)], f"la BD nueva no pasó quick_check: {check}"
            migrations = conn.execute(
                "SELECT COUNT(*) FROM _sqlx_migrations WHERE success = 1"
            ).fetchone()[0]
            assert migrations > 0, "la BD nueva debe tener migraciones aplicadas"

        fresh_console_errors = fresh_session.app.console_errors()
        assert not fresh_console_errors, (
            f"errores en la consola de la vista web tras empezar de cero: {fresh_console_errors}"
        )

        fresh_session.quit_app()
        fresh_log = fresh_session.terminal_log.read_text(encoding="utf-8", errors="replace")
        assert "base de datos dañada conservada como" in fresh_log.lower()
        assert "panicked at" not in fresh_log
        fresh_errors = log_errors(fresh_session, [])
        assert not fresh_errors, f"errores en logs del arranque con BD nueva: {fresh_errors}"
    finally:
        fresh_session.stop()

