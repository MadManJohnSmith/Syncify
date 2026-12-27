<template>
  <BaseModal
    :open="accountLabel !== null"
    :title="`Remove “${accountLabel ?? ''}”?`"
    role="alertdialog"
    size="sm"
    :persistent="busy"
    :hide-close="busy"
    data-testid="settings-remove-account-dialog"
    @close="emit('cancel')"
  >
    <div class="space-y-4 text-sm">
      <div class="space-y-2 text-ink-2">
        <p><span class="font-medium text-error">Deleted:</span> the account, its credentials, its imported library entries, favorites, playlists and sync history.</p>
        <p><span class="font-medium text-ok">Kept:</span> canonical tracks, track sources and your downloaded files, so nothing shared is lost.</p>
        <p>Downloads and syncs running for this account are cancelled. This action cannot be undone.</p>
      </div>
      <label class="notice-banner is-warn cursor-pointer">
        <input v-model="deleteAudio" type="checkbox" class="mt-0.5" data-testid="settings-remove-account-audio" />
        <span class="text-ink-2">
          Also delete the audio files this account downloaded.
          <span class="block text-xs">Unchecked: the files stay on disk and in your library.</span>
        </span>
      </label>
    </div>
    <template #footer>
      <button type="button" class="btn btn--secondary" :disabled="busy" @click="emit('cancel')">Cancel</button>
      <button
        type="button"
        class="btn btn--danger-solid"
        :disabled="busy"
        data-testid="settings-remove-account-confirm"
        @click="emit('confirm', deleteAudio)"
      >{{ busy ? 'Deleting…' : 'Delete account' }}</button>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import { ref, watch } from 'vue'
import BaseModal from '@/components/ui/BaseModal.vue'

const props = defineProps<{ accountLabel: string | null; busy: boolean }>()
const emit = defineEmits<{ cancel: []; confirm: [deleteAudio: boolean] }>()

const deleteAudio = ref(false)
// Cada apertura parte de «conservar el audio».
watch(() => props.accountLabel, () => { deleteAudio.value = false })
</script>
