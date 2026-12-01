"""Audio de la sesión e2e: PipeWire privado, captura y análisis determinista.

`AudioStack` levanta un PipeWire y un WirePlumber propios en el
XDG_RUNTIME_DIR de la sesión, con un único sink nulo (`e2e_sink`) y sin
monitores de hardware: la app suena ahí (rodio → ALSA → pipewire-alsa) y nada
llega a los altavoces ni a la sesión de audio del usuario. `pw-record` graba
el monitor del sink a WAV.

`analyze()` trocea la grabación en ventanas y, con el algoritmo de Goertzel,
decide en cada una qué tono de los esperados suena o si hay silencio. Los
escenarios usan pistas sintéticas de un tono cada una, así que la línea de
tiempo de tonos dice qué pista sonó, cuándo empezó, cuánto duró el hueco
entre dos y si una pausa calló de verdad la salida.
"""

from __future__ import annotations

import array
import math
import os
import shutil
import signal
import subprocess
import time
import wave
from dataclasses import dataclass
from pathlib import Path

RATE = 48_000
SINK = "e2e_sink"

PIPEWIRE_SINK_CONF = """context.objects = [
  { factory = adapter
    args = {
      factory.name = support.null-audio-sink
      node.name = "e2e_sink"
      node.description = "Syncify e2e sink"
      media.class = Audio/Sink
      audio.position = [ FL FR ]
      audio.rate = 48000
      priority.session = 10000
      priority.driver = 10000
    }
  }
]
"""

# Sin monitores: el WirePlumber privado no debe ver ni abrir tarjetas reales.
WIREPLUMBER_CONF = """wireplumber.profiles = {
  main = {
    monitor.alsa = disabled
    monitor.alsa-midi = disabled
    monitor.bluez = disabled
    monitor.bluez-midi = disabled
    monitor.v4l2 = disabled
    monitor.libcamera = disabled
  }
}
"""


class AudioError(RuntimeError):
    pass


def available() -> bool:
    return all(shutil.which(t) for t in ("pipewire", "wireplumber", "pw-record", "wpctl"))


class AudioStack:
    def __init__(self, env: dict[str, str], logs: Path) -> None:
        self.env = env
        self.logs = logs
        self._procs: list[subprocess.Popen] = []
        self._recorder: subprocess.Popen | None = None
        self.recording: Path | None = None
        self.recording_started: float | None = None

    def start(self) -> None:
        if not available():
            raise AudioError("faltan pipewire, wireplumber o pw-record")
        config = Path(self.env["XDG_CONFIG_HOME"])
        (config / "pipewire/pipewire.conf.d").mkdir(parents=True, exist_ok=True)
        (config / "pipewire/pipewire.conf.d/e2e-sink.conf").write_text(PIPEWIRE_SINK_CONF, encoding="utf-8")
        (config / "wireplumber/wireplumber.conf.d").mkdir(parents=True, exist_ok=True)
        (config / "wireplumber/wireplumber.conf.d/e2e-no-hardware.conf").write_text(WIREPLUMBER_CONF, encoding="utf-8")
        self.logs.mkdir(parents=True, exist_ok=True)
        for name in ("pipewire", "wireplumber"):
            log = open(self.logs / f"{name}.log", "w", encoding="utf-8")
            self._procs.append(subprocess.Popen([name], env=self.env, stdout=log, stderr=subprocess.STDOUT))
            log.close()
            time.sleep(0.3)
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            status = subprocess.run(["wpctl", "status"], env=self.env, capture_output=True, text=True).stdout
            if "Syncify e2e sink" in status:
                return
            time.sleep(0.2)
        raise AudioError("el sink e2e no apareció en PipeWire")

    def start_recording(self, path: Path) -> None:
        self.recording = path
        self._recorder = subprocess.Popen(
            ["pw-record", "--target", SINK, "-P", "{ stream.capture.sink = true }",
             "--rate", str(RATE), "--channels", "2", "--format", "s16", str(path)],
            env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        self.recording_started = time.monotonic()
        time.sleep(0.3)

    def stop_recording(self) -> Path:
        if not self._recorder or not self.recording:
            raise AudioError("no hay grabación en curso")
        self._recorder.send_signal(signal.SIGINT)
        try:
            self._recorder.wait(5)
        except subprocess.TimeoutExpired:
            self._recorder.kill()
        self._recorder = None
        return self.recording

    def now(self) -> float:
        """Segundos desde que empezó la grabación (para alinear acciones con el audio)."""
        assert self.recording_started is not None
        return time.monotonic() - self.recording_started

    def stop(self) -> None:
        if self._recorder:
            self.stop_recording()
        for proc in reversed(self._procs):
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(5)
                except subprocess.TimeoutExpired:
                    proc.kill()
        self._procs.clear()


# -- fixtures de audio ------------------------------------------------------

def make_tone_flac(path: Path, freq: float, seconds: float, amplitude: float = 0.5,
                   rate: int = 44_100, title: str | None = None) -> Path:
    """FLAC estéreo de 16 bits con un tono puro (ffmpeg)."""
    path.parent.mkdir(parents=True, exist_ok=True)
    cmd = ["ffmpeg", "-nostdin", "-loglevel", "error", "-y", "-f", "lavfi",
           "-i", f"aevalsrc={amplitude}*sin(2*PI*{freq}*t)|{amplitude}*sin(2*PI*{freq}*t):s={rate}:d={seconds}",
           "-sample_fmt", "s16", "-c:a", "flac"]
    if title:
        cmd += ["-metadata", f"title={title}"]
    subprocess.run([*cmd, str(path)], check=True)
    return path


# -- análisis -----------------------------------------------------------------

@dataclass
class Segment:
    label: str  # nombre del tono o "silence"
    start: float
    end: float

    @property
    def duration(self) -> float:
        return self.end - self.start


def read_mono(path: Path) -> tuple[array.array, int]:
    with wave.open(str(path), "rb") as w:
        channels, width, rate = w.getnchannels(), w.getsampwidth(), w.getframerate()
        if width != 2:
            raise AudioError(f"se esperaba PCM de 16 bits, no {width * 8}")
        frames = w.readframes(w.getnframes())
    samples = array.array("h")
    samples.frombytes(frames)
    if channels == 1:
        return samples, rate
    mono = array.array("h", (samples[i] for i in range(0, len(samples), channels)))
    return mono, rate


def goertzel_power(block: array.array, start: int, n: int, coeff: float) -> float:
    s1 = s2 = 0.0
    for i in range(start, start + n):
        s0 = block[i] + coeff * s1 - s2
        s2, s1 = s1, s0
    return s1 * s1 + s2 * s2 - coeff * s1 * s2


def analyze(path: Path, tones: dict[str, float], window: float = 0.02,
            silence_dbfs: float = -50.0) -> list[Segment]:
    """Línea de tiempo de tonos y silencios, con ventanas de `window` segundos."""
    samples, rate = read_mono(path)
    n = max(1, int(rate * window))
    coeffs = {name: 2 * math.cos(2 * math.pi * freq / rate) for name, freq in tones.items()}
    labels = []
    for start in range(0, len(samples) - n + 1, n):
        energy = sum(s * s for s in samples[start:start + n]) / n
        dbfs = 10 * math.log10(energy / (32768.0 ** 2)) if energy > 0 else -120.0
        if dbfs < silence_dbfs:
            labels.append("silence")
            continue
        powers = {name: goertzel_power(samples, start, n, c) for name, c in coeffs.items()}
        best = max(powers, key=powers.get)
        labels.append(best)
    segments: list[Segment] = []
    for i, label in enumerate(labels):
        t0, t1 = i * window, (i + 1) * window
        if segments and segments[-1].label == label:
            segments[-1].end = t1
        else:
            segments.append(Segment(label, t0, t1))
    return segments


def merge_short(segments: list[Segment], min_duration: float = 0.06) -> list[Segment]:
    """Absorbe fragmentos de menos de `min_duration` (bordes de ventana) en el vecino anterior."""
    out: list[Segment] = []
    for seg in segments:
        if out and (seg.duration < min_duration or seg.label == out[-1].label):
            out[-1].end = seg.end
        else:
            out.append(Segment(seg.label, seg.start, seg.end))
    return out


def describe(segments: list[Segment]) -> str:
    return " → ".join(f"{s.label}[{s.start:.2f}-{s.end:.2f}]" for s in segments)


def first(segments: list[Segment], label: str, after: float = 0.0) -> Segment | None:
    return next((s for s in segments if s.label == label and s.end > after), None)


def env_with_runtime(base: dict[str, str]) -> dict[str, str]:
    env = dict(base)
    env.setdefault("PIPEWIRE_RUNTIME_DIR", env.get("XDG_RUNTIME_DIR", os.environ.get("XDG_RUNTIME_DIR", "")))
    return env
