"""Reproducción real: tres pistas locales suenan en orden, sin hueco audible entre ellas, y la pausa calla la salida.

Cada pista es un FLAC sintético con un tono propio (A=440 Hz, B=660 Hz, C=990
Hz). La app suena en el sink nulo de un PipeWire privado (`e2e/audio.py`); la
grabación se analiza con Goertzel y las medidas quedan en `audio.json`:
latencia del primer sonido, hueco entre pistas, silencio de la pausa y
duraciones.
"""

import json

from e2e import audio, fixtures

TAGS = {"smoke", "audio"}
PLATFORMS = {"linux"}  # PipeWire privado
AUDIO = True
TONES = {"A": 440.0, "B": 660.0, "C": 990.0}
SECONDS = 4.0

# Umbrales de aceptación (medidos el 2026-12-01 en Gallifrey; ver audio.json).
MAX_START_LATENCY_S = 3.0
MAX_GAP_S = 0.25
MAX_PAUSE_REACTION_S = 0.6
DURATION_TOLERANCE_S = 0.3


def seed(session):
    music = session.home / "Music" / "E2E"
    tracks = [
        {"title": f"Tone {name}", "duration_ms": int(SECONDS * 1000),
         "path": audio.make_tone_flac(music / f"{n:02d} - Tone {name}.flac", freq, SECONDS, title=f"Tone {name}")}
        for n, (name, freq) in enumerate(TONES.items(), 1)
    ]
    session.track_ids = fixtures.seed_local_library(session.db_path, tracks)


def run(session, app):
    [(album_id,)] = session.query("SELECT album_id FROM tracks WHERE id = ?", (session.track_ids[0],))
    app.dismiss_hints()
    # «Play» del álbum: reemplaza la cola con sus pistas (en Library, el doble
    # clic reproduce solo esa pista, sin cola).
    app.eval(f"history.pushState({{}}, '', '/album/{album_id}'); dispatchEvent(new PopStateEvent('popstate')); return true")
    app.wait_route(f"/album/{album_id}")
    app.wait_text("Tone C")
    app.settle()
    app.screenshot("album")
    stack = session.audio
    capture = app.artifacts / "capture.wav"
    stack.start_recording(capture)
    stack.wait_captured(0.2, timeout=5.0)
    marks = {"click": stack.now()}
    app.click(text="Play Album", selector="button")
    # A dura 4 s; a mitad de B se pausa y se reanuda.
    stack.wait_for_tone(TONES, "B", min_duration=SECONDS / 2 - 0.5, timeout=SECONDS * 3)
    marks["pause"] = stack.now()
    app.press(" ", selector="body")
    stack.wait_for_tone(TONES, "silence", after=marks["pause"], min_duration=0.4, timeout=5.0)
    marks["resume"] = stack.now()
    app.press(" ", selector="body")
    stack.wait_for_tone(TONES, "C", after=marks["resume"], min_duration=0.5, timeout=SECONDS * 3)
    app.screenshot("after-playback")
    stack.stop_recording()

    segments = audio.merge_short(audio.analyze(capture, TONES))
    sounding = [s for s in segments if s.label != "silence"]
    order = [s.label for s in sounding]
    metrics = {"marks": marks, "timeline": audio.describe(segments)}
    (app.artifacts / "audio.json").write_text(json.dumps(metrics, indent=2), encoding="utf-8")

    collapsed = [label for i, label in enumerate(order) if i == 0 or label != order[i - 1]]
    assert collapsed[:3] == ["A", "B", "C"], f"orden de pistas {collapsed}; línea de tiempo: {metrics['timeline']}"

    first_a = audio.first(segments, "A")
    metrics["start_latency_s"] = round(first_a.start - marks["click"], 3)

    # Hueco A→B: silencio entre el último trozo de A y el primero de B.
    last_a_end = max(s.end for s in segments if s.label == "A")
    first_b = audio.first(segments, "B")
    metrics["gap_a_b_s"] = round(max(0.0, first_b.start - last_a_end), 3)
    metrics["duration_a_s"] = round(sum(s.duration for s in segments if s.label == "A"), 3)

    pause_silence = next((s for s in segments if s.label == "silence" and s.end > marks["pause"]
                          and s.start < marks["resume"]), None)
    metrics["pause_reaction_s"] = round(pause_silence.start - marks["pause"], 3) if pause_silence else None
    metrics["pause_silence_s"] = round(pause_silence.duration, 3) if pause_silence else None
    metrics["duration_b_s"] = round(sum(s.duration for s in segments if s.label == "B"), 3)
    (app.artifacts / "audio.json").write_text(json.dumps(metrics, indent=2), encoding="utf-8")

    assert metrics["start_latency_s"] < MAX_START_LATENCY_S, f"latencia de arranque {metrics['start_latency_s']} s"
    assert metrics["gap_a_b_s"] < MAX_GAP_S, f"hueco A→B de {metrics['gap_a_b_s']} s"
    assert abs(metrics["duration_a_s"] - SECONDS) < DURATION_TOLERANCE_S, f"A sonó {metrics['duration_a_s']} s"
    assert pause_silence is not None, f"la pausa no calló la salida; {metrics['timeline']}"
    assert metrics["pause_reaction_s"] < MAX_PAUSE_REACTION_S, f"la pausa tardó {metrics['pause_reaction_s']} s"
    assert abs(metrics["duration_b_s"] - SECONDS) < DURATION_TOLERANCE_S, (
        f"B sonó {metrics['duration_b_s']} s en total (pausa y reanudación no deben perder ni repetir audio)")
