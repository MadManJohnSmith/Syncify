"""El esqueleto es el mismo en todas las vistas: la cabecera no cambia de sitio al navegar, y Cozy/Compact la mueve en todas."""

import json

TAGS = {"smoke", "visual"}
TOLERANCE_PX = 1

MEASURE = """
  const rect = (el) => { const r = el.getBoundingClientRect(); return {left: r.left, top: r.top, right: r.right, height: r.height}; };
  const shown = (sel) => [...document.querySelectorAll(sel)].find(__e2e.visible);
  const header = shown('[data-testid="page-header"]');
  const title = header && header.querySelector('h1');
  return header && {header: rect(header), titleLeft: title.getBoundingClientRect().left};
"""


def run(session, app):
    app.dismiss_hints()
    hrefs = list(dict.fromkeys(link["href"] for link in app.nav_links()))
    measured, failures = {}, []
    for density in ("cozy", "compact"):
        app.click(selector=f"[data-testid='density-{density}']")
        app.settle()
        views = measured[density] = {}
        for href in hrefs:
            app.goto(href)
            views[href] = app.wait_for(MEASURE, what=f"cabecera de {href}")
            app.screenshot(f"{density}-{href.strip('/').replace('/', '-')}")
        reference_href, reference = next(iter(views.items()))
        for href, view in views.items():
            for key in ("left", "top", "right"):
                if abs(view["header"][key] - reference["header"][key]) > TOLERANCE_PX:
                    failures.append(f"{density} {href}: {key} de la cabecera en {view['header'][key]:.0f} px; "
                                    f"en {reference_href}, {reference['header'][key]:.0f}")
            if abs(view["titleLeft"] - reference["titleLeft"]) > TOLERANCE_PX:
                failures.append(f"{density} {href}: el título empieza en {view['titleLeft']:.0f} px; "
                                f"en {reference_href}, {reference['titleLeft']:.0f}")
    for href in hrefs:
        if measured["compact"][href]["header"]["height"] >= measured["cozy"][href]["header"]["height"]:
            failures.append(f"{href}: Compact no reduce la cabecera")
    (app.artifacts / "skeleton.json").write_text(json.dumps(measured, indent=2), encoding="utf-8")
    assert not failures, f"{len(failures)} diferencias de esqueleto:\n" + "\n".join(failures)
