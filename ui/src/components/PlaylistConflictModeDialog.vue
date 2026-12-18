<template>
  <BaseModal
    :open="open"
    title="Keep your local changes?"
    size="md"
    :persistent="busy"
    data-testid="playlist-conflict-mode-dialog"
    @close="emit('cancel')"
  >
    <div class="space-y-4">
      <p class="text-ink-2">
        “{{ playlistName }}”<template v-if="serviceName"> comes from {{ serviceName }}</template>.
        By default the provider wins and this edit would be overwritten on the next sync.
        Choose how future conflicts should be handled before saving.
      </p>

      <button
        type="button"
        data-testid="conflict-mode-editable"
        :disabled="busy"
        class="choice-card"
        @click="emit('choose', 'editable')"
      >
        <span class="block text-sm font-semibold text-ink">Editable</span>
        <span class="block text-xs text-ink-2 mt-1">
          Keep editing this playlist. If the provider changes the same thing, the conflict goes to review and nothing is overwritten.
        </span>
      </button>

      <button
        type="button"
        data-testid="conflict-mode-local"
        :disabled="busy"
        class="choice-card"
        @click="emit('choose', 'gana_local')"
      >
        <span class="block text-sm font-semibold text-ink">Local wins</span>
        <span class="block text-xs text-ink-2 mt-1">
          Keep this playlist as yours. Future provider changes are observed but never applied to it.
        </span>
      </button>
    </div>
    <template #footer>
      <button
        type="button"
        data-testid="conflict-mode-cancel"
        :disabled="busy"
        class="btn btn--secondary btn--compact"
        @click="emit('cancel')"
      >
        Cancel edit
      </button>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import type { PlaylistConflictMode } from '@/api/types'
import BaseModal from '@/components/ui/BaseModal.vue'

defineProps<{
  open: boolean
  playlistName: string
  serviceName?: string | null
  busy?: boolean
}>()

const emit = defineEmits<{
  (event: 'choose', mode: Extract<PlaylistConflictMode, 'editable' | 'gana_local'>): void
  (event: 'cancel'): void
}>()
</script>
