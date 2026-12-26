"""Accesibilidad WCAG 2.2 A/AA con axe-core en cada vista y overlays: ninguna regla empeora respecto al techo de `a11y_baseline.json`."""

import json

from e2e import a11y

TAGS = {"smoke", "a11y"}

STATUS_POPOVERS = (
    ("overlay:status-sync-popover", ".sync-status"),
    ("overlay:status-network-popover", "[data-testid='status-bar-network']"),
    ("overlay:status-storage-popover", "[data-testid='status-bar-storage']"),
)


def _record(key, found, baseline, report, worse, better):
    report[key] = found
    w, b = a11y.check(key, found, baseline)
    worse += w
    better += b


def run(session, app):
    app.dismiss_hints()
    baseline = a11y.load_baseline()
    report, worse, better = {}, [], []
    for href in dict.fromkeys(link["href"] for link in app.nav_links()):
        app.goto(href)
        _record(href, a11y.run_axe(app), baseline, report, worse, better)

    for key, trigger in STATUS_POPOVERS:
        if not app.exists(selector=trigger):
            continue
        app.click(selector=trigger)
        app.wait_for("return !!document.querySelector('.status-popover')", what=key)
        app.settle(0.3)
        _record(
            key,
            a11y.run_axe(app, context=".status-popover", tags=a11y.OVERLAY_TAGS),
            baseline,
            report,
            worse,
            better,
        )
        app.click(selector=".status-popover button[aria-label^='Close']")
        app.wait_for("return !document.querySelector('.status-popover')", what=f"cerrar {key}")

    app.eval("window.dispatchEvent(new CustomEvent('syncify:open-fullscreen-player')); return true")
    app.wait_for("return !!document.querySelector('[data-testid=\"fullscreen-player\"]')", what="overlay:fullscreen-player")
    app.settle(0.3)
    _record(
        "overlay:fullscreen-player",
        a11y.run_axe(app, context="[data-testid='fullscreen-player']", tags=a11y.OVERLAY_TAGS),
        baseline,
        report,
        worse,
        better,
    )
    app.click(selector="[data-testid='close-fullscreen-player']")
    app.wait_for("return !document.querySelector('[data-testid=\"fullscreen-player\"]')", what="cerrar fullscreen-player")

    (app.artifacts / "a11y.json").write_text(json.dumps(report, indent=2, ensure_ascii=False), encoding="utf-8")
    if better:
        (app.artifacts / "a11y-better.txt").write_text(
            "Mejoras: baja el techo con `python -m e2e.a11y --lower-baseline <ejecución>`\n" + "\n".join(better) + "\n",
            encoding="utf-8")
    assert not worse, f"{len(worse)} empeoramientos de accesibilidad:\n" + "\n".join(worse)
