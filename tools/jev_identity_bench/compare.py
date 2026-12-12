"""Comparación de modelos con el banco de identidad (addendum v3 del pre-registro).

Uso (desde ``tools/``)::

    python -m jev_identity_bench.compare --pairs <corpus.jsonl> --out <directorio local> \
        --url http://localhost:20128/v1/systemone --key-file ~/.config/syncify-bench/omniroute.key \
        --model openrouter/antdigital/lingdt-decision-fast-1.0:free=none \
        --model openrouter/perplexity/pplx-decider-v1.3:free=perplexity \
        --reuse jev-1.13-free=<run-v2> --concurrency 2

Reutiliza ``bench`` (formulaciones, partición, AUC, IC, regla v2) sin tocarlo.
Los resultados llevan títulos de la biblioteca: no se versionan; al issue solo
va la tabla agregada.
"""

from __future__ import annotations

import argparse
import json
import re
import statistics
import time
from pathlib import Path

from . import bench, stats
from .pairs import load_pairs
from .providers import ADAPTERS, ProviderClient, ProviderUnavailable, read_key, supported_question_ids
from .questions import QUESTION_SPECS, question_hash

#: Pre-registro v3: más de este porcentaje de pares con fallo HTTP/red = incompleto.
INCOMPLETE_FAILURE_RATE = 0.20
#: Empate de AUC puntual en validación: desempata cobertura y luego latencia.
TIE_EPSILON = 0.005


def slug(model: str) -> str:
    return re.sub(r"[^A-Za-z0-9._-]+", "_", model).strip("_")


def parse_model_arg(text: str) -> tuple[str, str]:
    """``id=adaptador``; el id puede llevar ``/`` y ``:``, el adaptador no."""
    model, _, adapter = text.rpartition("=")
    if not model:
        model, adapter = text, "none"
    if adapter not in ADAPTERS:
        raise ValueError(f"adaptador desconocido en {text!r}: {adapter}")
    return model, adapter


# --------------------------------------------------------------------------- corrida


def failed_pair_ids(result: bench.RunResult) -> set[int]:
    return {row["pair_id"] for row in result.rows if row["error"] is not None}


def run_model(config: bench.Config, client: ProviderClient, pairs, rate_limit_cooldown: float = 60.0,
              sleep=None) -> bench.RunResult:
    """Corrida completa y, una sola vez, segunda pasada de los pares que acabaron en 429.

    Es la única repetición permitida (pre-registro v3): los demás fallos no se
    reintentan. Los pares ya decididos no se vuelven a pedir.
    """
    if config.question_ids is None:
        config.question_ids = supported_question_ids(client.adapter, QUESTION_SPECS)
    result = bench.run(config, client.decide, pairs)
    limited = {row["pair_id"] for row in result.rows if row["error"] and "HTTP 429" in row["error"]}
    if limited:
        (sleep or time.sleep)(rate_limit_cooldown)
        again = bench.run(config, client.decide, [pair for pair in pairs if pair.pair_id in limited],
                          run_id=result.run_id)
        replaced = {row["pair_id"] for row in again.rows}
        result.rows = [row for row in result.rows if row["pair_id"] not in replaced] + again.rows
        result.meta["second_pass_pairs"] = len(limited)
    result.meta["provider"] = {
        "adapter": client.adapter,
        "rate_limited_responses": client.stats.rate_limited,
        "network_retries": client.stats.network_retried,
        "waited_s": round(client.stats.waited_s, 1),
    }
    return result


def load_result(run_dir: Path, pairs, config: bench.Config, corpus_sha256: str | None) -> bench.RunResult:
    """Corrida guardada, reutilizable solo si corpus, preguntas y partición son idénticos."""
    meta = json.loads((run_dir / "run_meta.json").read_text(encoding="utf-8"))
    expected = {spec["id"]: question_hash(spec) for spec in QUESTION_SPECS}
    if meta.get("pairs_sha256") != corpus_sha256:
        raise ValueError("la corrida guardada usó otro corpus: hay que repetirla")
    if meta.get("question_hashes") != expected:
        raise ValueError("la corrida guardada usó otras formulaciones: hay que repetirla")
    if meta.get("seed") != config.seed:
        raise ValueError("la corrida guardada usó otra semilla: hay que repetirla")
    if meta.get("simulated"):
        raise ValueError("la corrida guardada es simulada")
    rows = [json.loads(line) for line in (run_dir / "scores.jsonl").read_text(encoding="utf-8").splitlines() if line]
    return bench.RunResult(rows=rows, pairs=list(pairs), config=config, run_id=meta["run_id"],
                           started_utc=meta["started_utc"], meta=meta)


# --------------------------------------------------------------------------- resumen


def validation_scores(result: bench.RunResult, question_id: str) -> dict[int, float]:
    split = bench.split_ids(result.pairs, seed=result.config.seed)
    scores = {row["pair_id"]: row["p_same_effective"] for row in bench.labeled_rows(result.rows)
              if row["question_id"] == question_id}
    return {i: scores[i] for i in split["validation"] if i in scores}


def summarize_model(model: str, result: bench.RunResult) -> dict:
    decision = bench.adoption_decision(result)
    metrics = bench.metrics_by_question(result)
    candidate = decision["candidate"]
    pair_ids = {row["pair_id"] for row in result.rows}
    failed = failed_pair_ids(result)
    latencies = {}
    for row in result.rows:
        if row["latency_ms"] is not None and row["pair_id"] not in latencies:
            latencies[row["pair_id"]] = row["latency_ms"]
    block = decision["validation"] or {}
    point = decision["operating_point"] or {}
    failure_rate = len(failed) / len(pair_ids) if pair_ids else 1.0
    return {
        "model": model,
        "resolved": sorted({row["model_resolved"] for row in result.rows if row["model_resolved"]}),
        "pairs": len(pair_ids),
        "questions_evaluated": sorted({row["question_id"] for row in result.rows}),
        "failed_pairs": len(failed),
        "failure_rate": failure_rate,
        "complete": failure_rate <= INCOMPLETE_FAILURE_RATE and bool(pair_ids),
        "candidate": candidate,
        "training_auc": decision["training_auc"],
        "candidate_training_auc": decision["training_auc"].get(candidate) if candidate else None,
        "candidate_coverage": metrics[candidate]["coverage"] if candidate in metrics else None,
        "validation": block,
        "validation_scores": validation_scores(result, candidate) if candidate else {},
        "checks": decision["checks"],
        "adopt_v2_criteria": bool(decision["checks"]) and all(decision["checks"].values()),
        "accuracy_at_0.5": point.get("accuracy_at_0.5"),
        "rule_accuracy": point.get("rule_accuracy"),
        "mean_latency_ms": statistics.fmean(latencies.values()) if latencies else None,
        "per_question": {q: {"auc": m["auc"], "ci": m["ci"], "coverage": m["coverage"]}
                         for q, m in metrics.items()},
        "provider": result.meta.get("provider"),
        "second_pass_pairs": result.meta.get("second_pass_pairs", 0),
    }


def choose_best(summaries: list[dict], config: bench.Config, pairs) -> dict:
    """Regla del addendum v3: mayor AUC puntual de validación entre los modelos completos.

    Empate (< ``TIE_EPSILON``): mayor cobertura de la candidata y luego menor latencia.
    «Distinguible» solo si el límite inferior del IC pareado frente a cada otro
    modelo completo es > 0. Aparte se dice si supera a la regla v2.
    """
    eligible = [s for s in summaries if s["complete"] and s["validation"] and s["validation"].get("auc") is not None]
    split = bench.split_ids(pairs, seed=config.seed)
    label_of = {pair.pair_id: 1 if pair.label == "S" else 0 for pair in pairs}
    ids = sorted(split["validation"])
    labels = [label_of[i] for i in ids]
    if not eligible:
        return {"leader": None, "pairwise": {}, "distinguishable": False, "beats_rule": False,
                "reading": "ningún modelo completó la corrida"}

    def key(summary):
        return (-round(summary["validation"]["auc"] / TIE_EPSILON), -(summary["candidate_coverage"] or 0),
                summary["mean_latency_ms"] if summary["mean_latency_ms"] is not None else float("inf"))

    ordered = sorted(eligible, key=key)
    leader = ordered[0]
    pairwise = {}
    for other in ordered[1:]:
        a = [leader["validation_scores"][i] for i in ids]
        b = [other["validation_scores"][i] for i in ids]
        pairwise[other["model"]] = {
            "diff": leader["validation"]["auc"] - other["validation"]["auc"],
            "ci": stats.bootstrap_auc_diff_ci(a, b, labels, resamples=config.bootstrap, seed=config.seed),
        }
    distinguishable = all(p["ci"] is not None and p["ci"][0] > 0 for p in pairwise.values())
    rule_auc = leader["validation"]["rule_auc"]
    diff_ci = leader["validation"]["diff_ci"]
    beats_rule = (leader["validation"]["auc"] > rule_auc) and diff_ci is not None and diff_ci[0] > 0
    return {"leader": leader["model"], "order": [s["model"] for s in ordered], "pairwise": pairwise,
            "distinguishable": distinguishable, "beats_rule": beats_rule, "rule_auc": rule_auc}


# --------------------------------------------------------------------------- informe


def _f(value, digits: int = 3) -> str:
    return "n/a" if value is None else f"{value:.{digits}f}"


def _ci(value) -> str:
    return "n/a" if not value else f"[{value[0]:.3f}, {value[1]:.3f}]"


def render_report(summaries: list[dict], best: dict, config: bench.Config, meta: dict) -> str:
    lines = [
        "# Comparación de modelos · banco de identidad (addendum v3)", "",
        f"- corpus sha256: {meta.get('pairs_sha256')}",
        f"- pares: {meta.get('pairs_count')}; semilla {config.seed}; bootstrap {config.bootstrap}",
        "", "## Resumen por modelo (candidata de cada modelo, elegida en entrenamiento)", "",
        "| modelo | completa | formulaciones | candidata | cobertura | AUC entren. | AUC valid. | IC 95 % | regla v2 | "
        "dif. vs regla | IC dif. | pares con error | latencia media (ms) |",
        "|---|---|---|---|---|---|---|---|---|---|---|---|---|",
    ]
    for s in summaries:
        v = s["validation"] or {}
        diff = (v["auc"] - v["rule_auc"]) if v.get("auc") is not None and v.get("rule_auc") is not None else None
        lines.append(
            f"| {s['model']} | {'sí' if s['complete'] else 'INCOMPLETA'} | {len(s['questions_evaluated'])}/{len(QUESTION_SPECS)} | {s['candidate']} "
            f"| {_f(s['candidate_coverage'], 2)} | {_f(s['candidate_training_auc'])} | {_f(v.get('auc'))} "
            f"| {_ci(v.get('ci'))} | {_f(v.get('rule_auc'))} | {_f(diff)} | {_ci(v.get('diff_ci'))} "
            f"| {s['failed_pairs']}/{s['pairs']} | {_f(s['mean_latency_ms'], 0)} |")
    lines += ["", "## AUC por formulación en los 100 pares (descriptivo)", "",
              "| modelo | " + " | ".join(spec["id"] for spec in QUESTION_SPECS) + " |",
              "|---|" + "---|" * len(QUESTION_SPECS)]
    for s in summaries:
        cells = []
        for spec in QUESTION_SPECS:
            q = s["per_question"].get(spec["id"])
            cells.append("n/a" if not q else f"{_f(q['auc'])} (cob. {_f(q['coverage'], 2)})")
        lines.append(f"| {s['model']} | " + " | ".join(cells) + " |")
    lines += ["", "## Infraestructura", ""]
    for s in summaries:
        p = s["provider"] or {}
        lines.append(f"- {s['model']}: resuelto {s['resolved'] or 'n/a'}; 429 {p.get('rate_limited_responses', 'n/a')}; "
                     f"reintentos de red {p.get('network_retries', 'n/a')}; segunda pasada por 429: "
                     f"{s['second_pass_pairs']} pares.")
    lines += ["", "## Mejor modelo (regla del addendum)", ""]
    if best["leader"] is None:
        lines.append(f"- {best['reading']}.")
    else:
        lines.append(f"- orden por AUC de validación: {', '.join(best['order'])}.")
        lines.append(f"- líder: {best['leader']}.")
        for other, p in best["pairwise"].items():
            lines.append(f"  - frente a {other}: diferencia {_f(p['diff'])} IC pareado {_ci(p['ci'])}.")
        lines.append(f"- distinguible de todos los demás (límite inferior > 0): {'sí' if best['distinguishable'] else 'no'}.")
        lines.append(f"- supera a la regla v2 ({_f(best['rule_auc'])}) con IC pareado > 0: {'sí' if best['beats_rule'] else 'no'}.")
    lines.append("")
    return "\n".join(lines)


# --------------------------------------------------------------------------- CLI


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Comparación de modelos con el banco de identidad (v3)")
    parser.add_argument("--pairs", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--url", required=True)
    parser.add_argument("--key-file", required=True, type=Path)
    parser.add_argument("--model", action="append", default=[], help="id=adaptador (none|perplexity|respan)")
    parser.add_argument("--reuse", action="append", default=[], help="id=directorio de una corrida guardada")
    parser.add_argument("--concurrency", type=int, default=2)
    parser.add_argument("--seed", type=int, default=539)
    parser.add_argument("--bootstrap", type=int, default=2000)
    parser.add_argument("--limit", type=int, default=None)
    parser.add_argument("--strata", default="A=1-24,B=25-54,C=55-74,D=75-104")
    parser.add_argument("--development-stratum", default="A")
    parser.add_argument("--only", default=None, help="solo este modelo (resto: se carga lo ya guardado)")
    args = parser.parse_args(argv)

    pairs = load_pairs(args.pairs)
    corpus_sha = bench.file_sha256(args.pairs)
    base = bench.Config(pairs_path=args.pairs, out_dir=args.out, concurrency=args.concurrency, seed=args.seed,
                        bootstrap=args.bootstrap, limit=args.limit, strata=bench.parse_strata(args.strata),
                        development_stratum=args.development_stratum)
    key = read_key(args.key_file)
    args.out.mkdir(parents=True, exist_ok=True)

    results: dict[str, bench.RunResult] = {}
    for text in args.reuse:
        model, _, directory = text.partition("=")
        results[model] = load_result(Path(directory), pairs, base, corpus_sha)
    for text in args.model:
        model, adapter = parse_model_arg(text)
        model_dir = args.out / slug(model)
        if args.only and args.only != model:
            if (model_dir / "scores.jsonl").exists():
                results[model] = load_result(model_dir, pairs, base, corpus_sha)
            continue
        config = bench.Config(**{**base.__dict__, "out_dir": model_dir, "model": model})
        client = ProviderClient(args.url, model, key, adapter)
        try:
            result = run_model(config, client, pairs)
        except ProviderUnavailable as error:  # clave ilegible, etc.
            print(f"{model}: no se pudo correr ({error})")
            continue
        bench.write_outputs(result)
        results[model] = result
        done = len(failed_pair_ids(result))
        print(f"{model}: {len(result.pairs)} pares, {done} con error")

    summaries = [summarize_model(model, result) for model, result in results.items()]
    best = choose_best(summaries, base, pairs)
    meta = {"pairs_sha256": corpus_sha, "pairs_count": len(pairs)}
    report = render_report(summaries, best, base, meta)
    (args.out / "COMPARACION.md").write_text(report, encoding="utf-8")
    serializable = [{k: v for k, v in s.items() if k != "validation_scores"} for s in summaries]
    (args.out / "comparison.json").write_text(
        json.dumps({"summaries": serializable, "best": best}, indent=2, ensure_ascii=False), encoding="utf-8")
    print(report)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
