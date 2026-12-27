"""MPRIS: el reproductor se publica en D-Bus con estado y metadatos, y Pause/Play/Next desde fuera mandan sobre el audio y la UI.

Es el contrato que usan las teclas multimedia, los applets del escritorio y
`playerctl`: si responde aquí, responde en Plasma o GNOME.
"""

import time

from e2e import audio, fixtures
from e2e.desktop import Mpris

TAGS = {"smoke", "desktop", "audio"}
PLATFORMS = {"linux"}  # D-Bus y PipeWire privados
AUDIO = True
TONES = {"A": 440.0, "B": 660.0}
SECONDS = 6.0


def seed(session):
    music = session.home / "Music" / "E2E"
    tracks = [{"title": f"Tone {n}", "duration_ms": int(SECONDS * 1000),
               "path": audio.make_tone_flac(music / f"{i:02d}.flac", f, SECONDS, title=f"Tone {n}")}
              for i, (n, f) in enumerate(TONES.items(), 1)]
    session.track_ids = fixtures.seed_local_library(session.db_path, tracks)


def wait(predicate, what, timeout=5.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = predicate()
        if value:
            return value
        time.sleep(0.1)
    raise AssertionError(f"tiempo agotado esperando {what}")


def run(session, app):
    [(album_id,)] = session.query("SELECT album_id FROM tracks WHERE id = ?", (session.track_ids[0],))
    app.dismiss_hints()
    app.eval(f"history.pushState({{}}, '', '/album/{album_id}'); dispatchEvent(new PopStateEvent('popstate')); return true")
    app.wait_text("Tone B")
    bus = session.bus()
    try:
        mpris = Mpris(bus)
        stack = session.audio
        stack.start_recording(app.artifacts / "capture.wav")
        app.click(text="Play Album", selector="button")
        wait(mpris.present, "org.mpris.MediaPlayer2.syncify en el bus")
        wait(
            lambda: mpris.status() == "Playing" and mpris.title() == "Tone A",
            "PlaybackStatus = Playing y Metadata xesam:title = Tone A",
        )
        assert mpris.title() == "Tone A", f"Metadata xesam:title = {mpris.title()!r}"
        stack.wait_for_tone(TONES, "A", min_duration=0.3, timeout=5.0)

        marks = {"pause": stack.now()}
        mpris.command("Pause")
        wait(lambda: mpris.status() == "Paused", "PlaybackStatus = Paused tras Pause")
        app.wait_for("return !!__e2e.find({text: 'play_arrow', selector: 'button'})", what="la UI muestra «play» tras la pausa externa")
        stack.wait_for_tone(TONES, "silence", after=marks["pause"], min_duration=0.25, timeout=5.0)
        marks["play"] = stack.now()
        mpris.command("Play")
        wait(lambda: mpris.status() == "Playing", "PlaybackStatus = Playing tras Play")
        stack.wait_for_tone(TONES, "A", after=marks["play"], min_duration=0.3, timeout=5.0)
        marks["next"] = stack.now()
        mpris.command("Next")
        wait(lambda: mpris.title() == "Tone B", "Metadata xesam:title = Tone B tras Next")
        stack.wait_for_tone(TONES, "B", after=marks["next"], min_duration=0.3, timeout=5.0)
        app.screenshot("after-mpris")
        stack.stop_recording()
        audio_mpris = audio.merge_short(audio.analyze(app.artifacts / "capture.wav", TONES))
    finally:
        bus.close()

    timeline = audio.describe(audio_mpris)
    (app.artifacts / "audio.txt").write_text(f"{marks}\n{timeline}\n", encoding="utf-8")
    silence = next((s for s in audio_mpris if s.label == "silence" and s.start >= marks["pause"] - 0.1
                    and s.start < marks["play"]), None)
    assert silence and silence.start - marks["pause"] < 0.6, f"Pause por MPRIS no calló la salida: {timeline}"
    b = audio.first(audio_mpris, "B", after=marks["next"])
    assert b and b.start - marks["next"] < 1.0, f"Next por MPRIS no pasó a B en < 1 s: {timeline}"
    a_after_next = [s for s in audio_mpris if s.label == "A" and s.start > b.start]
    assert not a_after_next, f"A volvió a sonar tras Next: {timeline}"
