<template>
  <BaseToggle
    title="Analyze BPM & tempo during download"
    subtitle="Extracts BPM, key and energy in the background as tracks download, without slowing down active downloads."
    :checked="enabled"
    test-id="analyze-bpm-on-download"
    @click="toggle"
  />
</template>

<script setup lang="ts">
import { onMounted, ref } from 'vue'
import BaseToggle from '@/components/settings/BaseToggle.vue'
import { settingsApi } from '@/api/settings'

const enabled = ref(false)

async function toggle() {
  const next = !enabled.value
  await settingsApi.saveSetting('dl_analyze_bpm_on_download', next ? 'true' : 'false')
  enabled.value = next
}

onMounted(async () => {
  // BPM-02: la clave solo existe una vez guardada; ausente = apagado.
  const kv = await settingsApi
    .getSettingsByKeys(['dl_analyze_bpm_on_download'])
    .catch(() => ({} as Record<string, string>))
  const value = kv?.dl_analyze_bpm_on_download
  enabled.value = value === 'true' || value === '1'
})
</script>
