/**
 * Abre una dirección http(s) en el navegador del sistema (#49).
 *
 * En la ventana de Tauri `window.open(url, '_blank')` no lleva al navegador
 * del sistema; el plugin shell sí (`shell:allow-open` acepta solo http/https
 * en capabilities/default.json). Fuera de Tauri (tests, vista web) se usa
 * `window.open`.
 */
import { invoke } from '@tauri-apps/api/core'

export async function openExternal(url: string): Promise<void> {
    if (!/^https?:\/\//i.test(url)) throw new Error(`Refusing to open a non-web address: ${url}`)
    const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
    if (inTauri) {
        await invoke('plugin:shell|open', { path: url })
        return
    }
    window.open(url, '_blank', 'noopener,noreferrer')
}
