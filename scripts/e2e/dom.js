// Ayudantes que el runner e2e instala en la vista web (window.__e2e).
// Se envían antes de cada eval y solo se instalan una vez por carga de página.
if (!window.__e2e) {
  const errors = [];
  const originalError = console.error;
  console.error = (...args) => {
    errors.push(args.map((a) => (a && a.stack) || String(a)).join(' '));
    originalError.apply(console, args);
  };
  window.addEventListener('error', (e) => errors.push('onerror: ' + e.message));
  window.addEventListener('unhandledrejection', (e) => {
    const r = e.reason;
    errors.push('unhandledrejection: ' + ((r && r.message) || String(r)));
  });

  const CLICKABLE =
    'button, a, [role=button], [role=tab], [role=menuitem], [role=option], [role=switch], [role=checkbox], label, summary, li, input[type=checkbox], input[type=radio]';

  function visible(el) {
    if (!el || !el.isConnected) return false;
    const r = el.getBoundingClientRect();
    if (r.width === 0 || r.height === 0) return false;
    for (let n = el; n; n = n.parentElement) {
      const s = getComputedStyle(n);
      if (s.display === 'none' || s.visibility === 'hidden' || s.opacity === '0') return false;
    }
    return true;
  }

  function norm(text) {
    return (text || '').replace(/\s+/g, ' ').trim();
  }

  function describe(el) {
    if (!el) return null;
    const r = el.getBoundingClientRect();
    return {
      tag: el.tagName.toLowerCase(),
      id: el.id || null,
      testid: el.getAttribute('data-testid'),
      text: norm(el.innerText || el.value).slice(0, 120),
      rect: { x: r.x, y: r.y, width: r.width, height: r.height },
    };
  }

  // Busca por selector CSS, por texto visible o por ambos. Con texto devuelve
  // el elemento clicable más interno cuyo texto coincide (exacto o contenido).
  function findAll(q) {
    const scope = q.within ? document.querySelector(q.within) : document;
    if (!scope) return [];
    let nodes = Array.from(scope.querySelectorAll(q.selector || (q.text != null ? CLICKABLE : '*')));
    if (q.text != null) {
      const wanted = norm(q.text).toLowerCase();
      nodes = nodes.filter((el) => {
        const t = norm(el.innerText || el.value || el.getAttribute('aria-label')).toLowerCase();
        return q.exact ? t === wanted : t.includes(wanted);
      });
      nodes = nodes.filter((el) => !nodes.some((o) => o !== el && el.contains(o)));
    }
    return q.hidden ? nodes : nodes.filter(visible);
  }

  function find(q) {
    const all = findAll(q);
    return all.length ? all[q.index || 0] || null : null;
  }

  function mustFind(q) {
    const el = find(q);
    if (!el) throw new Error('no encontrado: ' + JSON.stringify(q));
    return el;
  }

  function click(q) {
    const el = mustFind(q);
    el.scrollIntoView({ block: 'center', inline: 'center' });
    const r = el.getBoundingClientRect();
    const opts = { bubbles: true, cancelable: true, composed: true, view: window, clientX: r.x + r.width / 2, clientY: r.y + r.height / 2, button: 0 };
    el.dispatchEvent(new PointerEvent('pointerdown', opts));
    el.dispatchEvent(new MouseEvent('mousedown', opts));
    if (typeof el.focus === 'function') el.focus();
    el.dispatchEvent(new PointerEvent('pointerup', opts));
    el.dispatchEvent(new MouseEvent('mouseup', opts));
    el.click();
    return describe(el);
  }

  function dblclick(q) {
    const el = mustFind(q);
    el.scrollIntoView({ block: 'center', inline: 'center' });
    const r = el.getBoundingClientRect();
    const opts = { bubbles: true, cancelable: true, composed: true, view: window, clientX: r.x + r.width / 2, clientY: r.y + r.height / 2, button: 0, detail: 2 };
    el.dispatchEvent(new MouseEvent('dblclick', opts));
    return describe(el);
  }

  function type(q, value, { clear = true } = {}) {
    const el = mustFind(q);
    el.focus();
    const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
    const setter = Object.getOwnPropertyDescriptor(proto, 'value').set;
    setter.call(el, (clear ? '' : el.value) + value);
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
    return describe(el);
  }

  function press(key, q, mods = {}) {
    const el = q ? mustFind(q) : document.activeElement || document.body;
    const code = key === ' ' ? 'Space' : key.length === 1 ? 'Key' + key.toUpperCase() : key;
    const opts = { key, code, bubbles: true, cancelable: true, composed: true,
      ctrlKey: !!mods.ctrl, shiftKey: !!mods.shift, altKey: !!mods.alt, metaKey: !!mods.meta };
    el.dispatchEvent(new KeyboardEvent('keydown', opts));
    el.dispatchEvent(new KeyboardEvent('keyup', opts));
    return describe(el);
  }

  // Problemas de maquetación medibles sin juicio estético: elementos que se
  // salen de la ventana en horizontal, texto recortado sin elipsis y botones
  // pisados por otro elemento en su centro.
  function layoutIssues() {
    const issues = [];
    const vw = document.documentElement.clientWidth;
    if (document.documentElement.scrollWidth > vw + 1) {
      issues.push({ kind: 'page-horizontal-scroll', width: document.documentElement.scrollWidth, viewport: vw });
    }
    for (const el of document.querySelectorAll('body *')) {
      if (!visible(el)) continue;
      const r = el.getBoundingClientRect();
      if (r.right > vw + 1 && r.left < vw && getComputedStyle(el).position !== 'fixed') {
        let clipped = false;
        for (let p = el.parentElement; p; p = p.parentElement) {
          const ox = getComputedStyle(p).overflowX;
          if (ox !== 'visible') { clipped = true; break; }
        }
        if (!clipped) issues.push({ kind: 'overflows-viewport', el: describe(el) });
      }
      const s = getComputedStyle(el);
      if (r.width >= 4 && r.height >= 4 && el.children.length === 0 && norm(el.innerText) && s.overflow === 'hidden' &&
          s.textOverflow !== 'ellipsis' && el.scrollWidth > el.clientWidth + 2 && s.whiteSpace === 'nowrap') {
        issues.push({ kind: 'text-clipped', el: describe(el) });
      }
    }
    // Un icono de Material Symbols cuya ligadura no existe en la fuente se
    // pinta como su nombre en texto: mucho más ancho que alto.
    for (const el of document.querySelectorAll('.material-symbols-outlined, .material-symbols-rounded, .material-icons')) {
      if (!visible(el)) continue;
      const r = el.getBoundingClientRect();
      if (r.width > r.height * 1.6 && norm(el.innerText).length > 2) {
        issues.push({ kind: 'broken-icon', el: describe(el) });
      }
    }
    // Cada control se desplaza antes a la vista: uno que solo queda bajo la
    // barra de estado hasta hacer scroll no es un fallo, uno que sigue tapado sí.
    for (const el of document.querySelectorAll('button, a, [role=button]')) {
      if (!visible(el)) continue;
      el.scrollIntoView({ block: 'center', inline: 'nearest' });
      const r = el.getBoundingClientRect();
      const cx = r.x + r.width / 2;
      const cy = r.y + r.height / 2;
      if (cx < 0 || cy < 0 || cx > vw || cy > window.innerHeight) continue;
      const top = document.elementFromPoint(cx, cy);
      if (top && top !== el && !el.contains(top) && !top.contains(el)) {
        issues.push({ kind: 'covered-control', el: describe(el), by: describe(top) });
      }
    }
    return issues;
  }

  // Cierra avisos transitorios (el «Pro tip» de atajos) para que no tapen
  // controles en capturas y comprobaciones de maquetación.
  function dismissHints() {
    let closed = 0;
    for (const box of document.querySelectorAll('div')) {
      if (!visible(box) || !/Pro tip/.test(box.innerText || '') || box.innerText.length > 200) continue;
      const button = Array.from(box.querySelectorAll('button')).find((b) => norm(b.innerText) === 'close');
      if (button) { button.click(); closed += 1; }
    }
    return closed;
  }

  window.__e2e = { errors, visible, find, findAll, describe, click, dblclick, type, press, layoutIssues, dismissHints, norm };
}
