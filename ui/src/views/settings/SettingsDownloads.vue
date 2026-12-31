<template>
  <div class="space-y-8 animate-in fade-in duration-300">
    <!-- Output flags are persisted as dl_generate_* settings used by the download worker. -->
    <section id="downloads-favorites" class="space-y-4" data-testid="auto-download-settings">
      <h3 class="text-lg font-semibold text-ink">Favorites</h3>
      <AutoDownloadNewFavoritesToggle />
    </section>

    <section id="downloads-sidecars" class="space-y-4" data-testid="sidecar-settings">
      <h3 class="text-lg font-semibold text-ink">Download sidecars</h3>
      <p class="text-xs text-ink-2">Controls new output only; disabling a sidecar does not delete existing files. Animated artwork is saved as a sidecar by default; embedding it as the FLAC front cover is opt-in and limited to 8 MB.</p>
      <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
        <label v-for="flag in sidecarFlags" :key="flag.key" class="flex items-center gap-3 p-3 rounded-lg bg-surface border border-line text-sm text-ink">
          <input type="checkbox" :data-testid="`sidecar-${flag.key}`" :checked="sidecars[flag.key]" @change="toggleSidecar(flag.key, $event)" />
          {{ flag.label }}
        </label>
      </div>
      <label class="flex items-center gap-3 p-3 rounded-lg bg-surface border border-line text-sm" :class="sidecars.dl_generate_animated_cover ? 'text-ink' : 'bg-shell text-ink-2'">
        <input
          type="checkbox"
          data-testid="sidecar-dl_embed_animated_cover"
          :checked="embedAnimatedCover"
          :disabled="!sidecars.dl_generate_animated_cover"
          @change="toggleEmbedAnimatedCover"
        />
        Embed animated cover in FLAC (animated WebP, up to 8 MB)
      </label>
      <!-- ADR-0032: animated + static cover coexistence when animated FLAC embedding is active. -->
      <fieldset
        data-testid="animated-cover-coexistence"
        class="p-3 rounded-lg border border-line space-y-2 text-sm"
        :class="sidecars.dl_generate_animated_cover && embedAnimatedCover ? 'bg-surface text-ink' : 'bg-shell text-ink-2'"
        :disabled="!sidecars.dl_generate_animated_cover || !embedAnimatedCover"
      >
        <legend class="text-xs font-medium text-ink-2 px-1">Animated &amp; static cover placement</legend>
        <label :for="`${formId}-coexistence-animated_in_static_out`" class="flex items-start gap-3 cursor-pointer">
          <input
            :id="`${formId}-coexistence-animated_in_static_out`"
            type="radio"
            name="dl_animated_cover_coexistence"
            value="animated_in_static_out"
            data-testid="coexistence-animated_in_static_out"
            :checked="animatedCoverCoexistence === 'animated_in_static_out'"
            @change="selectAnimatedCoverCoexistence('animated_in_static_out')"
          />
          <span>
            <span class="font-medium block">Animated inside FLAC, static outside (cover.jpg) — Default</span>
            <span class="text-xs text-ink-2 block">Keeps only the animated WebP inside the FLAC (recommended for Symfonium, which hides animation if any static image is embedded) and saves the static cover as cover.jpg in the album folder. A file whose static cover cannot be kept there is left unchanged.</span>
          </span>
        </label>
        <label :for="`${formId}-coexistence-both_embedded`" class="flex items-start gap-3 cursor-pointer">
          <input
            :id="`${formId}-coexistence-both_embedded`"
            type="radio"
            name="dl_animated_cover_coexistence"
            value="both_embedded"
            data-testid="coexistence-both_embedded"
            :checked="animatedCoverCoexistence === 'both_embedded'"
            @change="selectAnimatedCoverCoexistence('both_embedded')"
          />
          <span>
            <span class="font-medium block">Both inside FLAC</span>
            <span class="text-xs text-ink-2 block">Embeds the animated WebP as the front cover and the static image as a secondary embedded picture recognized by Syncify.</span>
          </span>
        </label>
        <p
          v-if="animatedCoverCoexistence === 'animated_in_static_out' && !sidecars.dl_generate_cover_art"
          data-testid="animated-cover-static-folder-disabled-note"
          class="text-xs text-ink-2 bg-shell border border-line rounded p-2"
        >
          Cover artwork sidecar is turned off, so cover.jpg will not be written to album folders. Enable "Cover artwork sidecar" above if you want the static cover saved alongside your audio files.
        </p>
        <p class="text-xs text-ink-3">To apply this setting to already-downloaded albums, run the animated cover sweep in Metadata.</p>
      </fieldset>
      <!-- #760: opt-in; solo omite el sidecar si lo incrustado quedó verificado en el audio. -->
      <div class="grid grid-cols-1 sm:grid-cols-2 gap-3" data-testid="embedded-sidecar-skips">
        <label v-for="flag in embeddedSkipFlags" :key="flag.key" class="flex items-center gap-3 p-3 rounded-lg bg-surface border border-line text-sm text-ink">
          <input type="checkbox" :data-testid="`sidecar-${flag.key}`" :checked="embeddedSkips[flag.key]" @change="toggleEmbeddedSkip(flag.key, $event)" />
          {{ flag.label }}
        </label>
      </div>
      <button type="button" class="btn btn--primary" @click="applySymfoniumSidecars">Use Symfonium sidecar preset</button>
      <p v-if="sidecarError" role="alert" class="text-sm text-error">{{ sidecarError }}</p>
    </section>

    <SilenceTrimSection />

    <RejectedDownloadsSection />
  </div>
</template>

<script setup lang="ts">
import { ref, onMounted } from 'vue'
import {
  settingsApi,
  ANIMATED_COVER_COEXISTENCE_KEY,
  normalizeAnimatedCoverCoexistence,
  type AnimatedCoverCoexistenceMode,
} from '@/api/settings'
import RejectedDownloadsSection from '@/components/settings/RejectedDownloadsSection.vue'
import SilenceTrimSection from '@/components/settings/SilenceTrimSection.vue'
import AutoDownloadNewFavoritesToggle from '@/components/settings/AutoDownloadNewFavoritesToggle.vue'
import { nextFormId } from '@/utils/formId'

const formId = nextFormId('settings-downloads')

const sidecarFlags = [
  { key: 'dl_generate_lyrics_lrc', label: 'Lyrics (.lrc)' },
  { key: 'dl_generate_cover_art', label: 'Cover artwork sidecar' },
  { key: 'dl_generate_animated_cover', label: 'Animated cover sidecar (when available)' },
  { key: 'dl_generate_booklet', label: 'Booklet' },
  { key: 'dl_generate_artist_sidecars', label: 'Artist sidecars' },
] as const
type SidecarKey = (typeof sidecarFlags)[number]['key']
const sidecars = ref<Record<SidecarKey, boolean>>({
  dl_generate_lyrics_lrc: true,
  dl_generate_cover_art: true,
  dl_generate_animated_cover: true,
  dl_generate_booklet: true,
  dl_generate_artist_sidecars: true,
})
// #760: no duplicar en un fichero aparte lo que ya va incrustado en el audio.
const embeddedSkipFlags = [
  { key: 'dl_skip_lrc_when_embedded', label: 'Skip the .lrc file when lyrics are embedded in the audio' },
  { key: 'dl_skip_cover_when_embedded', label: 'Skip the cover file when the cover is embedded in the audio' },
] as const
type EmbeddedSkipKey = (typeof embeddedSkipFlags)[number]['key']
const embeddedSkips = ref<Record<EmbeddedSkipKey, boolean>>({
  dl_skip_lrc_when_embedded: false,
  dl_skip_cover_when_embedded: false,
})
async function toggleEmbeddedSkip(key: EmbeddedSkipKey, event: Event) {
  const checked = (event.target as HTMLInputElement).checked
  sidecarError.value = null
  try {
    await settingsApi.saveSetting(key, String(checked))
    embeddedSkips.value[key] = checked
  } catch (error) {
    (event.target as HTMLInputElement).checked = embeddedSkips.value[key]
    sidecarError.value = `Could not save sidecar setting: ${String(error)}`
  }
}
const sidecarError = ref<string | null>(null)
// #623: opt-in, independent of the sidecar preset; disabled until the animated
// cover sidecar is enabled.
const embedAnimatedCover = ref(false)
const animatedCoverCoexistence = ref<AnimatedCoverCoexistenceMode>('animated_in_static_out')
async function toggleEmbedAnimatedCover(event: Event) {
  const checked = (event.target as HTMLInputElement).checked
  sidecarError.value = null
  try {
    await settingsApi.saveSetting('dl_embed_animated_cover', String(checked))
    embedAnimatedCover.value = checked
  } catch (error) {
    (event.target as HTMLInputElement).checked = embedAnimatedCover.value
    sidecarError.value = `Could not save animated cover embed setting: ${String(error)}`
  }
}
async function selectAnimatedCoverCoexistence(mode: AnimatedCoverCoexistenceMode) {
  const previous = animatedCoverCoexistence.value
  sidecarError.value = null
  animatedCoverCoexistence.value = mode
  try {
    await settingsApi.saveAnimatedCoverCoexistence(mode)
  } catch (error) {
    animatedCoverCoexistence.value = previous
    sidecarError.value = `Could not save animated cover placement setting: ${String(error)}`
  }
}
async function applySymfoniumSidecars() {
  sidecarError.value = null
  try {
    await settingsApi.saveSettingsBatch(Object.fromEntries(sidecarFlags.map(flag => [flag.key, 'true'])))
    for (const flag of sidecarFlags) sidecars.value[flag.key] = true
  } catch (error) {
    sidecarError.value = `Could not apply sidecar preset: ${String(error)}`
  }
}
async function toggleSidecar(key: SidecarKey, event: Event) {
  const checked = (event.target as HTMLInputElement).checked
  sidecarError.value = null
  try {
    await settingsApi.saveSetting(key, String(checked))
    sidecars.value[key] = checked
  } catch (error) {
    (event.target as HTMLInputElement).checked = sidecars.value[key]
    sidecarError.value = `Could not save sidecar setting: ${String(error)}`
  }
}

onMounted(async () => {
  try {
    const sidecarKv = await settingsApi.getSettingsByKeys([
      ...sidecarFlags.map(flag => flag.key),
      ...embeddedSkipFlags.map(flag => flag.key),
      'dl_embed_animated_cover',
      ANIMATED_COVER_COEXISTENCE_KEY,
    ])
    for (const flag of embeddedSkipFlags) {
      const value = sidecarKv[flag.key]
      if (value !== undefined) embeddedSkips.value[flag.key] = value === 'true' || value === '1'
    }
    for (const flag of sidecarFlags) {
      const value = sidecarKv[flag.key]
      if (value !== undefined) sidecars.value[flag.key] = value === 'true' || value === '1'
    }
    embedAnimatedCover.value = sidecarKv.dl_embed_animated_cover === 'true' || sidecarKv.dl_embed_animated_cover === '1'
    animatedCoverCoexistence.value = normalizeAnimatedCoverCoexistence(
      sidecarKv[ANIMATED_COVER_COEXISTENCE_KEY]
    )
  } catch (err) {
    console.error('Failed to initialize download settings:', err)
  }
})
</script>
