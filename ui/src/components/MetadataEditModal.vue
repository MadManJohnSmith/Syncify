<template>
  <BaseModal
    :open="modelValue"
    title="Edit Metadata"
    subtitle="Update track details manually."
    :icon="ICONS.library.tag"
    size="lg"
    :persistent="isSaving"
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
      <div v-if="track?.id">
        <EdicionesDePista :track-id="track.id" />
      </div>
      <form @submit.prevent="saveMetadata" class="space-y-4">

        <!-- Title & Artist -->
        <div class="grid grid-cols-1 gap-4">
          <div class="form-group">
            <label class="form-label">Title</label>
            <input 
              v-model="form.title" 
              type="text" 
              required
              class="form-field"
            >
          </div>

          <div class="form-group">
            <label class="form-label">Artist</label>
            <input 
              v-model="form.artist" 
              type="text" 
              required
              class="form-field"
            >
          </div>
        </div>

        <!-- Album & Year -->
        <div class="grid grid-cols-4 gap-4">
          <div class="col-span-3 form-group">
            <label class="form-label">Album</label>
            <input 
              v-model="form.album" 
              type="text" 
              class="form-field"
            >
          </div>

          <div class="col-span-1 form-group">
            <label class="form-label">Year</label>
            <input 
              v-model="form.year" 
              type="number" 
              class="form-field"
            >
          </div>
        </div>

        <!-- Genre & ISRC -->
        <div class="grid grid-cols-2 gap-4">
          <div class="form-group">
            <label class="form-label">Genre</label>
            <input 
              v-model="form.genre" 
              type="text" 
              class="form-field"
            >
          </div>

          <div class="form-group">
            <label class="form-label">ISRC</label>
            <input 
              v-model="form.isrc" 
              type="text" 
              class="form-field font-mono"
            >
          </div>
        </div>

        <!-- BPM & Key -->
        <div class="grid grid-cols-3 gap-4">
          <div class="form-group">
            <label class="form-label">BPM</label>
            <input 
              v-model="form.bpm" 
              type="number" 
              class="form-field"
            >
          </div>

          <div class="form-group">
            <label class="form-label">Key</label>
            <input 
              v-model="form.musicalKey" 
              type="text" 
              class="form-field"
            >
          </div>

          <div class="form-group flex flex-col justify-end pb-2">
            <label class="flex items-center gap-2 cursor-pointer">
              <input v-model="form.explicit" type="checkbox" >
              <span class="text-sm font-medium text-ink">Explicit</span>
            </label>
          </div>
        </div>

      </form>
    </div>
    <template #footer>
      <button 
        @click="handleClose"
        :disabled="isSaving"
        class="btn btn--secondary"
      >
        Cancel
      </button>
      <button 
        @click="saveMetadata"
        :disabled="isSaving"
        class="btn btn--primary"
      >
        <AppIcon v-if="isSaving" :name="ICONS.status.loading" size="sm" class="animate-spin" />
        {{ isSaving ? 'Saving...' : 'Save Changes' }}
      </button>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import BaseModal from '@/components/ui/BaseModal.vue';
import AppIcon from '@/components/ui/AppIcon.vue';
import ErrorMessage from '@/components/ui/ErrorMessage.vue';
import { ICONS } from '@/design/icons';
import EdicionesDePista from './EdicionesDePista.vue'
import { ref, watch } from 'vue';
import { metadataApi } from '@/api/metadata';
import type { LibraryTrack } from '@/api/types';

// Define a more flexible track input type that works with both LibraryTrack and MetadataTrack
interface TrackInput {
  id: number;
  title: string;
  artist_name?: string | null;
  album_name?: string | null;
  release_year?: number | null;
  genre?: string | null;
  isrc?: string | null;
  bpm?: number | null;
  musical_key?: string | null;
  explicit?: boolean | null;
}

const props = defineProps<{
  modelValue: boolean;
  track: TrackInput | null | undefined;
}>();

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void;
  (e: 'saved', track: LibraryTrack): void;
}>();

// Reactive state
const isSaving = ref(false);
const error = ref<string | null>(null);

const form = ref({
  title: '',
  artist: '',
  album: '',
  year: null as number | null,
  genre: '',
  isrc: '',
  bpm: null as number | null,
  musicalKey: '',
  explicit: false,
});

// Watch for track changes to update form
watch(() => props.track, (newTrack) => {
  if (newTrack) {
    form.value = {
      title: newTrack.title || '',
      artist: newTrack.artist_name || '',
      album: newTrack.album_name || '',
      year: newTrack.release_year || null,
      genre: newTrack.genre || '',
      isrc: newTrack.isrc || '',
      bpm: newTrack.bpm || null,
      musicalKey: newTrack.musical_key || '',
      explicit: newTrack.explicit || false,
    };
  }
}, { immediate: true });

// Close handler
function handleClose() {
  if (!isSaving.value) {
    emit('update:modelValue', false);
    error.value = null;
  }
}

// Save handler
async function saveMetadata() {
  if (!props.track || isSaving.value) return;
  
  isSaving.value = true;
  error.value = null;
  
  try {
    const updatedTrack = await metadataApi.updateTrackMetadata(props.track.id, {
      title: form.value.title,
      artistName: form.value.artist,
      albumName: form.value.album,
      year: form.value.year || undefined,
      genre: form.value.genre,
      isrc: form.value.isrc,
      bpm: form.value.bpm || undefined,
      musicalKey: form.value.musicalKey,
      explicit: form.value.explicit,
    });
    
    emit('saved', updatedTrack);
    handleClose();
  } catch (err) {
    error.value = err instanceof Error ? err.message : 'Failed to save metadata';
  } finally {
    isSaving.value = false;
  }
}
</script>
