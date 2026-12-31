<script setup lang="ts">
/**
 * Shared error (States & Modals 4.6/4.14/4.18 + the error rule).
 *
 * The message is selectable, long detail expands, and "Copy full message"
 * copies title, message and detail together for a bug report. `variant`:
 * - `block`: centred, for a view or panel that failed to load;
 * - `card`: bordered card inside a page (History Load Failed);
 * - `inline`: one compact row in a form, list or modal.
 */
import { computed, ref, watch } from 'vue'
import AppIcon from './AppIcon.vue'
import { ICONS } from '@/design/icons'
import { useCopy } from '@/composables/useCopy'
import { useLiveAnnouncer } from '@/composables/useLiveAnnouncer'

const props = withDefaults(
  defineProps<{
    id?: string
    title: string
    message?: string
    /** Raw error text (stack, HTTP body); hidden behind "Show details". */
    detail?: string
    variant?: 'block' | 'card' | 'inline'
    /** Announce the error through the persistent LiveAnnouncer on mount and text changes. */
    announce?: boolean
    retryLabel?: string
    /** data-testid for the retry button, for views whose tests click it. */
    retryTestid?: string
    secondaryLabel?: string
    /** data-testid for the secondary action button. */
    secondaryTestid?: string
  }>(),
  { variant: 'card', announce: true },
)

defineEmits<{ retry: []; secondary: [] }>()

const open = ref(false)
const { copied, copy } = useCopy()
const { announceAssertive } = useLiveAnnouncer()
const fullText = computed(() => [props.title, props.message, props.detail].filter(Boolean).join('\n'))
const announcementText = computed(() => [props.title, props.message].filter(Boolean).join('. '))

watch(
  [() => props.announce, announcementText],
  ([shouldAnnounce, text]) => {
    if (shouldAnnounce && text) {
      announceAssertive(text)
    }
  },
  { immediate: true },
)
</script>

<template>
  <div :id="id" class="error-message" :class="`is-${variant}`">
    <span class="error-tile"><AppIcon :name="ICONS.status.error" :size="variant === 'inline' ? 'sm' : 'lg'" /></span>
    <div class="error-body">
      <p class="error-title select-text">{{ title }}</p>
      <p v-if="message" class="error-text select-text">{{ message }}</p>
      <pre v-if="detail && open" class="error-detail select-text">{{ detail }}</pre>
      <div class="error-actions">
        <button v-if="retryLabel" type="button" class="error-button is-primary" :data-testid="retryTestid" @click="$emit('retry')">
          <AppIcon :name="ICONS.sync.retry" size="xs" />{{ retryLabel }}
        </button>
        <button v-if="secondaryLabel" type="button" class="error-button" :data-testid="secondaryTestid" @click="$emit('secondary')">
          {{ secondaryLabel }}
        </button>
        <button
          v-if="detail"
          type="button"
          class="error-link"
          :aria-expanded="open"
          @click="open = !open"
        >{{ open ? 'Hide details' : 'Show details' }}</button>
        <button type="button" class="error-link" @click="copy(fullText)">
          <AppIcon :name="copied ? ICONS.status.check : ICONS.action.copy" size="xs" />
          {{ copied ? 'Copied' : 'Copy full message' }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.error-message { display: flex; gap: var(--space-3); color: var(--text-1); }
.error-message.is-block {
  flex-direction: column;
  align-items: center;
  text-align: center;
  padding: var(--space-8) var(--space-4);
}
.error-message.is-card {
  padding: var(--space-4);
  border-radius: var(--radius-lg);
  border: 1px solid color-mix(in srgb, var(--error) 35%, var(--border));
  background: color-mix(in srgb, var(--error) 6%, var(--surface-1));
}
.error-message.is-inline { gap: var(--space-2); align-items: flex-start; }
.error-tile {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 36px;
  height: 36px;
  border-radius: var(--radius-md);
  border: 1px solid color-mix(in srgb, var(--error) 30%, transparent);
  background: color-mix(in srgb, var(--error) 15%, transparent);
  color: var(--error);
}
.is-inline .error-tile { width: auto; height: auto; border: 0; background: none; }
.error-body { min-width: 0; flex: 1; }
.is-block .error-body { max-width: 420px; }
.error-title { font-size: 13px; font-weight: 600; }
.is-inline .error-title { font-size: 12px; }
.error-text { margin-top: 2px; font-size: 12px; line-height: 1.45; color: var(--text-2); overflow-wrap: anywhere; }
.error-detail {
  margin-top: var(--space-2);
  max-height: 200px;
  overflow: auto;
  padding: var(--space-2);
  border-radius: var(--radius-md);
  background: var(--surface-lowest);
  font-family: var(--font-mono, ui-monospace, monospace);
  font-size: 12px;
  line-height: 1.45;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  color: var(--text-2);
  text-align: left;
}
.error-actions { display: flex; flex-wrap: wrap; align-items: center; gap: var(--space-2); margin-top: var(--space-2); }
.is-block .error-actions { justify-content: center; }
.error-button {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
  min-height: var(--target-min);
  padding: 0 var(--space-3);
  border-radius: var(--radius-md);
  border: 1px solid var(--border);
  background: var(--surface-lowest);
  font-size: 12px;
  font-weight: 500;
  color: var(--text-1);
}
.error-button:hover { background: var(--surface-2); }
.error-button.is-primary { background: var(--accent); border-color: var(--accent); color: var(--on-accent); }
.error-button.is-primary:hover { background: var(--accent-hover); }
.error-link {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
  min-height: var(--target-min);
  font-size: 12px;
  font-weight: 500;
  color: var(--text-2);
}
.error-link:hover { color: var(--text-1); text-decoration: underline; }
.error-button:focus-visible,
.error-link:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
</style>
