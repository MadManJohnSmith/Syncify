"""Re-descarga sin red: la fila y el fichero locales sobreviven al intento fallido y la pista sigue sonando (#563)."""

import sqlite3
import time
from contextlib import closing

from e2e import audio, fixtures

TAGS = {"failures", "audio"}
PLATFORMS = {"linux"}  # FLAC sintético con ffmpeg y sink nulo de PipeWire
AUDIO = True
TONES = {"LOCAL": 440.0}
SECONDS = 3.0

# El intento de re-descarga no tiene red ni credenciales: el worker registra el
# fallo esperado. Lo que importa es que la fila anterior siga en el ledger.
ALLOWED_LOG_ERRORS = [r"Download failed"]


def seed(session):
    music = session.home / "Music" / "E2E"
    local_file = audio.make_tone_flac(
        music / "4.flac", TONES["LOCAL"], SECONDS, title="Keep Me"
    )
    [track_id] = fixtures.seed_local_library(
        session.db_path,
        [{"title": "Keep Me", "duration_ms": int(SECONDS * 1000), "path": local_file}],
    )
    session.track_id = track_id
    session.local_file = local_file
    with closing(sqlite3.connect(session.db_path)) as conn:
        # Fuente descargable y calidad ya máxima: el guardrail C3 no puede
        # confundir la re-descarga con una pista ya descargada que se omite.
        qobuz_id = conn.execute("SELECT id FROM services WHERE name = 'qobuz'").fetchone()[0]
        conn.execute(
            "UPDATE track_sources SET service_id = ?, service_track_id = 'qobuz-e2e-redownload', "
            "format = 'FLAC', bit_depth = 24, sample_rate = 96000 WHERE track_id = ?",
            (qobuz_id, track_id),
        )
        conn.execute(
            "UPDATE downloads SET file_format = 'FLAC', bit_depth = 24, sample_rate = 96000 "
            "WHERE track_id = ?",
            (track_id,),
        )
        conn.commit()


def _queue_status(session, track_id):
    rows = session.query(
        "SELECT status FROM download_queue WHERE track_id = ? ORDER BY id DESC LIMIT 1",
        (track_id,),
    )
    return rows[0][0] if rows else None


def run(session, app):
    track_id = session.track_id
    local_file = session.local_file
    original = local_file.read_bytes()

    app.dismiss_hints()
    app.goto("/library")
    app.wait_text("Keep Me")
    app.click(selector=f"[data-testid='track-detail-open-{track_id}']")
    app.wait_for(
        "return !!document.querySelector('button[data-testid=\"track-detail-download\"]')",
        timeout=45,
        what="el panel de detalle de la pista",
    )
    label = app.eval(
        "return document.querySelector('button[data-testid=\"track-detail-download\"]').innerText.trim()"
    )
    assert "Re-download" in label, f"el panel ofrece {label!r}, no «Re-download»"
    app.screenshot("track-detail")
    app.click(selector="button[data-testid='track-detail-download']")

    deadline = time.monotonic() + 40
    status = None
    while time.monotonic() < deadline:
        status = _queue_status(session, track_id)
        if status in ("failed", "cancelled", "complete"):
            break
        time.sleep(0.5)
    assert status in ("failed", "cancelled"), (
        f"la re-descarga sin red terminó en {status!r}, se esperaba failed/cancelled"
    )

    rows = session.query("SELECT file_path FROM downloads WHERE track_id = ?", (track_id,))
    assert rows, "la re-descarga fallida borró la fila de downloads (#563)"
    assert rows[0][0] == str(local_file), f"la fila local cambió a {rows[0][0]!r}"
    assert local_file.exists(), f"la re-descarga borró {local_file}"
    assert local_file.read_bytes() == original, "la re-descarga modificó el fichero local"
    app.screenshot("after-failed-redownload")

    stack = session.audio
    capture = app.artifacts / "capture.wav"
    stack.start_recording(capture)
    loaded = app.eval(
        "return await window.__TAURI_INTERNALS__.invoke('player_load_track',"
        f" {{trackId: {track_id}, autoplay: true, volume: 0.8}})"
    )
    assert loaded and loaded.get("seq"), f"player_load_track no cargó la pista local: {loaded!r}"
    stack.wait_for_tone(TONES, "LOCAL", min_duration=0.2, timeout=5.0)
    stack.stop_recording()
    segments = audio.merge_short(audio.analyze(capture, TONES))
    heard = audio.first(segments, "LOCAL")
    assert heard is not None, (
        "la pista no sonó desde el fichero local tras fallar la re-descarga: "
        f"{audio.describe(segments)}"
    )
