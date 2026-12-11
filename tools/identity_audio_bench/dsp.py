"""DSP determinista en stdlib: alineación, anulación, bandas y sonoridad.

No hay `numpy` ni `scipy`: el repo no las declara y esta herramienta no las
añade. Las operaciones son O(n) o O(n log n) con una FFT radix-2 propia; el
coste está acotado por `MAX_*_SECONDS` y es aceptable para un banco de QA que
corre fuera de la app, no para un pipeline interactivo.
"""

from __future__ import annotations

import math

#: Ventana máxima de la prueba de anulación. Un par puede durar horas; medir
#: los primeros minutos es suficiente para decidir identidad y acota el coste.
MAX_NULL_SECONDS = 180.0
#: Ventana máxima del balance espectral.
MAX_SPECTRAL_SECONDS = 30.0
#: Duración del núcleo sobre el que `align` refina el lag al muestreo.
CORE_SECONDS = 0.5
#: Un núcleo «tiene energía» si su RMS llega a esta fracción del RMS de la ventana.
CORE_RMS_RATIO = 0.5
#: Suelo absoluto del umbral (≈ −60 dBFS): por debajo es silencio digital o dither.
CORE_RMS_FLOOR = 1e-3

BANDS = (
    (20.0, 150.0, "bass"),
    (150.0, 2000.0, "low_mid"),
    (2000.0, 6000.0, "high_mid"),
    (6000.0, 16000.0, "treble"),
)


def next_pow2(value: int) -> int:
    result = 1
    while result < value:
        result <<= 1
    return result


def _fft(values: list[complex], invert: bool = False) -> None:
    """Cooley-Tukey iterativo in-place. `len(values)` debe ser potencia de 2."""
    size = len(values)
    j = 0
    for i in range(1, size):
        bit = size >> 1
        while j & bit:
            j ^= bit
            bit >>= 1
        j ^= bit
        if i < j:
            values[i], values[j] = values[j], values[i]
    length = 2
    sign = 1.0 if invert else -1.0
    while length <= size:
        angle = sign * 2.0 * math.pi / length
        step = complex(math.cos(angle), math.sin(angle))
        half = length >> 1
        for start in range(0, size, length):
            factor = 1 + 0j
            for index in range(start, start + half):
                even = values[index]
                odd = values[index + half] * factor
                values[index] = even + odd
                values[index + half] = even - odd
                factor *= step
        length <<= 1
    if invert:
        inverse = 1.0 / size
        for index in range(size):
            values[index] *= inverse


def _mean(values: list[float]) -> float:
    return math.fsum(values) / len(values) if values else 0.0


def envelope(samples: tuple[float, ...] | list[float], rate: int, hop_seconds: float) -> list[float]:
    """RMS por ventana de `hop_seconds`; cuantiza el desplazamiento entre señales."""
    hop = max(1, int(round(rate * hop_seconds)))
    out = []
    total = len(samples)
    for start in range(0, total - hop + 1, hop):
        window = samples[start:start + hop]
        out.append(math.sqrt(math.fsum(value * value for value in window) / hop))
    return out


def _decimate_range(
    samples: tuple[float, ...] | list[float], start: int, count: int, factor: int
) -> list[float]:
    """Decima `count` muestras desde `start`, rellenando con 0 fuera del fichero."""
    out = []
    total = len(samples)
    for index in range(count):
        position = start + index * factor
        if position < 0 or position >= total:
            out.append(0.0)
            continue
        end = min(total, position + factor)
        window = samples[position:end]
        out.append(math.fsum(window) / max(1, end - position))
    return out


def _waveform_lag_candidates(
    left: tuple[float, ...] | list[float],
    right: tuple[float, ...] | list[float],
    rate: int,
    start: int,
    max_lag_seconds: float = 2.0,
    window_seconds: float = 10.0,
) -> list[tuple[float, int]]:
    """Lags candidatos por correlación cruzada de forma de onda (FFT).

    Una envolvente es ambigua con señal estacionaria (un tono mantenido tiene
    energía casi constante); la forma de onda sí tiene picos, pero un tono puro
    repite el pico cada periodo. Por eso se devuelven todos los candidatos
    dentro del 90 % del máximo y `align` los puntúa con el error real: el lag
    verdadero minimiza la resta; en empate gana la corrección más pequeña.
    """
    factor = max(1, rate // 4000)
    available = max(0.1, (len(left) - start) / rate)
    window = max(1, int(min(window_seconds, available) * rate / factor))
    max_lag = max(1, int(max_lag_seconds * rate / factor))
    left_window = _decimate_range(left, start, window, factor)
    right_window = _decimate_range(right, start - max_lag * factor, window + 2 * max_lag, factor)
    left_mean = _mean(left_window)
    right_mean = _mean(right_window)
    left_window = [value - left_mean for value in left_window]
    right_window = [value - right_mean for value in right_window]
    size = next_pow2(len(left_window) + len(right_window))
    spectrum_left = [complex(value, 0.0) for value in left_window] + [0j] * (
        size - len(left_window)
    )
    spectrum_right = [complex(value, 0.0) for value in right_window] + [0j] * (
        size - len(right_window)
    )
    _fft(spectrum_left)
    _fft(spectrum_right)
    for index in range(size):
        spectrum_left[index] = spectrum_left[index].conjugate() * spectrum_right[index]
    _fft(spectrum_left, invert=True)
    correlations = [
        (spectrum_left[index].real, index) for index in range(2 * max_lag + 1)
    ]
    maximum = max(value for value, _ in correlations)
    if maximum <= 0.0:
        return [(0.0, 0)]
    threshold = maximum * 0.90
    by_lag: dict[int, float] = {}
    for value, index in correlations:
        if value >= threshold:
            lag = (index - max_lag) * factor
            by_lag[lag] = max(by_lag.get(lag, -1e300), value)
    by_lag[0] = max(by_lag.get(0, -1e300), 0.0)
    return sorted(
        ((value, lag) for lag, value in by_lag.items()),
        key=lambda item: (-item[0], abs(item[1])),
    )


def _refine_candidate(
    left: list[float],
    right: list[float],
    candidate: int,
    max_samples: int,
    radius: int = 8,
) -> tuple[float, int]:
    """Mejor lag en `candidate ± radius` con una ventana corta.

    El llamador rellena la cabecera de `left` con `radius` ceros y la de
    `right` con `padding` ceros (>= el lag máximo), y pasa
    `candidate + padding`; así los lags negativos tienen índices válidos. El
    lag devuelto incluye `padding` y el llamador lo resta. Se puntúa el error
    de `right[lag+i] − g·left[i]` con la ganancia óptima de cada lag; la
    ventana se acota a `max_samples` para que el coste no dependa de la
    duración del fichero.
    """
    if candidate < radius:
        return float("inf"), candidate
    right_start = candidate - radius
    available = min(len(left) - radius, len(right) - right_start)
    if available <= 2 * radius + 1:
        return float("inf"), candidate
    core = min(available, max_samples) - 2 * radius
    if core <= 0:
        return float("inf"), candidate
    left_core = left[radius:radius + core]
    right_core = right[right_start:right_start + 2 * radius + core]
    left_energy = math.fsum(value * value for value in left_core)
    if left_energy <= 0.0:
        return float("inf"), candidate
    right_energy = math.fsum(value * value for value in right_core[:core])
    best_error = float("inf")
    best_lag = candidate - radius
    for step in range(2 * radius + 1):
        if right_energy > 0.0:
            dot = math.fsum(
                left_core[index] * right_core[step + index] for index in range(core)
            )
            error = right_energy - (dot * dot / left_energy)
            if error < best_error:
                best_error = error
                best_lag = candidate - radius + step
        if step < 2 * radius:
            right_energy += (
                right_core[step + core] ** 2 - right_core[step] ** 2
            )
    return best_error, best_lag


def _energy_window(
    samples: tuple[float, ...] | list[float], rate: int, seconds: float = 20.0
) -> tuple[int, int]:
    """Ventana de `seconds` con más energía, para alinear sobre contenido real."""
    if not samples:
        return 0, 0
    hop = 0.1
    levels = envelope(samples, rate, hop)
    count = max(1, int(round(seconds / hop)))
    if count >= len(levels):
        return 0, len(samples)
    running = math.fsum(levels[:count])
    best_start = 0
    best_energy = running
    for start in range(1, len(levels) - count + 1):
        running += levels[start + count - 1] - levels[start - 1]
        if running > best_energy:
            best_energy = running
            best_start = start
    return int(best_start * hop * rate), int((best_start + count) * hop * rate)


def _first_energetic_core(
    samples: tuple[float, ...] | list[float], rate: int, start: int, end: int
) -> int | None:
    """Primera muestra de `[start, end)` desde la que un núcleo de `CORE_SECONDS` tiene energía.

    El núcleo cuenta si su RMS llega a `CORE_RMS_RATIO` veces el RMS de toda la
    ventana (con suelo `CORE_RMS_FLOOR`). Se busca con paso de 0,1 s. Devuelve
    `None` si la ventana es silencio: no hay nada que alinear.
    """
    hop = 0.1
    levels = envelope(samples[start:end], rate, hop)
    if not levels:
        return None
    energies = [level * level for level in levels]
    blocks = min(len(energies), max(1, int(round(CORE_SECONDS / hop))))
    threshold = max(
        CORE_RMS_FLOOR**2, CORE_RMS_RATIO**2 * math.fsum(energies) / len(energies)
    )
    running = math.fsum(energies[:blocks])
    for index in range(len(energies) - blocks + 1):
        if index:
            running += energies[index + blocks - 1] - energies[index - 1]
        if running / blocks >= threshold:
            return start + index * max(1, int(round(rate * hop)))
    return None


def align(
    left: tuple[float, ...] | list[float],
    right: tuple[float, ...] | list[float],
    rate: int,
    max_lag_seconds: float = 1.0,
) -> tuple[int, float] | None:
    """Devuelve `(lag_muestras, ncc)` o `None` si no hay solapamiento útil.

    Correlación cruzada de forma de onda por FFT sobre una ventana con energía,
    refinamiento a 8 kHz y ajuste final a muestra. La correlación se hace desde
    el primer núcleo con energía de la ventana (`_first_energetic_core`), así que
    un silencio inicial no deja el par sin medida. La correlación normalizada
    (`ncc`) se calcula sobre todo el solape.
    """
    if not left or not right:
        return None
    window_start, end = _energy_window(left, rate)
    if end <= window_start:
        return None
    start = _first_energetic_core(left, rate, window_start, end)
    if start is None:
        return None
    ranked = _waveform_lag_candidates(left, right, rate, start, max_lag_seconds)
    shortlist = {lag for _, lag in ranked[:8]}
    shortlist.update(lag for _, lag in sorted(ranked, key=lambda item: abs(item[1]))[:8])
    short_end = min(end, start + int(3.0 * rate))
    left_full = list(left[start:short_end])
    if not left_full:
        return None
    radius = 8
    right_padding = max(radius, int(max_lag_seconds * rate) + radius)
    # `right` empieza `right_padding` muestras antes del núcleo: con un núcleo
    # lejos del inicio, un lag negativo necesita el audio previo de `right`.
    right_begin = start - right_padding
    padded_left = [0.0] * radius + left_full
    padded_right = [0.0] * max(0, -right_begin) + list(
        right[max(0, right_begin):short_end]
    )
    scored = []
    for candidate in shortlist:
        error, local_best = _refine_candidate(
            padded_left,
            padded_right,
            candidate + right_padding,
            int(0.5 * rate),
            radius=radius,
        )
        if not math.isfinite(error):
            continue
        local_best -= right_padding
        scored.append((round(error, 12), abs(local_best), local_best))
    if not scored:
        return None
    best = min(scored)[2]
    return best, _ncc(left, right, best)


def _ncc(
    left: tuple[float, ...] | list[float], right: tuple[float, ...] | list[float], lag: int
) -> float:
    start_left = max(0, -lag)
    start_right = max(0, lag)
    length = min(len(left) - start_left, len(right) - start_right)
    if length <= 0:
        return 0.0
    dot = 0.0
    left_energy = 0.0
    right_energy = 0.0
    for index in range(length):
        first = left[start_left + index]
        second = right[start_right + index]
        dot += first * second
        left_energy += first * first
        right_energy += second * second
    denominator = math.sqrt(left_energy * right_energy)
    return dot / denominator if denominator else 0.0


def null_test(
    left: tuple[float, ...] | list[float],
    right: tuple[float, ...] | list[float],
    rate: int,
    max_seconds: float = MAX_NULL_SECONDS,
) -> dict:
    """Alinea, iguala ganancia por mínimos cuadrados y mide la energía residual.

    `residual_db = 10·log10( E(B − gA) / E(gA) )`, con `g = <A,B>/<A,A>`.
    Para el mismo máster es muy negativo; para contenido distinto ronda 0 dB.
    """
    aligned = align(left, right, rate)
    if aligned is None:
        return {"available": False, "reason": "no_overlap"}
    lag, ncc = aligned
    start_left = max(0, -lag)
    start_right = max(0, lag)
    limit = int(max_seconds * rate)
    length = min(len(left) - start_left, len(right) - start_right, limit)
    if length < int(0.25 * rate):
        return {"available": False, "reason": "overlap_too_short", "lag_samples": lag}
    dot = 0.0
    left_energy = 0.0
    right_energy = 0.0
    for index in range(length):
        first = left[start_left + index]
        second = right[start_right + index]
        dot += first * second
        left_energy += first * first
        right_energy += second * second
    if left_energy <= 0.0:
        return {"available": False, "reason": "silence"}
    gain = dot / left_energy
    residual_energy = max(0.0, right_energy - 2.0 * gain * dot + gain * gain * left_energy)
    reference_energy = gain * gain * left_energy
    if reference_energy <= 0.0:
        return {"available": False, "reason": "silence"}
    residual_db = 10.0 * math.log10(max(residual_energy / reference_energy, 1e-30))
    return {
        "available": True,
        "lag_samples": lag,
        "lag_ms": round(1000.0 * lag / rate, 3),
        "gain_db": round(20.0 * math.log10(abs(gain)) if gain else -120.0, 3),
        "polarity": "normal" if gain >= 0 else "inverted",
        "ncc": round(ncc, 5),
        "residual_db": round(max(residual_db, -120.0), 3),
        "overlap_s": round(length / rate, 4),
        "method": "xcorr_waveform+ls_gain_subtract",
    }


def _hann(size: int) -> list[float]:
    if size == 1:
        return [1.0]
    return [0.5 - 0.5 * math.cos(2.0 * math.pi * index / (size - 1)) for index in range(size)]


def _band_ranges(rate: int) -> list[tuple[float, float, str]]:
    nyquist = rate / 2.0
    ranges = []
    for low, high, name in BANDS:
        if low >= nyquist:
            continue
        ranges.append((low, min(high, nyquist - 1.0), name))
    return ranges


def spectral_balance(
    samples: tuple[float, ...] | list[float],
    rate: int,
    max_seconds: float = MAX_SPECTRAL_SECONDS,
    frame_size: int = 2048,
) -> dict:
    """Reparto de energía por bandas, en dB relativo al total (independiente de ganancia)."""
    limit = min(len(samples), int(max_seconds * rate))
    if limit < frame_size:
        return {"available": False, "reason": "too_short"}
    window = _hann(frame_size)
    hop = frame_size // 2
    power = [0.0] * (frame_size // 2 + 1)
    frames = 0
    start = 0
    while start + frame_size <= limit:
        segment = [samples[start + index] * window[index] for index in range(frame_size)]
        values = [complex(value, 0.0) for value in segment]
        _fft(values)
        for index in range(1, len(power)):
            magnitude = values[index]
            power[index] += magnitude.real * magnitude.real + magnitude.imag * magnitude.imag
        frames += 1
        start += hop
    if frames == 0:
        return {"available": False, "reason": "no_frames"}
    ranges = _band_ranges(rate)
    bin_width = rate / float(frame_size)
    total = 0.0
    for index in range(1, len(power)):
        frequency = index * bin_width
        if 20.0 <= frequency < min(16000.0, rate / 2.0):
            total += power[index]
    if total <= 0.0:
        return {"available": False, "reason": "silence"}
    shares = {}
    for low, high, name in ranges:
        band_energy = 0.0
        for index in range(1, len(power)):
            frequency = index * bin_width
            if low <= frequency < high:
                band_energy += power[index]
        shares[name] = round(10.0 * math.log10(max(band_energy / total, 1e-12)), 3)
    return {
        "available": True,
        "bands_hz": {name: [low, high] for low, high, name in ranges},
        "share_db": shares,
        "frames": frames,
        "method": "fft_hann_power_share",
    }


def _biquad(
    samples: list[float], coefficients: tuple[float, float, float, float, float]
) -> list[float]:
    b0, b1, b2, a1, a2 = coefficients
    out = [0.0] * len(samples)
    x1 = x2 = y1 = y2 = 0.0
    for index, value in enumerate(samples):
        result = b0 * value + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2
        x2, x1 = x1, value
        y2, y1 = y1, result
        out[index] = result
    return out


def _k_weighting(rate: int) -> tuple[tuple[float, ...], tuple[float, ...]]:
    """K-weighting BS.1770 calculado para la tasa dada (bilineal, RBJ)."""
    shelf_f0 = 1681.974450955533
    shelf_gain = 3.999843853973347
    shelf_q = 0.7071752369554196
    omega = 2.0 * math.pi * shelf_f0 / rate
    cosine = math.cos(omega)
    sine = math.sin(omega)
    amplitude = 10.0 ** (shelf_gain / 40.0)
    alpha = sine / (2.0 * shelf_q)
    root = 2.0 * math.sqrt(amplitude) * alpha
    a0 = (amplitude + 1.0) - (amplitude - 1.0) * cosine + root
    shelf = (
        amplitude * ((amplitude + 1.0) + (amplitude - 1.0) * cosine + root) / a0,
        -2.0 * amplitude * ((amplitude - 1.0) + (amplitude + 1.0) * cosine) / a0,
        amplitude * ((amplitude + 1.0) + (amplitude - 1.0) * cosine - root) / a0,
        2.0 * ((amplitude - 1.0) - (amplitude + 1.0) * cosine) / a0,
        ((amplitude + 1.0) - (amplitude - 1.0) * cosine - root) / a0,
    )
    highpass_f0 = 38.13547087602444
    highpass_q = 0.5003270373238773
    omega = 2.0 * math.pi * highpass_f0 / rate
    cosine = math.cos(omega)
    sine = math.sin(omega)
    alpha = sine / (2.0 * highpass_q)
    a0 = 1.0 + alpha
    highpass = (
        (1.0 + cosine) / 2.0 / a0,
        -(1.0 + cosine) / a0,
        (1.0 + cosine) / 2.0 / a0,
        -2.0 * cosine / a0,
        (1.0 - alpha) / a0,
    )
    return shelf, highpass


def _block_loudness(
    filtered: list[float], rate: int, block_seconds: float, hop_seconds: float
) -> list[float]:
    block = max(1, int(round(block_seconds * rate)))
    hop = max(1, int(round(hop_seconds * rate)))
    values = []
    for start in range(0, len(filtered) - block + 1, hop):
        energy = math.fsum(value * value for value in filtered[start:start + block]) / block
        if energy > 0.0:
            values.append(-0.691 + 10.0 * math.log10(energy))
    return values


def pure_loudness(samples: tuple[float, ...] | list[float], rate: int) -> dict:
    """Aproximación BS.1770 en stdlib. Se usa solo cuando falta `ffmpeg`.

    No sustituye a `ebur128` para publicar cifras: el JSON declara el método y
    el protocolo prohíbe comparar valores medidos con métodos distintos.
    """
    if not samples:
        return {"available": False, "reason": "empty"}
    shelf, highpass = _k_weighting(rate)
    filtered = _biquad(_biquad(list(samples), shelf), highpass)
    integrated = None
    blocks = _block_loudness(filtered, rate, 0.4, 0.1)
    if blocks:
        absolute = [value for value in blocks if value > -70.0]
        if absolute:
            relative = -0.691 + 10.0 * math.log10(
                math.fsum(10.0 ** ((value + 0.691) / 10.0) for value in absolute) / len(absolute)
            ) - 10.0
            gated = [value for value in absolute if value > relative]
            if gated:
                integrated = -0.691 + 10.0 * math.log10(
                    math.fsum(10.0 ** ((value + 0.691) / 10.0) for value in gated) / len(gated)
                )
    lra = None
    short = _block_loudness(filtered, rate, 3.0, 1.0)
    if short:
        absolute = [value for value in short if value > -70.0]
        if absolute:
            mean_energy = math.fsum(
                10.0 ** ((value + 0.691) / 10.0) for value in absolute
            ) / len(absolute)
            relative = -0.691 + 10.0 * math.log10(mean_energy) - 20.0
            gated = sorted(value for value in absolute if value > relative)
            if gated:
                lra = _percentile(gated, 0.95) - _percentile(gated, 0.10)
    peak = max(abs(value) for value in samples)
    true_peak = 20.0 * math.log10(peak) if peak > 0.0 else -120.0
    return {
        "available": integrated is not None,
        "integrated_lufs": round(integrated, 3) if integrated is not None else None,
        "lra_lu": round(lra, 3) if lra is not None else None,
        "true_peak_dbtp": round(max(true_peak, -120.0), 3),
        "true_peak_method": "sample_peak",
        "method": "bs1770_python",
    }


def _percentile(sorted_values: list[float], fraction: float) -> float:
    if not sorted_values:
        return 0.0
    position = fraction * (len(sorted_values) - 1)
    lower = int(math.floor(position))
    upper = min(lower + 1, len(sorted_values) - 1)
    weight = position - lower
    return sorted_values[lower] * (1.0 - weight) + sorted_values[upper] * weight
