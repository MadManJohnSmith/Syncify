/**
 * Modo de pintado ligero (#489).
 *
 * Cuando WebKitGTK corre sin composición acelerada (ruta `compatible`), cairo
 * repinta en CPU cada `backdrop-filter`, cada `filter: blur` y cada animación
 * de opacidad, y la UI va a tirones aunque no haya nada que hacer.
 *
 * La clase `render-lite` en `<html>` neutraliza esos efectos desde
 * `styles/main.css`. Desde #54 la decide la ruta efectiva del arranque, que el
 * backend publica en `window.__SYNCIFY_RENDER_ROUTE__` antes del primer
 * pintado: con la ruta `accelerated` la GPU pinta los efectos y se conservan.
 * Sin ruta publicada se asume CPU en Linux, el comportamiento anterior.
 */
export const RENDER_LITE_CLASS = 'render-lite'

declare global {
    interface Window {
        __SYNCIFY_RENDER_ROUTE__?: string
    }
}

/** `true` si el motor de pintado corre sin composición acelerada. */
export function shouldUseRenderLite(userAgent: string, renderRoute?: string): boolean {
    const linuxWebKitGtk = /Linux/i.test(userAgent) && !/Android/i.test(userAgent)
    return linuxWebKitGtk && renderRoute !== 'accelerated'
}

export function applyRenderLite(root: HTMLElement, userAgent: string): boolean {
    const route = typeof window === 'undefined' ? undefined : window.__SYNCIFY_RENDER_ROUTE__
    const lite = shouldUseRenderLite(userAgent, route)
    root.classList.toggle(RENDER_LITE_CLASS, lite)
    return lite
}
