"""Recuperación de una cola grande con IO lento sin congelar `player:tick` ni el audio (#222).

El nombre es corto a propósito: el socket de PipeWire del sandbox vive en
`<out>/<escenario>/sandbox/run/` y los sockets Unix limitan la ruta a 108 bytes.

Siembra un álbum sintético local (tres tonos FLAC) junto con una cola grande en
estado de recuperación al arrancar (120 filas `downloading`, 300 ficheros
abandonados en `.staging/`, 40 entradas abiertas en `operation_journal` y un
FIFO que retiene `open()`). Fija `TOKIO_WORKER_THREADS=1` para que cualquier IO
de fichero bloqueante dentro del runtime async (regresión de #589) congele de
forma determinista el ticker del reproductor e IPC, independientemente del
número de núcleos de la máquina.

Mientras el álbum suena en el PipeWire privado (`AUDIO = True`), el escenario:
1. mantiene bloqueada la recuperación de arranque 3 s y luego la libera para
   que complete la reconciliación del journal, la purga de `.staging/` y la
   recuperación de las 120 filas de `download_queue` en paralelo con el audio;
2. dispara una segunda reconciliación (`trigger_startup_reconciliation`) con un
   FIFO retenido 3 s en mitad de la reproducción.

Afirma que la recuperación termina limpia, que el hueco máximo entre eventos
`player:tick` durante toda la ventana es menor que 2 s y que el audio grabado
continúa sonando sin cortes inesperados.
"""

import errno
import json
import os
import shutil
import sqlite3
import threading
import time
from contextlib import closing
from pathlib import Path

from e2e import audio, fixtures

TAGS = {"audio", "failures"}
PLATFORMS = {"linux"}  # PipeWire privado + FIFO POSIX (os.mkfifo)
AUDIO = True
# Con 1 worker en el runtime async (análogo al `current_thread` de
# `tests/recovery_responsiveness_test.rs`), cualquier syscall bloqueante de
# fichero inline en `operation_recovery` paraliza `player:tick` e IPC; con #589
# (`tokio::fs` + `spawn_blocking`) el pool de blocking absorbe la espera.
ENV = {"TOKIO_WORKER_THREADS": "1"}

TONES = {"A": 440.0, "B": 660.0, "C": 990.0}
TRACK_SECONDS = 6.0

QUEUE_DOWNLOADING_ROWS = 120
EXTRA_STAGING_FILES = 180
JOURNAL_CASE1_ROWS = 15
JOURNAL_CASE3_ROWS = 25

STALL_WINDOW_S = 3.0
STARTUP_FIFO_WATCHDOG_S = 25.0
MAX_TICK_GAP_S = 2.0
MAX_INTER_TRACK_GAP_S = 0.5
MIN_PLAYING_TICKS = 20

_FLAC_HEADER_PAYLOAD = b"fLaC" + b"\x00" * 32


def _write_fifo_nonblocking(path: Path, payload: bytes, timeout_s: float = 10.0) -> bool:
    """Abre el extremo de escritura del FIFO sin quedarse colgado si no hay lector."""
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        try:
            fd = os.open(str(path), os.O_WRONLY | os.O_NONBLOCK)
        except OSError as exc:
            if exc.errno in (errno.ENXIO, errno.ENOENT):
                time.sleep(0.05)
                continue
            raise
        try:
            os.write(fd, payload)
        finally:
            os.close(fd)
        return True
    return False


def _start_startup_fifo_watchdog(session) -> None:
    """Desbloquea el FIFO de arranque cuando `run()` lo ordena, o tras el watchdog.

    Si una regresión congela el runtime durante el arranque, el watchdog evita
    esperar 90 s de `boot_timeout` y deja constancia en `startup_fifo_rescued`
    para que el escenario reporte tanto el bloqueo de arranque como el hueco de
    `player:tick` en la fase 2.
    """
    session.startup_fifo_release = threading.Event()
    session.startup_fifo_done = threading.Event()
    session.startup_fifo_rescued = False

    def worker() -> None:
        released = session.startup_fifo_release.wait(timeout=STARTUP_FIFO_WATCHDOG_S)
        if not released:
            session.startup_fifo_rescued = True
        _write_fifo_nonblocking(session.startup_fifo, _FLAC_HEADER_PAYLOAD, timeout_s=15.0)
        session.startup_fifo_done.set()

    thread = threading.Thread(target=worker, name="e2e-s222-startup-fifo", daemon=True)
    thread.start()
    session.startup_fifo_thread = thread


def seed(session):
    music = session.home / "Music" / "E2E"
    tracks = [
        {
            "title": f"Tone {name}",
            "duration_ms": int(TRACK_SECONDS * 1000),
            "path": audio.make_tone_flac(
                music / f"{n:02d} - Tone {name}.flac",
                freq,
                TRACK_SECONDS,
                title=f"Tone {name}",
            ),
        }
        for n, (name, freq) in enumerate(TONES.items(), 1)
    ]
    session.track_ids = fixtures.seed_local_library(
        session.db_path, tracks, album="Recovery Playback Album"
    )

    downloads_root = session.home / "Music" / "Downloads"
    staging_dir = downloads_root / ".staging"
    recovered_dir = downloads_root / "Recovered"
    staging_dir.mkdir(parents=True, exist_ok=True)
    recovered_dir.mkdir(parents=True, exist_ok=True)
    session.downloads_root = downloads_root
    session.staging_dir = staging_dir

    # Reutilizamos un FLAC sintético corto para las entradas Case 1 del journal
    # (ejercita `is_valid_audio_file` y `measured_audio_facts` en metaflac).
    sample_flac = audio.make_tone_flac(
        downloads_root / "_sample_recovery.flac", 523.25, 0.5, title="Sample Recovery"
    )
    session.sample_flac = sample_flac

    startup_fifo = downloads_root / "stalled-startup.flac"
    os.mkfifo(str(startup_fifo), 0o600)
    session.startup_fifo = startup_fifo

    with closing(sqlite3.connect(session.db_path)) as conn:
        conn.execute(
            "UPDATE folder_settings SET base_folder = ? WHERE id = 1",
            (str(downloads_root),),
        )
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('dl_temp_dir', ?)",
            (str(staging_dir),),
        )

        # Pistas auxiliares para la cola en recuperación (separadas del álbum que suena).
        rec_artist_id = fixtures.insert(conn, "artists", {"name": "Recovery Queue Artist"})
        rec_album_id = fixtures.insert(conn, "albums", {"title": "Recovery Queue Album"})
        fixtures.insert(
            conn, "album_artists", {"album_id": rec_album_id, "artist_id": rec_artist_id}
        )

        rec_track_ids = []
        for i in range(QUEUE_DOWNLOADING_ROWS):
            tid = fixtures.insert(
                conn,
                "tracks",
                {
                    "title": f"Recovery Track {i:03d}",
                    "album_id": rec_album_id,
                    "track_number": i + 1,
                    "duration_ms": 180_000,
                },
            )
            rec_track_ids.append(tid)
            part = staging_dir / f"q{i:03d}.part"
            part.write_bytes(b"partial-download-payload")
            fixtures.insert(
                conn,
                "download_queue",
                {
                    "track_id": tid,
                    "status": "downloading",
                    "progress_percent": 37.0,
                    "staging_path": str(part),
                    "started_at": "2026-12-01T10:00:00Z",
                },
            )

        # Restos abandonados adicionales en subdirectorios de `.staging/` para
        # ejercitar la pasada `walkdir` de `purge_abandoned_staging`.
        for j in range(EXTRA_STAGING_FILES):
            subdir = staging_dir / f"batch_{j % 12:02d}"
            subdir.mkdir(parents=True, exist_ok=True)
            (subdir / f"orphan_{j:03d}.part").write_bytes(b"orphan-staging-chunk")

        # Primera fila del journal (checkpoint más antiguo): FIFO que bloquea `open()`.
        # `track_id` es NULL para que Case 1 no abra el FIFO una segunda vez en `measured_audio_facts`.
        fixtures.insert(
            conn,
            "operation_journal",
            {
                "operation_id": "e2e-s222-startup-fifo",
                "operation_type": "download_qobuz",
                "provider": "qobuz",
                "phase": "transfer",
                "status": "started",
                "checkpoint_at": "2026-01-01T00:00:00Z",
                "expected_output_path": str(startup_fifo),
                "staging_path": None,
                "input_identity": "{}",
            },
        )

        # Filas Case 1: fichero FLAC válido ya promovido al destino + resto en staging.
        for i in range(JOURNAL_CASE1_ROWS):
            dest = recovered_dir / f"case1_{i:02d}.flac"
            shutil.copy2(sample_flac, dest)
            stg = staging_dir / f"case1_{i:02d}.part"
            stg.write_bytes(b"leftover-staging")
            fixtures.insert(
                conn,
                "operation_journal",
                {
                    "operation_id": f"e2e-s222-case1-{i:02d}",
                    "operation_type": "download_qobuz",
                    "track_id": rec_track_ids[i],
                    "provider": "qobuz",
                    "phase": "promotion",
                    "status": "checkpointed",
                    "checkpoint_at": f"2026-01-01T00:01:{i:02d}Z",
                    "expected_output_path": str(dest),
                    "staging_path": str(stg),
                    "input_identity": "{}",
                },
            )

        # Filas Case 3: transferencia incompleta en `.staging/`.
        for i in range(JOURNAL_CASE3_ROWS):
            stg = staging_dir / f"case3_{i:02d}.part"
            stg.write_bytes(b"truncated-audio-bytes")
            fixtures.insert(
                conn,
                "operation_journal",
                {
                    "operation_id": f"e2e-s222-case3-{i:02d}",
                    "operation_type": "download_qobuz",
                    "track_id": rec_track_ids[JOURNAL_CASE1_ROWS + i],
                    "provider": "qobuz",
                    "phase": "transfer",
                    "status": "started",
                    "checkpoint_at": f"2026-01-01T00:02:{i:02d}Z",
                    "expected_output_path": str(recovered_dir / f"missing_{i:02d}.flac"),
                    "staging_path": str(stg),
                    "input_identity": "{}",
                },
            )

        conn.commit()

    # Arranca el watchdog justo antes de que `session.start()` lance la app.
    _start_startup_fifo_watchdog(session)


def _install_tick_probe(app) -> None:
    """Registra un listener de `player:tick` dentro de la vista web."""
    app.eval(
        """
        const ti = window.__TAURI_INTERNALS__;
        if (!ti || typeof ti.invoke !== 'function' || typeof ti.transformCallback !== 'function') {
          throw new Error('__TAURI_INTERNALS__ no disponible para medir player:tick');
        }
        window.__s222Ticks = [];
        const handler = ti.transformCallback((ev) => {
          const p = (ev && ev.payload) || {};
          window.__s222Ticks.push({
            t_ms: performance.now(),
            seq: p.seq ?? null,
            state: p.state ?? null,
            position_sec: p.position_sec ?? null,
            duration_sec: p.duration_sec ?? null,
          });
        });
        window.__s222EventId = await ti.invoke('plugin:event|listen', {
          event: 'player:tick',
          target: { kind: 'Any' },
          handler,
        });
        return true;
        """
    )


def _read_and_cleanup_tick_probe(app) -> list[dict]:
    return app.eval(
        """
        const ticks = (window.__s222Ticks || []).slice();
        const ti = window.__TAURI_INTERNALS__;
        if (ti && window.__s222EventId != null) {
          try {
            if (window.__TAURI_EVENT_PLUGIN_INTERNALS__) {
              window.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener('player:tick', window.__s222EventId);
            }
            await ti.invoke('plugin:event|unlisten', {
              event: 'player:tick',
              eventId: window.__s222EventId,
            });
          } catch (_) {}
          window.__s222EventId = null;
        }
        return ticks;
        """
    )


_SEED_LEFTOVER_NAMES = ("orphan_", "case1_", "case3_")


def _count_seeded_staging_leftovers(staging_dir: Path) -> tuple[int, int]:
    """Ficheros sembrados que la recuperación debía purgar, y total visible.

    Solo cuentan los sembrados (`orphan_*`, `case1_*`, `case3_*`): tras
    reencolar las filas, el worker reclama descargas y crea sus propios
    ficheros de staging transitorios en `<qid>.*`, que no son restos.
    """
    seeded = 0
    total = 0
    if staging_dir.is_dir():
        for p in staging_dir.rglob("*"):
            if p.is_file() and not p.name.startswith("."):
                total += 1
                if p.name.startswith(_SEED_LEFTOVER_NAMES):
                    seeded += 1
    return seeded, total


def _insert_midplay_recovery_batch(session) -> Path:
    """Inserta un lote nuevo en `operation_journal` con otro FIFO para ejercitar
    `trigger_startup_reconciliation` mientras el álbum ya está sonando."""
    midplay_fifo = session.downloads_root / "stalled-midplay.flac"
    os.mkfifo(str(midplay_fifo), 0o600)

    mid_dir = session.downloads_root / "MidplayRecovered"
    mid_dir.mkdir(parents=True, exist_ok=True)
    with closing(sqlite3.connect(session.db_path, timeout=10.0)) as conn:
        fixtures.insert(
            conn,
            "operation_journal",
            {
                "operation_id": "e2e-s222-midplay-fifo",
                "operation_type": "download_qobuz",
                "provider": "qobuz",
                "phase": "transfer",
                "status": "started",
                "checkpoint_at": "2026-01-02T00:00:00Z",
                "expected_output_path": str(midplay_fifo),
                "staging_path": None,
                "input_identity": "{}",
            },
        )
        for i in range(8):
            dest = mid_dir / f"mid_{i:02d}.flac"
            shutil.copy2(session.sample_flac, dest)
            fixtures.insert(
                conn,
                "operation_journal",
                {
                    "operation_id": f"e2e-s222-midplay-case1-{i:02d}",
                    "operation_type": "download_qobuz",
                    "provider": "qobuz",
                    "phase": "promotion",
                    "status": "checkpointed",
                    "checkpoint_at": f"2026-01-02T00:01:{i:02d}Z",
                    "expected_output_path": str(dest),
                    "staging_path": None,
                    "input_identity": "{}",
                },
            )
        conn.commit()
    return midplay_fifo


def run(session, app):
    [(album_id,)] = session.query(
        "SELECT album_id FROM tracks WHERE id = ?", (session.track_ids[0],)
    )
    app.dismiss_hints()
    app.eval(
        f"history.pushState({{}}, '', '/album/{album_id}');"
        " dispatchEvent(new PopStateEvent('popstate')); return true"
    )
    app.wait_route(f"/album/{album_id}")
    app.wait_text("Tone C")
    app.settle()

    stack = session.audio
    capture = app.artifacts / "capture.wav"
    stack.start_recording(capture)
    time.sleep(0.4)

    _install_tick_probe(app)
    marks = {"play_click": stack.now()}
    app.click(text="Play Album", selector="button")

    # Espera a que el reproductor arranque y emita los primeros `player:tick`.
    app.wait_for(
        "return (window.__s222Ticks || []).filter(t => t.state === 'playing').length >= 3",
        timeout=10.0,
        interval=0.15,
        what="primeros eventos player:tick en estado playing",
    )
    marks["playing_confirmed"] = stack.now()

    # Fase 1: la recuperación de arranque sigue bloqueada en `startup_fifo`
    # mientras el álbum suena. Dejamos correr STALL_WINDOW_S y luego la liberamos
    # para que reconcilie las 40 filas del journal, purgue .staging/ y recupere
    # las 120 filas `downloading` en paralelo con la reproducción.
    startup_fifo_still_open_at_play = not session.startup_fifo_rescued
    if startup_fifo_still_open_at_play:
        time.sleep(STALL_WINDOW_S)
    marks["startup_fifo_released"] = stack.now()
    session.startup_fifo_release.set()
    session.startup_fifo_done.wait(timeout=15.0)

    deadline = time.monotonic() + 20.0
    stuck_remaining = -1
    open_ops_remaining = -1
    while time.monotonic() < deadline:
        stuck_remaining = session.query(
            "SELECT COUNT(*) FROM download_queue WHERE status = 'downloading'"
        )[0][0]
        open_ops_remaining = session.query(
            "SELECT COUNT(*) FROM operation_journal"
            " WHERE status IN ('started', 'checkpointed', 'persisting', 'recovering')"
        )[0][0]
        if stuck_remaining == 0 and open_ops_remaining == 0:
            break
        time.sleep(0.2)
    marks["startup_recovery_done"] = stack.now()
    seeded_staging_remaining, staging_files_total = _count_seeded_staging_leftovers(
        session.staging_dir
    )

    # Fase 2: con el álbum sonando, dispara `trigger_startup_reconciliation`
    # sobre un FIFO que retiene `open()` durante STALL_WINDOW_S. Si el runtime
    # queda bloqueado en IO sync, `player:tick` se detiene >= STALL_WINDOW_S
    # mientras el hilo de audio sigue enviando tono a PipeWire.
    midplay_fifo = _insert_midplay_recovery_batch(session)
    midplay_writer_done = threading.Event()

    def midplay_writer() -> None:
        time.sleep(STALL_WINDOW_S)
        _write_fifo_nonblocking(midplay_fifo, _FLAC_HEADER_PAYLOAD, timeout_s=10.0)
        midplay_writer_done.set()

    writer_thread = threading.Thread(
        target=midplay_writer, name="e2e-s222-midplay-fifo", daemon=True
    )
    marks["midplay_recovery_start"] = stack.now()
    app.eval(
        """
        window.__s222Midplay = { done: false, result: null, error: null };
        window.__TAURI_INTERNALS__.invoke('trigger_startup_reconciliation')
          .then((res) => { window.__s222Midplay = { done: true, result: res, error: null }; })
          .catch((err) => { window.__s222Midplay = { done: true, result: null, error: String(err) }; });
        return true;
        """
    )
    writer_thread.start()

    # No llamamos al puente durante el stall para no interferir con la medida
    # de `player:tick` ni provocar timeout del puente en una regresión.
    time.sleep(STALL_WINDOW_S + 0.5)
    writer_thread.join(timeout=15.0)
    assert midplay_writer_done.is_set(), "el escritor del FIFO de fase 2 no terminó"

    midplay_outcome = app.wait_for(
        "return window.__s222Midplay && window.__s222Midplay.done && window.__s222Midplay",
        timeout=20.0,
        interval=0.2,
        what="fin de trigger_startup_reconciliation en fase 2",
    )
    marks["midplay_recovery_done"] = stack.now()
    assert midplay_outcome["error"] is None, f"trigger_startup_reconciliation falló: {midplay_outcome['error']}"

    # Espera un margen breve para asegurar que Tone B (y el paso a C si llega) queden grabados.
    min_capture_s = marks["play_click"] + TRACK_SECONDS * 2.1
    remaining_s = min_capture_s - stack.now()
    if remaining_s > 0:
        time.sleep(remaining_s)

    ticks = _read_and_cleanup_tick_probe(app)
    app.screenshot("after-recovery-playback")
    stack.stop_recording()

    playing_ticks = [t for t in ticks if t.get("state") == "playing"]
    gaps_s = [
        round((playing_ticks[i]["t_ms"] - playing_ticks[i - 1]["t_ms"]) / 1000.0, 4)
        for i in range(1, len(playing_ticks))
    ]
    max_tick_gap_s = max(gaps_s) if gaps_s else None

    segments = audio.merge_short(audio.analyze(capture, TONES))
    sounding = [s for s in segments if s.label != "silence"]
    order = [s.label for s in sounding]
    collapsed = [
        label for i, label in enumerate(order) if i == 0 or label != order[i - 1]
    ]
    total_sounding_s = round(sum(s.duration for s in sounding), 3)

    first_a = audio.first(segments, "A")
    first_b = audio.first(segments, "B")
    gap_a_b_s = None
    if first_a is not None and first_b is not None:
        last_a_end = max(s.end for s in segments if s.label == "A")
        gap_a_b_s = round(max(0.0, first_b.start - last_a_end), 3)

    # Silencios inesperados dentro de la ventana de reproducción activa (después de
    # arrancar A y antes del final del último tono grabado).
    mid_silences = []
    if sounding:
        play_start = sounding[0].start
        play_end = sounding[-1].end
        mid_silences = [
            round(s.duration, 3)
            for s in segments
            if s.label == "silence" and s.start >= play_start and s.end <= play_end
        ]
    max_audio_silence_s = max(mid_silences) if mid_silences else 0.0

    open_ops_after_phase2 = session.query(
        "SELECT COUNT(*) FROM operation_journal"
        " WHERE status IN ('started', 'checkpointed', 'persisting', 'recovering')"
    )[0][0]

    metrics = {
        "boot_timings": session.timings,
        "startup_fifo_rescued_by_watchdog": session.startup_fifo_rescued,
        "startup_fifo_still_open_at_play": startup_fifo_still_open_at_play,
        "stuck_remaining": stuck_remaining,
        "open_ops_remaining": open_ops_remaining,
        "open_ops_after_phase2": open_ops_after_phase2,
        "seeded_staging_remaining": seeded_staging_remaining,
        "staging_files_total_snapshot": staging_files_total,
        # RecoveryAuditSummary serializa en camelCase.
        "midplay_scanned": (midplay_outcome.get("result") or {}).get("totalJournalScanned"),
        "tick_count_total": len(ticks),
        "tick_count_playing": len(playing_ticks),
        "max_tick_gap_s": max_tick_gap_s,
        "top5_tick_gaps_s": sorted(gaps_s, reverse=True)[:5],
        "marks": {k: round(v, 3) for k, v in marks.items()},
        "audio_order": collapsed,
        "total_sounding_s": total_sounding_s,
        "gap_a_b_s": gap_a_b_s,
        "max_audio_silence_s": max_audio_silence_s,
        "audio_timeline": audio.describe(segments),
    }
    (app.artifacts / "recovery_metrics.json").write_text(
        json.dumps(metrics, indent=2), encoding="utf-8"
    )

    assert not session.startup_fifo_rescued, (
        "la recuperación de arranque bloqueó el runtime hasta que saltó el watchdog "
        f"de {STARTUP_FIFO_WATCHDOG_S:.0f} s (timings={session.timings}, max_tick_gap_s={max_tick_gap_s})"
    )
    assert stuck_remaining == 0, f"{stuck_remaining} filas siguen en 'downloading' tras la recuperación"
    assert open_ops_remaining == 0, f"{open_ops_remaining} filas de operation_journal siguen abiertas tras arranque"
    assert open_ops_after_phase2 == 0, f"{open_ops_after_phase2} filas de operation_journal siguen abiertas tras fase 2"
    assert seeded_staging_remaining == 0, (
        f"quedan {seeded_staging_remaining} ficheros sembrados sin purgar en .staging/ "
        f"(snapshot total con actividad del worker: {staging_files_total})"
    )
    assert len(playing_ticks) >= MIN_PLAYING_TICKS, (
        f"solo llegaron {len(playing_ticks)} eventos player:tick en reproducción (mínimo {MIN_PLAYING_TICKS})"
    )
    assert max_tick_gap_s is not None and max_tick_gap_s < MAX_TICK_GAP_S, (
        f"hueco máximo entre player:tick = {max_tick_gap_s:.3f} s (>= {MAX_TICK_GAP_S} s); "
        f"top5={metrics['top5_tick_gaps_s']}"
    )
    assert collapsed[:2] == ["A", "B"], (
        f"el audio grabado no mantuvo la secuencia esperada A→B: {collapsed}; {metrics['audio_timeline']}"
    )
    assert total_sounding_s >= TRACK_SECONDS * 1.5, (
        f"el audio grabado solo sonó {total_sounding_s} s; {metrics['audio_timeline']}"
    )
    assert max_audio_silence_s < MAX_INTER_TRACK_GAP_S, (
        f"silencio inesperado de {max_audio_silence_s} s en mitad de la reproducción; {metrics['audio_timeline']}"
    )
