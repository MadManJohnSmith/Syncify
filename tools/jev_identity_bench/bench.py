"""Orquestación del banco: corrida en sombra, JSONL con procedencia, cola e informe.

Uso:
    python -m jev_identity_bench --pairs <fichero> --out <directorio> [--client real|simulated]

La corrida real usa scripts/jev_systemone.py (System One, jev-1.13-free) y la
clave de un fichero 600 o del entorno, nunca impresa. Los resultados no se
versionan.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import csv
import hashlib
import json
import math
import statistics
import subprocess
import sys
import uuid
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Callable

from . import stats
from .pairs import Pair, load_pairs
from .questions import (
    QUESTION_SPECS,
    SPEC_BY_ID,
    build_questions,
    canonical_json,
    question_hash,
    state_for,
    state_hash,
)

REPO_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_MODEL = "jev-1.13-free"
REVIEW_LABELS = {"unknown", "uncertain", "abstain", "insufficient_evidence"}

#: Anclas de la regla determinista v2 del propietario (pre-registro).
RULE_MAX_DURATION_DELTA_S = 5

#: Suelo de adopción del pre-registro: 40 pares y 15 por clase en validación.
ADOPTION_MIN_PAIRS = 40
ADOPTION_MIN_VALIDATION_PER_CLASS = 15


@dataclass
class ClientDecision:
    answers: dict
    latency_ms: int | None = None
    cost: float | None = None
    billing: str | None = None
    model: str | None = None


Decide = Callable[[dict, dict], ClientDecision]


@dataclass
class Config:
    pairs_path: Path
    out_dir: Path
    model: str = DEFAULT_MODEL
    question_ids: list[str] | None = None
    concurrency: int = 8
    seed: int = 539
    bootstrap: int = 2000
    limit: int | None = None
    simulated: bool = False
    #: Lotes del corpus por rango de id, p. ej. ``{"A": (1, 24)}``. Solo descriptivo.
    strata: dict[str, tuple[int, int]] = field(default_factory=dict)
    #: Lote del que salió el wording de las preguntas: se excluye en la sensibilidad.
    development_stratum: str | None = None


@dataclass
class RunResult:
    rows: list[dict]
    pairs: list[Pair]
    config: Config
    run_id: str
    started_utc: str
    meta: dict = field(default_factory=dict)


def clamp01(value: float) -> float:
    return max(0.0, min(1.0, float(value)))


# --------------------------------------------------------------------------- clientes


def real_client(model: str = DEFAULT_MODEL) -> Decide:
    scripts = REPO_ROOT / "scripts"
    if str(scripts) not in sys.path:
        sys.path.insert(0, str(scripts))
    import jev_systemone  # noqa: E402  (depende del sys.path de arriba)

    def decide(state: dict, questions: dict) -> ClientDecision:
        decision = jev_systemone.decide(state, questions, model=model)
        return ClientDecision(
            answers=decision.answers,
            latency_ms=decision.latency_ms,
            cost=decision.cost,
            billing=decision.billing,
            model=getattr(decision, "model", None),
        )

    return decide


def simulated_client(state: dict, questions: dict) -> ClientDecision:
    """Cliente determinista para tests: sin red y en función de la evidencia."""
    derived = state.get("evidence", {}).get("derived", {})
    difference = derived.get("duration_difference_s")
    has_variant = bool(derived.get("variant_keywords"))
    if difference is None:
        p_same = 0.5
    else:
        p_same = 1 / (1 + pow(2.718281828, (difference - 20) / 8))
    if has_variant:
        p_same *= 0.4
    p_same = clamp01(p_same)

    answers = {}
    for question_id, question in questions.items():
        kind = question.get("type")
        if kind == "noul":
            answers[question_id] = {
                "type": "noul",
                "noul": p_same,
                "confidence": abs(p_same - 0.5) * 2,
            }
        elif kind == "score":
            top = len(question.get("criteria", [])) - 1
            answers[question_id] = {
                "type": "score",
                "score": round(p_same * top, 3),
                "confidence": abs(p_same - 0.5) * 2,
            }
        else:
            labels = list((question.get("criteria") or {}).keys())
            positive = labels[0]
            negative = labels[1] if len(labels) > 1 else labels[0]
            choice = positive if p_same >= 0.5 else negative
            answers[question_id] = {
                "type": "choice",
                "choice": choice,
                "confidence": max(p_same, 1 - p_same),
                "probabilities": {positive: p_same, negative: 1 - p_same},
            }
    return ClientDecision(answers=answers, latency_ms=0, cost=0.0, billing="simulated", model="simulated")


# --------------------------------------------------------------------------- lectura de respuestas


def extract_p_same(answer: dict | None, spec: dict) -> float | None:
    if not isinstance(answer, dict):
        return None
    kind = answer.get("type")
    if kind == "noul":
        value = answer.get("noul")
        return clamp01(value) if isinstance(value, (int, float)) else None
    if kind == "score":
        value = answer.get("score")
        top = max(1, len(spec["question"].get("criteria", [])) - 1)
        return clamp01(float(value) / top) if isinstance(value, (int, float)) else None
    if kind == "choice":
        positive = set(spec["positive_labels"])
        probabilities = answer.get("probabilities")
        if isinstance(probabilities, dict) and probabilities:
            return clamp01(sum(float(probabilities.get(label, 0) or 0) for label in positive))
        choice, confidence = answer.get("choice"), answer.get("confidence")
        if choice is None or not isinstance(confidence, (int, float)):
            return None
        return clamp01(confidence if choice in positive else 1 - confidence)
    return None


def is_needs_review(answer: dict | None, spec: dict) -> bool:
    if not isinstance(answer, dict) or answer.get("type") != spec["type"]:
        return True
    confidence = answer.get("confidence")
    if isinstance(confidence, (int, float)) and confidence < 0.5:
        return True
    if spec["type"] == "choice":
        choice = answer.get("choice")
        if choice is None or choice not in (spec["question"].get("criteria") or {}):
            return True
        if choice in REVIEW_LABELS:
            return True
    if spec["type"] == "noul" and answer.get("noul") is None:
        return True
    if spec["type"] == "score" and answer.get("score") is None:
        return True
    return False


# --------------------------------------------------------------------------- corrida


def _clock() -> str:
    return datetime.now(timezone.utc).isoformat()


def run(config: Config, decide: Decide, pairs: list[Pair] | None = None,
        run_id: str | None = None, clock: Callable[[], str] = _clock) -> RunResult:
    pairs = list(pairs if pairs is not None else load_pairs(config.pairs_path))
    if config.limit is not None:
        pairs = pairs[: config.limit]
    question_ids = config.question_ids or [spec["id"] for spec in QUESTION_SPECS]
    questions = build_questions(question_ids)
    run_id = run_id or uuid.uuid4().hex[:16]
    started = clock()
    simulated = config.simulated or decide is simulated_client
    model_requested = "simulated" if simulated else config.model

    def work(pair: Pair) -> tuple[Pair, dict, ClientDecision | None, str | None]:
        state = state_for(pair)
        try:
            return pair, state, decide(state, questions), None
        except Exception as error:  # noqa: BLE001 - se registra el tipo, nunca la clave
            return pair, state, None, f"{type(error).__name__}: {error}"

    outcomes = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, config.concurrency)) as pool:
        futures = [pool.submit(work, pair) for pair in pairs]
        for future in concurrent.futures.as_completed(futures):
            outcomes.append(future.result())
    outcomes.sort(key=lambda item: item[0].pair_id)

    rows = []
    for pair, state, decision, error in outcomes:
        for question_id in question_ids:
            spec = SPEC_BY_ID[question_id]
            answers = decision.answers if decision is not None and isinstance(decision.answers, dict) else {}
            answer = answers.get(question_id)
            review = error is not None or is_needs_review(answer, spec)
            p_same = extract_p_same(answer, spec)
            rows.append({
                "run_id": run_id,
                "timestamp_utc": clock(),
                "pair_id": pair.pair_id,
                "label": pair.label,
                "question_id": question_id,
                "question_version": spec["version"],
                "question_hash": question_hash(spec),
                "state_hash": state_hash(state),
                "state_chars": len(canonical_json(state)),
                "simulated": simulated,
                "model_requested": model_requested,
                "model_resolved": decision.model if decision else None,
                "answer_type": answer.get("type") if isinstance(answer, dict) else None,
                "choice": answer.get("choice") if isinstance(answer, dict) else None,
                "p_same": p_same,
                "p_same_effective": 0.5 if review or p_same is None else p_same,
                "confidence": answer.get("confidence") if isinstance(answer, dict) else None,
                "probabilities": answer.get("probabilities") if isinstance(answer, dict) else None,
                "latency_ms": decision.latency_ms if decision else None,
                "cost": decision.cost if decision else None,
                "billing": decision.billing if decision else None,
                "needs_review": review,
                "error": error,
            })
    meta = {
        "run_id": run_id,
        "started_utc": started,
        "simulated": simulated,
        "model_requested": model_requested,
        "question_hashes": {qid: question_hash(SPEC_BY_ID[qid]) for qid in question_ids},
        "seed": config.seed,
        "bootstrap_resamples": config.bootstrap,
        "repo_commit": repo_commit(),
        "pairs_sha256": file_sha256(config.pairs_path),
        "pairs_count": len(pairs),
        "concurrency": config.concurrency,
    }
    return RunResult(rows=rows, pairs=pairs, config=config, run_id=run_id, started_utc=started, meta=meta)


def file_sha256(path: Path) -> str | None:
    try:
        return hashlib.sha256(Path(path).read_bytes()).hexdigest()
    except OSError:
        return None


def repo_commit() -> str | None:
    try:
        done = subprocess.run(["git", "-C", str(REPO_ROOT), "rev-parse", "HEAD"],
                              capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.SubprocessError):
        return None
    if done.returncode != 0:
        return None
    return done.stdout.strip() or None


# --------------------------------------------------------------------------- métricas e informe


def labeled_rows(rows: list[dict]) -> list[dict]:
    return [row for row in rows if row["label"] in {"S", "N"}]


def _labels(rows: list[dict]) -> list[int]:
    return [1 if row["label"] == "S" else 0 for row in rows]


def metrics_by_question(result: RunResult) -> dict[str, dict]:
    by_question: dict[str, list[dict]] = {}
    for row in labeled_rows(result.rows):
        by_question.setdefault(row["question_id"], []).append(row)
    metrics = {}
    for question_id, rows in by_question.items():
        effective = [row["p_same_effective"] for row in rows]
        labels = _labels(rows)
        decided = [row for row in rows if not row["needs_review"] and row["p_same"] is not None]
        auc_value = stats.auc(effective, labels)
        interval = stats.bootstrap_auc_ci(effective, labels, resamples=result.config.bootstrap,
                                         seed=result.config.seed)
        width = (interval[1] - interval[0]) if interval else 0.0
        metrics[question_id] = {
            "n": len(rows),
            "positives": sum(labels),
            "negatives": len(labels) - sum(labels),
            "coverage": len(decided) / len(rows) if rows else 0.0,
            "auc": auc_value,
            "ci": interval,
            "accuracy": stats.accuracy(effective, labels),
            "confusion": stats.confusion(effective, labels),
            "ece": stats.expected_calibration_error(effective, labels),
            "auc_decided": stats.auc([row["p_same"] for row in decided], _labels(decided)),
            "accuracy_decided": stats.accuracy([row["p_same"] for row in decided], _labels(decided)),
            "needed_n": stats.needed_sample_size(len(rows), width, 0.20),
        }
    return metrics


def baseline_metrics(result: RunResult) -> dict[str, float | None]:
    pairs = [pair for pair in result.pairs if pair.label in {"S", "N"}]
    labels = [1 if pair.label == "S" else 0 for pair in pairs]
    rule_scores = [rule_score(pair) for pair in pairs]
    return {
        "random": 0.5,
        "frequency": stats.auc([0.5] * len(pairs), labels),
        "rule_v2": stats.auc(rule_scores, labels),
    }


def pair_scores(result: RunResult) -> list[dict]:
    by_pair: dict[int, list[dict]] = {}
    for row in result.rows:
        by_pair.setdefault(row["pair_id"], []).append(row)
    pair_text = {pair.pair_id: pair.redacted for pair in result.pairs}
    current = {pair.pair_id: pair.label for pair in result.pairs}
    records = []
    for pair_id, rows in by_pair.items():
        values = [row["p_same_effective"] for row in rows]
        mean = statistics.fmean(values)
        spread = statistics.stdev(values) if len(values) > 1 else 0.0
        reviews = sum(1 for row in rows if row["needs_review"])
        confidences = [row["confidence"] for row in rows if isinstance(row["confidence"], (int, float))]
        if spread >= 0.15:
            reason = "desacuerdo entre formulaciones"
        elif abs(mean - 0.5) < 0.2:
            reason = "puntuación cerca de 0.5"
        elif reviews:
            reason = "needs_review"
        else:
            reason = "acuerdo"
        records.append({
            "pair_id": pair_id,
            "current_label": current.get(pair_id, "?"),
            "n_formulations": len(rows),
            "p_mean": round(mean, 4),
            "p_std": round(spread, 4),
            "p_min": round(min(values), 4),
            "p_max": round(max(values), 4),
            "min_confidence": round(min(confidences), 4) if confidences else None,
            "needs_review": reviews,
            "priority_reason": reason,
            "pair_redacted": pair_text.get(pair_id, ""),
        })
    records.sort(key=lambda row: (-row["p_std"], abs(row["p_mean"] - 0.5), row["pair_id"]))
    for rank, record in enumerate(records, 1):
        record["priority"] = rank
    return records


def split_ids(pairs: list[Pair], seed: int = 539, min_validation: int = 4) -> dict:
    by_class = {}
    for label in ("S", "N"):
        ids = sorted(pair.pair_id for pair in pairs if pair.label == label)
        size = max(min_validation, math.ceil(len(ids) / 3))
        ranked = sorted(ids, key=lambda pair_id: hashlib.sha256(f"{seed}:split:{pair_id}".encode()).hexdigest())
        by_class[label] = {
            "validation": sorted(ranked[:size]),
            "training": sorted(set(ids) - set(ranked[:size])),
        }
    validation = sorted(by_class["S"]["validation"] + by_class["N"]["validation"])
    training = sorted(by_class["S"]["training"] + by_class["N"]["training"])
    return {"validation": validation, "training": training, "by_class": by_class}


def adoption_gate(result: RunResult) -> dict:
    """Suelo de adopción del pre-registro, derivado del corpus y su partición."""
    split = split_ids(result.pairs, seed=result.config.seed)
    validation_s = len(split["by_class"]["S"]["validation"])
    validation_n = len(split["by_class"]["N"]["validation"])
    n_pairs = len(result.pairs)
    blockers = []
    if n_pairs < ADOPTION_MIN_PAIRS:
        blockers.append(f"{n_pairs} < {ADOPTION_MIN_PAIRS} pares")
    if validation_s < ADOPTION_MIN_VALIDATION_PER_CLASS:
        blockers.append(f"{validation_s} S en validación < {ADOPTION_MIN_VALIDATION_PER_CLASS}")
    if validation_n < ADOPTION_MIN_VALIDATION_PER_CLASS:
        blockers.append(f"{validation_n} N en validación < {ADOPTION_MIN_VALIDATION_PER_CLASS}")
    return {
        "n_pairs": n_pairs,
        "validation": {"S": validation_s, "N": validation_n},
        "eligible": not blockers,
        "blockers": blockers,
    }


def rule_score(pair: Pair) -> float:
    """Regla determinista v2: 1 = S, 0 = N, 0.5 = abstención (sin duraciones)."""
    difference = pair.duration_difference_s
    if difference is None:
        return 0.5
    return 1.0 if difference <= RULE_MAX_DURATION_DELTA_S and not pair.variant_keywords else 0.0


def parse_strata(text: str) -> dict[str, tuple[int, int]]:
    """``A=1-24,B=25-54`` -> ``{"A": (1, 24), "B": (25, 54)}``."""
    strata = {}
    for item in filter(None, (part.strip() for part in text.split(","))):
        name, _, span = item.partition("=")
        low, _, high = span.partition("-")
        strata[name.strip()] = (int(low), int(high))
    return strata


def _auc_block(scores: list[float], rule: list[float], labels: list[int], config: Config) -> dict:
    return {
        "n": len(labels),
        "positives": sum(labels),
        "auc": stats.auc(scores, labels),
        "ci": stats.bootstrap_auc_ci(scores, labels, resamples=config.bootstrap, seed=config.seed),
        "rule_auc": stats.auc(rule, labels),
        "diff_ci": stats.bootstrap_auc_diff_ci(scores, rule, labels, resamples=config.bootstrap,
                                               seed=config.seed),
    }


def adoption_decision(result: RunResult) -> dict:
    """Criterio de adopción del pre-registro v2, aplicado una sola vez.

    Candidata única: la formulación de mayor AUC en entrenamiento (empate: orden
    de ``QUESTION_SPECS``). Se juzga en validación con el IC bootstrap sembrado
    y contra la regla v2. Las demás formulaciones son descriptivas.
    """
    gate = adoption_gate(result)
    split = split_ids(result.pairs, seed=result.config.seed)
    pair_by_id = {pair.pair_id: pair for pair in result.pairs}
    scores: dict[str, dict[int, float]] = {}
    for row in labeled_rows(result.rows):
        scores.setdefault(row["question_id"], {})[row["pair_id"]] = row["p_same_effective"]
    order = [spec["id"] for spec in QUESTION_SPECS if spec["id"] in scores]

    def labels_of(ids: list[int]) -> list[int]:
        return [1 if pair_by_id[i].label == "S" else 0 for i in ids]

    training = {}
    for question_id in order:
        ids = [i for i in split["training"] if i in scores[question_id]]
        training[question_id] = stats.auc([scores[question_id][i] for i in ids], labels_of(ids))
    ranked = [q for q in order if training[q] is not None]
    candidate = max(ranked, key=lambda q: (training[q], -order.index(q))) if ranked else None
    decision = {"gate": gate, "training_auc": training, "candidate": candidate, "adopt": False,
                "checks": {}, "validation": None, "operating_point": None, "sensitivity": None,
                "strata": []}
    if candidate is None:
        return decision
    ids = [i for i in split["validation"] if i in scores[candidate]]
    cand = [scores[candidate][i] for i in ids]
    rule = [rule_score(pair_by_id[i]) for i in ids]
    labels = labels_of(ids)
    block = _auc_block(cand, rule, labels, result.config)
    decision["validation"] = block
    lower = block["ci"][0] if block["ci"] else None
    decision["checks"] = {
        "ci_lower_ge_0.70": lower is not None and lower >= 0.70,
        "auc_ge_0.80": block["auc"] is not None and block["auc"] >= 0.80,
        "beats_rule_v2": (block["auc"] is not None and block["rule_auc"] is not None
                          and block["auc"] > block["rule_auc"]),
    }
    decision["adopt"] = gate["eligible"] and all(decision["checks"].values())
    climb = hill_climb(result, candidate)
    threshold = climb.get("threshold") if climb["applicable"] else None
    decision["operating_point"] = {
        "hill_climb": climb,
                "accuracy_at_0.5": stats.accuracy(cand, labels, 0.5),
        "balanced_accuracy_at_0.5": stats.balanced_accuracy(cand, labels, 0.5),
        "accuracy_at_threshold": stats.accuracy(cand, labels, threshold) if threshold is not None else None,
        "rule_accuracy": stats.accuracy(rule, labels, 1.0),
        "rule_balanced_accuracy": stats.balanced_accuracy(rule, labels, 1.0),
        "rule_abstentions": sum(1 for value in rule if value == 0.5),
    }
    development = result.config.development_stratum
    if development and development in result.config.strata:
        low, high = result.config.strata[development]
        kept = [i for i in ids if not low <= i <= high]
        decision["sensitivity"] = {
            "excluded": development,
            **_auc_block([scores[candidate][i] for i in kept], [rule_score(pair_by_id[i]) for i in kept],
                         labels_of(kept), result.config),
        }
    groups = dict(result.config.strata)
    for name, (low, high) in groups.items():
        every = [i for i in sorted(pair_by_id) if low <= i <= high and i in scores[candidate]]
        decision["strata"].append({"name": name, **_auc_block(
            [scores[candidate][i] for i in every], [rule_score(pair_by_id[i]) for i in every],
            labels_of(every), result.config)})
    for name, known in (("con duraciones", True), ("sin duraciones", False)):
        every = [i for i in sorted(pair_by_id)
                 if (pair_by_id[i].duration_difference_s is not None) == known and i in scores[candidate]]
        if every:
            decision["strata"].append({"name": name, **_auc_block(
                [scores[candidate][i] for i in every], [rule_score(pair_by_id[i]) for i in every],
                labels_of(every), result.config)})
    return decision


def hill_climb(result: RunResult, question_id: str | None = None) -> dict:
    """Ajuste de umbral solo si el pre-registro lo permite; si no, no aplicable."""
    split = split_ids(result.pairs, seed=result.config.seed)
    counts = {
        "train_S": len(split["by_class"]["S"]["training"]),
        "train_N": len(split["by_class"]["N"]["training"]),
        "val_S": len(split["by_class"]["S"]["validation"]),
        "val_N": len(split["by_class"]["N"]["validation"]),
    }
    if counts["train_S"] < 20 or counts["train_N"] < 20 or counts["val_S"] < 10 or counts["val_N"] < 10:
        return {
            "applicable": False,
            "reason": ("no procede: el pre-registro exige >=20 por clase en entrenamiento y "
                       ">=10 por clase en validación"),
            "counts": counts,
        }
    question_id = question_id or (result.rows[0]["question_id"] if result.rows else None)
    scores: dict[int, list[float]] = {}
    labels: dict[int, int] = {}
    for row in result.rows:
        if row["question_id"] != question_id or row["label"] not in {"S", "N"}:
            continue
        scores.setdefault(row["pair_id"], []).append(row["p_same_effective"])
        labels[row["pair_id"]] = 1 if row["label"] == "S" else 0
    consensus = {pair_id: statistics.fmean(values) for pair_id, values in scores.items()}
    training = sorted(split["training"])
    validation = sorted(split["validation"])
    sweep = stats.threshold_sweep([consensus[i] for i in training], [labels[i] for i in training])
    threshold, training_score = max(sweep, key=lambda item: (item[1], -item[0]))
    validation_score = stats.balanced_accuracy(
        [consensus[i] for i in validation], [labels[i] for i in validation], threshold
    )
    return {
        "applicable": True,
        "question_id": question_id,
        "threshold": threshold,
        "balanced_accuracy_training": training_score,
        "balanced_accuracy_validation": validation_score,
        "counts": counts,
    }


def _fmt(value, digits: int = 3) -> str:
    if value is None:
        return "n/a"
    if isinstance(value, float):
        return f"{value:.{digits}f}"
    return str(value)


def _interval(value) -> str:
    return f"[{value[0]:.3f}, {value[1]:.3f}]" if value else "n/a"


def adoption_section(decision: dict) -> list[str]:
    lines = ["", "## Decisión de adopción (pre-registro v2)", ""]
    if decision["candidate"] is None:
        return lines + ["- sin candidata: ninguna formulación tiene AUC en entrenamiento.", ""]
    training = ", ".join(f"{q} {_fmt(v)}" for q, v in decision["training_auc"].items())
    block = decision["validation"]
    lines += [
        f"- AUC en entrenamiento: {training}.",
        f"- candidata (mayor AUC en entrenamiento): {decision['candidate']}.",
        f"- validación: n={block['n']} ({block['positives']} S); AUC {_fmt(block['auc'])} "
        f"IC 95 % {_interval(block['ci'])}; regla v2 {_fmt(block['rule_auc'])}; "
        f"diferencia pareada IC 95 % {_interval(block['diff_ci'])}.",
        "- criterios: " + ", ".join(f"{name}={'sí' if ok else 'no'}" for name, ok in decision["checks"].items()) + ".",
    ]
    point = decision["operating_point"]
    climb = point["hill_climb"]
    lines.append(
        f"- punto de operación en validación: exactitud a 0.5 {_fmt(point['accuracy_at_0.5'])} "
        f"(balanceada {_fmt(point['balanced_accuracy_at_0.5'])}); "
        f"regla v2 {_fmt(point['rule_accuracy'])} (balanceada {_fmt(point['rule_balanced_accuracy'])}, "
        f"{point['rule_abstentions']} abstenciones)."
    )
    if climb["applicable"]:
        lines.append(
            f"- umbral del hill climb {_fmt(climb['threshold'])}: exactitud balanceada "
            f"{_fmt(climb['balanced_accuracy_training'])} en entrenamiento, "
            f"{_fmt(climb['balanced_accuracy_validation'])} en validación."
        )
    if decision["sensitivity"]:
        sens = decision["sensitivity"]
        lines.append(
            f"- sensibilidad sin el lote {sens['excluded']}: n={sens['n']} ({sens['positives']} S); "
            f"AUC {_fmt(sens['auc'])} IC 95 % {_interval(sens['ci'])}; regla v2 {_fmt(sens['rule_auc'])}."
        )
    for stratum in decision["strata"]:
        lines.append(
            f"- grupo {stratum['name']}: n={stratum['n']} ({stratum['positives']} S); "
            f"AUC {_fmt(stratum['auc'])} IC 95 % {_interval(stratum['ci'])}; regla v2 {_fmt(stratum['rule_auc'])}."
        )
    lines.append(f"- veredicto: {'ADOPTAR (solo sombra)' if decision['adopt'] else 'NO se adopta'}"
                 + ("" if decision["gate"]["eligible"] else f" (suelo: {'; '.join(decision['gate']['blockers'])})") + ".")
    return lines + [""]


def build_report(result: RunResult) -> str:
    metrics = metrics_by_question(result)
    baselines = baseline_metrics(result)
    positives = sum(1 for pair in result.pairs if pair.label == "S")
    negatives = sum(1 for pair in result.pairs if pair.label == "N")
    lines = [
        "# Informe DT-M · banco de identidad con jev-1.13-free",
        "",
        f"- run_id: {result.run_id}",
        f"- inicio (UTC): {result.started_utc}",
        f"- modelo pedido: {result.meta.get('model_requested', result.config.model)}",
        f"- simulado: {'sí' if result.meta.get('simulated', result.config.simulated) else 'no'}",
        f"- pares: {len(result.pairs)} ({positives} S, {negatives} N)",
        f"- semilla: {result.config.seed}; bootstrap: {result.config.bootstrap}",
        f"- commit: {result.meta.get('repo_commit') or 'n/a'}",
        "",
        "## Separación por formulación",
        "",
        "| pregunta | n | cobertura | AUC | IC 95 % | exactitud | exactitud decididas | ECE | pares más necesarios |",
        "|---|---|---|---|---|---|---|---|---|",
    ]
    for question_id in metrics:
        m = metrics[question_id]
        interval = f"[{m['ci'][0]:.3f}, {m['ci'][1]:.3f}]" if m["ci"] else "n/a"
        lines.append(
            f"| {question_id} | {m['n']} | {m['coverage']:.2f} | {_fmt(m['auc'])} | {interval} "
            f"| {_fmt(m['accuracy'])} | {_fmt(m['accuracy_decided'])} | {_fmt(m['ece'])} | {m['needed_n']} |"
        )
    lines += [
        "",
        "## Líneas base (AUC sobre los mismos pares)",
        "",
        f"- azar (0.5): {_fmt(baselines['random'])}",
        f"- frecuencia (mayoría): {_fmt(baselines['frequency'])}",
        f"- regla determinista v2 del propietario: {_fmt(baselines['rule_v2'])}",
        "",
        "## Cola de revisión (prioridad)",
        "",
        "| # | par | etiqueta actual | p medio | desv. | motivo |",
        "|---|---|---|---|---|---|",
    ]
    for record in pair_scores(result)[:10]:
        lines.append(
            f"| {record['priority']} | {record['pair_id']} | {record['current_label']} "
            f"| {record['p_mean']:.3f} | {record['p_std']:.3f} | {record['priority_reason']} |"
        )
    climb = hill_climb(result)
    lines += ["", "## Hill climb de umbrales", ""]
    if climb["applicable"]:
        lines.append(
            f"- umbral {_fmt(climb['threshold'])}: exactitud balanceada "
            f"{_fmt(climb['balanced_accuracy_training'])} en entrenamiento, "
            f"{_fmt(climb['balanced_accuracy_validation'])} en validación (evaluación única)."
        )
    else:
        lines.append(f"- {climb['reason']} ({climb['counts']}).")
    lines += adoption_section(adoption_decision(result))
    gate = adoption_gate(result)
    if gate["eligible"]:
        reading = (
            f"Lectura: con {gate['n_pairs']} pares se cumple el suelo de adopción. "
            "Se adopta una formulación solo si el límite inferior del IC 95 % del AUC es ≥ 0.70, "
            "su AUC en validación es ≥ 0.80 y supera a la regla determinista v2. "
            "El orden entre preguntas es una pista, no verdad calibrada."
        )
    else:
        blockers = "; ".join(gate["blockers"])
        reading = (
            f"Lectura: con {gate['n_pairs']} pares no se cumple el suelo de adopción "
            f"({blockers}); ninguna formulación se adopta en esta corrida. "
            "El orden entre preguntas es una pista, no verdad calibrada."
        )
    lines += ["", reading, ""]
    return "\n".join(lines)


# --------------------------------------------------------------------------- escritura


def write_outputs(result: RunResult) -> dict[str, Path]:
    out = result.config.out_dir
    out.mkdir(parents=True, exist_ok=True)
    paths = {}
    rows = sorted(result.rows, key=lambda row: (row["pair_id"], row["question_id"]))
    paths["scores"] = out / "scores.jsonl"
    with paths["scores"].open("w", encoding="utf-8") as handle:
        for row in rows:
            handle.write(json.dumps(row, ensure_ascii=False) + "\n")
    paths["meta"] = out / "run_meta.json"
    paths["meta"].write_text(json.dumps(result.meta, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    paths["queue"] = out / "review_queue.csv"
    records = pair_scores(result)
    with paths["queue"].open("w", encoding="utf-8", newline="") as handle:
        writer = csv.DictWriter(handle, fieldnames=list(records[0]) if records else ["pair_id"])
        writer.writeheader()
        writer.writerows(records)
    paths["report"] = out / "REPORT.md"
    paths["report"].write_text(build_report(result), encoding="utf-8")
    roc_dir = out / "roc"
    roc_dir.mkdir(exist_ok=True)
    for question_id in sorted({row["question_id"] for row in result.rows}):
        subset = [row for row in labeled_rows(result.rows) if row["question_id"] == question_id]
        points = stats.roc_points([row["p_same_effective"] for row in subset], _labels(subset))
        path = roc_dir / f"{question_id}.csv"
        with path.open("w", encoding="utf-8", newline="") as handle:
            writer = csv.writer(handle)
            writer.writerow(["threshold", "tpr", "fpr"])
            writer.writerows(points)
        paths[f"roc_{question_id}"] = path
    return paths


# --------------------------------------------------------------------------- CLI


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Banco DT-M de identidad con jev-1.13-free")
    parser.add_argument("--pairs", required=True, type=Path, help="markdown o JSONL de pares etiquetados")
    parser.add_argument("--out", required=True, type=Path, help="directorio de resultados (no versionado)")
    parser.add_argument("--client", choices=("real", "simulated"), default="real")
    parser.add_argument("--model", default=DEFAULT_MODEL)
    parser.add_argument("--questions", default=None, help="ids separados por comas (por defecto, todos)")
    parser.add_argument("--concurrency", type=int, default=8)
    parser.add_argument("--seed", type=int, default=539)
    parser.add_argument("--bootstrap", type=int, default=2000)
    parser.add_argument("--limit", type=int, default=None)
    parser.add_argument("--strata", default="", help="lotes descriptivos por rango de id, p. ej. A=1-24,B=25-54")
    parser.add_argument("--development-stratum", default=None,
                        help="lote del que salió el wording; se excluye en la sensibilidad")
    parser.add_argument("--dry-run", action="store_true", help="construye estados y hashes sin llamar al modelo")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    question_ids = args.questions.split(",") if args.questions else None
    pairs = load_pairs(args.pairs)
    if args.dry_run:
        split = split_ids(pairs, seed=args.seed)
        print(json.dumps({
            "pairs": len(pairs),
            "labels": {label: sum(1 for pair in pairs if pair.label == label) for label in ("S", "N", "?")},
            "split": {"validation": split["validation"], "training": split["training"]},
            "question_hashes": {spec["id"]: question_hash(spec) for spec in QUESTION_SPECS},
        }, indent=2, ensure_ascii=False))
        return 0
    simulated = args.client == "simulated"
    config = Config(
        pairs_path=args.pairs,
        out_dir=args.out,
        model="simulated" if simulated else args.model,
        question_ids=question_ids,
        concurrency=args.concurrency,
        seed=args.seed,
        bootstrap=args.bootstrap,
        limit=args.limit,
        simulated=simulated,
        strata=parse_strata(args.strata),
        development_stratum=args.development_stratum,
    )
    decide = real_client(args.model) if args.client == "real" else simulated_client
    result = run(config, decide, pairs)
    paths = write_outputs(result)
    print(build_report(result))
    for name, path in paths.items():
        print(f"{name}: {path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
