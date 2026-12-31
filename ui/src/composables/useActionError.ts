import { useToast, type ToastAction } from './useToast'

const DEFAULT_FALLBACK_MESSAGE = 'An unexpected error occurred.'
export const SOURCE_IDENTITY_MISSING_CODE = 'SourceIdentityMissing'
export const SOURCE_IDENTITY_MISSING_TITLE = 'Source identity missing'
const DEFAULT_MISSING_SOURCE_MESSAGE =
    'One or more tracks have no available streaming provider source.'

export interface SourceErrorToastOptions {
    /** Unknown error value caught from a rejected backend call or async action. */
    error: unknown
    /** Fallback toast title when the error is not SourceIdentityMissing. */
    fallbackTitle: string
    /** Custom description when SourceIdentityMissing is detected. */
    missingSourceMessage?: string
    /** Fallback message used when `error` cannot be normalized to readable text. */
    fallbackMessage?: string
}

export interface SourceErrorToastResult {
    id: string
    message: string
    isSourceIdentityMissing: boolean
}

export interface ActionErrorOptions {
    /** Plain-language user-facing toast title (no Rust command names or stack traces). */
    title: string
    /** Unknown error value caught from a rejected backend call or async action. */
    error: unknown
    /** Optional diagnostic prefix for console logging. */
    context?: string
    /** Fallback message used when `error` cannot be normalized to readable text. */
    fallbackMessage?: string
    /** Optional retry callback wired to a clickable `kind: 'retry'` toast action. */
    retry?: () => void | Promise<void>
    /** Custom label for the retry button (defaults to `'Retry'`). */
    retryLabel?: string
    /** Console log level for diagnostic output (defaults to `'error'`). */
    logLevel?: 'error' | 'warn'
}

export interface ActionErrorResult {
    id: string
    message: string
}

function cleanErrorText(raw: string): string {
    const lines = raw
        .split(/\r?\n/)
        .map(line => line.trim())
        .filter(Boolean)

    const cleanLines: string[] = []
    for (const line of lines) {
        if (/^stack backtrace:/i.test(line) || /^at\s+\S/.test(line)) {
            break
        }
        cleanLines.push(line)
    }

    return cleanLines.join(' ').replace(/\s+/g, ' ').trim()
}

/**
 * Normalize an unknown thrown value into a concise, plain-language description
 * suitable for persistent error toasts and inline error banners.
 */
export function formatActionError(
    error: unknown,
    fallback: string = DEFAULT_FALLBACK_MESSAGE,
): string {
    let raw = ''

    if (typeof error === 'string') {
        raw = error
    } else if (error instanceof Error) {
        raw = error.message
    } else if (error && typeof error === 'object') {
        const record = error as Record<string, unknown>
        if (typeof record.message === 'string') {
            raw = record.message
        } else if (typeof record.error === 'string') {
            raw = record.error
        }
    } else if (typeof error === 'number' || typeof error === 'boolean') {
        raw = String(error)
    }

    const cleaned = cleanErrorText(raw)
    return cleaned || fallback
}

/**
 * Log diagnostic details and surface a persistent error toast (recorded in
 * notification history) with an optional one-click retry action.
 */
export function reportActionError(options: ActionErrorOptions): ActionErrorResult {
    const message = formatActionError(options.error, options.fallbackMessage)
    const logPrefix = options.context ?? `${options.title}:`

    if (options.logLevel === 'warn') {
        console.warn(logPrefix, options.error)
    } else {
        console.error(logPrefix, options.error)
    }

    const actions: ToastAction[] | undefined = options.retry
        ? [{
            label: options.retryLabel ?? 'Retry',
            kind: 'retry',
            primary: true,
            handler: options.retry,
        }]
        : undefined

    const toast = useToast()
    const id = toast.error(options.title, message, actions)

    return { id, message }
}

export function isSourceIdentityMissing(error: unknown): boolean {
    return formatActionError(error, '').includes(SOURCE_IDENTITY_MISSING_CODE)
}

/**
 * Normalize an unknown error with `formatActionError`, classify `SourceIdentityMissing`
 * failures into the standard "Source identity missing" toast, or show a fallback
 * error toast otherwise.
 */
export function reportSourceAwareError(
    options: SourceErrorToastOptions,
): SourceErrorToastResult {
    const message = formatActionError(options.error, options.fallbackMessage)
    const toast = useToast()

    if (message.includes(SOURCE_IDENTITY_MISSING_CODE)) {
        const missingMessage = options.missingSourceMessage ?? DEFAULT_MISSING_SOURCE_MESSAGE
        const id = toast.error(SOURCE_IDENTITY_MISSING_TITLE, missingMessage)
        return { id, message: missingMessage, isSourceIdentityMissing: true }
    }

    const id = toast.error(options.fallbackTitle, message)
    return { id, message, isSourceIdentityMissing: false }
}

export function useActionError() {
    return {
        formatActionError,
        reportActionError,
        isSourceIdentityMissing,
        reportSourceAwareError,
    }
}
