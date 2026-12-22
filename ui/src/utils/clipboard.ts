/**
 * The one way to copy text. WebKitGTK/WebView2 can reject the async Clipboard
 * API (`NotAllowedError`), so it falls back to `execCommand('copy')`.
 */
export async function copyText(text: string): Promise<void> {
    try {
        await navigator.clipboard.writeText(text)
        return
    } catch {
        // Missing or rejected: try the legacy path below.
    }
    if (!copyWithTextarea(text)) throw new Error('Clipboard is not available')
}

function copyWithTextarea(text: string): boolean {
    const previousFocus = document.activeElement as HTMLElement | null
    const textarea = document.createElement('textarea')
    textarea.value = text
    textarea.setAttribute('readonly', '')
    textarea.setAttribute('aria-hidden', 'true')
    textarea.style.position = 'fixed'
    textarea.style.top = '0'
    textarea.style.left = '-9999px'
    document.body.appendChild(textarea)
    try {
        textarea.focus()
        textarea.select()
        return document.execCommand('copy')
    } catch {
        return false
    } finally {
        textarea.remove()
        previousFocus?.focus?.()
    }
}
