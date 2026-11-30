/**
 * Modo de pintado ligero (#489).
 *
 * En Linux la app arranca hoy siempre con WebKitGTK sin composición acelerada
 * (`WEBKIT_DISABLE_COMPOSITING_MODE=1` en `src-tauri/src/main.rs`; el modo
 * persistido aún no se lee al arrancar, #54). En ese camino cairo cada
 * `backdrop-filter`, cada `filter: blur` y cada animación de opacidad se
 * repinta en CPU, y la UI va a tirones aunque no haya nada que hacer.
 *
 * La clase `render-lite` en `<html>` neutraliza esos efectos desde
 * `styles/main.css`. Cuando #54 aterrice, la decisión debe salir del modo de
 * composición efectivo en vez de la plataforma.
 */
export const RENDER_LITE_CLASS = 'render-lite'

/** `true` si el motor de pintado corre sin composición acelerada. */
export function shouldUseRenderLite(userAgent: string): boolean {
    return /Linux/i.test(userAgent) && !/Android/i.test(userAgent)
}

export function applyRenderLite(root: HTMLElement, userAgent: string): boolean {
    const lite = shouldUseRenderLite(userAgent)
    root.classList.toggle(RENDER_LITE_CLASS, lite)
    return lite
}
