import { onBeforeUnmount, onMounted, ref, type Ref } from 'vue';

const QUERY = '(prefers-reduced-motion: reduce)';

/** `true` si el sistema pide menos movimiento; `false` donde no hay `matchMedia`. */
export function prefersReducedMotion(): boolean {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
    return window.matchMedia(QUERY).matches;
}

/** Preferencia reactiva: sigue los cambios del sistema mientras el componente está montado. */
export function useReducedMotion(): Ref<boolean> {
    const reduced = ref(prefersReducedMotion());
    let query: MediaQueryList | null = null;
    const onChange = (event: MediaQueryListEvent) => {
        reduced.value = event.matches;
    };

    onMounted(() => {
        if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
        query = window.matchMedia(QUERY);
        reduced.value = query.matches;
        query.addEventListener?.('change', onChange);
    });
    onBeforeUnmount(() => query?.removeEventListener?.('change', onChange));
    return reduced;
}
