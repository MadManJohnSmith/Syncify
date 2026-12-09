# identity_audio_bench

Herramienta de QA **fuera de la app** (post-beta, #658) para medir si dos
ficheros de audio son el mismo máster. No importa código de `src-tauri` ni de
`ui`, no toca la biblioteca del usuario, no usa red ni credenciales y no
necesita `numpy`/`scipy`: solo stdlib. `ffmpeg` y `fpcalc` se usan si ya están
en el entorno; si faltan, la medida se omite con una razón explícita.

El protocolo, los umbrales y los límites están pre-registrados en
[`docs/DT-M-protocolo-audio-identidad.md`](../../docs/DT-M-protocolo-audio-identidad.md)
y congelados en `docs/DT-M-protocolo-audio-identidad.sha256`.

## Uso

Desde la raíz del repo:

```bash
# un par
PYTHONPATH=tools python3 -m identity_audio_bench measure a.flac b.m4a --decide

# varios pares desde un manifiesto [{"a": "...", "b": "..."}, ...]
PYTHONPATH=tools python3 -m identity_audio_bench pairs \
  --manifest pares.json --out medidas.jsonl --blind-dir ciego/ --decide

# aplicar la regla a medidas ya calculadas
PYTHONPATH=tools python3 -m identity_audio_bench decide medidas.jsonl

# congelación del protocolo y de la herramienta
PYTHONPATH=tools python3 -m identity_audio_bench freeze --write
PYTHONPATH=tools python3 -m identity_audio_bench freeze --check
```

La salida es JSON Lines (un objeto por par). Cada objeto lleva `pair_id` opaco,
`measures` y, con `--decide`, `decision`. **No contiene rutas, títulos,
artistas, álbumes, años ni nombres de cuenta.**

## Medidas

| Clave | Contenido |
|---|---|
| `duration` | duración A/B, diferencia y ratio |
| `fingerprint` | similitud Chromaprint o `available: false` + `reason` |
| `loudness` | integrada, LRA, true peak, diferencias y `method` |
| `spectral` | reparto por bandas y diferencia máxima |
| `null_test` | lag, ganancia, correlación y residuo de la resta alineada |
| `source_errors` | códigos estables por lado, sin rutas |

## Estructura

- `pcm.py`: decodificación a mono 32 kHz (WAV con `wave`; el resto con `ffmpeg`).
- `dsp.py`: FFT, alineación, anulación, bandas y BS.1770 de respaldo.
- `loudness.py`: `ffmpeg ebur128` y diferencias.
- `fingerprint.py`: `fpcalc -raw` y similitud por bits.
- `measure.py`: ensamblado sin metadatos.
- `protocol.py`: regla S/N/`?` y umbrales.
- `blind.py`: ficheros ciegos con allowlist.
- `freeze.py`: manifiesto SHA-256.
- `tests/`: suite determinista, sin red ni audio real.

## Tests

```bash
PYTHONPATH=tools python3 -m unittest discover -s tools/identity_audio_bench/tests -p 'test_*.py' -v
```

Los casos base generan WAV sintéticos con la stdlib y no dependen de binarios.
Los dos casos de recodificado usan `ffmpeg` y se saltan con razón si no está.
No hay sleeps ni acceso a red.
