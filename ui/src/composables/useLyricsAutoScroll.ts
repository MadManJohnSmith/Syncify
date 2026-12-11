import { onBeforeUnmount, ref, type Ref } from 'vue';
import { centeredScrollTop } from '../utils/lyricsPresentation';

export const AUTO_SCROLL_RESUME_MS = 4000;

/**
 * Auto-scroll centrado en la línea activa. Un gesto manual del usuario (rueda,
 * toque, teclado, arrastre de la barra) lo pausa; vuelve solo tras
 * `resumeDelayMs` sin gestos, o al instante con `resume()` (botón «volver a la
 * línea actual»). Los desplazamientos programáticos no cuentan como gesto.
 */
export function useLyricsAutoScroll(options: {
    container: Ref<HTMLElement | null>;
    reducedMotion: Ref<boolean>;
    /** Elemento que debe quedar centrado; se vuelve a pedir al reanudar. */
    target: () => HTMLElement | null;
    resumeDelayMs?: number;
}) {
    const paused = ref(false);
    let timer: ReturnType<typeof setTimeout> | null = null;

    function clearTimer() {
        if (timer !== null) clearTimeout(timer);
        timer = null;
    }

    function scrollToTarget() {
        const container = options.container.value;
        const el = options.target();
        if (!container || !el) return;
        const containerRect = container.getBoundingClientRect();
        const elRect = el.getBoundingClientRect();
        const top = centeredScrollTop({
            scrollTop: container.scrollTop,
            containerTop: containerRect.top,
            containerHeight: container.clientHeight,
            elementTop: elRect.top,
            elementHeight: elRect.height,
        });
        if (typeof container.scrollTo === 'function') {
            container.scrollTo({ top, behavior: options.reducedMotion.value ? 'auto' : 'smooth' });
        } else {
            container.scrollTop = top;
        }
    }

    /** Centra el objetivo salvo que el usuario esté explorando por su cuenta. */
    function follow() {
        if (!paused.value) scrollToTarget();
    }

    function resume() {
        clearTimer();
        paused.value = false;
        scrollToTarget();
    }

    function notifyUserScroll() {
        paused.value = true;
        clearTimer();
        timer = setTimeout(resume, options.resumeDelayMs ?? AUTO_SCROLL_RESUME_MS);
    }

    onBeforeUnmount(clearTimer);
    return { paused, follow, resume, notifyUserScroll };
}
