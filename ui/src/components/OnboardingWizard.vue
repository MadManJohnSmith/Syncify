<template>
  <Transition name="fade">
    <div
      v-if="isVisible"
      ref="dialogEl"
      role="dialog"
      aria-modal="true"
      aria-label="Welcome to Syncify"
      tabindex="-1"
      class="onboarding-wizard fixed inset-0 z-50 bg-gradient-to-br from-shell via-base to-shell flex flex-col items-center overflow-y-auto"
    >
      
      <!-- Step Indicator (not on welcome) -->
      <div v-if="currentStep > 0 && currentStep < 5" class="step-indicator shrink-0 pt-8 flex items-center gap-2">
        <div v-for="step in 4" :key="step" :class="[
          'w-2.5 h-2.5 rounded-full transition-all',
          currentStep === step ? 'w-8 bg-accent' : currentStep > step ? 'bg-accent' : 'bg-elevated border border-line'
        ]"></div>
        <span class="ml-3 text-sm text-ink-2">Step {{ currentStep }} of 4</span>
      </div>
      
      <!-- Content Container -->
      <div class="wizard-content w-full max-w-3xl mx-auto px-8 py-8 my-auto shrink-0">
        
        <!-- Step 0: Welcome -->
        <Transition name="slide" mode="out-in">
          <div v-if="currentStep === 0" key="welcome" class="wizard-step text-center">
            <!-- Logo -->
            <div class="logo-container mb-8 animate-fade-in-up">
              <BrandMark variant="isotype" :size="96" />
            </div>
            
            <!-- Heading -->
            <h1 class="text-4xl font-bold text-ink mb-3 animate-fade-in-up" style="animation-delay: 100ms">Welcome to Syncify</h1>
            <p class="text-xl text-ink-2 mb-12 animate-fade-in-up" style="animation-delay: 200ms">Your unified music library orchestrator</p>
            
            <!-- Feature Cards -->
            <div class="grid grid-cols-3 gap-4 mb-12 animate-fade-in-up" style="animation-delay: 300ms">
              <div class="p-6 bg-surface rounded-2xl border border-line">
                <div class="h-12 w-12 mx-auto rounded-xl bg-info/15 text-info flex items-center justify-center mb-3">
                  <span class="material-symbols-outlined text-2xl">cloud_download</span>
                </div>
                <p class="text-ink font-medium">Import from any service</p>
              </div>
              <div class="p-6 bg-surface rounded-2xl border border-line">
                <div class="h-12 w-12 mx-auto rounded-xl bg-accent-soft text-accent-ink flex items-center justify-center mb-3">
                  <span class="material-symbols-outlined text-2xl">high_quality</span>
                </div>
                <p class="text-ink font-medium">Download in best quality</p>
              </div>
              <div class="p-6 bg-surface rounded-2xl border border-line">
                <div class="h-12 w-12 mx-auto rounded-xl bg-ok/15 text-ok flex items-center justify-center mb-3">
                  <span class="material-symbols-outlined text-2xl">sync</span>
                </div>
                <p class="text-ink font-medium">Sync across platforms</p>
              </div>
            </div>
            
            <!-- Buttons -->
            <div class="flex flex-col items-center gap-4 animate-fade-in-up" style="animation-delay: 400ms">
              <button type="button" @click="nextStep" class="min-h-8 px-8 py-4 bg-accent hover:bg-accent-hover text-on-accent text-lg font-semibold rounded-xl transition-colors shadow-lg shadow-accent/30">
                Get Started
              </button>
              <button type="button" @click="skipSetup" class="min-h-8 px-3 py-1 text-ink-2 hover:text-ink text-sm transition-colors">
                Skip Setup
              </button>
            </div>
          </div>
        </Transition>
        
        <!-- Step 1: Download Location -->
        <Transition name="slide" mode="out-in">
          <div v-if="currentStep === 1" key="location" class="wizard-step">
            <h2 class="text-3xl font-bold text-ink text-center mb-2">Where should we save your music?</h2>
            <p class="text-ink-2 text-center mb-10">Choose a folder with plenty of space</p>
            
            <!-- Folder Selector -->
            <div class="p-6 bg-surface rounded-2xl border border-line mb-6">
              <div class="flex items-center gap-4">
                <div class="h-16 w-16 rounded-xl bg-warn/15 text-warn flex items-center justify-center shrink-0">
                  <span class="material-symbols-outlined text-3xl">folder</span>
                </div>
                <div class="flex-1 min-w-0">
                  <p class="font-medium truncate" :class="downloadPath ? 'text-ink' : 'text-ink-2'">
                    {{ downloadPath || 'No folder selected yet — choose one to enable downloads' }}
                  </p>
                  <p v-if="availableSpaceLabel" class="text-sm text-ink-2 mt-1">
                    Available space: <span class="text-ok">{{ availableSpaceLabel }}</span>
                  </p>
                </div>
                <button
                  type="button"
                  @click="chooseDifferentFolder"
                  :disabled="isChoosingFolder"
                  class="min-h-8 px-4 py-2 bg-elevated hover:bg-highest border border-line text-ink rounded-lg text-sm font-medium transition-colors disabled:opacity-60"
                >
                  {{ isChoosingFolder ? 'Opening...' : 'Choose Different Folder' }}
                </button>
              </div>
              <div
                v-if="folderReadFailed && !downloadPath"
                class="mt-4 flex items-center justify-between gap-3"
                data-testid="onboarding-folder-read-failed"
                role="alert"
              >
                <p class="text-sm text-error">Could not read your saved folder.</p>
                <button
                  type="button"
                  class="btn btn--secondary btn--compact"
                  data-testid="onboarding-folder-retry"
                  @click="retryFolderRead"
                >Retry</button>
              </div>
            </div>
            
            <!-- Organization Preview -->
            <div class="p-6 bg-surface rounded-2xl border border-line">
              <p class="text-sm text-ink-2 mb-3">Your music will be organized like this:</p>
              <div class="font-mono text-sm space-y-1">
                <p class="text-ink"><span class="material-symbols-outlined text-[14px] align-middle" aria-hidden="true">folder</span> Syncify</p>
                <p class="text-ink ml-4">└── <span class="material-symbols-outlined text-[14px] align-middle" aria-hidden="true">folder</span> Queen</p>
                <p class="text-ink ml-8">└── <span class="material-symbols-outlined text-[14px] align-middle" aria-hidden="true">folder</span> A Night at the Opera</p>
                <p class="text-ink-2 ml-12">└── <span class="material-symbols-outlined text-[14px] align-middle" aria-hidden="true">music_note</span> 01 - Bohemian Rhapsody.flac</p>
              </div>
              <p class="text-xs text-ink-2 mt-4">You can customize this later in Settings</p>
            </div>
            
            <!-- Navigation -->
            <div class="flex items-center justify-between mt-10">
              <button type="button" @click="prevStep" class="min-h-8 px-6 py-3 text-ink-2 hover:text-ink transition-colors">
                Back
              </button>
              <button type="button" @click="skipSetup" class="min-h-8 px-3 py-1 text-ink-2 hover:text-ink text-sm transition-colors">
                Skip Setup
              </button>
              <button type="button" @click="nextStep" class="min-h-8 px-8 py-3 bg-accent hover:bg-accent-hover text-on-accent font-semibold rounded-xl transition-colors">
                Next
              </button>
            </div>
          </div>
        </Transition>
        
        <!-- Step 2: Connect Service -->
        <Transition name="slide" mode="out-in">
          <div v-if="currentStep === 2" key="service" class="wizard-step">
            <h2 class="text-3xl font-bold text-ink text-center mb-2">Connect a streaming service</h2>
            <p class="text-ink-2 text-center mb-10">Start by linking your favorite music platform</p>
            
            <!-- Service Grid -->
            <div class="service-selection grid grid-cols-3 gap-4 mb-6">
              <button 
                v-for="service in services" 
                :key="service.id"
                type="button"
                @click="connectService(service)"
                :disabled="isConnecting"
                :data-testid="`onboarding-service-${service.id}`"
                :class="[
                  'p-6 rounded-2xl border transition-all text-center relative disabled:opacity-70 disabled:cursor-wait',
                  service.connected 
                    ? 'bg-ok/10 border-ok/40' 
                    : 'bg-surface border-line hover:border-accent/50 hover:bg-elevated'
                ]"
              >
                <div :class="[
                  'h-16 w-16 mx-auto rounded-xl flex items-center justify-center mb-3',
                  service.connected ? 'bg-ok/15 text-ok' : service.bgClass
                ]">
                  <span v-if="service.loading" class="material-symbols-outlined text-2xl animate-spin text-current">progress_activity</span>
                  <ServiceLogo v-else :service="service.id" size="xl" />
                </div>
                <p class="text-ink font-medium mb-1">{{ service.name }}</p>
                <p v-if="service.loading" class="text-sm text-accent-ink flex items-center justify-center gap-1">
                  Connecting...
                </p>
                <p v-else-if="service.connected" class="text-sm text-ok flex items-center justify-center gap-1">
                  <span class="material-symbols-outlined text-[16px]">check_circle</span>
                  Connected
                </p>
                <p v-else class="text-sm text-ink-2">Click to connect</p>
              </button>
            </div>

            <div v-if="failedServices.length > 0" class="space-y-2 mb-6" data-testid="onboarding-service-errors">
              <ErrorMessage
                v-for="service in failedServices"
                :key="service.id"
                variant="inline"
                :title="`Could not connect to ${service.name}`"
                :message="service.error ?? ''"
              />
            </div>

            <!-- Login in progress: the same window/browser flow as Accounts -->
            <div v-if="activeLogin" class="mb-6" data-testid="onboarding-login-pending">
              <div class="flex items-center justify-between gap-3 text-sm text-ink-2">
                <p>Finish signing in to continue.</p>
                <button type="button" @click="cancelActiveLogin" class="min-h-8 px-3 py-1 rounded border border-line hover:bg-elevated text-ink">
                  Cancel
                </button>
              </div>
              <TidalLoginPanel
                v-if="activeLogin.serviceId === 'tidal'"
                :key="activeLogin.profileKey"
                :profile-key="activeLogin.profileKey"
              />
            </div>
            
            <!-- Info Box -->
            <div class="p-4 bg-info/10 border border-info/20 rounded-xl flex items-start gap-3">
              <span class="material-symbols-outlined text-info mt-0.5">info</span>
              <div>
                <p class="text-sm text-ink">Don't worry, you can add more services later</p>
                <p class="text-xs text-ink-2 mt-1">Your credentials are encrypted and stored locally</p>
              </div>
            </div>
            
            <!-- Navigation -->
            <div class="flex items-center justify-between mt-10">
              <button type="button" @click="prevStep" class="min-h-8 px-6 py-3 text-ink-2 hover:text-ink transition-colors">
                Back
              </button>
              <button type="button" @click="nextStep" class="min-h-8 px-3 py-1 text-ink-2 hover:text-ink text-sm transition-colors">
                Skip for Now
              </button>
              <button type="button" @click="nextStep" :disabled="!hasConnectedService" :class="[
                'min-h-8 px-8 py-3 font-semibold rounded-xl transition-colors',
                hasConnectedService ? 'bg-accent hover:bg-accent-hover text-on-accent' : 'bg-elevated text-ink-2 border border-line cursor-not-allowed'
              ]">
                Next
              </button>
            </div>
          </div>
        </Transition>
        
        <!-- Step 3: Quality Preferences -->
        <Transition name="slide" mode="out-in">
          <div v-if="currentStep === 3" key="quality" class="wizard-step">
            <h2 class="text-3xl font-bold text-ink text-center mb-2">Choose your audio quality</h2>
            <p class="text-ink-2 text-center mb-10">Balance quality and storage space</p>
            
            <!-- Quality Presets -->
            <div class="space-y-4 mb-6">
              <button 
                v-for="preset in qualityPresets" 
                :key="preset.id"
                type="button"
                @click="chooseQuality(preset.id)"
                :class="[
                  'quality-preset w-full p-5 rounded-2xl border transition-all text-left flex items-center gap-4',
                  selectedQuality === preset.id 
                    ? 'bg-accent-soft border-accent/50' 
                    : 'bg-surface border-line hover:border-line-strong'
                ]"
              >
                <div :class="[
                  'h-12 w-12 rounded-xl flex items-center justify-center shrink-0',
                  preset.id === 'audiophile' ? 'bg-warn/15 text-warn' :
                  'bg-elevated text-ink-2'
                ]">
                  <span class="material-symbols-outlined text-2xl">{{ preset.icon }}</span>
                </div>
                <div class="flex-1">
                  <div class="flex items-center gap-2">
                    <p class="text-ink font-medium">{{ preset.name }}</p>
                    <span v-if="preset.recommended" class="px-2 py-0.5 bg-ok/15 text-ok text-[10px] font-medium rounded">RECOMMENDED</span>
                  </div>
                  <p class="text-sm text-ink-2 mt-0.5">{{ preset.description }}</p>
                  <p class="text-xs text-ink-2 mt-1">~{{ preset.storage }} per album</p>
                </div>
                <div :class="[
                  'w-5 h-5 rounded-full border-2 flex items-center justify-center shrink-0',
                  selectedQuality === preset.id ? 'border-accent bg-accent' : 'border-line-strong'
                ]">
                  <span v-if="selectedQuality === preset.id" class="w-2 h-2 bg-on-accent rounded-full"></span>
                </div>
              </button>
            </div>

            <p class="text-center text-sm text-ink-2 mt-6">You can change this anytime in Settings</p>
            
            <!-- Navigation -->
            <div class="flex items-center justify-between mt-10">
              <button type="button" @click="prevStep" class="min-h-8 px-6 py-3 text-ink-2 hover:text-ink transition-colors">
                Back
              </button>
              <button type="button" @click="skipSetup" class="min-h-8 px-3 py-1 text-ink-2 hover:text-ink text-sm transition-colors">
                Skip Setup
              </button>
              <button type="button" @click="nextStep" class="min-h-8 px-8 py-3 bg-accent hover:bg-accent-hover text-on-accent font-semibold rounded-xl transition-colors">
                Next
              </button>
            </div>
          </div>
        </Transition>
        
        <!-- Step 4: Import Content -->
        <Transition name="slide" mode="out-in">
          <div v-if="currentStep === 4" key="import" class="wizard-step">
            <h2 class="text-3xl font-bold text-ink text-center mb-2">What would you like to import?</h2>
            <p class="text-ink-2 text-center mb-10">We'll add these to your library</p>
            
            <template v-if="hasConnectedService">
              <!-- Import Options -->
              <div class="import-options space-y-3 mb-6">
                <label v-for="option in importOptions" :key="option.id" :class="[
                  'flex items-center gap-4 p-4 rounded-xl border cursor-pointer transition-all',
                  option.selected ? 'bg-accent-soft border-accent/50' : 'bg-surface border-line hover:border-line-strong'
                ]">
                  <input type="checkbox" v-model="option.selected" @change="markImportsTouched" class="w-5 h-5 rounded border-line text-accent accent-accent focus:ring-accent">
                  <div class="flex-1">
                    <p class="text-ink font-medium">{{ option.name }}</p>
                  </div>
                  <span class="material-symbols-outlined text-ink-2">{{ option.icon }}</span>
                </label>
              </div>

              <!-- #197 (SB02): «Auto-download my favorites» retirado del
                   onboarding — el disparador no existe (PLAN A-04) y la KV
                   dl_auto_download_favorites no tenía lector. -->
            </template>

            <template v-else>
              <!-- No service connected options -->
              <div class="space-y-4">
                <div class="p-6 bg-surface border border-line rounded-2xl">
                  <p class="text-ink font-medium mb-3">Scan local music folder</p>
                  <div class="flex gap-3">
                    <input
                      type="text"
                      v-model="localFolderPath"
                      placeholder="/home/username/Music"
                      aria-label="Local music folder"
                      @keydown.enter="scanTypedFolder"
                      class="flex-1 min-w-0 px-4 py-2 bg-shell border border-line rounded-lg text-ink placeholder:text-ink-3"
                    >
                    <button
                      type="button"
                      data-testid="onboarding-scan-typed"
                      @click="scanTypedFolder"
                      :disabled="isScanning || !localFolderPath.trim()"
                      class="min-h-8 px-4 py-2 bg-elevated hover:bg-highest border border-line text-ink rounded-lg font-medium disabled:opacity-60"
                    >
                      Scan
                    </button>
                    <button
                      type="button"
                      @click="browseAndScanLocalFolder"
                      :disabled="isScanning"
                      class="min-h-8 px-4 py-2 bg-accent hover:bg-accent-hover text-on-accent rounded-lg font-medium disabled:opacity-60"
                    >
                      {{ isScanning ? 'Scanning...' : 'Browse' }}
                    </button>
                  </div>
                  <p v-if="scanStatus" class="text-sm mt-2" :class="scanFailed ? 'text-error' : 'text-ok'">{{ scanStatus }}</p>
                </div>

                <div class="p-6 bg-surface border border-line rounded-2xl">
                  <p class="text-ink font-medium mb-3">Import from URL</p>
                  <div class="flex gap-3">
                    <input
                      type="text"
                      v-model="importUrl"
                      placeholder="https://open.spotify.com/playlist/..."
                      class="flex-1 px-4 py-2 bg-shell border border-line rounded-lg text-ink placeholder:text-ink-3"
                    >
                    <button
                      type="button"
                      @click="importFromUrlInput"
                      :disabled="isImportingUrl || !importUrl.trim()"
                      class="min-h-8 px-4 py-2 bg-accent hover:bg-accent-hover text-on-accent rounded-lg font-medium disabled:opacity-60"
                    >
                      {{ isImportingUrl ? 'Importing...' : 'Import' }}
                    </button>
                  </div>
                  <p v-if="urlImportStatus" class="text-sm mt-2" :class="urlImportFailed ? 'text-error' : 'text-ok'">{{ urlImportStatus }}</p>
                </div>
              </div>
            </template>
            
            <!-- Navigation -->
            <div class="flex items-center justify-between mt-10">
              <button type="button" @click="prevStep" class="min-h-8 px-6 py-3 text-ink-2 hover:text-ink transition-colors">
                Back
              </button>
              <button type="button" @click="skipSetup" class="min-h-8 px-3 py-1 text-ink-2 hover:text-ink text-sm transition-colors">
                Skip Setup
              </button>
              <button type="button" @click="nextStep" class="min-h-8 px-8 py-3 bg-accent hover:bg-accent-hover text-on-accent font-semibold rounded-xl transition-colors">
                Next
              </button>
            </div>
          </div>
        </Transition>
        
        <!-- Step 5: All Set -->
        <Transition name="slide" mode="out-in">
          <div v-if="currentStep === 5" key="complete" class="wizard-step setup-complete text-center">
            <!-- Celebration -->
            <div class="mb-6 animate-bounce"><span class="material-symbols-outlined text-[60px] text-accent-ink" aria-hidden="true">celebration</span></div>
            
            <h2 class="text-3xl font-bold text-ink mb-2">You're all set!</h2>
            <p class="text-ink-2 mb-10">Syncify is ready to go</p>
            
            <!-- Summary Cards -->
            <div class="grid grid-cols-2 gap-4 mb-8">
              <div class="p-4 bg-surface border border-line rounded-xl flex items-center gap-3 text-left">
                <span class="material-symbols-outlined text-ok">check_circle</span>
                <div>
                  <p class="text-sm text-ink-2">Connected</p>
                  <p class="text-ink font-medium">{{ connectedServiceNames || 'No service' }}</p>
                </div>
              </div>
              <div class="p-4 bg-surface border border-line rounded-xl flex items-center gap-3 text-left">
                <span class="material-symbols-outlined text-warn">folder</span>
                <div>
                  <p class="text-sm text-ink-2">Download location</p>
                  <p class="text-ink font-medium truncate text-sm">{{ downloadPath || 'Not set' }}</p>
                </div>
              </div>
              <div class="p-4 bg-surface border border-line rounded-xl flex items-center gap-3 text-left">
                <span class="material-symbols-outlined text-accent-ink">high_quality</span>
                <div>
                  <p class="text-sm text-ink-2">Quality</p>
                  <p class="text-ink font-medium">{{ qualityLabel }}</p>
                </div>
              </div>
              <div class="p-4 bg-surface border border-line rounded-xl flex items-center gap-3 text-left">
                <span class="material-symbols-outlined text-info">library_music</span>
                <div>
                  <p class="text-sm text-ink-2">Import on first sync</p>
                  <p class="text-ink font-medium">{{ importPlanLabel }}</p>
                </div>
              </div>
            </div>
            
            <!-- Persistence failure (item 44): if quality or import
                 preferences were not really saved through the settings
                 API, the wizard does NOT close and onboarding is not marked
                 as completed until the retry confirms. -->
            <div
              v-if="setupSaveErrors.length > 0"
              class="save-errors mb-6 max-w-md mx-auto p-4 bg-error/10 border border-error/30 rounded-xl text-left"
              data-testid="onboarding-save-errors"
            >
              <p class="text-sm text-error font-medium flex items-center gap-2">
                <span class="material-symbols-outlined text-[16px]">error</span>
                Some settings could not be saved
              </p>
              <ul class="mt-2 space-y-1">
                <li v-for="failure in setupSaveErrors" :key="failure" class="text-xs text-ink-2 break-words">• {{ failure }}</li>
              </ul>
              <p class="text-xs text-ink-2 mt-2">Press "Start Using Syncify" again to retry.</p>
            </div>

            <!-- Optional Features -->
            <div class="space-y-3 mb-10 text-left max-w-md mx-auto">
              <label class="flex items-center gap-3 cursor-pointer">
                <input type="checkbox" v-model="takeTour" class="w-4 h-4 rounded border-line text-accent accent-accent focus:ring-accent">
                <span class="text-ink">Take a quick tour</span>
              </label>
            </div>

            <!-- Start Button -->
            <button
              type="button"
              @click="completeSetup"
              :disabled="isSavingSetup"
              class="min-h-8 px-10 py-4 bg-accent hover:bg-accent-hover text-on-accent text-lg font-semibold rounded-xl transition-colors shadow-lg shadow-accent/30 disabled:opacity-60 disabled:cursor-wait"
            >
              <span v-if="isSavingSetup" class="material-symbols-outlined align-middle text-base animate-spin mr-1">progress_activity</span>
              {{ isSavingSetup ? 'Saving...' : 'Start Using Syncify' }}
            </button>
          </div>
        </Transition>
      </div>
    </div>
  </Transition>

  <!-- App Tour Overlay: teleported so it can spotlight the real app UI after the wizard closes -->
  <Teleport to="body">
    <Transition name="fade">
      <div
        v-if="showTourOverlay"
        ref="tourOverlayRef"
        role="dialog"
        aria-modal="true"
        aria-labelledby="app-tour-title"
        tabindex="-1"
        class="app-tour fixed inset-0 z-[300]"
      >

        <!-- Spotlight Effect (its box-shadow dims everything outside the target) -->
        <div class="spotlight-effect" :style="spotlightStyle"></div>

        <!-- Tour Tooltip -->
        <div class="tour-tooltip absolute bg-surface border border-line rounded-xl p-5 shadow-2xl max-w-sm" :style="tooltipStyle">
          <p id="app-tour-title" class="text-ink font-medium mb-2">{{ tourSteps[tourIndex].title }}</p>
          <p class="text-sm text-ink-2 mb-4">{{ tourSteps[tourIndex].description }}</p>
          <div class="flex items-center justify-between">
            <span class="text-xs text-ink-2">{{ tourIndex + 1 }} of {{ tourSteps.length }}</span>
            <div class="flex gap-2">
              <button type="button" @click="skipTour" class="min-h-8 px-3 py-1 text-ink-2 hover:text-ink text-sm">Skip Tour</button>
              <button type="button" @click="nextTourStep" class="min-h-8 px-4 py-1 bg-accent hover:bg-accent-hover text-on-accent rounded-lg text-sm font-medium">
                {{ tourIndex === tourSteps.length - 1 ? 'Got it!' : 'Next' }}
              </button>
            </div>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<script setup lang="ts">
import { QUALITY_TIERS } from '@/utils/downloadQuality'
import BrandMark from '@/components/ui/BrandMark.vue'
import { ref, computed, onMounted, onBeforeUnmount, nextTick } from 'vue'
import { open } from '@tauri-apps/plugin-dialog'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { TauriEvents } from '@/api/tauri'
import TidalLoginPanel from '@/components/TidalLoginPanel.vue'
import { accountsApi } from '@/api/accounts'
import { enqueueDownloads } from '@/api/downloadEnqueue'
import { getDefaultDownloadPath, validateDirectoryPath, saveSettingsBatch, getSettingsByKeys, getFolderSettings, getQualityPreferences, normalizeServiceQuality, saveSetting } from '@/api/settings'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { libraryApi } from '@/api/library'
import { useToast } from '@/composables/useToast'
import { useFocusTrap } from '@/composables/useFocusTrap'
import ServiceLogo from '@/components/ui/ServiceLogo.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import type { ImportPreferences } from '@/api/types'

export interface OnboardingService {
  id: string
  name: string
  letter: string
  bgClass: string
  bgColor?: string
  connected: boolean
  loading?: boolean
  error?: string | null
}

const emit = defineEmits<{
  (e: 'complete'): void
  (e: 'skip'): void
}>()

const toast = useToast()
const downloadSettings = useDownloadSettings()

// Wizard State
const isVisible = ref(true)
const dialogEl = ref<HTMLElement | null>(null)
useFocusTrap(dialogEl, isVisible)
const currentStep = ref(0)

// Step 1: Download Location
// Empty until the real OS default resolves: never show or persist a made-up path.
const downloadPath = ref('')
const availableSpaceLabel = ref<string | null>(null)
const isChoosingFolder = ref(false)
const folderReadFailed = ref(false)

// Step 2: Services
const services = ref<OnboardingService[]>([
  { id: 'spotify', name: 'Spotify', letter: 'S', bgClass: 'bg-provider-spotify/15 text-provider-spotify', connected: false },
  { id: 'apple', name: 'Apple Music', letter: 'A', bgClass: 'bg-provider-apple/15 text-provider-apple', connected: false },
  { id: 'qobuz', name: 'Qobuz', letter: 'Q', bgClass: 'bg-provider-qobuz/15 text-provider-qobuz', connected: false },
  { id: 'tidal', name: 'Tidal', letter: 'T', bgClass: 'bg-provider-tidal/15 text-provider-tidal', connected: false },
  { id: 'deezer', name: 'Deezer', letter: 'D', bgClass: 'bg-provider-deezer/15 text-provider-deezer', connected: false },
  { id: 'soundcloud', name: 'SoundCloud', letter: 'S', bgClass: 'bg-provider-soundcloud/15 text-provider-soundcloud', connected: false },
])

const hasConnectedService = computed(() => services.value.some(s => s.connected))
const connectedServiceNames = computed(() => services.value.filter(s => s.connected).map(s => s.name).join(', '))
const failedServices = computed(() => services.value.filter(s => s.error))

// Step 3: Quality
const selectedQuality = ref('audiophile')

const qualityPresets = ref([
  // C-10: mismos nombres que Ajustes (tabla única); antes «High Quality» era
  // lossless aquí y 320 kbps en Ajustes.
  { id: 'audiophile', name: QUALITY_TIERS.hires.long, description: `${QUALITY_TIERS.hires.spec} when available`, storage: '1 GB', icon: 'star', recommended: true },
  { id: 'balanced', name: QUALITY_TIERS.lossless.long, description: QUALITY_TIERS.lossless.spec, storage: '300 MB', icon: 'star_half' },
  { id: 'saver', name: QUALITY_TIERS.high.long, description: QUALITY_TIERS.high.spec, storage: '100 MB', icon: 'star_outline' },
])

/**
 * Maps the wizard preset ids onto the canonical per-service quality vocabulary
 * used by `update_quality_preference` (same options as Settings > Quality).
 */
const QUALITY_PRESET_MAP: Record<string, { maxQuality: string; preferredFormat: string }> = {
  audiophile: { maxQuality: 'hires', preferredFormat: 'flac' },
  balanced: { maxQuality: 'lossless', preferredFormat: 'flac' },
  saver: { maxQuality: 'high', preferredFormat: 'mp3' },
}

const qualityLabel = computed(() => {
  const preset = qualityPresets.value.find(p => p.id === selectedQuality.value)
  return preset?.name || 'Unchanged'
})

// Step 4: Import
const importOptions = ref([
  { id: 'favorites', name: 'My Favorites', icon: 'favorite', selected: true },
  { id: 'playlists', name: 'My Playlists', icon: 'queue_music', selected: false },
  { id: 'albums', name: 'Saved Albums', icon: 'album', selected: true },
  { id: 'artists', name: 'Followed Artists', icon: 'person', selected: true },
])

// No-service branch: local folder scan / URL import
const localFolderPath = ref('')
const isScanning = ref(false)
const scanStatus = ref<string | null>(null)
const scanFailed = ref(false)
const importUrl = ref('')
const isImportingUrl = ref(false)
const urlImportStatus = ref<string | null>(null)
const urlImportFailed = ref(false)

/** Services whose stored import choices disagree: left as they are. */
const importsMixed = ref(false)

/** Services this wizard has saved, so a resumed setup knows they were chosen. */
const IMPORTS_SAVED_KEY = 'onboarding_imports_saved'
const savedImportServices = new Set<string>()

const IMPORT_FIELDS = {
  favorites: 'favorite_tracks',
  playlists: 'playlists',
  albums: 'favorite_albums',
  artists: 'favorite_artists',
} as const

/**
 * Whether the stored choices are someone's. Every service is seeded with all
 * four on, so only a different set, or one this wizard saved, counts.
 */
function isChosenImport(serviceName: string, stored: ImportPreferences): boolean {
  return savedImportServices.has(serviceName) || Object.values(IMPORT_FIELDS).some(field => !stored[field])
}

const importPlanLabel = computed(() => {
  if (!hasConnectedService.value) return 'No service connected'
  if (importsMixed.value) return 'Unchanged'
  const chosen = importOptions.value.filter(o => o.selected).map(o => o.name)
  return chosen.length > 0 ? chosen.join(', ') : 'Nothing selected'
})

// Step 5: Completion
const takeTour = ref(false)
// Item 44: save state of the final step. While `isSavingSetup` the button
// waits for the settings API confirmation; `setupSaveErrors` lists what
// did NOT save so the user can retry before closing.
const isSavingSetup = ref(false)
const setupSaveErrors = ref<string[]>([])

// Tour State — targets are real shell elements marked with data-tour
const showTourOverlay = ref(false)
const tourOverlayRef = ref<HTMLElement | null>(null)
useFocusTrap(tourOverlayRef, showTourOverlay)
const tourIndex = ref(0)
const tourSteps = ref([
  { title: 'Library Tab', description: 'This is your unified music collection from all connected services.', target: '[data-tour="library"]' },
  { title: 'Downloads Tab', description: 'Manage your download queue and see progress here.', target: '[data-tour="downloads"]' },
  { title: 'Connect Services', description: 'Click here to add more streaming services to Syncify.', target: '[data-tour="accounts"]' },
  { title: 'Quick Search', description: 'Press Ctrl+F anytime to search your entire library.', target: '[data-tour="search"]' },
  { title: 'Settings', description: 'Customize quality, storage, and other preferences here.', target: '[data-tour="settings"]' },
])

const spotlightStyle = ref<Record<string, string>>({
  top: '0px',
  left: '0px',
  width: '0px',
  height: '0px',
})

const tooltipStyle = ref<Record<string, string>>({
  top: '0px',
  left: '0px',
})

const TOUR_TOOLTIP_WIDTH = 384 // max-w-sm
const TOUR_TOOLTIP_HEIGHT_ESTIMATE = 170
const TOUR_SPOTLIGHT_PADDING = 8

/**
 * Positions the spotlight over the real DOM element for the current tour step.
 * Steps whose target element cannot be found are skipped; when no target is
 * found at all the tour ends instead of showing a placeholder rectangle.
 */
function positionTourStep(attempt = 0) {
  if (attempt >= tourSteps.value.length) {
    skipTour()
    return
  }

  const step = tourSteps.value[tourIndex.value]
  const el = document.querySelector(step.target)
  if (!el) {
    if (tourIndex.value < tourSteps.value.length - 1) {
      tourIndex.value++
      positionTourStep(attempt + 1)
    } else {
      skipTour()
    }
    return
  }

  const rect = el.getBoundingClientRect()
  const pad = TOUR_SPOTLIGHT_PADDING
  spotlightStyle.value = {
    top: `${Math.max(0, rect.top - pad)}px`,
    left: `${Math.max(0, rect.left - pad)}px`,
    width: `${rect.width + pad * 2}px`,
    height: `${rect.height + pad * 2}px`,
  }

  const viewportWidth = window.innerWidth
  const left = Math.min(
    Math.max(8, rect.left + rect.width / 2 - TOUR_TOOLTIP_WIDTH / 2),
    Math.max(8, viewportWidth - TOUR_TOOLTIP_WIDTH - 8)
  )
  const belowFits = rect.bottom + TOUR_TOOLTIP_HEIGHT_ESTIMATE < window.innerHeight
  const top = belowFits ? rect.bottom + 12 : Math.max(8, rect.top - TOUR_TOOLTIP_HEIGHT_ESTIMATE - 12)
  tooltipStyle.value = {
    top: `${top}px`,
    left: `${left}px`,
  }
}

// Methods
// Each step is saved as it is left, so quitting midway or skipping keeps it
// (S-73, S-75). `completeSetup` writes everything again and confirms.
let furthestStep = 0
let qualityTouched = false
let importTouched = false
let skipFailed = false
const isSkipping = ref(false)
let saveQueue: Promise<unknown> = Promise.resolve()

// Set on mount. Saving a choice waits for the one on file, so a resumed setup
// never writes a default over it.
let folderRestored: Promise<void> = Promise.resolve()
let qualityRestored: Promise<void> = Promise.resolve()
let importsRestored: Promise<void> = Promise.resolve()

async function restoreDownloadPath() {
  folderReadFailed.value = false
  try {
    // An unread setting is not an absent one: only the latter gets the OS
    // default. The folder settings are canonical; the old key may be stale.
    const path = (await getFolderSettings())?.base_folder?.trim()
      || (await getSettingsByKeys(['dl_download_path']))?.dl_download_path?.trim()
      || (await getDefaultDownloadPath())?.trim()
    if (path && !downloadPath.value) downloadPath.value = path
  } catch {
    // No path: the step says so and offers to read it again.
    folderReadFailed.value = true
  }
}

async function retryFolderRead() {
  folderRestored = restoreDownloadPath()
  await folderRestored
  await refreshAvailableSpace()
}

/**
 * Selects the preset every service is already on, quality and format both. Services left on `inherit`
 * (a new install) keep the recommended one; mixed per-service choices, or an
 * unreadable table, select nothing, so only an explicit pick overwrites them.
 */
async function restoreQuality() {
  let saved: { tier: string; format: string }[]
  try {
    const rows = await getQualityPreferences()
    saved = (Array.isArray(rows) ? rows : []).map(row => ({
      tier: normalizeServiceQuality(row.max_quality),
      format: (row.preferred_format ?? '').toLowerCase(),
    }))
  } catch {
    if (!qualityTouched) selectedQuality.value = ''
    return
  }
  if (qualityTouched || saved.every(row => row.tier === 'inherit')) return
  const preset = Object.entries(QUALITY_PRESET_MAP)
    .find(([, q]) => saved.every(row => row.tier === q.maxQuality && row.format === q.preferredFormat))
  selectedQuality.value = preset?.[0] ?? ''
}

/** Saves run one at a time, so an older choice never lands after a newer one. */
function enqueueSave(save: () => Promise<string[]>): Promise<string[]> {
  const result = saveQueue.then(save)
  saveQueue = result.catch(() => {})
  return result
}

function reportSaveFailures(failures: string[]) {
  if (failures.length > 0) toast.error(`Some settings could not be saved: ${failures.join('; ')}`)
}

function chooseQuality(id: string) {
  selectedQuality.value = id
  qualityTouched = true
  skipFailed = false
}

/** Shows the choices on file for the connected services, unless already picked. */
async function restoreImports() {
  try {
    const marker = await getSettingsByKeys([IMPORTS_SAVED_KEY])
    for (const name of (marker?.[IMPORTS_SAVED_KEY] ?? '').split(',')) {
      if (name) savedImportServices.add(name)
    }
    const chosen: ImportPreferences[] = []
    for (const service of services.value.filter(s => s.connected)) {
      const name = backendServiceNameOf(service.id)
      const stored = await accountsApi.getServiceImportPreferences(name)
      if (stored && isChosenImport(name, stored)) chosen.push(stored)
    }
    if (importTouched || chosen.length === 0) return
    const fields = Object.values(IMPORT_FIELDS)
    importsMixed.value = chosen.some(prefs => fields.some(field => prefs[field] !== chosen[0][field]))
    if (importsMixed.value) return
    for (const option of importOptions.value) {
      option.selected = chosen[0][IMPORT_FIELDS[option.id as keyof typeof IMPORT_FIELDS]]
    }
  } catch {
    // Unread: the wizard keeps its own defaults and the save step reads again.
  }
}

function markImportsTouched() {
  importsMixed.value = false
  importTouched = true
  skipFailed = false
}

function nextStep() {
  if (currentStep.value >= 5) return
  const save = ({ 1: saveDownloadLocation, 3: saveQuality, 4: saveImportOptions } as Record<number, () => Promise<string[]>>)[currentStep.value]
  if (save) void enqueueSave(save).then(reportSaveFailures)
  skipFailed = false
  currentStep.value++
  furthestStep = Math.max(furthestStep, currentStep.value)
}

function prevStep() {
  if (currentStep.value > 0) {
    skipFailed = false
    currentStep.value--
  }
}

/**
 * Skipping keeps what was already chosen: the folder once its step was shown,
 * quality and imports once picked or passed. A failed save keeps the wizard
 * open once; skipping again, with nothing changed since, leaves without it.
 */
async function skipSetup() {
  if (isSkipping.value) return
  const reached = Math.max(furthestStep, currentStep.value)
  if (reached > 0 && !skipFailed) {
    isSkipping.value = true
    const failures = await enqueueSave(async () => [
      ...await saveDownloadLocation(),
      ...(qualityTouched || reached > 3 ? await saveQuality() : []),
      ...(importTouched || reached > 4 ? await saveImportOptions() : []),
    ])
    isSkipping.value = false
    if (failures.length > 0) {
      skipFailed = true
      toast.error(`Some settings could not be saved: ${failures.join('; ')}. Skip again to leave without them.`)
      return
    }
  }
  isVisible.value = false
  emit('skip')
}

/**
 * Maps wizard service ids onto the backend service names used by the
 * settings/sync commands (the wizard grid uses 'apple' for Apple Music).
 */
function backendServiceNameOf(serviceId: string): string {
  return serviceId === 'apple' ? 'apple_music' : serviceId
}

/** Formats a byte count as a human-readable disk-space label. */
function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return ''
  const gb = bytes / (1024 ** 3)
  if (gb >= 1) return `${gb >= 100 ? Math.round(gb) : Math.round(gb * 10) / 10} GB`
  const mb = bytes / (1024 ** 2)
  if (mb >= 1) return `${Math.round(mb)} MB`
  return `${Math.round(bytes)} B`
}

/**
 * Queries the real free disk space for the chosen download location via the
 * existing path-validation command. The metric is hidden when it cannot be
 * determined instead of showing a hardcoded value.
 */
async function refreshAvailableSpace() {
  availableSpaceLabel.value = null
  const path = downloadPath.value.trim()
  if (!path) return
  try {
    const validation = await validateDirectoryPath(path)
    if (
      validation &&
      typeof validation === 'object' &&
      typeof (validation as { available_bytes?: unknown }).available_bytes === 'number' &&
      (validation as { available_bytes: number }).available_bytes > 0
    ) {
      availableSpaceLabel.value = formatBytes((validation as { available_bytes: number }).available_bytes)
    }
  } catch {
    // Space unknown — keep the metric hidden rather than inventing a value
  }
}

/** Opens the real OS folder dialog and re-checks available space on change. */
async function chooseDifferentFolder() {
  if (isChoosingFolder.value) return
  isChoosingFolder.value = true
  try {
    const selected = await open({
      directory: true,
      multiple: false,
      title: 'Choose Download Folder',
      defaultPath: downloadPath.value || undefined,
    })
    if (selected && typeof selected === 'string') {
      downloadPath.value = selected
      skipFailed = false
      await refreshAvailableSpace()
    }
  } catch (err) {
    console.error('[OnboardingWizard] Folder dialog failed:', err)
  } finally {
    isChoosingFolder.value = false
  }
}

async function scanFolder(path: string) {
  const res = await libraryApi.scanLocalLibraryWithProgress(path, { recursive: true })
  if (res.success && res.data) {
    scanStatus.value = `Scanned ${res.data.total_files} files into your library.`
  } else {
    scanFailed.value = true
    scanStatus.value = res.error || 'Scan failed.'
  }
}

/** Scans the path typed in the field, after checking that it is a folder. */
async function scanTypedFolder() {
  const path = localFolderPath.value.trim()
  if (!path || isScanning.value) return
  isScanning.value = true
  scanFailed.value = false
  scanStatus.value = null
  try {
    const check = await validateDirectoryPath(path)
    if (check && check.exists && check.is_dir) {
      await scanFolder(path)
    } else {
      scanFailed.value = true
      scanStatus.value = check?.error_message || 'That folder does not exist.'
    }
  } catch (err) {
    scanFailed.value = true
    scanStatus.value = err instanceof Error ? err.message : String(err)
  } finally {
    isScanning.value = false
  }
}

/** Opens the folder dialog and scans the selected folder into the local library. */
async function browseAndScanLocalFolder() {
  if (isScanning.value) return
  isScanning.value = true
  scanFailed.value = false
  scanStatus.value = null
  try {
    const result = await open({
      directory: true,
      multiple: false,
      title: 'Select Music Folder to Scan',
      defaultPath: localFolderPath.value || undefined,
    })
    const selected = typeof result === 'string' ? result : null
    if (!selected) return

    localFolderPath.value = selected
    await scanFolder(selected)
  } catch (err) {
    scanFailed.value = true
    scanStatus.value = err instanceof Error ? err.message : String(err)
  } finally {
    isScanning.value = false
  }
}

/** Parses the entered URL through the real import endpoint. */
async function importFromUrlInput() {
  const url = importUrl.value.trim()
  if (!url || isImportingUrl.value) return
  isImportingUrl.value = true
  urlImportFailed.value = false
  urlImportStatus.value = null
  try {
    // The download goes to the folder on file: save step 1's before queueing.
    const failures = await enqueueSave(saveDownloadLocation)
    if (failures.length > 0) throw new Error(`Could not save the ${failures.join('; ')}`)
    if (!downloadPath.value.trim()) throw new Error('Choose a download folder first (step 1).')
    const res = await enqueueDownloads({ target: 'url', url })
    urlImportStatus.value = res && res.id
      ? `Parsed ${res.service} ${res.content_type} — find it in Downloads.`
      : 'Import started — find it in Downloads.'
    importUrl.value = ''
  } catch (err) {
    urlImportFailed.value = true
    urlImportStatus.value = err instanceof Error ? err.message : String(err)
  } finally {
    isImportingUrl.value = false
  }
}

/**
 * Download location, under the same keys as Settings > General. The batch also
 * sets `folder_settings.base_folder` in one transaction, so it is the only write.
 */
async function saveDownloadLocation(): Promise<string[]> {
  await folderRestored
  const failures: string[] = []
  const path = downloadPath.value.trim()
  if (path) {
    try {
      await saveSettingsBatch({ dl_download_path: path, download_dir: path })
    } catch (err) {
      failures.push(`download location (${err instanceof Error ? err.message : String(err)})`)
    }
  }
  return failures
}

/** Quality preset across all services (same path as Settings > Quality). */
async function saveQuality(): Promise<string[]> {
  await qualityRestored
  const failures: string[] = []
  const quality = QUALITY_PRESET_MAP[selectedQuality.value]
  if (quality) {
    try {
      await downloadSettings.updateGlobalQuality(quality.maxQuality, quality.preferredFormat)
    } catch (err) {
      failures.push(`quality (${err instanceof Error ? err.message : String(err)})`)
    }
  }
  return failures
}

/** Import options per connected service (upserted).
 * #197 (SB02): the auto-download favorites KV is gone (PLAN A-04). */
async function saveImportOptions(): Promise<string[]> {
  await importsRestored
  const failures: string[] = []
  if (hasConnectedService.value) {
    const selected = new Map(importOptions.value.map(o => [o.id, o.selected]))
    for (const service of services.value.filter(s => s.connected)) {
      const serviceName = backendServiceNameOf(service.id)
      try {
        // Read-modify-write so options the wizard does not manage are preserved
        // A failed read skips the write: a missing row already reads as defaults.
        const current: ImportPreferences | null = await accountsApi.getServiceImportPreferences(serviceName)
        // Stored choices that disagree are only replaced by an explicit one.
        if (!importTouched && importsMixed.value && current && isChosenImport(serviceName, current)) continue
        await accountsApi.updateServiceImportPreferences({
          service_name: serviceName,
          favorite_tracks: selected.get('favorites') ?? false,
          favorite_albums: selected.get('albums') ?? false,
          favorite_artists: selected.get('artists') ?? false,
          playlists: selected.get('playlists') ?? false,
          purchases: current?.purchases ?? false,
          library_history: current?.library_history ?? false,
          include_appearances: current?.include_appearances ?? false,
        })
        savedImportServices.add(serviceName)
        await saveSetting(IMPORTS_SAVED_KEY, [...savedImportServices].join(','))
          .catch(err => console.warn('[OnboardingWizard] Could not note the saved import options:', err))
      } catch (err) {
        failures.push(`import options for ${service.name} (${err instanceof Error ? err.message : String(err)})`)
      }
    }
  }
  return failures
}

/** Saves every choice with the settings APIs and returns exactly what failed. */
async function persistOnboardingChoices(): Promise<string[]> {
  return enqueueSave(async () => [
    ...await saveDownloadLocation(),
    ...await saveQuality(),
    ...await saveImportOptions(),
  ])
}

/**
 * A service is connected only when the database holds an active account for it.
 * The bridge's status action answers `success` even when nobody is signed in.
 */
async function testConnection(serviceOrId: OnboardingService | string): Promise<boolean> {
  const service = typeof serviceOrId === 'string'
    ? services.value.find(s => s.id === serviceOrId)
    : serviceOrId
  if (!service) return false

  const backendName = backendServiceNameOf(service.id)
  service.error = null
  try {
    const [accounts, servicesList] = await Promise.all([accountsApi.getAccounts(), accountsApi.getServices()])
    const matched = servicesList.find(s => s.name.toLowerCase() === backendName)
    service.connected = !!matched && accounts.some(a => a.service_id === matched.id && a.is_active)
  } catch (err: unknown) {
    service.connected = false
    service.error = safeError(err)
  }
  return service.connected
}

// ── In-app login (#84): the same path Accounts and Settings use ────────────
type LoginOutcome = 'completed' | 'failed' | 'cancelled' | 'gone'
interface LoginPayload { profile_key?: string; error?: string | null }

const activeLogin = ref<{ serviceId: string; profileKey: string } | null>(null)
const isConnecting = computed(() => services.value.some(s => s.loading))
let loginUnlisteners: UnlistenFn[] = []
let settlePendingLogin: (() => void) | null = null
let disposed = false

/** Never render URLs (they may carry tokens) from a provider error. */
function safeError(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error)
  return message.replace(/https?:\/\/\S+/gi, '[URL omitted]').slice(0, 300)
}

function awaitLoginOutcome(profileKey: string): Promise<{ outcome: LoginOutcome; payload: LoginPayload }> {
  return new Promise((resolve, reject) => {
    let settled = false
    const release = () => {
      settled = true
      settlePendingLogin = null
      loginUnlisteners.forEach(unlisten => unlisten())
      loginUnlisteners = []
    }
    const finish = (outcome: LoginOutcome, payload: LoginPayload = {}) => {
      if (settled) return
      release()
      resolve({ outcome, payload })
    }
    settlePendingLogin = () => finish('cancelled')
    const register = (outcome: LoginOutcome, event: string) =>
      listen<LoginPayload>(event, e => {
        const payload = e?.payload ?? {}
        if (payload.profile_key && payload.profile_key !== profileKey) return
        finish(outcome, payload)
      }).then(unlisten => {
        if (settled) unlisten()
        else loginUnlisteners.push(unlisten)
      })
    void Promise.all([
      register('completed', TauriEvents.ACCOUNT_LOGIN_COMPLETED),
      register('failed', TauriEvents.ACCOUNT_LOGIN_FAILED),
      register('cancelled', TauriEvents.ACCOUNT_LOGIN_CANCELLED),
    ]).then(async () => {
      if (settled) return
      // #565/#576: the attempt may have ended before the listeners existed.
      const alive = await accountsApi.isAccountLoginActive(profileKey).catch(() => true)
      if (settled || alive) return
      const recorded = await accountsApi.getAccountLoginOutcome(profileKey).catch(() => null)
      if (recorded) finish(recorded.outcome, recorded.payload as LoginPayload)
      else finish('gone')
    }).catch((err: unknown) => {
      if (settled) return
      release()
      reject(err)
    })
  })
}

async function cancelActiveLogin() {
  const attempt = activeLogin.value
  if (!attempt) return
  try {
    await accountsApi.cancelAccountLogin(attempt.profileKey)
    settlePendingLogin?.()
  } catch (err) {
    toast.error(`Could not cancel the login: ${safeError(err)}`)
  }
}

async function connectService(service: OnboardingService) {
  // One login at a time (#662).
  if (isConnecting.value) return
  service.loading = true
  try {
    if (await testConnection(service)) {
      importsRestored = restoreImports()
      return
    }
    const backendName = backendServiceNameOf(service.id)
    if (backendName === 'spotify') {
      // #597: without API credentials the backend rejects the attempt mutely.
      const config = await accountsApi.getSpotifyApiConfig().catch(() => null)
      if (config && !config.configured) {
        service.error = 'Add your Spotify API credentials in Accounts first'
        return
      }
    }
    const started = await accountsApi.startAccountLogin(backendName)
    if (disposed) {
      await accountsApi.cancelAccountLogin(started.profile_key).catch(() => {})
      return
    }
    activeLogin.value = { serviceId: service.id, profileKey: started.profile_key }
    const { outcome, payload } = await awaitLoginOutcome(started.profile_key)
    if (outcome === 'completed') {
      service.connected = true
      importsRestored = restoreImports()
    } else if (outcome === 'failed') {
      service.error = safeError(payload.error || `Failed to connect to ${service.name}`)
    } else if (outcome === 'gone') {
      await testConnection(service)
    }
  } catch (err: unknown) {
    service.error = safeError(err)
  } finally {
    activeLogin.value = null
    service.loading = false
  }
}

/** Escape cancels a pending login, closes the tour, or goes back a step. */
function handleEscape(event: KeyboardEvent) {
  if (event.key !== 'Escape' || event.defaultPrevented || isSavingSetup.value) return
  if (showTourOverlay.value) skipTour()
  else if (!isVisible.value) return
  else if (activeLogin.value) void cancelActiveLogin()
  else if (currentStep.value > 0) prevStep()
  else void skipSetup()
}

onBeforeUnmount(() => {
  disposed = true
  window.removeEventListener('keydown', handleEscape)
  window.removeEventListener('resize', handleTourResize)
  const attempt = activeLogin.value
  if (attempt) void accountsApi.cancelAccountLogin(attempt.profileKey).catch(() => {})
  settlePendingLogin?.()
})

/**
 * Persists every onboarding choice, waits for the settings API to confirm and
 * ONLY THEN closes the wizard (item 44). If quality or import preferences
 * did not really save, the wizard stays open, shows what failed and lets the
 * user retry: `complete` is never emitted with unconfirmed settings, so
 * App.vue cannot mark the onboarding as done.
 */
async function completeSetup() {
  if (isSavingSetup.value) return
  isSavingSetup.value = true
  let failures: string[] = []
  try {
    failures = await persistOnboardingChoices()
  } finally {
    isSavingSetup.value = false
  }

  if (failures.length > 0) {
    setupSaveErrors.value = failures
    toast.error(`Some settings could not be saved: ${failures.join('; ')}`)
    return
  }
  setupSaveErrors.value = []

  if (takeTour.value) {
    await startTour()
  } else {
    isVisible.value = false
    emit('complete')
  }
}

/** Re-positions the spotlight when the window is resized mid-tour. */
function handleTourResize() {
  positionTourStep()
}

/** Hides the wizard and spotlights the real app elements marked with data-tour. */
async function startTour() {
  isVisible.value = false
  showTourOverlay.value = true
  tourIndex.value = 0
  await nextTick()
  positionTourStep()
  window.addEventListener('resize', handleTourResize)
}

function nextTourStep() {
  if (tourIndex.value < tourSteps.value.length - 1) {
    tourIndex.value++
    positionTourStep()
  } else {
    skipTour()
  }
}

function skipTour() {
  showTourOverlay.value = false
  window.removeEventListener('resize', handleTourResize)
  emit('complete')
}

onMounted(async () => {
  window.addEventListener('keydown', handleEscape)
  dialogEl.value?.focus()

  folderRestored = restoreDownloadPath()
  qualityRestored = restoreQuality()
  await folderRestored

  // Real free-space metric for the chosen location
  await refreshAvailableSpace()

  // Check initial account states
  try {
    const [accounts, servicesList] = await Promise.all([accountsApi.getAccounts(), accountsApi.getServices()])
    for (const service of services.value) {
      const matched = servicesList.find(s => s.name.toLowerCase() === backendServiceNameOf(service.id))
      if (matched && accounts.some(a => a.service_id === matched.id && a.is_active)) service.connected = true
    }
  } catch {
    // Non-blocking initialization
  }
  importsRestored = restoreImports()
})

defineExpose({
  testConnection,
  connectService,
  services,
  isVisible,
  currentStep,
  skipSetup,
  completeSetup,
  skipTour,
  downloadPath,
  availableSpaceLabel,
  importOptions,
  selectedQuality,
  localFolderPath,
  importUrl,
  scanStatus,
  urlImportStatus,
  chooseDifferentFolder,
  refreshAvailableSpace,
  persistOnboardingChoices,
  isSavingSetup,
  setupSaveErrors,
  showTourOverlay,
  tourIndex,
  spotlightStyle,
  tooltipStyle,
})
</script>

<style scoped>
/* Animations */
@keyframes fade-in-up {
  from {
    opacity: 0;
    transform: translateY(20px);
  }
  to {
    opacity: 1;
    transform: translateY(0);
  }
}

.animate-fade-in-up {
  animation: fade-in-up 0.5s ease-out forwards;
  opacity: 0;
}

/* Step Transitions */
.slide-enter-active,
.slide-leave-active {
  transition: all 0.3s ease;
}

.slide-enter-from {
  opacity: 0;
  transform: translateX(30px);
}

.slide-leave-to {
  opacity: 0;
  transform: translateX(-30px);
}

/* Fade Transition */
.fade-enter-active,
.fade-leave-active {
  transition: opacity 0.3s ease;
}

.fade-enter-from,
.fade-leave-to {
  opacity: 0;
}

/* Slide Down Transition */
.slide-down-enter-active,
.slide-down-leave-active {
  transition: all 0.2s ease;
}

.slide-down-enter-from,
.slide-down-leave-to {
  opacity: 0;
  transform: translateY(-10px);
}

/* Spotlight Effect */
.spotlight-effect {
  position: absolute;
  border: 3px solid var(--accent);
  border-radius: 8px;
  box-shadow: 0 0 0 9999px rgba(0, 0, 0, 0.8);
  pointer-events: none;
}
</style>
