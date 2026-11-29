<template>
  <div class="space-y-8 animate-in fade-in duration-300">
    <section class="space-y-4">
      <div class="flex items-center justify-between pb-2 border-b border-gray-200 dark:border-border-dark">
        <h3 class="text-lg font-semibold text-gray-900 dark:text-white flex items-center gap-2">
          <span>Audio Processing & Formatting</span>
        </h3>
      </div>

      <div v-if="downloadSettings.isLoading.value" class="flex items-center gap-2 text-text-secondary py-4">
        <span class="material-symbols-outlined animate-spin text-[18px]">progress_activity</span>
        <span class="text-sm">Loading audio settings...</span>
      </div>
      <div v-else class="space-y-6">
        <!-- #197 (SB02): la transcodificación se oculta — la feature no
             existe aún (el worker no consume sus ajustes); reapertura en la
             matriz. -->

        <!-- Embed Settings -->
        <div class="p-4 bg-white dark:bg-surface-dark rounded-xl border border-gray-200 dark:border-border-dark space-y-4">
          <div class="flex items-center justify-between pb-2 border-b border-gray-100 dark:border-border-dark">
            <h4 class="text-sm font-semibold text-gray-900 dark:text-white">Embedding & Tags</h4>
            <span class="text-[11px] text-text-secondary">Physical metadata inside the audio</span>
          </div>

          <BaseToggle
            title="Embed lyrics in audio files"
            subtitle="Embed synced and unsynced lyrics (LYRICS / UNSYNCEDLYRICS)"
            tooltip="Embeds lyrics inside the audio container. Direct FLAC downloads already include available lyrics automatically; this setting controls embedding in conversions and batch jobs."
            :checked="audioProcessing.embed_lyrics"
            @click="toggleEmbedLyrics"
          />

          <BaseToggle
            title="Embed album artwork"
            subtitle="Embed cover art in the image blocks of downloaded files"
            tooltip="Embeds the cover image in METADATA_BLOCK_PICTURE. Following the Symfonium standard, optimized WebP/JPEG images are preserved up to a safe limit of 800 KB."
            :checked="audioProcessing.embed_artwork"
            @click="toggleEmbedArtwork"
          />

          <!-- #197 (SB02): el tamaño máximo de portada se oculta — el worker
               fija el límite de tamaño (800 KB) y no consume el ajuste. -->
        </div>

        <!-- ReplayGain Settings -->
        <div class="p-4 bg-white dark:bg-surface-dark rounded-xl border border-gray-200 dark:border-border-dark space-y-4">
          <div class="flex items-center justify-between pb-2 border-b border-gray-100 dark:border-border-dark">
            <div>
              <h4 class="text-sm font-semibold text-gray-900 dark:text-white flex items-center gap-2">
                <span>ReplayGain & Normalization</span>
                <span class="px-2 py-0.5 text-[10px] font-bold rounded-full bg-amber-500/10 text-amber-600 dark:text-amber-400 border border-amber-500/20">
                  Post-Processing
                </span>
              </h4>
              <p class="text-xs text-text-secondary mt-0.5">Calculates gain metadata to avoid abrupt volume jumps between songs without altering audio quality.</p>
            </div>
          </div>

          <div>
            <div class="flex items-center gap-1.5 mb-1">
              <label class="block text-xs font-medium text-gray-600 dark:text-gray-400">ReplayGain mode</label>
              <span
                class="relative group/rg-tip inline-flex items-center"
                title="Calculation mode for the ReplayGain tags."
              >
                <span class="inline-flex items-center justify-center w-4 h-4 rounded-full bg-gray-200 dark:bg-surface-highlight text-gray-600 dark:text-gray-300 text-[10px] font-bold cursor-help">?</span>
                <span role="tooltip" class="absolute left-1/2 -translate-x-1/2 bottom-full mb-1.5 hidden group-hover/rg-tip:block z-40 w-56 p-2 text-xs font-normal text-white bg-gray-900 dark:bg-gray-800 rounded-lg shadow-xl pointer-events-none">
                  Off: no normalization. Track: normalizes each track individually. Album: preserves the original dynamics of the full album. Both: writes both tags.
                </span>
              </span>
            </div>
            <select
              :value="audioProcessing.replay_gain_mode"
              @change="setReplayGainMode(getEventValue($event))"
              class="w-full px-3 py-1.5 bg-gray-50 dark:bg-surface-highlight border border-gray-300 dark:border-gray-600 rounded-lg text-xs text-gray-900 dark:text-white"
            >
              <option value="off">Off (disabled)</option>
              <option value="track">Track gain</option>
              <option value="album">Album gain</option>
              <option value="both">Both (Track + Album)</option>
            </select>
          </div>

          <div v-if="audioProcessing.replay_gain_mode !== 'off'" class="pt-3 border-t border-gray-100 dark:border-gray-700">
            <div class="flex justify-between items-center text-xs mb-1">
              <div class="flex items-center gap-1.5">
                <label class="font-medium text-gray-700 dark:text-gray-300">Target loudness</label>
                <span
                  class="relative group/lufs-tip inline-flex items-center"
                  title="Target integrated loudness level per the EBU R128 standard."
                >
                  <span class="inline-flex items-center justify-center w-4 h-4 rounded-full bg-gray-200 dark:bg-surface-highlight text-gray-600 dark:text-gray-300 text-[10px] font-bold cursor-help">?</span>
                  <span role="tooltip" class="absolute left-1/2 -translate-x-1/2 bottom-full mb-1.5 hidden group-hover/lufs-tip:block z-40 w-56 p-2 text-xs font-normal text-white bg-gray-900 dark:bg-gray-800 rounded-lg shadow-xl pointer-events-none">
                    The EBU R128 standard value is -18 or -14 LUFS. Values closer to 0 are louder but reduce dynamic range.
                  </span>
                </span>
              </div>
              <span class="text-primary font-bold">{{ audioProcessing.target_loudness_lufs }} LUFS</span>
            </div>
            <input
              type="range"
              min="-23" max="-9" step="0.5"
              :value="audioProcessing.target_loudness_lufs"
              @input="setTargetLoudness(Number(getEventValue($event)))"
              class="w-full h-1.5 bg-gray-200 dark:bg-gray-700 rounded-lg appearance-none cursor-pointer accent-primary mt-1"
            >
          </div>
        </div>

        <!-- P07b (#415) y P08 (#139): ganancia de reproducción. Ajuste propio,
             separado del etiquetado de descarga de arriba: el motor (#408)
             aplica las columnas replaygain_* de tracks; el motor AGC (#139)
             nivela midiendo el audio. El modo es único: AGC y ReplayGain son
             excluyentes. -->
        <div class="p-4 bg-white dark:bg-surface-dark rounded-xl border border-gray-200 dark:border-border-dark space-y-4">
          <div class="flex items-center justify-between pb-2 border-b border-gray-100 dark:border-border-dark">
            <div>
              <h4 class="text-sm font-semibold text-gray-900 dark:text-white flex items-center gap-2">
                <span>Playback gain</span>
                <span class="px-2 py-0.5 text-[10px] font-bold rounded-full bg-sky-500/10 text-sky-600 dark:text-sky-400 border border-sky-500/20">
                  Playback
                </span>
              </h4>
              <p class="text-xs text-text-secondary mt-0.5">Levels what you hear with the library ReplayGain tags or dynamic AGC. ReplayGain and AGC are mutually exclusive and never rewrite files.</p>
            </div>
          </div>

          <div>
            <label for="playback-gain-mode" class="block text-xs font-medium text-gray-600 dark:text-gray-400 mb-1">Playback gain mode</label>
            <select
              id="playback-gain-mode"
              data-testid="playback-gain-mode"
              :value="playbackGain.mode"
              @change="setPlaybackGainMode(getEventValue($event))"
              class="w-full px-3 py-1.5 bg-gray-50 dark:bg-surface-highlight border border-gray-300 dark:border-gray-600 rounded-lg text-xs text-gray-900 dark:text-white"
            >
              <option value="off">Off (disabled)</option>
              <option value="track">Track gain</option>
              <option value="album">Album gain</option>
              <option value="agc">AGC (dynamic leveling)</option>
            </select>
            <p data-testid="playback-gain-exclusive-hint" class="mt-1 text-[11px] text-text-secondary">
              AGC and ReplayGain are alternatives: only the selected mode is applied.
            </p>
          </div>

          <div v-if="playbackGain.mode !== 'off'" class="pt-3 border-t border-gray-100 dark:border-gray-700">
            <div class="flex justify-between items-center text-xs mb-1">
              <label for="playback-gain-target" class="font-medium text-gray-700 dark:text-gray-300">Playback target loudness</label>
              <span data-testid="playback-gain-target" class="text-primary font-bold">{{ playbackGain.target_lufs }} LUFS</span>
            </div>
            <input
              id="playback-gain-target"
              data-testid="playback-gain-target-slider"
              type="range"
              :min="PLAYBACK_GAIN_TARGET_MIN_LUFS"
              :max="PLAYBACK_GAIN_TARGET_MAX_LUFS"
              step="1"
              :value="playbackGain.target_lufs"
              aria-label="Playback gain target loudness"
              @input="setPlaybackGainTarget(Number(getEventValue($event)))"
              class="w-full h-1.5 bg-gray-200 dark:bg-gray-700 rounded-lg appearance-none cursor-pointer accent-primary mt-1"
            >
            <div class="flex justify-between text-[10px] text-text-secondary mt-0.5">
              <span>{{ PLAYBACK_GAIN_TARGET_MIN_LUFS }} LUFS</span>
              <span>{{ PLAYBACK_GAIN_TARGET_MAX_LUFS }} LUFS</span>
            </div>
          </div>
        </div>

        <!-- P09b (#428): EQ paramétrico. El motor de #427 aplica la cascada
             a local y stream; aquí solo se editan las bandas y se persisten
             a través del composable (la vista nunca llama a `invoke`). -->
        <div class="p-4 bg-white dark:bg-surface-dark rounded-xl border border-gray-200 dark:border-border-dark space-y-4">
          <div class="flex items-start justify-between gap-3 pb-2 border-b border-gray-100 dark:border-border-dark">
            <div>
              <h4 class="text-sm font-semibold text-gray-900 dark:text-white flex items-center gap-2">
                <span>Equalizer</span>
                <span class="px-2 py-0.5 text-[10px] font-bold rounded-full bg-sky-500/10 text-sky-600 dark:text-sky-400 border border-sky-500/20">
                  Playback
                </span>
              </h4>
              <p class="text-xs text-text-secondary mt-0.5">Shapes what you hear with up to {{ EQ_MAX_BANDS }} parametric bands. An empty curve is flat and leaves the audio untouched.</p>
            </div>
            <div class="flex items-center gap-2 shrink-0">
              <span data-testid="eq-state" class="text-xs font-semibold text-primary">{{ eqStateLabel }}</span>
              <button
                type="button"
                data-testid="eq-flatten"
                class="px-2.5 py-1 text-xs font-medium rounded-lg border border-gray-300 dark:border-gray-600 text-gray-700 dark:text-gray-200 disabled:opacity-40 disabled:cursor-not-allowed hover:bg-gray-50 dark:hover:bg-surface-highlight"
                :disabled="eqBands.length === 0"
                @click="flattenEq"
              >Flatten</button>
              <button
                type="button"
                data-testid="eq-add-band"
                class="px-2.5 py-1 text-xs font-medium rounded-lg bg-primary text-white disabled:opacity-40 disabled:cursor-not-allowed"
                :disabled="eqBands.length >= EQ_MAX_BANDS"
                @click="addEqBand"
              >Add band</button>
            </div>
          </div>

          <p v-if="eqBands.length === 0" data-testid="eq-flat" class="text-xs text-text-secondary py-2">
            Flat response: no band is filtering the audio.
          </p>

          <div v-else class="space-y-3">
            <div
              v-for="(band, index) in eqBands"
              :key="index"
              data-testid="eq-band-row"
              class="grid grid-cols-1 sm:grid-cols-[auto_1fr_1fr_1fr_auto] items-end gap-2 p-3 rounded-lg bg-gray-50 dark:bg-surface-highlight border border-gray-100 dark:border-border-dark"
            >
              <div class="text-xs font-semibold text-gray-700 dark:text-gray-200 sm:pb-1.5">Band {{ index + 1 }}</div>
              <label class="block text-[11px] text-text-secondary">
                Frequency (Hz)
                <input
                  type="number"
                  :min="EQ_MIN_FREQUENCY_HZ"
                  :max="EQ_MAX_FREQUENCY_HZ"
                  step="1"
                  :value="band.frequency_hz"
                  :aria-label="`EQ band ${index + 1} frequency`"
                  :data-testid="`eq-band-${index}-frequency`"
                  class="mt-0.5 w-full px-2 py-1 bg-white dark:bg-surface-dark border border-gray-300 dark:border-gray-600 rounded-md text-xs text-gray-900 dark:text-white"
                  @change="setEqBandNumber(index, 'frequency_hz', $event)"
                >
              </label>
              <label class="block text-[11px] text-text-secondary">
                Q
                <input
                  type="number"
                  :min="EQ_MIN_Q"
                  :max="EQ_MAX_Q"
                  step="0.1"
                  :value="band.q"
                  :aria-label="`EQ band ${index + 1} Q`"
                  :data-testid="`eq-band-${index}-q`"
                  class="mt-0.5 w-full px-2 py-1 bg-white dark:bg-surface-dark border border-gray-300 dark:border-gray-600 rounded-md text-xs text-gray-900 dark:text-white"
                  @change="setEqBandNumber(index, 'q', $event)"
                >
              </label>
              <label class="block text-[11px] text-text-secondary">
                Gain (dB)
                <input
                  type="number"
                  :min="-EQ_MAX_GAIN_DB"
                  :max="EQ_MAX_GAIN_DB"
                  step="0.5"
                  :value="band.gain_db"
                  :aria-label="`EQ band ${index + 1} gain`"
                  :data-testid="`eq-band-${index}-gain`"
                  class="mt-0.5 w-full px-2 py-1 bg-white dark:bg-surface-dark border border-gray-300 dark:border-gray-600 rounded-md text-xs text-gray-900 dark:text-white"
                  @change="setEqBandNumber(index, 'gain_db', $event)"
                >
              </label>
              <button
                type="button"
                :aria-label="`Remove EQ band ${index + 1}`"
                :data-testid="`eq-band-${index}-remove`"
                class="px-2 py-1 text-xs font-medium rounded-md border border-red-300/60 text-red-600 dark:text-red-400 hover:bg-red-50 dark:hover:bg-red-500/10"
                @click="removeEqBand(index)"
              >Remove</button>
            </div>
          </div>
        </div>

        <!-- P06b (#414): crossfade entre pistas. El motor (#407) solo conoce
             la duración de la mezcla; 0 s deja la reproducción gapless. -->
        <div class="p-4 bg-white dark:bg-surface-dark rounded-xl border border-gray-200 dark:border-border-dark space-y-4">
          <div class="flex items-center justify-between pb-2 border-b border-gray-100 dark:border-border-dark">
            <div>
              <h4 class="text-sm font-semibold text-gray-900 dark:text-white flex items-center gap-2">
                <span>Crossfade</span>
                <span class="px-2 py-0.5 text-[10px] font-bold rounded-full bg-sky-500/10 text-sky-600 dark:text-sky-400 border border-sky-500/20">
                  Playback
                </span>
              </h4>
              <p class="text-xs text-text-secondary mt-0.5">Blends the end of one track into the next. 0 s keeps gapless playback.</p>
              <p
                v-if="crossfadeEngineStateLabel"
                data-testid="crossfade-engine-state"
                class="text-[11px] text-text-secondary mt-1"
              >Now playing: {{ crossfadeEngineStateLabel }}</p>
            </div>
            <span
              data-testid="crossfade-state"
              class="text-xs font-semibold text-primary"
            >{{ crossfadeStateLabel }}</span>
          </div>

          <BaseToggle
            test-id="crossfade-toggle"
            title="Enable crossfade"
            subtitle="Smooth the transition between consecutive tracks"
            tooltip="Only the natural end of a track blends; manual skips, pauses and stops stay gapless."
            :checked="crossfadeSeconds > 0"
            @click="toggleCrossfade"
          />

          <div v-if="crossfadeSeconds > 0" class="pt-3 border-t border-gray-100 dark:border-gray-700">
            <div class="flex justify-between items-center text-xs mb-1">
              <label for="crossfade-duration" class="font-medium text-gray-700 dark:text-gray-300">Duration</label>
              <span class="text-primary font-bold">{{ crossfadeSeconds.toFixed(1) }} s</span>
            </div>
            <input
              id="crossfade-duration"
              type="range"
              min="0"
              :max="CROSSFADE_MAX_SECONDS"
              step="0.5"
              :value="crossfadeSeconds"
              aria-label="Crossfade duration"
              @input="setCrossfade(Number(getEventValue($event)))"
              class="w-full h-1.5 bg-gray-200 dark:bg-gray-700 rounded-lg appearance-none cursor-pointer accent-primary mt-1"
            >
            <div class="flex justify-between text-[10px] text-text-secondary mt-0.5">
              <span>Off (0 s)</span>
              <span>{{ CROSSFADE_MAX_SECONDS }} s</span>
            </div>
          </div>
        </div>
      </div>
    </section>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import {
  CROSSFADE_MAX_SECONDS,
  EQ_MAX_BANDS,
  EQ_MAX_FREQUENCY_HZ,
  EQ_MAX_GAIN_DB,
  EQ_MAX_Q,
  EQ_MIN_FREQUENCY_HZ,
  EQ_MIN_Q,
  PLAYBACK_GAIN_TARGET_MAX_LUFS,
  PLAYBACK_GAIN_TARGET_MIN_LUFS,
  clampPlaybackGainTargetLufs,
  createDefaultEqBand,
  isPlaybackGainMode,
  normalizePlayerEqBand,
} from '@/api/settings'
import type { PlayerEqBand } from '@/api/types'
import BaseToggle from '@/components/settings/BaseToggle.vue'
import { crossfadeEngineLabel, usePlayerCrossfadeState } from '@/composables/playerCrossfadeState'

const getEventValue = (e: any) => e.target?.value || ''

// P06b (#414): duración usada al reactivar el crossfade si no había ninguna.
const DEFAULT_CROSSFADE_SECONDS = 6

const downloadSettings = useDownloadSettings()
const audioProcessing = computed(() => downloadSettings.audioProcessingSettings)
const crossfadeSeconds = computed(() => downloadSettings.crossfadeSettings.seconds)
const playbackGain = computed(() => downloadSettings.playbackGainSettings)
const eqBands = computed(() => downloadSettings.playerEqSettings.bands)
const crossfadeStateLabel = computed(() =>
  crossfadeSeconds.value > 0 ? `${crossfadeSeconds.value.toFixed(1)} s` : 'Off · gapless'
)
// #137: lo que el motor hace ahora con la transición (solo con el ajuste activo).
const crossfadeEngineState = usePlayerCrossfadeState()
const crossfadeEngineStateLabel = computed(() =>
  crossfadeSeconds.value > 0 ? crossfadeEngineLabel(crossfadeEngineState.value) : null
)
const eqStateLabel = computed(() => {
  const count = eqBands.value.length
  if (count === 0) return 'Flat'
  return `${count} band${count === 1 ? '' : 's'}`
})

async function toggleEmbedLyrics() {
  downloadSettings.audioProcessingSettings.embed_lyrics = !downloadSettings.audioProcessingSettings.embed_lyrics
  await downloadSettings.saveAudioProcessingSettings()
}

async function toggleEmbedArtwork() {
  downloadSettings.audioProcessingSettings.embed_artwork = !downloadSettings.audioProcessingSettings.embed_artwork
  await downloadSettings.saveAudioProcessingSettings()
}

async function setReplayGainMode(mode: string) {
  downloadSettings.audioProcessingSettings.replay_gain_mode = mode
  await downloadSettings.saveAudioProcessingSettings()
}

async function setTargetLoudness(lufs: number) {
  downloadSettings.audioProcessingSettings.target_loudness_lufs = lufs
  await downloadSettings.saveAudioProcessingSettings()
}

async function setPlaybackGainMode(mode: string) {
  if (!isPlaybackGainMode(mode)) return
  await downloadSettings.setPlaybackGainSettings({ mode })
}

async function setPlaybackGainTarget(lufs: number) {
  if (!Number.isFinite(lufs)) return
  await downloadSettings.setPlaybackGainSettings({
    target_lufs: clampPlaybackGainTargetLufs(lufs),
  })
}

async function saveEqBands(bands: PlayerEqBand[]) {
  try {
    await downloadSettings.setPlayerEqSettings(bands)
  } catch {
    // El composable ya revirtió el estado visible; el editor sigue usable.
  }
}

function setEqBandNumber(index: number, field: 'frequency_hz' | 'q' | 'gain_db', event: Event) {
  const raw = getEventValue(event)
  if (raw === '') return
  const value = Number(raw)
  if (!Number.isFinite(value)) return
  const bands = eqBands.value.map((band, position) =>
    position === index ? normalizePlayerEqBand({ ...band, [field]: value }) : { ...band }
  )
  void saveEqBands(bands)
}

function addEqBand() {
  if (eqBands.value.length >= EQ_MAX_BANDS) return
  const last = eqBands.value[eqBands.value.length - 1]
  const nextFrequency = last
    ? Math.min(EQ_MAX_FREQUENCY_HZ, last.frequency_hz * 2)
    : undefined
  void saveEqBands([...eqBands.value, createDefaultEqBand(nextFrequency)])
}

function removeEqBand(index: number) {
  void saveEqBands(eqBands.value.filter((_band, position) => position !== index))
}

function flattenEq() {
  if (eqBands.value.length === 0) return
  void saveEqBands([])
}

async function toggleCrossfade() {
  const next = crossfadeSeconds.value > 0 ? 0 : DEFAULT_CROSSFADE_SECONDS
  await downloadSettings.setCrossfadeSeconds(next)
}

async function setCrossfade(seconds: number) {
  if (!Number.isFinite(seconds)) return
  await downloadSettings.setCrossfadeSeconds(seconds)
}
</script>
