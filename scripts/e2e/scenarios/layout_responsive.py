"""Maquetación a 1280×800, 1600×1000 y 1920×1080: ningún control tapado ni nada fuera de la ventana en ninguna vista.

Las comprobaciones son geométricas (`__e2e.layoutIssues()` en `dom.js`), no
estéticas: un botón cuyo centro pertenece a otro elemento no recibe el clic, y
un elemento que sale de la ventana sin contenedor con scroll no se ve y un
icono sin glifo en la fuente se pinta como su nombre en texto. El
texto recortado sin elipsis queda en `layout.json` como aviso.
"""

import json

TAGS = {"smoke", "visual"}
SIZES = [(1280, 800), (1600, 1000), (1920, 1080)]
BLOCKING = {"covered-control", "overflows-viewport", "page-horizontal-scroll", "broken-icon"}


def run(session, app):
    app.dismiss_hints()
    hrefs = list(dict.fromkeys(link["href"] for link in app.nav_links()))
    report, failures = {}, []
    for width, height in SIZES:
        app.set_size(width, height)
        for href in hrefs:
            app.goto(href)
            issues = app.layout_issues()
            key = f"{width}x{height} {href}"
            report[key] = issues
            for issue in issues:
                if issue["kind"] in BLOCKING:
                    el = issue.get("el") or {}
                    by = (issue.get("by") or {}).get("text", "")[:40]
                    failures.append(f"{key}: {issue['kind']} «{el.get('text', '')[:40]}»" + (f" bajo «{by}»" if by else ""))
            if any(i["kind"] in BLOCKING for i in issues):
                app.screenshot(f"{width}x{height}-{href.strip('/').replace('/', '-')}")
    (app.artifacts / "layout.json").write_text(json.dumps(report, indent=2, ensure_ascii=False), encoding="utf-8")
    assert not failures, f"{len(failures)} problemas de maquetación:\n" + "\n".join(failures)
