<template>
  <BaseModal
    :open="modelValue"
    title="Connect New Service"
    subtitle="Sync your library across platforms."
    :icon="ICONS.sync.hub"
    size="xl"
    :persistent="isConnecting"
    @close="handleClose"
  >
    <div class="space-y-4">
      <ErrorMessage
        v-if="error"
        variant="inline"
        :title="error"
        secondary-label="Dismiss"
        @secondary="error = null"
      />
      <div class="">
        <!-- Service Grid -->
        <div class="grid grid-cols-2 sm:grid-cols-3 gap-4">
          <!-- Spotify -->
          <button 
            @click="connectService('spotify')"
            :disabled="isConnecting"
            :class="getButtonClass('spotify')"
          >
            <div v-if="connectingService === 'spotify'" class="absolute inset-0 flex items-center justify-center bg-surface/85 rounded-xl">
              <span class="material-symbols-outlined text-[24px] animate-spin text-accent">progress_activity</span>
            </div>
            <div class="relative h-14 w-14 flex items-center justify-center rounded-full bg-provider-spotify/10 text-provider-spotify group-hover:bg-provider-spotify/20 transition-colors">
              <span class="material-symbols-outlined text-[32px]">library_music</span>
            </div>
            <span class="text-sm font-semibold text-ink group-hover:text-accent transition-colors">Spotify</span>
          </button>

          <!-- Apple Music -->
          <button 
            @click="connectService('apple_music')"
            :disabled="isConnecting"
            :class="getButtonClass('apple_music')"
          >
            <div v-if="connectingService === 'apple_music'" class="absolute inset-0 flex items-center justify-center bg-surface/85 rounded-xl">
              <span class="material-symbols-outlined text-[24px] animate-spin text-accent">progress_activity</span>
            </div>
            <div class="relative h-14 w-14 flex items-center justify-center rounded-full bg-provider-apple/10 text-provider-apple group-hover:bg-provider-apple/20 transition-colors">
              <span class="material-symbols-outlined text-[32px]">music_note</span>
            </div>
            <span class="text-sm font-semibold text-ink group-hover:text-accent transition-colors">Apple Music</span>
          </button>

          <!-- Tidal -->
          <button 
            @click="connectService('tidal')"
            :disabled="isConnecting"
            :class="getButtonClass('tidal')"
          >
            <div v-if="connectingService === 'tidal'" class="absolute inset-0 flex items-center justify-center bg-surface/85 rounded-xl">
              <span class="material-symbols-outlined text-[24px] animate-spin text-accent">progress_activity</span>
            </div>
            <div class="absolute top-3 left-3 rounded bg-accent-soft px-2 py-0.5 text-[10px] font-bold uppercase tracking-wider text-accent border border-accent/20">Hi-Fi</div>
            <div class="relative h-14 w-14 flex items-center justify-center rounded-full bg-provider-tidal/10 text-provider-tidal group-hover:bg-provider-tidal/20 group-hover:ring-2 ring-accent transition-all">
              <span class="font-extrabold text-2xl tracking-tighter italic">T</span>
            </div>
            <span class="text-sm font-semibold text-ink group-hover:text-accent transition-colors">Tidal</span>
          </button>

          <!-- Qobuz -->
          <button 
            @click="connectService('qobuz')"
            :disabled="isConnecting"
            :class="getButtonClass('qobuz')"
          >
            <div v-if="connectingService === 'qobuz'" class="absolute inset-0 flex items-center justify-center bg-surface/85 rounded-xl">
              <span class="material-symbols-outlined text-[24px] animate-spin text-accent">progress_activity</span>
            </div>
            <div class="relative h-14 w-14 flex items-center justify-center rounded-full bg-provider-qobuz/10 text-provider-qobuz group-hover:bg-provider-qobuz/20 transition-colors">
              <span class="material-symbols-outlined text-[32px]">album</span>
            </div>
            <span class="text-sm font-semibold text-ink group-hover:text-accent transition-colors">Qobuz</span>
          </button>

          <!-- Deezer -->
          <button 
            @click="connectService('deezer')"
            :disabled="isConnecting"
            :class="getButtonClass('deezer')"
          >
            <div v-if="connectingService === 'deezer'" class="absolute inset-0 flex items-center justify-center bg-surface/85 rounded-xl">
              <span class="material-symbols-outlined text-[24px] animate-spin text-accent">progress_activity</span>
            </div>
            <div class="relative h-14 w-14 flex items-center justify-center rounded-full bg-provider-deezer/10 text-provider-deezer group-hover:bg-provider-deezer/20 transition-colors">
              <span class="material-symbols-outlined text-[32px]">graphic_eq</span>
            </div>
            <span class="text-sm font-semibold text-ink group-hover:text-accent transition-colors">Deezer</span>
          </button>

          <!-- SoundCloud -->
          <button 
            @click="connectService('soundcloud')"
            :disabled="isConnecting"
            :class="getButtonClass('soundcloud')"
          >
            <div v-if="connectingService === 'soundcloud'" class="absolute inset-0 flex items-center justify-center bg-surface/85 rounded-xl">
              <span class="material-symbols-outlined text-[24px] animate-spin text-accent">progress_activity</span>
            </div>
            <div class="relative h-14 w-14 flex items-center justify-center rounded-full bg-provider-soundcloud/10 text-provider-soundcloud group-hover:bg-provider-soundcloud/20 transition-colors">
              <span class="material-symbols-outlined text-[32px]">cloud</span>
            </div>
            <span class="text-sm font-semibold text-ink group-hover:text-accent transition-colors">SoundCloud</span>
          </button>
        </div>
      </div>
    </div>
    <template #footer>
      <button type="button" :disabled="isConnecting" class="btn btn--secondary" @click="handleClose">Cancel</button>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import BaseModal from '@/components/ui/BaseModal.vue';
import ErrorMessage from '@/components/ui/ErrorMessage.vue';
import { ICONS } from '@/design/icons';
import { ref, watch } from 'vue';
import { startAuthAndSave } from '@/api/accounts';

const props = defineProps<{
  modelValue: boolean
}>();

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
  (e: 'connected', service: string, displayName: string): void
}>();

// Reactive state
const isConnecting = ref(false);
const connectingService = ref<string | null>(null);
const error = ref<string | null>(null);

// Clear stale errors each time the modal is (re)opened so the UI starts clean.
watch(
  () => props.modelValue,
  (isOpen) => {
    if (isOpen) {
      error.value = null;
    }
  }
);

// Button class helper
const baseButtonClass = 'choice-card group relative flex flex-col items-center justify-center gap-4 p-6 text-center';

function getButtonClass(service: string): string {
  if (isConnecting.value && connectingService.value !== service) {
    return baseButtonClass + ' opacity-50 cursor-not-allowed';
  }
  return baseButtonClass + ' disabled:opacity-50 disabled:cursor-not-allowed';
}

// Close handler
function handleClose() {
  if (!isConnecting.value) {
    emit('update:modelValue', false);
  }
}

// Connect to a service
async function connectService(serviceName: string) {
  if (isConnecting.value) return;

  isConnecting.value = true;
  connectingService.value = serviceName;
  error.value = null;

  try {
    const result = await startAuthAndSave(serviceName);

    if (result.success) {
      const rawName = result.data?.display_name;
      const displayName =
        typeof rawName === 'string' && rawName.trim() !== '' ? rawName : serviceName;
      emit('connected', serviceName, displayName);
      emit('update:modelValue', false);
    } else {
      error.value = result.error || `Failed to connect to ${serviceName}`;
    }
  } catch (err) {
    error.value =
      err instanceof Error && err.message.trim() !== ''
        ? err.message
        : `Failed to connect to ${serviceName}`;
  } finally {
    isConnecting.value = false;
    connectingService.value = null;
  }
}
</script>
