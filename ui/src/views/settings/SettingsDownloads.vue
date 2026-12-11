<template>
  <div class="space-y-8 animate-in fade-in duration-300">
    
    <!-- Output flags are persisted as dl_generate_* settings used by the download worker. -->
    <section class="space-y-4" data-testid="sidecar-settings">
      <h3 class="text-lg font-semibold text-gray-900 dark:text-white">Download sidecars</h3>
      <p class="text-xs text-text-secondary">Controls new output only; disabling a sidecar does not delete existing files. Animated artwork is saved as a sidecar by default; embedding it as the FLAC front cover is opt-in and limited to 8 MB.</p>
      <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
        <label v-for="flag in sidecarFlags" :key="flag.key" class="flex items-center gap-3 p-3 rounded-lg bg-surface border border-line text-sm text-ink">
          <input type="checkbox" :data-testid="`sidecar-${flag.key}`" :checked="sidecars[flag.key]" @change="toggleSidecar(flag.key, $event)" />
          {{ flag.label }}
        </label>
      </div>
      <label class="flex items-center gap-3 p-3 rounded-lg bg-surface border border-line text-sm text-ink" :class="{ 'opacity-50': !sidecars.dl_generate_animated_cover }">
        <input
          type="checkbox"
          data-testid="sidecar-dl_embed_animated_cover"
          :checked="embedAnimatedCover"
          :disabled="!sidecars.dl_generate_animated_cover"
          @change="toggleEmbedAnimatedCover"
        />
        Embed animated cover in FLAC (animated WebP, up to 8 MB)
      </label>
      <!-- #760: opt-in; solo omite el sidecar si lo incrustado quedó verificado en el audio. -->
      <div class="grid grid-cols-1 sm:grid-cols-2 gap-3" data-testid="embedded-sidecar-skips">
        <label v-for="flag in embeddedSkipFlags" :key="flag.key" class="flex items-center gap-3 p-3 rounded-lg bg-surface border border-line text-sm text-ink">
          <input type="checkbox" :data-testid="`sidecar-${flag.key}`" :checked="embeddedSkips[flag.key]" @change="toggleEmbeddedSkip(flag.key, $event)" />
          {{ flag.label }}
        </label>
      </div>
      <button type="button" class="px-3 py-2 rounded-lg bg-accent text-on-accent text-sm" @click="applySymfoniumSidecars">Use Symfonium sidecar preset</button>
      <p v-if="sidecarError" role="alert" class="text-sm text-red-500">{{ sidecarError }}</p>
    </section>

    <!-- Section 5: Folder & File Structure (Template Editor) -->
    <section class="space-y-4">
      <div class="pb-2 border-b border-gray-200 dark:border-border-dark">
        <h3 class="text-lg font-semibold text-gray-900 dark:text-white flex items-center gap-2">
          <span class="material-symbols-outlined text-primary text-[22px]">segment</span>
          Folder & File Naming Structure
        </h3>
        <p class="text-xs text-text-secondary mt-0.5">Define naming templates and organization schema for music files</p>
      </div>

      <div>
        <label class="block text-sm font-medium text-gray-700 dark:text-gray-300 mb-2">Preset Templates</label>
        <div class="relative">
          <select 
            data-testid="preset-template-select"
            v-model="selectedPreset" 
            class="w-full px-3 py-2 bg-white dark:bg-surface-dark border border-gray-300 dark:border-gray-600 rounded-lg text-gray-900 dark:text-white text-sm focus:ring-2 focus:ring-primary focus:border-transparent outline-none appearance-none cursor-pointer"
          >
            <option v-for="(_preset, key) in folderPresets" :key="key" :value="key">{{ key }}</option>
            <option value="Custom">Custom (User Defined)</option>
          </select>
          <div class="absolute inset-y-0 right-0 flex items-center px-2 pointer-events-none text-gray-500">
            <span class="material-symbols-outlined text-[20px]">expand_more</span>
          </div>
        </div>
      </div>

      <div class="p-6 rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark space-y-4">
        <h4 class="font-medium text-gray-900 dark:text-white mb-2">Template Editor</h4>
        
        <div class="space-y-4">
          <div>
            <label class="block text-sm font-medium text-gray-700 dark:text-gray-300 mb-2">Folder template</label>
            <input 
              type="text" 
              data-testid="folder-template-input"
              v-model="folderTemplate" 
              @input="selectedPreset = 'Custom'" 
              class="w-full px-3 py-2 bg-gray-50 dark:bg-surface-highlight/50 border border-gray-300 dark:border-gray-600 rounded-lg text-gray-900 dark:text-white font-mono text-sm focus:ring-2 focus:ring-primary focus:border-transparent outline-none"
            />
          </div>
          <div>
            <label class="block text-sm font-medium text-gray-700 dark:text-gray-300 mb-2">File naming template</label>
            <input 
              type="text" 
              data-testid="file-template-input"
              v-model="fileTemplate" 
              @input="selectedPreset = 'Custom'" 
              class="w-full px-3 py-2 bg-gray-50 dark:bg-surface-highlight/50 border border-gray-300 dark:border-gray-600 rounded-lg text-gray-900 dark:text-white font-mono text-sm focus:ring-2 focus:ring-primary focus:border-transparent outline-none"
            />
          </div>
        </div>

        <p v-if="unknownTemplateVariables.length" data-testid="unknown-template-variables" role="alert" class="text-xs text-amber-600 dark:text-amber-400">
          Unknown variables are removed from the generated path:
          <span class="font-mono">{{ unknownTemplateVariables.join(', ') }}</span>
        </p>

        <!-- Template Variables Cheat Sheet -->
        <div class="mt-4">
          <button 
            type="button"
            @click="showVariables = !showVariables" 
            class="flex items-center gap-2 text-sm text-primary hover:text-primary-hover font-medium cursor-pointer"
          >
            <span class="material-symbols-outlined text-[18px]">{{ showVariables ? 'expand_less' : 'expand_more' }}</span>
            {{ showVariables ? 'Hide available variables' : 'Show available variables' }}
          </button>
          
          <div v-if="showVariables" class="mt-3 p-4 bg-background-light dark:bg-background-dark rounded-lg border border-gray-200 dark:border-gray-700 text-xs space-y-3 max-h-60 overflow-y-auto custom-scrollbar">
            <div v-for="(vars, category) in templateVariables" :key="category">
              <h5 class="font-bold text-gray-900 dark:text-white mb-1.5">{{ category }}</h5>
              <div class="flex flex-wrap gap-2">
                <span 
                  v-for="v in vars" 
                  :key="v" 
                  @click="insertVariable(v)"
                  class="px-1.5 py-0.5 bg-gray-100 dark:bg-surface-highlight rounded border border-gray-200 dark:border-gray-600 text-gray-600 dark:text-gray-300 font-mono cursor-pointer hover:bg-primary/10 hover:text-primary hover:border-primary/30 transition-colors"
                  title="Click to copy variable"
                >
                  {{ v }}
                </span>
              </div>
            </div>
          </div>
        </div>

        <!-- Live Path Preview -->
        <div class="mt-4 p-4 bg-background-light dark:bg-background-dark rounded-lg border border-dashed border-gray-300 dark:border-gray-600">
          <div class="flex justify-between items-center mb-2">
            <span class="text-xs text-text-secondary uppercase tracking-wider font-semibold">Generated Path Preview</span>
          </div>
          <div class="font-mono text-sm text-gray-700 dark:text-gray-300 break-all flex items-center gap-1.5">
            <span class="text-primary material-symbols-outlined text-[18px]">audiotrack</span>
            <span class="text-gray-400 font-sans text-xs">{{ downloadSettings.downloadDto.library_root || 'Music' }}\</span>
            <span>{{ previewPath }}</span>
          </div>
        </div>
      </div>

      <!-- File Naming Rules -->
      <div class="p-6 rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark space-y-4">
        <h4 class="font-medium text-gray-900 dark:text-white">File Naming Rules</h4>
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <div>
            <label class="block text-xs font-medium text-gray-600 dark:text-gray-400 mb-1">Artist Separator</label>
            <input
              type="text"
              v-model="downloadSettings.folderSettings.artist_separator"
              @change="downloadSettings.saveFolderSettings()"
              placeholder=", "
              class="w-full px-3 py-2 bg-gray-50 dark:bg-surface-highlight/50 border border-gray-300 dark:border-gray-600 rounded-lg text-gray-900 dark:text-white text-sm focus:ring-2 focus:ring-primary outline-none"
            />
            <p class="text-[11px] text-text-secondary mt-1">Delimiter for multi-artist tracks (e.g., ', ', '; ', ' / ')</p>
          </div>
          <div>
            <label class="block text-xs font-medium text-gray-600 dark:text-gray-400 mb-1">Replace spaces in filenames with</label>
            <select
              v-model="downloadSettings.folderSettings.replace_spaces_with"
              @change="downloadSettings.saveFolderSettings()"
              class="w-full px-3 py-2 bg-gray-50 dark:bg-surface-highlight/50 border border-gray-300 dark:border-gray-600 rounded-lg text-gray-900 dark:text-white text-sm focus:ring-2 focus:ring-primary outline-none"
            >
              <option :value="null">Keep spaces (Default)</option>
              <option value="_">Underscore (_)</option>
              <option value="-">Hyphen (-)</option>
              <option value=".">Dot (.)</option>
            </select>
            <p class="text-[11px] text-text-secondary mt-1">Character replacement for whitespace across paths</p>
          </div>
        </div>
        <div>
          <label class="block text-xs font-medium text-gray-600 dark:text-gray-400 mb-1">Max path / filename length</label>
          <input
            type="number"
            v-model="downloadSettings.folderSettings.max_path_length"
            @change="downloadSettings.saveFolderSettings()"
            min="64"
            max="1024"
            class="w-full px-3 py-2 bg-gray-50 dark:bg-surface-highlight/50 border border-gray-300 dark:border-gray-600 rounded-lg text-gray-900 dark:text-white text-sm focus:ring-2 focus:ring-primary outline-none"
          />
        </div>
      </div>
    </section>

    <p class="text-xs text-text-secondary">Folder templates are included in the global Save Changes button; the sidecar switches apply immediately.</p>

  </div>
</template>

<script setup lang="ts">
import { ref, computed, watch, onMounted } from 'vue'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { settingsApi, normalizeServiceQuality } from '@/api/settings'

const downloadSettings = useDownloadSettings()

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

const insertVariable = (v: string) => {
  navigator.clipboard?.writeText(v)
}

// Keep the shared settings object dirty until the global Save Changes commits it.
watch([folderTemplate, fileTemplate], () => {
  downloadSettings.folderSettings.folder_template = folderTemplate.value
  downloadSettings.folderSettings.file_template = fileTemplate.value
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
    const qobuzPref = downloadSettings.getQualityForService('qobuz') || downloadSettings.qualityPreferences.value[0]
    if (qobuzPref) {
      selectedGlobalQuality.value = normalizeServiceQuality(qobuzPref.max_quality)
      selectedGlobalFormat.value = qobuzPref.preferred_format || 'flac'
    }

    const sidecarKv = await settingsApi.getSettingsByKeys([
      ...sidecarFlags.map(flag => flag.key),
      ...embeddedSkipFlags.map(flag => flag.key),
      'dl_embed_animated_cover',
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
  } catch (err) {
    console.error('Failed to initialize download settings:', err)
  }
})
</script>

<style scoped>
.custom-scrollbar::-webkit-scrollbar {
  width: 6px;
}
</style>
