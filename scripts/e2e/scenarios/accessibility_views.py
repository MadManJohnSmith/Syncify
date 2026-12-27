"""Accesibilidad WCAG 2.1 A/AA con axe-core en cada vista: ninguna regla empeora respecto al techo de `a11y_baseline.json`."""

import json

from e2e import a11y

TAGS = {"smoke", "a11y"}


def run(session, app):
    app.dismiss_hints()
    baseline = a11y.load_baseline()
    report, riso_report, worse, better = {}, {}, [], []
    for href in dict.fromkeys(link["href"] for link in app.nav_links()):
        app.goto(href)
        per_theme = []
        for theme in a11y.EVAL_THEMES:
            found = a11y.run_axe(app, theme=theme)
            per_theme.append(found)
            if theme == "riso":
                riso_report[href] = found
            w, _ = a11y.check(href, found, baseline, theme=theme)
            worse += w
        merged = a11y.merge_violations(*per_theme)
        report[href] = merged
        _, b = a11y.check(href, merged, baseline)
        better += b
    (app.artifacts / "a11y.json").write_text(json.dumps(report, indent=2, ensure_ascii=False), encoding="utf-8")
    (app.artifacts / "a11y-riso.json").write_text(json.dumps(riso_report, indent=2, ensure_ascii=False), encoding="utf-8")
    if better:
        (app.artifacts / "a11y-better.txt").write_text(
            "Mejoras: baja el techo con `python -m e2e.a11y --lower-baseline <ejecución>`\n" + "\n".join(better) + "\n",
            encoding="utf-8")
    assert not worse, f"{len(worse)} empeoramientos de accesibilidad:\n" + "\n".join(worse)
