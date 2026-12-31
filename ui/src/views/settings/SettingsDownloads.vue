<template>
  <div class="space-y-8 animate-in fade-in duration-300">
    
    <!-- Output flags are persisted as dl_generate_* settings used by the download worker. -->
    <section class="space-y-4" data-testid="auto-download-settings">
      <h3 class="text-lg font-semibold text-ink">Favorites</h3>
      <AutoDownloadNewFavoritesToggle />
    </section>

    <section class="space-y-4" data-testid="sidecar-settings">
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

    <!-- Section 5: Folder & File Structure (Template Editor) -->
    <section class="space-y-4">
      <div class="pb-2 border-b border-line">
        <h3 class="text-lg font-semibold text-ink flex items-center gap-2">
          <span class="material-symbols-outlined text-accent-ink text-[22px]">segment</span>
          Folder & File Naming Structure
        </h3>
        <p class="text-xs text-ink-2 mt-0.5">Define naming templates and organization schema for music files</p>
      </div>

      <div>
        <label :for="`${formId}-preset`" class="block text-sm font-medium text-ink mb-2">Preset Templates</label>
        <div class="relative">
          <select 
            :id="`${formId}-preset`"
            data-testid="preset-template-select"
            v-model="selectedPreset" 
            class="w-full px-3 py-2 bg-surface border border-line rounded-lg text-ink text-sm focus-visible:focus-ring focus:border-accent appearance-none cursor-pointer"
          >
            <option v-for="(_preset, key) in folderPresets" :key="key" :value="key">{{ key }}</option>
            <option value="Custom">Custom (User Defined)</option>
          </select>
          <div class="absolute inset-y-0 right-0 flex items-center px-2 pointer-events-none text-ink-3">
            <span class="material-symbols-outlined text-[20px]">expand_more</span>
          </div>
        </div>
      </div>

      <div class="p-6 rounded-xl border border-line bg-surface space-y-4">
        <h4 class="font-medium text-ink mb-2">Template Editor</h4>
        
        <div>
          <div class="space-y-4">
            <div>
              <label :for="`${formId}-folder-template`" class="block text-sm font-medium text-ink mb-2">Folder template</label>
              <input 
                :id="`${formId}-folder-template`"
                type="text" 
                data-testid="folder-template-input"
                v-model="folderTemplate" 
                :aria-invalid="folderTemplateField.ariaInvalid.value"
                :aria-describedby="folderTemplateField.describedBy.value"
                @input="selectedPreset = 'Custom'" 
                @blur="saveTemplates"
                class="w-full px-3 py-2 bg-shell border border-line rounded-lg text-ink font-mono text-sm focus-visible:focus-ring focus:border-accent"
              />
            </div>
            <div>
              <label :for="`${formId}-file-template`" class="block text-sm font-medium text-ink mb-2">File naming template</label>
              <input 
                :id="`${formId}-file-template`"
                type="text" 
                data-testid="file-template-input"
                v-model="fileTemplate" 
                :aria-invalid="fileTemplateField.ariaInvalid.value"
                :aria-describedby="fileTemplateField.describedBy.value"
                @input="selectedPreset = 'Custom'" 
                @blur="saveTemplates"
                class="w-full px-3 py-2 bg-shell border border-line rounded-lg text-ink font-mono text-sm focus-visible:focus-ring focus:border-accent"
              />
            </div>
          </div>

          <div aria-live="assertive" aria-atomic="true">
            <p v-if="templateError" :id="templateErrorId" data-testid="template-error" role="alert" class="mt-2 text-xs text-error">{{ templateError }}</p>
          </div>

          <div aria-live="assertive" aria-atomic="true">
            <p v-if="unknownTemplateVariables.length" :id="unknownTemplateVariablesId" data-testid="unknown-template-variables" role="alert" class="mt-2 text-xs text-warn">
              Unknown variables are removed from the generated path:
              <span class="font-mono">{{ unknownTemplateVariables.join(', ') }}</span>
            </p>
          </div>
        </div>

        <!-- Template Variables Cheat Sheet -->
        <div class="mt-4">
          <button 
            type="button"
            @click="showVariables = !showVariables" 
            class="min-h-8 flex items-center gap-2 text-sm text-accent-ink hover:underline font-medium cursor-pointer"
          >
            <span class="material-symbols-outlined text-[18px]">{{ showVariables ? 'expand_less' : 'expand_more' }}</span>
            {{ showVariables ? 'Hide available variables' : 'Show available variables' }}
          </button>
          
          <div v-if="showVariables" class="mt-3 p-4 bg-base rounded-lg border border-line text-xs space-y-3 max-h-60 overflow-y-auto custom-scrollbar">
            <div v-for="(vars, category) in templateVariables" :key="category">
              <h5 class="font-bold text-ink mb-2">{{ category }}</h5>
              <div class="flex flex-wrap gap-2">
                <button
                  v-for="v in vars"
                  :key="v"
                  type="button"
                  @click="insertVariable(v)"
                  class="min-h-8 px-2 py-1 bg-elevated rounded border border-line-control text-ink-2 font-mono text-xs cursor-pointer hover:bg-accent-soft hover:text-accent-ink hover:border-accent/30 transition-colors"
                  title="Click to copy variable"
                >
                  {{ v }}
                </button>
              </div>
            </div>
          </div>
        </div>

        <!-- Live Path Preview -->
        <div class="mt-4 p-4 bg-base rounded-lg border border-dashed border-line-strong">
          <div class="flex justify-between items-center mb-2">
            <span class="text-xs text-ink-2 uppercase tracking-wider font-semibold">Generated Path Preview</span>
          </div>
          <div class="font-mono text-sm text-ink break-all flex items-center gap-2">
            <span class="text-accent-ink material-symbols-outlined text-[18px]">audiotrack</span>
            <span class="text-ink-2 font-sans text-xs">{{ downloadSettings.downloadDto.library_root || 'Music' }}\</span>
            <span>{{ previewPath }}</span>
          </div>
        </div>
      </div>

      <!-- File Naming Rules -->
      <div class="p-6 rounded-xl border border-line bg-surface space-y-4">
        <h4 class="font-medium text-ink">File Naming Rules</h4>
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <div>
            <label :for="`${formId}-artist-separator`" class="block text-xs font-medium text-ink-2 mb-1">Artist Separator</label>
            <input
              :id="`${formId}-artist-separator`"
              type="text"
              v-model="downloadSettings.folderSettings.artist_separator"
              :aria-describedby="artistSeparatorField.describedBy.value"
              :aria-invalid="artistSeparatorField.ariaInvalid.value"
              @change="saveArtistSeparator"
              placeholder=", "
              class="w-full px-3 py-2 bg-shell border border-line rounded-lg text-ink placeholder:text-ink-3 text-sm focus-visible:focus-ring"
            />
            <p :id="`${formId}-artist-separator-hint`" class="text-[11px] text-ink-2 mt-1">Delimiter for multi-artist tracks (e.g., ', ', '; ', ' / ')</p>
            <div aria-live="assertive" aria-atomic="true">
              <p v-if="separatorError" :id="artistSeparatorField.errorId.value" role="alert" class="mt-1 text-xs text-error">{{ separatorError }}</p>
            </div>
          </div>
          <div>
            <label :for="`${formId}-replace-spaces`" class="block text-xs font-medium text-ink-2 mb-1">Replace spaces in filenames with</label>
            <select
              :id="`${formId}-replace-spaces`"
              v-model="downloadSettings.folderSettings.replace_spaces_with"
              :aria-describedby="`${formId}-replace-spaces-hint`"
              @change="downloadSettings.saveFolderSettings()"
              class="w-full px-3 py-2 bg-shell border border-line rounded-lg text-ink text-sm focus-visible:focus-ring"
            >
              <option :value="null">Keep spaces (Default)</option>
              <option value="_">Underscore (_)</option>
              <option value="-">Hyphen (-)</option>
              <option value=".">Dot (.)</option>
            </select>
            <p :id="`${formId}-replace-spaces-hint`" class="text-[11px] text-ink-2 mt-1">Character replacement for whitespace across paths</p>
          </div>
        </div>
        <div>
          <label :for="`${formId}-max-path-length`" class="block text-xs font-medium text-ink-2 mb-1">Max path / filename length</label>
          <input
            :id="`${formId}-max-path-length`"
            type="number"
            data-testid="max-path-length-input"
            v-model="downloadSettings.folderSettings.max_path_length"
            :aria-invalid="maxPathLengthField.ariaInvalid.value"
            :aria-describedby="maxPathLengthField.describedBy.value"
            @change="saveMaxPathLength"
            min="64"
            max="1024"
            class="w-full px-3 py-2 bg-shell border border-line rounded-lg text-ink text-sm focus-visible:focus-ring"
          />
          <div aria-live="assertive" aria-atomic="true">
            <p v-if="pathLengthError" :id="maxPathLengthField.errorId.value" role="alert" class="mt-1 text-xs text-error">{{ pathLengthError }}</p>
          </div>
        </div>
      </div>
    </section>

  </div>
</template>

<script setup lang="ts">
import { ref, computed, watch, onMounted, onBeforeUnmount, nextTick } from 'vue'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import {
  settingsApi,
  normalizeServiceQuality,
  ANIMATED_COVER_COEXISTENCE_KEY,
  normalizeAnimatedCoverCoexistence,
  type AnimatedCoverCoexistenceMode,
} from '@/api/settings'
import { reportSaveError } from '@/api/saveStatus'
import { useToast } from '@/composables/useToast'
import { copyText } from '@/utils/clipboard'
import RejectedDownloadsSection from '@/components/settings/RejectedDownloadsSection.vue'
import SilenceTrimSection from '@/components/settings/SilenceTrimSection.vue'
import AutoDownloadNewFavoritesToggle from '@/components/settings/AutoDownloadNewFavoritesToggle.vue'
import { nextFormId } from '@/utils/formId'
import { useFieldError } from '@/composables/useFieldError'

const formId = nextFormId('settings-downloads')
const templateErrorId = `${formId}-template-error`
const unknownTemplateVariablesId = `${formId}-unknown-template-variables`

const downloadSettings = useDownloadSettings()
const toast = useToast()

const showVariables = ref(false)
const selectedPreset = ref('Symfonium-optimized')
const folderTemplate = ref('{AlbumArtist}/{Album} ({Year})')
const fileTemplate = ref('{TrackNumber:pad2}. {Title}.{Format:lower}')
const selectedGlobalQuality = ref('hires')
const selectedGlobalFormat = ref('flac')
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
const folderPresets: Record<string, { folder: string, file: string }> = {
  'Symfonium-optimized': { folder: '{AlbumArtist}/{Album} ({Year})', file: '{TrackNumber:pad2}. {Title}.{Format:lower}' },
  'Audiophile': { folder: '{AlbumArtist}/{Year} - {Album} [{Quality}]', file: '{TrackNumber:pad2} - {Title}.{Format:lower}' },
  'MusicBrainz-friendly': { folder: '{AlbumArtist}/{MBReleaseID} - {Album}', file: '{TrackNumber:pad2} - {Title}.{Format:lower}' },
  'Label-centric': { folder: '{Label}/{AlbumArtist}/{Album} ({Year})', file: '{TrackNumber:pad2} - {Title}.{Format:lower}' },
  'Alphabetized': { folder: '{FirstLetter:upper}/{AlbumArtist}/{Album}', file: '{TrackNumber:pad2} - {Title}.{Format:lower}' },
  'Quality-Sorted': { folder: '{Quality}/{AlbumArtist}/{Album}', file: '{TrackNumber:pad2} - {Title}.{Format:lower}' },
  'Source-Based': { folder: '{Source}/{AlbumArtist}/{Album} [{Quality}]', file: '{TrackNumber:pad2} - {Title}.{Format:lower}' },
  'Genre-Based': { folder: '{Genre}/{AlbumArtist}/{Album}', file: '{TrackNumber:pad2} - {Title}.{Format:lower}' },
  'Compilation-Safe': { folder: 'Compilations/{Album} ({Year})', file: '{TrackNumber:pad2} - {Artist} - {Title}.{Format:lower}' },
  'Classical Music': { folder: '{Composer}/{Work}', file: '{TrackNumber:pad2} - {Title}.{Format:lower}' },
  'Multi-Disc': { folder: '{AlbumArtist}/{Album}/Disc {DiscNumber}', file: '{TrackNumber:pad2} - {Title}.{Format:lower}' },
  'Plex/Jellyfin Compatible': { folder: '{AlbumArtist}/{Album} ({Year})', file: '{AlbumArtist} - {Album} - {TrackNumber:pad2} - {Title}.{Format:lower}' },
  'Minimalist': { folder: '{AlbumArtist} - {Album}', file: '{TrackNumber:pad2} {Title}.{Format:lower}' },
  'Archival': { folder: '{AlbumArtist}/{Year} - {Album} [{Quality}] [{Source}] [{CatalogNumber}]', file: '{TrackNumber:pad2} - {Title} [{ISRC}].{Format:lower}' },
}

const templateVariables = {
  'Track Metadata': ['{Artist}', '{AlbumArtist}', '{Album}', '{Title}', '{TrackNumber}', '{TrackNumber:pad2}', '{DiscNumber}', '{DiscNumber:pad2}', '{Year}', '{Date}', '{OriginalDate}', '{Genre}'],
  'Audio Quality': ['{Quality}', '{SampleRate}', '{BitDepth}', '{Format}', '{Format:lower}'],
  'Identifiers': ['{ISRC}', '{MBTrackID}', '{MBReleaseID}', '{Barcode}', '{CatalogNumber}'],
  'Source': ['{Source}', '{Label}', '{ReleaseType}', '{Media}'],
  'Organization': ['{FirstLetter}', '{FirstLetter:upper}', '{ArtistInitial}'],
  'Classical': ['{Composer}', '{Work}']
}

// Watch preset selection changes
watch(selectedPreset, (newPreset) => {
  if (newPreset !== 'Custom' && folderPresets[newPreset]) {
    folderTemplate.value = folderPresets[newPreset].folder
    fileTemplate.value = folderPresets[newPreset].file
  }
})

function syncPresetFromTemplates() {
  const curFolder = (folderTemplate.value || '').trim()
  const curFile = (fileTemplate.value || '').trim()
  for (const [key, val] of Object.entries(folderPresets)) {
    if (val.folder === curFolder && (val.file === curFile || val.file.replace('.{Format:lower}', '') === curFile.replace('.{Format:lower}', ''))) {
      selectedPreset.value = key
      return
    }
  }
  selectedPreset.value = 'Custom'
}

// El renderer de Rust sustituye exactamente este catálogo; la paleta y el
// aviso de variables desconocidas se derivan de la misma lista.
const supportedTemplateVariables = new Set(
  Object.values(templateVariables).flat().map(variable => variable.slice(1, -1))
)

const unknownTemplateVariables = computed(() => {
  const unknown = new Set<string>()
  for (const match of `${folderTemplate.value}/${fileTemplate.value}`.matchAll(/\{([^}]*)\}/g)) {
    if (!supportedTemplateVariables.has(match[1])) unknown.add(`{${match[1]}}`)
  }
  return [...unknown]
})

// Path preview
const previewPath = computed(() => {
  let path = `${folderTemplate.value}/${fileTemplate.value}`

  const overrides: Record<string, string> = {
    '{Artist}': 'Queen', '{AlbumArtist}': 'Queen', '{Album}': 'A Night at the Opera', '{Title}': 'Bohemian Rhapsody',
    '{TrackNumber}': '1', '{TrackNumber:pad2}': '01', '{DiscNumber}': '1', '{DiscNumber:pad2}': '01',
    '{Year}': '1975', '{Date}': '1975-10-31', '{OriginalDate}': '1975-10-31', '{Genre}': 'Rock',
    '{Quality}': selectedGlobalQuality.value === 'hires' ? '24-96' : '16-44',
    '{SampleRate}': '96000', '{BitDepth}': '24',
    '{Format}': selectedGlobalFormat.value.toUpperCase(),
    '{Format:lower}': selectedGlobalFormat.value.toLowerCase(),
    '{Source}': 'Qobuz', '{ISRC}': 'GBUM71029604', '{MBTrackID}': '9f4e7d18-3c2b-4b5f-9a02-6d1f3b8c7e10',
    '{MBReleaseID}': '1e0eee38-a9f6-49bf-84de-e53f85bc47b7',
    '{Barcode}': '0724354265828', '{CatalogNumber}': 'CDP 7 46001 2',
    '{Label}': 'EMI', '{ReleaseType}': 'Album', '{Media}': 'CD',
    '{FirstLetter}': 'Q', '{FirstLetter:upper}': 'Q', '{ArtistInitial}': 'Q',
    '{Composer}': 'Freddie Mercury', '{Work}': 'Bohemian Rhapsody'
  }

  for (const [key, val] of Object.entries(overrides)) {
    path = path.replaceAll(key, val)
  }

  // El renderer retira los placeholders desconocidos; la vista previa no deja
  // llaves literales que el fichero real nunca tendría.
  return path.replace(/\{[^}]*\}/g, '')
})

const insertVariable = async (v: string) => {
  try {
    await copyText(v)
  } catch {
    toast.error(`Could not copy ${v}: type it by hand`)
  }
}

// Las plantillas se guardan solas: con una pausa al teclear o al salir del
// campo. Una plantilla inválida no llega a los ajustes compartidos, así que
// otro guardado de carpetas no puede colarla.
const TEMPLATE_SAVE_DELAY_MS = 600
const templatesLoaded = ref(false)
const templateError = ref<string | null>(null)
let templateTimer: ReturnType<typeof setTimeout> | null = null

function validateTemplate(name: string, value: string): string | null {
  if (!value.trim()) return `${name} cannot be empty.`
  if ((value.match(/\{/g)?.length ?? 0) !== (value.match(/\}/g)?.length ?? 0)) {
    return `${name} has an unclosed “{”.`
  }
  if (value.split(/[\\/]/).includes('..')) return `${name} cannot contain “..”.`
  return null
}

async function saveTemplates() {
  if (templateTimer) clearTimeout(templateTimer)
  templateTimer = null
  if (!templatesLoaded.value) return
  const folder = folderTemplate.value
  const file = fileTemplate.value
  const problem = validateTemplate('Folder template', folder)
    ?? validateTemplate('File naming template', file)
    ?? (/[\\/]/.test(file) ? 'File naming template cannot contain folders.' : null)
  templateError.value = problem
  if (problem) {
    reportSaveError(problem)
    return
  }
  const shared = downloadSettings.folderSettings
  if (shared.folder_template === folder && shared.file_template === file) return
  const previous = { folder: shared.folder_template, file: shared.file_template }
  shared.folder_template = folder
  shared.file_template = file
  try {
    await downloadSettings.saveFolderSettings()
  } catch {
    // El indicador de guardado ya muestra el error; se reintentará al editar.
    shared.folder_template = previous.folder
    shared.file_template = previous.file
  }
}

watch([folderTemplate, fileTemplate], () => {
  if (!templatesLoaded.value) return
  if (templateTimer) clearTimeout(templateTimer)
  templateTimer = setTimeout(saveTemplates, TEMPLATE_SAVE_DELAY_MS)
})

// Cambiar de pestaña antes de que venza la pausa no pierde lo escrito.
onBeforeUnmount(() => {
  if (templateTimer) void saveTemplates()
})

async function saveMaxPathLength() {
  const value = Number(downloadSettings.folderSettings.max_path_length)
  if (!Number.isInteger(value) || value < 64 || value > 1024) {
    pathLengthError.value = 'Max path length must be a whole number between 64 and 1024.'
    reportSaveError(pathLengthError.value)
    return
  }
  pathLengthError.value = null
  downloadSettings.folderSettings.max_path_length = value
  await downloadSettings.saveFolderSettings().catch(() => {})
}
const pathLengthError = ref<string | null>(null)

async function saveArtistSeparator() {
  if (!downloadSettings.folderSettings.artist_separator) {
    separatorError.value = 'Artist separator cannot be empty.'
    reportSaveError(separatorError.value)
    return
  }
  separatorError.value = null
  await downloadSettings.saveFolderSettings().catch(() => {})
}
const separatorError = ref<string | null>(null)

const folderTemplateField = useFieldError({
  errorId: templateErrorId,
  error: templateError,
  describedBy: () => (unknownTemplateVariables.value.length > 0 ? unknownTemplateVariablesId : undefined),
})
const fileTemplateField = useFieldError({
  errorId: templateErrorId,
  error: templateError,
  describedBy: () => (unknownTemplateVariables.value.length > 0 ? unknownTemplateVariablesId : undefined),
})
const artistSeparatorField = useFieldError({
  fieldId: `${formId}-artist-separator`,
  error: separatorError,
  describedBy: `${formId}-artist-separator-hint`,
})
const maxPathLengthField = useFieldError({
  fieldId: `${formId}-max-path-length`,
  error: pathLengthError,
})

onMounted(async () => {
  try {
    await downloadSettings.loadSettings()
    if (downloadSettings.folderSettings.folder_template) {
      folderTemplate.value = downloadSettings.folderSettings.folder_template
      fileTemplate.value = downloadSettings.folderSettings.file_template
      syncPresetFromTemplates()
    } else {
      selectedPreset.value = 'Symfonium-optimized'
    }
    // Lo cargado no se vuelve a guardar: el guardado empieza con la primera
    // edición.
    await nextTick()
    templatesLoaded.value = true
    const qobuzPref = downloadSettings.getQualityForService('qobuz') || downloadSettings.qualityPreferences.value[0]
    if (qobuzPref) {
      selectedGlobalQuality.value = normalizeServiceQuality(qobuzPref.max_quality)
      selectedGlobalFormat.value = qobuzPref.preferred_format || 'flac'
    }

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
