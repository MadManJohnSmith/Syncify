"""Estadística del banco: AUC, bootstrap con semilla, curvas y tamaño de muestra.

Solo stdlib: la corrida real no depende de numpy y los tests son deterministas.
"""

from __future__ import annotations

import math
import random


def _check(scores, labels) -> tuple[list[float], list[int]]:
    pairs = [(float(s), 1 if l == 1 else 0) for s, l in zip(scores, labels) if s is not None]
    return [s for s, _ in pairs], [l for _, l in pairs]


def auc(scores, labels) -> float | None:
    """Área bajo la curva ROC por rangos con empates promediados."""
    scores, labels = _check(scores, labels)
    positives = sum(labels)
    negatives = len(labels) - positives
    if positives == 0 or negatives == 0:
        return None
    order = sorted(range(len(scores)), key=lambda i: scores[i])
    ranks = [0.0] * len(scores)
    index = 0
    while index < len(order):
        end = index
        while end + 1 < len(order) and scores[order[end + 1]] == scores[order[index]]:
            end += 1
        average = (index + end) / 2 + 1
        for position in range(index, end + 1):
            ranks[order[position]] = average
        index = end + 1
    rank_sum = sum(rank for rank, label in zip(ranks, labels) if label == 1)
    return (rank_sum - positives * (positives + 1) / 2) / (positives * negatives)


def percentile(sorted_values: list[float], fraction: float) -> float:
    if not sorted_values:
        raise ValueError("sin valores")
    if len(sorted_values) == 1:
        return sorted_values[0]
    position = (len(sorted_values) - 1) * fraction
    lower = math.floor(position)
    upper = math.ceil(position)
    if lower == upper:
        return sorted_values[lower]
    weight = position - lower
    return sorted_values[lower] * (1 - weight) + sorted_values[upper] * weight


def bootstrap_auc_ci(scores, labels, resamples: int = 2000, seed: int = 539, level: float = 0.95):
    """IC percentil del AUC remuestreando pares con reemplazo (semilla fija)."""
    scores, labels = _check(scores, labels)
    n = len(labels)
    if n == 0 or len(set(labels)) < 2:
        return None
    rng = random.Random(seed)
    values = []
    for _ in range(resamples):
        indices = [rng.randrange(n) for _ in range(n)]
        sample_scores = [scores[i] for i in indices]
        sample_labels = [labels[i] for i in indices]
        value = auc(sample_scores, sample_labels)
        if value is not None:
            values.append(value)
    if not values:
        return None
    values.sort()
    tail = (1 - level) / 2
    return percentile(values, tail), percentile(values, 1 - tail)


def bootstrap_auc_diff_ci(scores_a, scores_b, labels, resamples: int = 2000, seed: int = 539,
                          level: float = 0.95):
    """IC percentil de AUC(a) - AUC(b) con remuestreo pareado de pares (semilla fija)."""
    n = len(labels)
    if n == 0 or len(scores_a) != n or len(scores_b) != n or len(set(labels)) < 2:
        return None
    rng = random.Random(seed)
    values = []
    for _ in range(resamples):
        indices = [rng.randrange(n) for _ in range(n)]
        sample_labels = [labels[i] for i in indices]
        a = auc([scores_a[i] for i in indices], sample_labels)
        b = auc([scores_b[i] for i in indices], sample_labels)
        if a is not None and b is not None:
            values.append(a - b)
    if not values:
        return None
    values.sort()
    tail = (1 - level) / 2
    return percentile(values, tail), percentile(values, 1 - tail)


def accuracy(scores, labels, threshold: float = 0.5) -> float | None:
    scores, labels = _check(scores, labels)
    if not scores:
        return None
    correct = sum(1 for s, l in zip(scores, labels) if (1 if s >= threshold else 0) == l)
    return correct / len(scores)


def balanced_accuracy(scores, labels, threshold: float = 0.5) -> float | None:
    scores, labels = _check(scores, labels)
    positives = [s for s, l in zip(scores, labels) if l == 1]
    negatives = [s for s, l in zip(scores, labels) if l == 0]
    if not positives or not negatives:
        return None
    tpr = sum(1 for s in positives if s >= threshold) / len(positives)
    tnr = sum(1 for s in negatives if s < threshold) / len(negatives)
    return (tpr + tnr) / 2


def confusion(scores, labels, threshold: float = 0.5) -> dict[str, int]:
    scores, labels = _check(scores, labels)
    counts = {"tp": 0, "fp": 0, "tn": 0, "fn": 0}
    for score, label in zip(scores, labels):
        predicted = 1 if score >= threshold else 0
        if predicted and label:
            counts["tp"] += 1
        elif predicted and not label:
            counts["fp"] += 1
        elif not predicted and not label:
            counts["tn"] += 1
        else:
            counts["fn"] += 1
    return counts


def expected_calibration_error(scores, labels, bins: int = 5) -> float | None:
    """ECE descriptivo; con 24 pares es una pista, no una calibración."""
    scores, labels = _check(scores, labels)
    if not scores:
        return None
    buckets: list[list[tuple[float, int]]] = [[] for _ in range(bins)]
    for score, label in zip(scores, labels):
        index = min(bins - 1, max(0, int(score * bins)))
        buckets[index].append((score, label))
    total = len(scores)
    error = 0.0
    for bucket in buckets:
        if not bucket:
            continue
        mean_score = sum(s for s, _ in bucket) / len(bucket)
        mean_label = sum(l for _, l in bucket) / len(bucket)
        error += len(bucket) / total * abs(mean_score - mean_label)
    return error


def roc_points(scores, labels) -> list[tuple[float, float, float]]:
    """Puntos (umbral, tpr, fpr) de mayor a menor puntuación."""
    scores, labels = _check(scores, labels)
    positives = sum(labels)
    negatives = len(labels) - positives
    if not positives or not negatives:
        return []
    points = []
    for threshold in sorted(set(scores), reverse=True):
        tp = sum(1 for s, l in zip(scores, labels) if s >= threshold and l == 1)
        fp = sum(1 for s, l in zip(scores, labels) if s >= threshold and l == 0)
        points.append((threshold, tp / positives, fp / negatives))
    return points


def needed_sample_size(n: int, observed_width: float, target_width: float = 0.20) -> int:
    """Pares estimados para llevar la anchura del IC al objetivo.

    La anchura escala como 1/sqrt(n): ``n_new = n * (w / target)^2``. Redondeado a
    múltiplos de 10 y nunca por debajo de ``n``.
    """
    if n <= 0 or observed_width <= 0 or target_width <= 0:
        return max(n, 0)
    if observed_width <= target_width:
        return 0
    estimate = n * (observed_width / target_width) ** 2
    return max(n, int(math.ceil(estimate / 10.0) * 10))


def threshold_sweep(scores, labels) -> list[tuple[float, float]]:
    """(umbral, exactitud balanceada) para el hill climb pre-registrado."""
    candidates = sorted({float(s) for s in scores if s is not None})
    edges = [0.0] + candidates + [1.0]
    rows = []
    for threshold in edges:
        value = balanced_accuracy(scores, labels, threshold)
        if value is not None:
            rows.append((threshold, value))
    return rows
