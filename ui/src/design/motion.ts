/**
 * Movimiento de elementos compartidos: una portada o un título que «viaja» de
 * un sitio a otro (el reproductor de la barra lateral al de pantalla
 * completa, una tarjeta de álbum a su detalle).
 *
 * Origen y destino se marcan con el mismo `data-shared-element="nombre"`. Se
 * vuela un fantasma (copia del destino, fijado sobre la ventana) entre los dos
 * rectángulos con la Web Animations API, así no le afecta el fundido del
 * contenedor que entra o sale. La duración sale del token `--motion-shared`;
 * con movimiento reducido vale 0 y no se anima nada.
 */

export const SHARED_ELEMENT_ATTR = 'data-shared-element';

/** Lo que el fantasma no hereda al salir de su contenedor. */
const COPIED_STYLES = [
    'fontFamily',
    'fontSize',
    'fontWeight',
    'lineHeight',
    'letterSpacing',
    'color',
    'textAlign',
    'textTransform',
    'whiteSpace',
    'textOverflow',
    'borderRadius',
    'backgroundColor',
] as const;

type Rect = Pick<DOMRect, 'left' | 'top' | 'width' | 'height'>;

function rootStyle(): CSSStyleDeclaration | null {
    if (typeof document === 'undefined' || typeof getComputedStyle !== 'function') return null;
    return getComputedStyle(document.documentElement);
}

/** Milisegundos de un token de duración (`420ms`, `0.42s`); 0 si no existe. */
export function motionMs(token: string): number {
    const raw = rootStyle()?.getPropertyValue(token).trim() ?? '';
    if (!raw) return 0;
    const value = parseFloat(raw);
    if (!Number.isFinite(value)) return 0;
    return raw.endsWith('ms') ? value : raw.endsWith('s') ? value * 1000 : value;
}

function motionEasing(): string {
    return rootStyle()?.getPropertyValue('--motion-ease').trim() || 'cubic-bezier(0.22, 1, 0.36, 1)';
}

function canAnimate(): boolean {
    return typeof Element !== 'undefined' && typeof Element.prototype.animate === 'function';
}

function isMeasurable(rect: Rect): boolean {
    return rect.width > 0 && rect.height > 0;
}

function onScreen(rect: Rect): boolean {
    if (!isMeasurable(rect) || typeof window === 'undefined') return false;
    return rect.left + rect.width > 0 && rect.top + rect.height > 0
        && rect.left < window.innerWidth && rect.top < window.innerHeight;
}

/** Copia inerte del elemento, fijada sobre la ventana en `rect`. */
function makeGhost(el: HTMLElement, rect: Rect): HTMLElement {
    const ghost = el.cloneNode(true) as HTMLElement;
    // Sin identificadores repetidos: ni pruebas ni lectores de pantalla lo ven.
    for (const node of [ghost, ...Array.from(ghost.querySelectorAll<HTMLElement>('[id],[data-testid],[data-shared-element]'))]) {
        node.removeAttribute('id');
        node.removeAttribute('data-testid');
        node.removeAttribute(SHARED_ELEMENT_ATTR);
    }
    ghost.setAttribute('aria-hidden', 'true');
    ghost.setAttribute('inert', '');
    const computed = getComputedStyle(el);
    for (const prop of COPIED_STYLES) ghost.style[prop] = computed[prop];
    Object.assign(ghost.style, {
        position: 'fixed',
        left: `${rect.left}px`,
        top: `${rect.top}px`,
        width: `${rect.width}px`,
        height: `${rect.height}px`,
        maxWidth: 'none',
        margin: '0',
        overflow: 'hidden',
        boxSizing: 'border-box',
        transformOrigin: '0 0',
        pointerEvents: 'none',
        zIndex: '400',
    });
    return ghost;
}

/** Transformación que lleva `home` sobre `rect` (escala uniforme por la altura). */
function placeOn(home: Rect, rect: Rect): string {
    const scale = rect.height / home.height;
    return `translate(${rect.left - home.left}px, ${rect.top - home.top}px) scale(${scale})`;
}

/**
 * Vuela una copia de `look` desde `from` hasta `to`. Los elementos de `hide`
 * quedan invisibles mientras dura el vuelo (el original que se ve al final y,
 * al volver, el origen sobre el que aterriza).
 */
export function flyGhost(look: HTMLElement, from: Rect, to: Rect, hide: HTMLElement[] = []): Promise<void> {
    const duration = motionMs('--motion-shared');
    if (!duration || !canAnimate() || !isMeasurable(from) || !isMeasurable(to)) return Promise.resolve();
    const home = look.getBoundingClientRect();
    if (!isMeasurable(home)) return Promise.resolve();

    const ghost = makeGhost(look, home);
    document.body.appendChild(ghost);
    const previous = hide.map((el) => el.style.visibility);
    hide.forEach((el) => { el.style.visibility = 'hidden'; });

    let finished = false;
    return new Promise<void>((resolve) => {
        const cleanUp = () => {
            if (finished) return;
            finished = true;
            ghost.remove();
            hide.forEach((el, i) => { el.style.visibility = previous[i]; });
            resolve();
        };
        const animation = ghost.animate(
            [{ transform: placeOn(home, from) }, { transform: placeOn(home, to) }],
            { duration, easing: motionEasing(), fill: 'forwards' },
        );
        animation.finished.then(cleanUp, cleanUp);
        // Red de seguridad: un fantasma nunca se queda en pantalla.
        setTimeout(cleanUp, duration + 250);
    });
}

/** Primer origen visible con ese nombre fuera de `scope`. */
function findSource(name: string, scope: HTMLElement): HTMLElement | null {
    const candidates = document.querySelectorAll<HTMLElement>(`[${SHARED_ELEMENT_ATTR}="${name}"]`);
    for (const el of Array.from(candidates)) {
        if (!scope.contains(el) && onScreen(el.getBoundingClientRect())) return el;
    }
    return null;
}

/**
 * Para una capa que entra o sale (el reproductor completo): cada elemento
 * marcado dentro de `scope` viaja desde (o hacia) su pareja de fuera.
 */
export function morphSharedElements(scope: HTMLElement, direction: 'enter' | 'leave'): Promise<void> {
    if (!motionMs('--motion-shared') || !canAnimate()) return Promise.resolve();
    const flights: Promise<void>[] = [];
    for (const target of Array.from(scope.querySelectorAll<HTMLElement>(`[${SHARED_ELEMENT_ATTR}]`))) {
        const name = target.getAttribute(SHARED_ELEMENT_ATTR);
        if (!name) continue;
        const source = findSource(name, scope);
        if (!source) continue;
        const sourceRect = source.getBoundingClientRect();
        const targetRect = target.getBoundingClientRect();
        flights.push(direction === 'enter'
            ? flyGhost(target, sourceRect, targetRect, [target])
            : flyGhost(target, targetRect, sourceRect, [target, source]));
    }
    return Promise.all(flights).then(() => undefined);
}

/**
 * Elementos que cambian de sitio dentro de la misma capa: se llama con el
 * diseño anterior aún en pantalla y se anima cuando `applied` termina (el
 * nuevo ya está puesto). Cada uno sale de donde estaba y acaba en su sitio.
 */
export async function glideElements(elements: HTMLElement[], applied: Promise<unknown>): Promise<void> {
    const duration = motionMs('--motion-shared');
    if (!duration || !canAnimate()) return;
    const before = elements.map((el) => el.getBoundingClientRect());
    await applied;
    elements.forEach((el, i) => {
        const now = el.getBoundingClientRect();
        if (!isMeasurable(before[i]) || !isMeasurable(now)) return;
        el.animate(
            [{ transform: placeOn(now, before[i]), transformOrigin: '0 0' }, { transform: 'none', transformOrigin: '0 0' }],
            { duration, easing: motionEasing() },
        );
    });
}

// Vuelo entre vistas (una tarjeta y la página que abre): el origen desaparece
// antes de que el destino exista, así que se guarda su rectángulo y su
// aspecto al pulsar, y se vuela cuando el destino se monta.
interface PendingFlight {
    rect: Rect;
    at: number;
}

const PENDING_TTL_MS = 1500;
const pending = new Map<string, PendingFlight>();

/** Recuerda dónde estaba el origen `name` justo antes de navegar. */
export function rememberSharedOrigin(name: string, el: Element | null | undefined): void {
    if (!el || !motionMs('--motion-shared')) return;
    const rect = el.getBoundingClientRect();
    if (onScreen(rect)) pending.set(name, { rect, at: Date.now() });
}

/** El destino `name` ya está en pantalla: vuela desde el origen recordado. */
export function landSharedElement(name: string, target: HTMLElement | null | undefined): Promise<void> {
    const flight = pending.get(name);
    pending.delete(name);
    if (!target || !flight || Date.now() - flight.at > PENDING_TTL_MS) return Promise.resolve();
    return flyGhost(target, flight.rect, target.getBoundingClientRect(), [target]);
}

/** Nombres de las parejas entre vistas. */
export const sharedCoverName = {
    album: (id: number | string) => `album-cover-${id}`,
    artist: (id: number | string) => `artist-image-${id}`,
};

/**
 * Al pulsar una tarjeta: guarda dónde estaba su portada (`[data-shared-cover]`
 * o el primer `TrackCover`) para que vuele hasta la cabecera del detalle.
 */
export function rememberCoverOrigin(name: string, event?: Event | null): void {
    const host = event?.currentTarget;
    if (!(host instanceof HTMLElement)) return;
    rememberSharedOrigin(name, host.querySelector('[data-shared-cover], .track-cover'));
}
