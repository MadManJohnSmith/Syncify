import { ref } from 'vue'

/**
 * One clipboard helper for every "Copy" / "Copy full message" button, so the
 * views stop repeating `navigator.clipboard.writeText` with their own feedback.
 * `copied` stays true for `resetMs` so the button can show a check mark.
 */
export function useCopy(resetMs = 1600) {
    const copied = ref(false)
    const failed = ref(false)
    let timer: ReturnType<typeof setTimeout> | undefined

    async function copy(text: string): Promise<boolean> {
        failed.value = false
        try {
            await navigator.clipboard.writeText(text)
            copied.value = true
            if (timer) clearTimeout(timer)
            timer = setTimeout(() => { copied.value = false }, resetMs)
            return true
        } catch {
            copied.value = false
            failed.value = true
            return false
        }
    }

    return { copied, failed, copy }
}

/** Title and body joined the way a bug report expects them. */
export function fullMessage(title: string, description?: string): string {
    return description ? `${title}\n${description}` : title
}
