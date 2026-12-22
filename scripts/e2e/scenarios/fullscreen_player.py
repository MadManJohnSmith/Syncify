"""Reproductor completo: la portada viaja al abrirlo y, en Metadata y en la cola, baja a la esquina inferior izquierda junto a los controles."""

import json

from e2e import audio, fixtures

TAGS = {"smoke", "visual"}
PLATFORMS = {"linux"}  # PipeWire privado
AUDIO = True
SECONDS = 60.0
SIZES = [(1200, 800), (1920, 1080)]  # la ventana por defecto y la del diseño
MIN_FRAMES = 4  # posiciones intermedias: menos es un salto, no una animación

# Pulsa `action` y anota en cada fotograma dónde está `target` hasta que se queda quieto.
SAMPLE = """
  const target = () => %(target)s;
  const seen = [];
  %(action)s;
  const start = performance.now();
  while (performance.now() - start < 1200) {
    await new Promise(requestAnimationFrame);
    const el = target();
    if (!el) continue;
    const r = el.getBoundingClientRect();
    const at = [r.left, r.top, r.width].map(Math.round);
    if (!seen.length || seen[seen.length - 1].join() !== at.join()) seen.push(at);
  }
  return seen;
"""
COVER = "document.querySelector('[data-testid=\"fullscreen-cover-container\"]')"
# El fantasma que vuela desde la barra lateral es hijo directo de <body>.
GHOST = "[...document.body.children].find((el) => el.inert && el.style.position === 'fixed' && el.style.zIndex === '400')"


def seed(session):
    music = session.home / "Music" / "E2E"
    tracks = [
        {"title": f"Long Tone {name}", "duration_ms": int(SECONDS * 1000),
         "path": audio.make_tone_flac(music / f"{n:02d} - Long Tone {name}.flac", freq, SECONDS, title=f"Long Tone {name}")}
        for n, (name, freq) in enumerate({"A": 440.0, "B": 660.0}.items(), 1)
    ]
    session.track_ids = fixtures.seed_local_library(session.db_path, tracks)


def click(selector):
    return f"document.querySelector({json.dumps(selector)}).click()"


def run(session, app):
    [(album_id,)] = session.query("SELECT album_id FROM tracks WHERE id = ?", (session.track_ids[0],))
    app.dismiss_hints()
    app.eval(f"history.pushState({{}}, '', '/album/{album_id}'); dispatchEvent(new PopStateEvent('popstate')); return true")
    app.wait_route(f"/album/{album_id}")
    app.click(text="Play Album", selector="button")
    app.wait_text("Long Tone A", selector="[data-testid='sidebar-player-card']")
    app.settle()

    # Medir antes de capturar: `screenshot` congela las animaciones.
    moves = {"open": app.eval(SAMPLE % {
        "target": GHOST, "action": "dispatchEvent(new CustomEvent('syncify:open-fullscreen-player'))"})}
    for view in ("metadata", "queue", "lyrics"):
        moves[view] = app.eval(SAMPLE % {"target": COVER, "action": click(f"[data-testid='tab-{view}']")})
    (app.artifacts / "moves.json").write_text(json.dumps(moves), encoding="utf-8")

    boxes = """
      const box = (sel) => {
        const r = document.querySelector(sel).getBoundingClientRect();
        return {left: r.left, top: r.top, right: r.right, bottom: r.bottom, width: r.width, height: r.height};
      };
      const at = {screen: {width: innerWidth, height: innerHeight}};
      for (const [name, sel] of Object.entries(%s)) at[name] = box(sel);
      return at;
    """
    parts = {"cover": "[data-testid='fullscreen-cover-container']", "title": "[data-testid='fullscreen-title']",
             "row": "[data-testid='fullscreen-cover-meta-row']", "dock": "[data-testid='fullscreen-dock']",
             "lyrics": "[data-testid='panel-lyrics']"}
    issues = []
    for width, height in SIZES:
        app.set_size(width, height)
        app.click(selector="[data-testid='tab-lyrics']")
        app.settle()
        app.screenshot(f"{width}-lyrics")
        stage = app.eval(boxes % json.dumps(parts))
        for view in ("metadata", "queue"):
            app.click(selector=f"[data-testid='tab-{view}']")
            app.settle()
            app.screenshot(f"{width}-{view}")
            at = app.eval(boxes % json.dumps({**parts, "panel": f"[data-testid='panel-{view}']"}))
            cover, title, dock, panel = at["cover"], at["title"], at["dock"], at["panel"]
            rules = {
                "portada en la esquina inferior izquierda": cover["left"] < 40 and at["screen"]["height"] - cover["bottom"] < 40,
                "portada legible": cover["width"] >= 160,
                "datos a la derecha de la portada": title["left"] >= cover["right"] and at["row"]["left"] >= cover["right"],
                "datos y controles sin pisarse": title["right"] <= dock["left"] and at["row"]["right"] <= dock["left"],
                "controles a la derecha": at["screen"]["width"] - dock["right"] < 40,
                "panel por encima de los datos y al lado de la portada": panel["bottom"] <= title["top"] and panel["left"] >= cover["right"],
                "panel con contenido": panel["height"] > 100,
                "la letra no se mueve": all(abs(at["lyrics"][k] - stage["lyrics"][k]) < 1 for k in ("left", "top", "width")),
            }
            issues += [f"{width}×{height} {view}: {rule}: {json.dumps(at)}" for rule, ok in rules.items() if not ok]
    assert not issues, "la pista que suena no queda como en el diseño:\n" + "\n".join(issues)

    still = {name: len(path) for name, path in moves.items() if name != "queue" and len(path) < MIN_FRAMES}
    assert not still, f"cambios sin animación (posiciones distintas de la portada): {still}"
