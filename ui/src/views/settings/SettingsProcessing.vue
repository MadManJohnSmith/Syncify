<template>
  <div class="space-y-8 animate-in fade-in duration-300">
    <section class="space-y-4">
      <div class="flex items-center justify-between pb-2 border-b border-line">
        <h3 class="text-lg font-semibold text-ink flex items-center gap-2">
          <span>Audio Processing & Formatting</span>
        </h3>
      </div>

      <div v-if="downloadSettings.isLoading.value" class="flex items-center gap-2 text-ink-2 py-4">
        <span class="material-symbols-outlined animate-spin text-[18px]">progress_activity</span>
        <span class="text-sm">Loading audio settings...</span>
      </div>
      <div v-else class="space-y-6">
        <!-- Audio Output Device -->
        <div class="p-4 bg-surface rounded-xl border border-line space-y-4">
          <div class="flex items-start justify-between gap-3 pb-2 border-b border-line">
            <div>
              <h4 class="text-sm font-semibold text-ink flex items-center gap-2">
                <span>Output Device</span>
                <span class="px-2 py-0.5 text-[10px] font-bold rounded-full bg-info/10 text-info border border-info/20">
                  Playback
                </span>
              </h4>
              <p class="text-xs text-ink-2 mt-0.5">Route playback to System Default or a specific audio interface / USB DAC in shared mode. Switching preserves your current track position and DSP settings.</p>
            </div>
            <button
              type="button"
              data-testid="output-device-refresh"
              class="min-h-8 px-3 py-1 text-xs font-medium rounded-lg border border-line-control bg-surface text-ink disabled:opacity-40 disabled:cursor-not-allowed hover:bg-elevated shrink-0"
              :disabled="isLoadingOutputDevices || isSwitchingOutputDevice"
              @click="refreshOutputDevices"
            >{{ isLoadingOutputDevices ? 'Refreshing…' : 'Refresh' }}</button>
          </div>

          <div>
            <label :for="`${formId}-output-device`" class="block text-xs font-medium text-ink-2 mb-1">Audio output device</label>
            <select
              :id="`${formId}-output-device`"
              data-testid="output-device-select"
              :value="selectedOutputDeviceValue"
              :aria-invalid="outputDeviceField.ariaInvalid.value"
              :aria-describedby="outputDeviceField.describedBy.value"
              :disabled="isSwitchingOutputDevice"
              @change="onSelectOutputDevice(getEventValue($event))"
              class="w-full px-3 py-2 bg-shell border border-line rounded-lg text-xs text-ink disabled:opacity-60"
            >
              <option value="">System Default</option>
              <option
                v-if="disconnectedSavedDevice"
                :value="disconnectedSavedDevice.id"
              >{{ disconnectedSavedDevice.label }}</option>
              <option
                v-for="device in audioOutput.devices"
                :key="device.id"
                :value="device.id"
              >{{ device.name }}{{ device.is_default ? ' (System Default)' : '' }}</option>
            </select>
          </div>

          <div class="flex items-center justify-between gap-2 text-xs">
            <span class="text-ink-2">Active output</span>
            <span data-testid="output-device-status" class="font-medium text-ink">{{ activeOutputLabel }}</span>
          </div>

          <p
            v-if="audioOutput.fallback_reason"
            role="status"
            aria-live="polite"
            data-testid="output-device-fallback"
            class="p-2.5 rounded-lg bg-warn/10 border border-warn/30 text-xs text-ink"
          >{{ audioOutput.fallback_reason }}</p>

          <div aria-live="assertive" aria-atomic="true">
            <p
              v-if="outputDeviceError"
              :id="outputDeviceField.errorId.value"
              role="alert"
              data-testid="output-device-error"
              class="p-2.5 rounded-lg bg-error/10 border border-error/30 text-xs text-error"
            >{{ outputDeviceError }}</p>
          </div>
        </div>

        <!-- #197 (SB02): la transcodificación se oculta — la feature no
             existe aún (el worker no consume sus ajustes); reapertura en la
             matriz. -->

        <!-- Embed Settings -->
        <div class="p-4 bg-surface rounded-xl border border-line space-y-4">
          <div class="flex items-center justify-between pb-2 border-b border-line">
            <h4 class="text-sm font-semibold text-ink">Embedding & Tags</h4>
            <span class="text-[11px] text-ink-2">Physical metadata inside the audio</span>
          </div>

          <BaseToggle
            title="Embed lyrics in audio files"
            subtitle="Embed synced and unsynced lyrics (LYRICS / UNSYNCEDLYRICS)"
            tooltip="Embeds lyrics inside the audio file of every download and batch job."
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
        <div class="p-4 bg-surface rounded-xl border border-line space-y-4">
          <div class="flex items-center justify-between pb-2 border-b border-line">
            <div>
              <h4 class="text-sm font-semibold text-ink flex items-center gap-2">
                <span>ReplayGain & Normalization</span>
                <span class="px-2 py-0.5 text-[10px] font-bold rounded-full bg-warn/10 text-ink border border-warn/30">
                  Post-Processing
                </span>
              </h4>
              <p class="text-xs text-ink-2 mt-0.5">Calculates gain metadata to avoid abrupt volume jumps between songs without altering audio quality.</p>
            </div>
          </div>

          <div>
            <div class="flex items-center gap-2 mb-1">
              <label :for="`${formId}-rg-mode`" class="block text-xs font-medium text-ink-2">ReplayGain mode</label>
              <span
                class="relative group/rg-tip inline-flex items-center"
              >
                <span class="inline-flex items-center justify-center w-4 h-4 rounded-full bg-elevated text-ink-2 text-[10px] font-bold cursor-help">?</span>
                <span id="rg-mode-tip" role="tooltip" class="absolute left-1/2 -translate-x-1/2 bottom-full mb-2 hidden group-hover/rg-tip:block z-40 w-56 p-2 text-xs font-normal text-ink bg-surface border border-line rounded-lg shadow-xl pointer-events-none">
                  Off: no normalization. Track: normalizes each track individually. Album: preserves the original dynamics of the full album. Both: writes both tags.
                </span>
              </span>
            </div>
            <select
              :id="`${formId}-rg-mode`"
              aria-describedby="rg-mode-tip"
              :value="audioProcessing.replay_gain_mode"
              @change="setReplayGainMode(getEventValue($event))"
              class="w-full px-3 py-2 bg-shell border border-line rounded-lg text-xs text-ink"
            >
              <option value="off">Off (disabled)</option>
              <option value="track">Track gain</option>
              <option value="album">Album gain</option>
              <option value="both">Both (Track + Album)</option>
            </select>
          </div>

          <div v-if="audioProcessing.replay_gain_mode !== 'off'" class="pt-3 border-t border-line">
            <div class="flex justify-between items-center text-xs mb-1">
              <div class="flex items-center gap-2">
                <label :for="`${formId}-target-loudness`" class="font-medium text-ink">Target loudness</label>
                <span
                  class="relative group/lufs-tip inline-flex items-center"
                >
                  <span class="inline-flex items-center justify-center w-4 h-4 rounded-full bg-elevated text-ink-2 text-[10px] font-bold cursor-help">?</span>
                  <span id="rg-lufs-tip" role="tooltip" class="absolute left-1/2 -translate-x-1/2 bottom-full mb-2 hidden group-hover/lufs-tip:block z-40 w-56 p-2 text-xs font-normal text-ink bg-surface border border-line rounded-lg shadow-xl pointer-events-none">
                    ReplayGain 2.0 uses -18 LUFS, streaming services about -14 LUFS and EBU R128 -23 LUFS. Values closer to 0 are louder but reduce dynamic range.
                  </span>
                </span>
              </div>
              <span class="text-accent-ink font-bold">{{ audioProcessing.target_loudness_lufs }} LUFS</span>
            </div>
            <input
              :id="`${formId}-target-loudness`"
              type="range"
              aria-describedby="rg-lufs-tip"
              min="-23" max="-9" step="0.5"
              :value="audioProcessing.target_loudness_lufs"
              :aria-valuetext="formatLufsValuetext(audioProcessing.target_loudness_lufs)"
              @input="setTargetLoudness(Number(getEventValue($event)))"
              class="w-full h-2 bg-elevated rounded-lg appearance-none cursor-pointer accent-accent mt-1"
            >
          </div>
        </div>

        <!-- P07b (#415) y P08 (#139): ganancia de reproducción. Ajuste propio,
             separado del etiquetado de descarga de arriba: el motor (#408)
             aplica las columnas replaygain_* de tracks; el motor AGC (#139)
             nivela midiendo el audio. El modo es único: AGC y ReplayGain son
             excluyentes. -->
        <div class="p-4 bg-surface rounded-xl border border-line space-y-4">
          <div class="flex items-center justify-between pb-2 border-b border-line">
            <div>
              <h4 class="text-sm font-semibold text-ink flex items-center gap-2">
                <span>Playback gain</span>
                <span class="px-2 py-0.5 text-[10px] font-bold rounded-full bg-info/10 text-info border border-info/20">
                  Playback
                </span>
              </h4>
              <p class="text-xs text-ink-2 mt-0.5">Levels what you hear with the library ReplayGain tags or dynamic AGC. ReplayGain and AGC are mutually exclusive and never rewrite files.</p>
            </div>
          </div>

          <div>
            <label for="playback-gain-mode" class="block text-xs font-medium text-ink-2 mb-1">Playback gain mode</label>
            <select
              id="playback-gain-mode"
              data-testid="playback-gain-mode"
              :value="playbackGain.mode"
              @change="setPlaybackGainMode(getEventValue($event))"
              class="w-full px-3 py-2 bg-shell border border-line rounded-lg text-xs text-ink"
            >
              <option value="off">Off (disabled)</option>
              <option value="track">Track gain</option>
              <option value="album">Album gain</option>
              <option value="agc">AGC (dynamic leveling)</option>
            </select>
            <p data-testid="playback-gain-exclusive-hint" class="mt-1 text-[11px] text-ink-2">
              AGC and ReplayGain are alternatives: only the selected mode is applied.
            </p>
          </div>

          <div v-if="playbackGain.mode !== 'off'" class="pt-3 border-t border-line">
            <div class="flex justify-between items-center text-xs mb-1">
              <label for="playback-gain-target" class="font-medium text-ink">Playback target loudness</label>
              <span data-testid="playback-gain-target" class="text-accent-ink font-bold">{{ playbackGain.target_lufs }} LUFS</span>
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
              :aria-valuetext="formatLufsValuetext(playbackGain.target_lufs)"
              @input="setPlaybackGainTarget(Number(getEventValue($event)))"
              class="w-full h-2 bg-elevated rounded-lg appearance-none cursor-pointer accent-accent mt-1"
            >
            <div class="flex justify-between text-[10px] text-ink-2 mt-0.5">
              <span>{{ PLAYBACK_GAIN_TARGET_MIN_LUFS }} LUFS</span>
              <span>{{ PLAYBACK_GAIN_TARGET_MAX_LUFS }} LUFS</span>
            </div>
          </div>
        </div>

        <!-- P09b (#428): EQ paramétrico. El motor de #427 aplica la cascada
             a local y stream; aquí solo se editan las bandas y se persisten
             a través del composable (la vista nunca llama a `invoke`). -->
        <div class="p-4 bg-surface rounded-xl border border-line space-y-4">
          <div class="flex items-start justify-between gap-3 pb-2 border-b border-line">
            <div>
              <h4 class="text-sm font-semibold text-ink flex items-center gap-2">
                <span>Equalizer</span>
                <span class="px-2 py-0.5 text-[10px] font-bold rounded-full bg-info/10 text-info border border-info/20">
                  Playback
                </span>
              </h4>
              <p class="text-xs text-ink-2 mt-0.5">Shapes what you hear with up to {{ EQ_MAX_BANDS }} parametric bands. An empty curve is flat and leaves the audio untouched.</p>
            </div>
            <div class="flex items-center gap-2 shrink-0">
              <span data-testid="eq-state" class="text-xs font-semibold text-accent-ink">{{ eqStateLabel }}</span>
              <button
                type="button"
                data-testid="eq-flatten"
                class="min-h-8 px-3 py-1 text-xs font-medium rounded-lg border border-line-control bg-surface text-ink disabled:opacity-40 disabled:cursor-not-allowed hover:bg-elevated"
                :disabled="eqBands.length === 0"
                @click="flattenEq"
              >Flatten</button>
              <button
                type="button"
                data-testid="eq-add-band"
                class="min-h-8 px-3 py-1 text-xs font-medium rounded-lg bg-accent hover:bg-accent-hover text-on-accent disabled:opacity-40 disabled:cursor-not-allowed"
                :disabled="eqBands.length >= EQ_MAX_BANDS"
                @click="addEqBand"
              >Add band</button>
            </div>
          </div>

          <div class="space-y-3">
            <label class="flex items-center gap-2 text-xs font-medium text-ink">
              <span>10-band preset</span>
              <select
                data-testid="eq-preset"
                :value="eqPreset"
                class="px-3 py-2 bg-shell border border-line rounded-lg text-xs text-ink"
                @change="applyEqPreset(getEventValue($event))"
              >
                <option v-for="preset in EQ_PRESETS" :key="preset.id" :value="preset.id">{{ preset.label }}</option>
                <option value="custom" disabled>Custom</option>
              </select>
            </label>

            <div v-if="eqGraphicGains" data-testid="eq-graphic" class="grid grid-cols-1 sm:grid-cols-2 gap-x-4 gap-y-1">
              <label
                v-for="(frequency, index) in GRAPHIC_EQ_FREQUENCIES"
                :key="frequency"
                class="flex items-center gap-2 text-[11px] text-ink-2"
              >
                <span class="w-12 text-right">{{ frequency >= 1000 ? `${frequency / 1000} kHz` : `${frequency} Hz` }}</span>
                <input
                  type="range"
                  :min="-GRAPHIC_EQ_MAX_GAIN_DB"
                  :max="GRAPHIC_EQ_MAX_GAIN_DB"
                  step="0.5"
                  :value="eqGraphicGains[index]"
                  :aria-label="`${frequency} Hz gain`"
                  :aria-valuetext="formatDecibelsValuetext(eqGraphicGains[index])"
                  :data-testid="`eq-graphic-${index}`"
                  class="flex-1 h-2 bg-elevated rounded-lg appearance-none cursor-pointer accent-accent"
                  @change="setEqGraphicGain(index, $event)"
                >
                <span class="w-12 text-ink">{{ eqGraphicGains[index] }} dB</span>
              </label>
            </div>
            <p v-else data-testid="eq-graphic-custom" class="text-[11px] text-ink-2">
              You have a custom parametric curve. Picking a preset replaces it with the 10-band one.
            </p>
          </div>

          <p v-if="eqBands.length === 0" data-testid="eq-flat" class="text-xs text-ink-2 py-2">
            Flat response: no band is filtering the audio.
          </p>

          <div v-else class="space-y-3">
            <div
              v-for="(band, index) in eqBands"
              :key="index"
              data-testid="eq-band-row"
              class="grid grid-cols-1 sm:grid-cols-[auto_1fr_1fr_1fr_auto] items-end gap-2 p-3 rounded-lg bg-shell border border-line"
            >
              <div class="text-xs font-semibold text-ink sm:pb-2">Band {{ index + 1 }}</div>
              <label class="block text-[11px] text-ink-2">
                Frequency (Hz)
                <input
                  type="number"
                  :min="EQ_MIN_FREQUENCY_HZ"
                  :max="EQ_MAX_FREQUENCY_HZ"
                  step="1"
                  :value="band.frequency_hz"
                  :aria-label="`EQ band ${index + 1} frequency`"
                  :data-testid="`eq-band-${index}-frequency`"
                  class="mt-0.5 w-full px-2 py-1 bg-surface border border-line rounded-md text-xs text-ink"
                  @change="setEqBandNumber(index, 'frequency_hz', $event)"
                >
              </label>
              <label class="block text-[11px] text-ink-2">
                Q
                <input
                  type="number"
                  :min="EQ_MIN_Q"
                  :max="EQ_MAX_Q"
                  step="0.1"
                  :value="band.q"
                  :aria-label="`EQ band ${index + 1} Q`"
                  :data-testid="`eq-band-${index}-q`"
                  class="mt-0.5 w-full px-2 py-1 bg-surface border border-line rounded-md text-xs text-ink"
                  @change="setEqBandNumber(index, 'q', $event)"
                >
              </label>
              <label class="block text-[11px] text-ink-2">
                Gain (dB)
                <input
                  type="number"
                  :min="-EQ_MAX_GAIN_DB"
                  :max="EQ_MAX_GAIN_DB"
                  step="0.5"
                  :value="band.gain_db"
                  :aria-label="`EQ band ${index + 1} gain`"
                  :data-testid="`eq-band-${index}-gain`"
                  class="mt-0.5 w-full px-2 py-1 bg-surface border border-line rounded-md text-xs text-ink"
                  @change="setEqBandNumber(index, 'gain_db', $event)"
                >
              </label>
              <button
                type="button"
                :aria-label="`Remove EQ band ${index + 1}`"
                :data-testid="`eq-band-${index}-remove`"
                class="min-h-8 px-3 py-1 text-xs font-medium rounded-md border border-error/30 text-error hover:bg-error/10"
                @click="removeEqBand(index)"
              >Remove</button>
            </div>
          </div>
        </div>

        <!-- P06b (#414): crossfade entre pistas. El motor (#407) solo conoce
             la duración de la mezcla; 0 s deja la reproducción gapless. -->
        <div class="p-4 bg-surface rounded-xl border border-line space-y-4">
          <div class="flex items-center justify-between pb-2 border-b border-line">
            <div>
              <h4 class="text-sm font-semibold text-ink flex items-center gap-2">
                <span>Crossfade</span>
                <span class="px-2 py-0.5 text-[10px] font-bold rounded-full bg-info/10 text-info border border-info/20">
                  Playback
                </span>
              </h4>
              <p class="text-xs text-ink-2 mt-0.5">Blends the end of one track into the next. 0 s keeps gapless playback.</p>
              <p
                v-if="crossfadeEngineStateLabel"
                data-testid="crossfade-engine-state"
                class="text-[11px] text-ink-2 mt-1"
              >Now playing: {{ crossfadeEngineStateLabel }}</p>
            </div>
            <span
              data-testid="crossfade-state"
              class="text-xs font-semibold text-accent-ink"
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

          <div v-if="crossfadeSeconds > 0" class="pt-3 border-t border-line">
            <div class="flex justify-between items-center text-xs mb-1">
              <label for="crossfade-duration" class="font-medium text-ink">Duration</label>
              <span class="text-accent-ink font-bold">{{ crossfadeSeconds.toFixed(1) }} s</span>
            </div>
            <input
              id="crossfade-duration"
              type="range"
              min="0"
              :max="CROSSFADE_MAX_SECONDS"
              step="0.5"
              :value="crossfadeSeconds"
              aria-label="Crossfade duration"
              :aria-valuetext="formatCrossfadeValuetext(crossfadeSeconds)"
              @input="setCrossfade(Number(getEventValue($event)))"
              class="w-full h-2 bg-elevated rounded-lg appearance-none cursor-pointer accent-accent mt-1"
            >
            <div class="flex justify-between text-[10px] text-ink-2 mt-0.5">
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
import { computed, onMounted } from 'vue'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { useAudioOutputDevices } from '@/composables/useAudioOutputDevices'
import { useRefreshOnReactivate } from '@/composables/useRefreshOnReactivate'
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
import {
  EQ_PRESETS,
  GRAPHIC_EQ_FREQUENCIES,
  GRAPHIC_EQ_MAX_GAIN_DB,
  graphicBands,
  graphicGains,
  matchingPreset,
} from '@/utils/eqPresets'
import type { PlayerEqBand } from '@/api/types'
import BaseToggle from '@/components/settings/BaseToggle.vue'
import { crossfadeEngineLabel, usePlayerCrossfadeState } from '@/composables/playerCrossfadeState'
import { nextFormId } from '@/utils/formId'
import { useFieldError } from '@/composables/useFieldError'
import {
  formatCrossfadeValuetext,
  formatDecibelsValuetext,
  formatLufsValuetext,
} from '@/utils/sliderValuetext'

const formId = nextFormId('settings-processing')

const getEventValue = (e: any) => e.target?.value || ''

// P06b (#414): duración usada al reactivar el crossfade si no había ninguna.
const DEFAULT_CROSSFADE_SECONDS = 6

const downloadSettings = useDownloadSettings()
const audioOutputDevices = useAudioOutputDevices()
const audioProcessing = computed(() => downloadSettings.audioProcessingSettings)
const audioOutput = computed(() => audioOutputDevices.audioOutputState)
const isLoadingOutputDevices = computed(() => audioOutputDevices.isLoadingOutputDevices.value)
const isSwitchingOutputDevice = computed(() => audioOutputDevices.isSwitchingOutputDevice.value)
const outputDeviceError = computed(() => audioOutputDevices.outputDeviceError.value)
const outputDeviceField = useFieldError({
  fieldId: `${formId}-output-device`,
  error: outputDeviceError,
})
const selectedOutputDeviceValue = computed(() => audioOutput.value.selected_device_id ?? '')
const disconnectedSavedDevice = audioOutputDevices.disconnectedSavedDevice
const activeOutputLabel = audioOutputDevices.activeOutputLabel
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

async function refreshOutputDevices() {
  try {
    await audioOutputDevices.refreshAudioOutputDevices()
  } catch {
    // Error is already surfaced via outputDeviceError.
  }
}

async function onSelectOutputDevice(value: string) {
  try {
    await audioOutputDevices.setAudioOutputDevice(value || null)
  } catch {
    // Selection rolled back and error surfaced via outputDeviceError.
  }
}

useRefreshOnReactivate(refreshOutputDevices)

onMounted(() => {
  void refreshOutputDevices()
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

const eqGraphicGains = computed(() => graphicGains(eqBands.value))
const eqPreset = computed(() => matchingPreset(eqGraphicGains.value))

function applyEqPreset(id: string) {
  const preset = EQ_PRESETS.find(p => p.id === id)
  if (!preset) return
  void saveEqBands(preset.gains.every(g => g === 0) ? [] : graphicBands(preset.gains))
}

function setEqGraphicGain(index: number, event: Event) {
  const gains = eqGraphicGains.value
  if (!gains) return
  const value = Number((event.target as HTMLInputElement).value)
  void saveEqBands(graphicBands(gains.map((gain, i) => (i === index ? value : gain))))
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
