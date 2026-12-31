import { nextTick, readonly, ref } from 'vue'

export type LivePoliteness = 'polite' | 'assertive'

export interface ProgressAnnounceOptions {
  /** Coarse percentage step between spoken milestones (default: 25). */
  step?: number
  /** Bypass milestone throttling and announce immediately. */
  force?: boolean
}

const politeMessage = ref('')
const assertiveMessage = ref('')
let politeSeq = 0
let assertiveSeq = 0
const lastMilestoneByKey = new Map<string, number>()
const debounceTimersByKey = new Map<string, ReturnType<typeof setTimeout>>()

function cancelDebouncedAnnouncement(key?: string): void {
  if (key !== undefined) {
    const timer = debounceTimersByKey.get(key)
    if (timer !== undefined) {
      clearTimeout(timer)
      debounceTimersByKey.delete(key)
    }
    return
  }
  for (const timer of debounceTimersByKey.values()) {
    clearTimeout(timer)
  }
  debounceTimersByKey.clear()
}

/**
 * Coalesces rapid polite status updates (such as search typing or multi-select
 * clicks) under a caller-provided key so screen readers are not flooded.
 */
function announcePoliteDebounced(key: string, message: string, delayMs = 250): void {
  cancelDebouncedAnnouncement(key)
  const trimmed = message.trim()
  if (!trimmed) return

  if (delayMs <= 0) {
    announcePolite(trimmed)
    return
  }

  const timer = setTimeout(() => {
    debounceTimersByKey.delete(key)
    announcePolite(trimmed)
  }, delayMs)
  debounceTimersByKey.set(key, timer)
}

function writeRegion(target: typeof politeMessage, politeness: LivePoliteness, message: string): void {
  const trimmed = message.trim()
  if (!trimmed) return

  const seq = politeness === 'assertive' ? ++assertiveSeq : ++politeSeq

  if (target.value === trimmed) {
    target.value = ''
    void nextTick(() => {
      const currentSeq = politeness === 'assertive' ? assertiveSeq : politeSeq
      if (currentSeq === seq) {
        target.value = trimmed
      }
    })
    return
  }

  target.value = trimmed
}

function announcePolite(message: string): void {
  writeRegion(politeMessage, 'polite', message)
}

function announceAssertive(message: string): void {
  writeRegion(assertiveMessage, 'assertive', message)
}

function announce(message: string, politeness: LivePoliteness = 'polite'): void {
  if (politeness === 'assertive') {
    announceAssertive(message)
  } else {
    announcePolite(message)
  }
}

/**
 * Announces high-frequency progress updates at coarse milestones (default 25%,
 * 50%, 75%, 100%) so screen readers are not flooded during rapid ticks, while
 * always announcing completion (>= 100%) immediately.
 */
function announceProgress(
  key: string,
  percent: number,
  message: string,
  options: ProgressAnnounceOptions = {},
): boolean {
  const trimmed = message.trim()
  if (!trimmed) return false

  const clamped = Math.min(100, Math.max(0, Number.isFinite(percent) ? percent : 0))
  const step = Math.max(1, Math.round(options.step ?? 25))
  const lastBucket = lastMilestoneByKey.get(key)

  if (options.force) {
    const bucket = clamped >= 100 ? 100 : Math.floor(clamped / step) * step
    lastMilestoneByKey.set(key, bucket)
    announcePolite(trimmed)
    return true
  }

  if (clamped >= 100) {
    if (lastBucket === 100) return false
    lastMilestoneByKey.set(key, 100)
    announcePolite(trimmed)
    return true
  }

  const bucket = Math.floor(clamped / step) * step
  if (bucket <= 0) return false
  if (lastBucket !== undefined && bucket <= lastBucket) return false

  lastMilestoneByKey.set(key, bucket)
  announcePolite(trimmed)
  return true
}

function clearProgressKey(key: string): void {
  lastMilestoneByKey.delete(key)
}

export function resetLiveAnnouncer(): void {
  politeSeq++
  assertiveSeq++
  cancelDebouncedAnnouncement()
  politeMessage.value = ''
  assertiveMessage.value = ''
  lastMilestoneByKey.clear()
}

export function useLiveAnnouncer() {
  return {
    politeMessage: readonly(politeMessage),
    assertiveMessage: readonly(assertiveMessage),
    announce,
    announcePolite,
    announcePoliteDebounced,
    cancelDebouncedAnnouncement,
    announceAssertive,
    announceProgress,
    clearProgressKey,
  }
}
