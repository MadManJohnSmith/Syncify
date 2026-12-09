"""Banco de identidad de audio: ¿dos ficheros son el mismo máster?

Herramienta de QA **fuera de la app** (post-beta, #658). No importa nada de
`src-tauri` ni de `ui`, no toca la biblioteca del usuario y no usa red.

La unidad de análisis es el par (A, B): se decodifica el audio a PCM, se alinean
las dos señales por correlación cruzada, se iguala la ganancia y se mide la
energía residual de la resta. Alrededor de esa prueba de anulación viven la
duración, la huella Chromaprint (si `fpcalc` existe), la sonoridad EBU R128 (si
`ffmpeg` existe) y el balance espectral por bandas.

Solo stdlib: el repo no declara `numpy` ni `scipy` como dependencia y esta
herramienta no las añade. `ffmpeg` y `fpcalc` se usan si ya están resueltos en
el entorno; sin ellos la herramienta degrada con una razón explícita, nunca
inventa una medida.
"""

__all__ = ["SCHEMA", "TOOL_VERSION"]

SCHEMA = "identity-audio-bench/v1"
TOOL_VERSION = "1.0.0"
