<template>
  <BaseToggle
    title="Download new favorites automatically"
    subtitle="After each favorites sync, Syncify queues the new favorite tracks that are not downloaded yet, in your Settings quality."
    :checked="enabled"
    test-id="auto-download-new-favorites"
    @click="toggle"
  />
</template>

<script setup lang="ts">
import { formatActionError } from '@/composables/useActionError'
/** Opción apagada al inicio (decisión del 2026-12-25, download-pipeline.md). */
import { onMounted, ref } from 'vue'
import BaseToggle from '@/components/settings/BaseToggle.vue'
import { getAutoDownloadNewFavorites, setAutoDownloadNewFavorites } from '@/api/downloadJobs'
import { useToast } from '@/composables/useToast'

const enabled = ref(false)
const toast = useToast()

async function toggle() {
  try {
    enabled.value = await setAutoDownloadNewFavorites(!enabled.value)
  } catch (e) {
    toast.error('Could not save the setting', formatActionError(e))
  }
}

onMounted(async () => {
  enabled.value = await getAutoDownloadNewFavorites().catch(() => false)
})
</script>
