import { ref } from 'vue'
import { copyText } from '@/utils/clipboard'
import { useLiveAnnouncer } from '@/composables/useLiveAnnouncer'

export interface CopyAnnounceOptions {
    successMessage?: string
    failureMessage?: string
}

const DEFAULT_SUCCESS_MESSAGE = 'Copied to clipboard'
const DEFAULT_FAILURE_MESSAGE = 'Could not copy to clipboard'

/**
 * Feedback state for every "Copy" / "Copy full message" button, on top of
 * `copyText`.
 * `copied` stays true for `resetMs` so the button can show a check mark, and
 * `useLiveAnnouncer` announces success politely or failure assertively.
 */
export function useCopy(resetMs = 1600, defaultOptions?: CopyAnnounceOptions) {
    const copied = ref(false)
    const failed = ref(false)
    let timer: ReturnType<typeof setTimeout> | undefined
    const { announcePolite, announceAssertive } = useLiveAnnouncer()

    async function copy(text: string, announceMessage?: string | CopyAnnounceOptions): Promise<boolean> {
        failed.value = false
        const opts: CopyAnnounceOptions = typeof announceMessage === 'string'
            ? { successMessage: announceMessage }
            : (announceMessage ?? {})
        const successMessage = opts.successMessage ?? defaultOptions?.successMessage ?? DEFAULT_SUCCESS_MESSAGE
        const failureMessage = opts.failureMessage ?? defaultOptions?.failureMessage ?? DEFAULT_FAILURE_MESSAGE

        try {
            await copyText(text)
            copied.value = true
            if (timer) clearTimeout(timer)
            timer = setTimeout(() => { copied.value = false }, resetMs)
            announcePolite(successMessage)
            return true
        } catch {
            copied.value = false
            failed.value = true
            announceAssertive(failureMessage)
            return false
        }
    }

    return { copied, failed, copy }
}

/** Title and body joined the way a bug report expects them. */
export function fullMessage(title: string, description?: string): string {
    return description ? `${title}\n${description}` : title
}
