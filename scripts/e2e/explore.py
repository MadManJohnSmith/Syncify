"""Exploración de la UI: elegir acciones válidas una tras otra y vigilar que nada se rompa.

Quién elige la acción es intercambiable:

- `RandomChooser(seed)`: aleatorio con semilla. Determinista dada la misma UI,
  gratis; encuentra cuelgues y errores por fuerza bruta.
- `JevChooser(goal)`: Jev (`jev-act`) elige la acción que avanza hacia un
  objetivo («abre un álbum y reprodúcelo»). Sirve para recorridos largos con
  sentido. Ruta única: OpenCode System One `jev-1.13-free` (scripts/jev_systemone.py).

Quién decide si algo está roto **no** es el que elige: el oráculo es el mismo
determinista de siempre. Cuenta como fallo un error nuevo en la consola de la
vista web, una línea ERROR o un pánico nuevos en el log, la app caída o la UI
colgada (un `eval` que no responde). Cada paso queda en `trace.json`; ante un
fallo se escribe `replay.py`, que repite la traza sin elegir nada.
"""

from __future__ import annotations

import json
import random
import re
import time
from dataclasses import asdict, dataclass, field
from pathlib import Path

from .client import App, BridgeError

import jev_systemone  # scripts/jev_systemone.py: scripts/ está en sys.path (python -m e2e desde scripts/)

# Nunca se pulsan: terminan la sesión, borran el estado que se está explorando
# o abren el navegador del sistema. El sandbox los haría inofensivos, pero la
# exploración dejaría de ser útil.
DENY = re.compile(r"(?i)\b(quit|exit|log ?out|sign ?out|disconnect|delete|remove|reset|wipe|purge|clear all|"
                  r"salir|borrar|eliminar|desconectar|restablecer)\b"
                  # Abren un diálogo nativo del SO (GTK `FileChooser`) que el DOM no
                  # puede cerrar: bloquea el hilo principal y el `eval` siguiente
                  # agota el tiempo (#843, `explore_random` con semilla de ese día).
                  r"|\b(browse|examinar|export|exportar|import|importar)\b")

# Fallos de comando que el sandbox provoca a propósito y la UI ya gestiona: la
# cuenta sembrada no tiene credenciales y no hay red. El envoltorio de `invoke`
# los escribe en la consola, pero no son defectos. Cualquier otro error de
# consola, y todo ERROR o pánico del log, sigue contando.
EXPECTED_COMMAND_ERRORS = re.compile(
    r'^\[Tauri\] Command "[a-z_]+" failed: .*('
    r'RequiresAuth|authentication required|Missing credentials'  # cuenta sin credenciales
    r'|error sending request|dns error|Network is unreachable|request failed'  # sin red
    r'|A login window is already open'  # segundo «Connect» mientras uno sigue abierto
    r'|API key no configurada|API key not configured'  # Last.fm/claves opcionales: el aviso dice dónde configurarla
    # El escenario no arranca PipeWire (`AUDIO = False`): el sandbox no tiene
    # salida de audio y `player_load_track` la reclama al pulsar Play (#843).
    # Los escenarios con `AUDIO = True` sí la tienen y no pasan por aquí.
    r'|no default audio output available'
    r')'
    r'|^MusicBrainz search failed|^Last\.fm enrichment failed',  # la UI lo registra sin el texto del error; sin red siempre falla
    re.IGNORECASE,
)
KNOWN_FILE = Path(__file__).with_name("explore_known.json")


def known_findings() -> list[tuple[re.Pattern, str]]:
    data = json.loads(KNOWN_FILE.read_text(encoding="utf-8"))
    return [(re.compile(k["pattern"]), k["issue"]) for k in data["known"]]


def ignored_console() -> re.Pattern:
    """Consola que el runner no cuenta al final de una exploración: lo esperado
    en el sandbox y lo ya conocido (cada hallazgo ya está en trace.json)."""
    parts = [EXPECTED_COMMAND_ERRORS.pattern] + [p.pattern for p, _ in known_findings()]
    return re.compile("|".join(f"(?:{p})" for p in parts), re.IGNORECASE)


def classify(problems: list[str], known: list[tuple[re.Pattern, str]]) -> tuple[list[str], list[str]]:
    """(nuevos, issues de los conocidos) de los problemas de un paso."""
    new, issues = [], []
    for problem in problems:
        hit = next((issue for pattern, issue in known if pattern.search(problem)), None)
        if hit:
            issues.append(hit)
        else:
            new.append(problem)
    return new, issues

OBSERVE_JS = r"""
  document.querySelectorAll('[data-e2e-cand]').forEach(el => el.removeAttribute('data-e2e-cand'));
  const sel = 'button, a[href], [role=button], [role=tab], [role=menuitem], [role=option], [role=switch], '
    + '[role=checkbox], input[type=checkbox], select, summary, .track-row';
  const out = [];
  let n = 0;
  for (const el of document.querySelectorAll(sel)) {
    if (!__e2e.visible(el) || el.disabled || el.getAttribute('aria-disabled') === 'true') continue;
    const href = el.getAttribute('href') || '';
    if (/^(https?:|mailto:)/.test(href)) continue;
    const r = el.getBoundingClientRect();
    const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
    if (hit && hit !== el && !el.contains(hit) && !hit.contains(el)) continue;  // tapado: no se puede pulsar
    const label = __e2e.norm(el.getAttribute('aria-label') || el.innerText || el.getAttribute('title') || el.value || '');
    if (!label && !el.getAttribute('data-testid')) continue;
    const id = 'c' + (++n);
    el.setAttribute('data-e2e-cand', id);
    out.push({id, tag: el.tagName.toLowerCase(), role: el.getAttribute('role') || el.tagName.toLowerCase(),
              label: label.slice(0, 80), testid: el.getAttribute('data-testid'),
              href: el.tagName === 'A' ? new URL(el.href).pathname : null});
  }
  const dialog = [...document.querySelectorAll('[role=dialog], .fixed.inset-0')].some(__e2e.visible);
  return {route: location.pathname, title: __e2e.norm(document.querySelector('h1')?.innerText || ''),
          dialog, candidates: out};
"""


@dataclass
class Step:
    n: int
    route: str
    action: dict
    chooser: str
    ms: float = 0.0
    problem: str | None = None


@dataclass
class Outcome:
    steps: list[Step] = field(default_factory=list)
    problem: str | None = None
    stopped: str | None = None  # el elector se retiró (Jev needs_review o bloqueado): no es un fallo
    known_hits: dict[str, int] = field(default_factory=dict)
    routes: set[str] = field(default_factory=set)
    actions: set[str] = field(default_factory=set)


def observe(app: App) -> dict:
    snap = app.eval(OBSERVE_JS)
    snap["candidates"] = [c for c in snap["candidates"] if not DENY.search(c["label"] or "")]
    return snap


def act(app: App, cand: dict) -> None:
    if cand["id"] == "escape":
        app.press("Escape")
    elif cand["id"] == "back":
        app.eval("history.back(); return true")
    else:
        app.eval(f"return __e2e.click({{selector: \"[data-e2e-cand='{cand['id']}']\"}})")


class RandomChooser:
    name = "random"

    def __init__(self, seed: int) -> None:
        self.rng = random.Random(seed)

    def choose(self, snap: dict, history: list[Step]) -> dict:
        options = list(snap["candidates"])
        if snap["dialog"] or self.rng.random() < 0.05:
            options.append({"id": "escape", "label": "Escape"})
        return self.rng.choice(options) if options else {"id": "back", "label": "back"}


class ChooserUnavailable(RuntimeError):
    pass


class JevChooser:
    """Pide a Jev (`jev-act`, ruta OpenCode System One) la siguiente acción hacia `goal`.

    Solo recibe evidencia de la UI del sandbox (rutas y etiquetas de controles
    sobre datos sintéticos), nunca datos del usuario. Un fallo del servicio o una
    elección sin confianza terminan el objetivo como needs_review: no se cae a
    otro elector.
    """

    name = "jev"

    # Umbral propio de la exploración (decisión delegada por el propietario,
    # 2026-12-01): aquí una elección dudosa no tiene coste (actúa en el sandbox y
    # el oráculo juzga), y con 0,5 Jev se retiraba en 4 de 5 objetivos ante
    # controles sin etiqueta clara. Por debajo de 0,3 sigue siendo needs_review.
    MIN_CONFIDENCE = 0.3

    def __init__(self, goal: str, timeout: float = 30.0) -> None:
        self.goal = goal
        self.timeout = timeout
        self.calls = 0
        self.decisions: list[dict] = []

    def request(self, snap: dict, history: list[Step]) -> tuple[dict, dict]:
        elements = {c["id"]: {"role": c["role"], "label": c["label"]} for c in snap["candidates"][:60]}
        criteria = {cid: f"Activate the observed {e['role']} «{e['label']}»." for cid, e in elements.items()}
        criteria["escape"] = "Close an open dialog or menu that blocks progress."
        criteria["blocked"] = "No observed control can advance the goal."
        recent = [f"{s.route}: {s.action.get('label')}" for s in history[-8:]]
        state = {
            "snapshot_id": f"step-{len(history)}",
            "goal": self.goal + " Stay inside the Syncify desktop app; never delete, reset or quit.",
            "surface": f"Syncify desktop app, route {snap['route']} «{snap['title']}»"
                       + (", a dialog is open" if snap["dialog"] else ""),
            "recent_actions": recent,
            "elements": elements,
            "allowed_actions": list(criteria),
        }
        questions = {"action": {
            "type": "choice",
            "instructions": "Choose the allowed next step that best advances the goal using only the observed "
                            "snapshot. Prefer controls not used in recent_actions.",
            "criteria": criteria,
        }}
        return state, questions

    def choose(self, snap: dict, history: list[Step]) -> dict:
        state, questions = self.request(snap, history)
        try:
            decision = jev_systemone.decide(state, questions, timeout=self.timeout)
        except jev_systemone.JevUnavailable as exc:
            raise ChooserUnavailable(f"needs_review: Jev no disponible ({exc})") from None
        self.calls += 1
        answer = decision.answers.get("action", {})
        value = jev_systemone.choice(answer, set(questions["action"]["criteria"]), self.MIN_CONFIDENCE)
        self.decisions.append({"step": len(history) + 1, "choice": answer.get("choice"),
                               "confidence": answer.get("confidence"), "accepted": value,
                               "latency_ms": decision.latency_ms, "cost": decision.cost,
                               "billing": decision.billing})
        if value is None:
            raise ChooserUnavailable(f"needs_review: elección sin confianza ({answer.get('choice')!r}, "
                                     f"confianza {answer.get('confidence')})")
        if value == "blocked":
            raise ChooserUnavailable("Jev: ningún control visible avanza hacia el objetivo")
        if value == "escape":
            return {"id": "escape", "label": "Escape"}
        return next(c for c in snap["candidates"] if c["id"] == value)


def _new_log_errors(session, seen: set[str]) -> list[str]:
    from .runner import log_errors  # import tardío: runner importa este módulo vía escenarios
    fresh = [line for line in log_errors(session, []) if line not in seen]
    seen.update(fresh)
    return fresh


def explore(session, app: App, chooser, steps: int, artifacts: Path) -> Outcome:
    outcome = Outcome()
    known = known_findings()
    seen_logs: set[str] = set(_new_log_errors(session, set()))
    console_before = len(app.console_errors())
    for n in range(1, steps + 1):
        try:
            snap = observe(app)
        except (BridgeError, OSError) as exc:  # OSError: el socket agotó el tiempo
            outcome.problem = f"paso {n}: la UI no responde al observar ({exc!r})"
            break
        outcome.routes.add(snap["route"])
        try:
            cand = chooser.choose(snap, outcome.steps)
        except ChooserUnavailable as exc:
            outcome.stopped = str(exc)
            break
        step = Step(n, snap["route"], {k: cand.get(k) for k in ("id", "tag", "label", "testid", "href")},
                    chooser.name)
        outcome.steps.append(step)
        outcome.actions.add(f"{snap['route']}|{cand.get('label')}")
        t0 = time.monotonic()
        try:
            act(app, cand)
            app.settle(0.3)
        except (BridgeError, OSError) as exc:  # OSError: un eval que no vuelve deja trace.json y replay.py
            if "no encontrado" not in str(exc):
                step.problem = f"acción falló: {exc!r}"
        step.ms = round((time.monotonic() - t0) * 1000, 1)
        problems = [step.problem] if step.problem else []
        if not session.app_running():
            problems.append("la app terminó")
        else:
            try:
                errors = app.console_errors()
                problems += [f"consola: {e}" for e in errors[console_before:]
                             if not EXPECTED_COMMAND_ERRORS.search(e)]
                console_before = len(errors)
            except (BridgeError, OSError) as exc:
                problems.append(f"UI colgada tras la acción ({exc!r})")
        problems += [f"log: {line}" for line in _new_log_errors(session, seen_logs)]
        new, issues = classify(problems, known)
        for issue in issues:
            outcome.known_hits[issue] = outcome.known_hits.get(issue, 0) + 1
        if problems:
            step.problem = "; ".join(problems)[:2000]
        if new or not session.app_running():
            outcome.problem = f"paso {n} ({snap['route']} → «{cand.get('label')}»): " + "; ".join(new or problems)[:2000]
            break
    write_trace(artifacts, outcome)
    if outcome.problem:
        write_replay(artifacts, outcome)
    return outcome


def write_trace(artifacts: Path, outcome: Outcome) -> None:
    data = {"problem": outcome.problem, "stopped": outcome.stopped, "known_hits": outcome.known_hits,
            "routes": sorted(outcome.routes), "distinct_actions": len(outcome.actions),
            "steps": [asdict(s) for s in outcome.steps]}
    (artifacts / "trace.json").write_text(json.dumps(data, indent=2, ensure_ascii=False), encoding="utf-8")


def write_replay(artifacts: Path, outcome: Outcome) -> Path:
    """Escenario que repite la traza sin elegir nada: base de la regresión."""
    lines = [f'"""Repetición de una exploración que falló: {outcome.problem!r}"""', "",
             'TAGS = {"explore-replay"}', "", "", "def run(session, app):", "    app.dismiss_hints()"]
    for s in outcome.steps:
        a = s.action
        lines.append(f"    # paso {s.n} en {s.route}")
        lines.append(f"    app.wait_route({s.route!r})")
        if a["id"] == "escape":
            lines.append("    app.press('Escape')")
        elif a["id"] == "back":
            lines.append("    app.eval('history.back(); return true')")
        elif a.get("testid"):
            lines.append(f"    app.click(selector={('[data-testid=' + repr(a['testid']) + ']')!r})")
        elif a.get("href") and a.get("tag") == "a":
            lines.append(f"    app.click(selector=\"a[href='{a['href']}']\")")
        else:
            lines.append(f"    app.click(text={a.get('label')!r}, selector={a.get('tag')!r}, exact=True)")
        lines.append("    app.settle(0.3)")
    path = artifacts / "replay.py"
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return path
