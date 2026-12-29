<template>
  <BaseModal
    :open="modelValue"
    title="Edit Metadata"
    subtitle="Update track details manually."
    :icon="ICONS.library.tag"
    size="lg"
    :persistent="isSaving || isDirty"
    @close="handleClose"
    @dismiss-attempt="handleClose"
  >
    <div class="space-y-4">
      <div aria-live="assertive" aria-atomic="true">
        <ErrorMessage
          v-if="error"
          :id="errorId"
          variant="inline"
          :title="error"
          secondary-label="Dismiss"
          @secondary="error = null"
        />
      </div>
      <div v-if="track?.id">
        <EdicionesDePista :track-id="track.id" />
      </div>
      <form id="metadata-edit-form" @submit.prevent="saveMetadata" class="space-y-4">

        <!-- Title & Artist -->
        <div class="grid grid-cols-1 gap-4">
          <div class="form-group">
            <label :for="`${formId}-title`" class="form-label">Title</label>
            <input
              :id="`${formId}-title`"
              v-model="form.title"
              type="text"
              required
              aria-required="true"
              :aria-invalid="titleField.ariaInvalid.value"
              :aria-describedby="titleField.describedBy.value"
              :class="['form-field', { 'border-error': titleField.isInvalid.value }]"
            >
          </div>

          <div class="form-group">
            <label :for="`${formId}-artist`" class="form-label">Artist</label>
            <input
              :id="`${formId}-artist`"
              v-model="form.artist"
              type="text"
              required
              aria-required="true"
              :aria-invalid="artistField.ariaInvalid.value"
              :aria-describedby="artistField.describedBy.value"
              :class="['form-field', { 'border-error': artistField.isInvalid.value }]"
            >
          </div>
        </div>

        <!-- Album & Year -->
        <div class="grid grid-cols-4 gap-4">
          <div class="col-span-3 form-group">
            <label :for="`${formId}-album`" class="form-label">Album</label>
            <input 
              :id="`${formId}-album`"
              v-model="form.album" 
              type="text" 
              class="form-field"
            >
          </div>

          <div class="col-span-1 form-group">
            <label :for="`${formId}-year`" class="form-label">Year</label>
            <input 
              :id="`${formId}-year`"
              v-model="form.year" 
              type="number" 
              class="form-field"
            >
          </div>
        </div>

        <!-- Genre & ISRC -->
        <div class="grid grid-cols-2 gap-4">
          <div class="form-group">
            <label :for="`${formId}-genre`" class="form-label">Genre</label>
            <input 
              :id="`${formId}-genre`"
              v-model="form.genre" 
              type="text" 
              class="form-field"
            >
          </div>

          <div class="form-group">
            <label :for="`${formId}-isrc`" class="form-label">ISRC</label>
            <input 
              :id="`${formId}-isrc`"
              v-model="form.isrc" 
              type="text" 
              class="form-field font-mono"
            >
          </div>
        </div>

        <!-- BPM & Key -->
        <div class="grid grid-cols-3 gap-4">
          <div class="form-group">
            <label :for="`${formId}-bpm`" class="form-label">BPM</label>
            <input 
              :id="`${formId}-bpm`"
              v-model="form.bpm" 
              type="number" 
              class="form-field"
            >
          </div>

          <div class="form-group">
            <label :for="`${formId}-key`" class="form-label">Key</label>
            <input 
              :id="`${formId}-key`"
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
      <span
        v-if="isDirty"
        data-testid="metadata-modal-unsaved-indicator"
        class="inline-flex items-center gap-2 text-xs font-medium text-warn mr-auto"
      >
        <span class="w-1.5 h-1.5 rounded-full bg-warn" aria-hidden="true"></span>
        Unsaved changes
      </span>
      <button 
        @click="handleClose"
        :disabled="isSaving"
        class="btn btn--secondary"
      >
        Cancel
      </button>
      <button 
        type="submit"
        form="metadata-edit-form"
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
import { computed, ref, watch } from 'vue';
import { metadataApi } from '@/api/metadata';
import { libraryApi } from '@/api/library';
import type { LibraryTrack } from '@/api/types';
import {
  normalizeNumber,
  normalizeText,
  useUnsavedChangesGuard,
} from '@/composables/useUnsavedChangesGuard';
import { nextFormId } from '@/utils/formId';
import { formatActionError } from '@/composables/useActionError';
import { useFieldError } from '@/composables/useFieldError';

const formId = nextFormId('metadata-edit');
const errorId = `${formId}-error`;

// Define a more flexible track input type that works with both LibraryTrack and MetadataTrack
interface TrackInput {
  id: number;
  title: string;
  /** PL-49: Metadata rows show `display_title` in `title`; this is `tracks.title`. */
  canonicalTitle?: string;
  artist_name?: string | null;
  album_name?: string | null;
  release_year?: number | null;
  // PL-03 (#58): Metadata pasa su propia forma (artist, album, year,
  // musicalKey); Library pasa la de la biblioteca. Se aceptan las dos.
  artist?: string | null;
  album?: string | null;
  year?: number | null;
  musicalKey?: string | null;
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
const invalidField = ref<'title' | 'artist' | 'both' | null>(null);

watch(error, (value) => {
  if (!value) invalidField.value = null;
});

const titleField = useFieldError({
  errorId,
  error: () => Boolean(error.value) && (invalidField.value === 'title' || invalidField.value === 'both'),
});
const artistField = useFieldError({
  errorId,
  error: () => Boolean(error.value) && (invalidField.value === 'artist' || invalidField.value === 'both'),
});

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

// What the form was filled with: only fields that differ from it are saved.
const initial = ref({ ...form.value });

const isDirty = computed(() => {
  if (!props.modelValue || !props.track) return false;
  const current = form.value;
  const base = initial.value;
  return (
    normalizeText(current.title) !== normalizeText(base.title)
    || normalizeText(current.artist) !== normalizeText(base.artist)
    || normalizeText(current.album) !== normalizeText(base.album)
    || normalizeNumber(current.year) !== normalizeNumber(base.year)
    || normalizeText(current.genre) !== normalizeText(base.genre)
    || normalizeText(current.isrc) !== normalizeText(base.isrc)
    || normalizeNumber(current.bpm) !== normalizeNumber(base.bpm)
    || normalizeText(current.musicalKey) !== normalizeText(base.musicalKey)
    || Boolean(current.explicit) !== Boolean(base.explicit)
  );
});

const { confirmDiscard } = useUnsavedChangesGuard(isDirty);

// Filled when the modal opens or the track changes, not when a background
// refresh replaces the same row and would wipe what is being typed (PL-11).
watch([() => props.modelValue, () => props.track?.id], () => {
  const track = props.track;
  if (track) {
    form.value = {
      title: track.canonicalTitle ?? track.title ?? '',
      artist: track.artist_name || track.artist || '',
      album: track.album_name || track.album || '',
      year: track.release_year || track.year || null,
      genre: track.genre || '',
      isrc: track.isrc || '',
      bpm: track.bpm || null,
      musicalKey: track.musical_key || track.musicalKey || '',
      explicit: track.explicit || false,
    };
    initial.value = { ...form.value };
  }
}, { immediate: true });

// Close handler
async function handleClose() {
  if (isSaving.value) return;
  if (isDirty.value) {
    const confirmed = await confirmDiscard();
    if (!confirmed) return;
  }
  emit('update:modelValue', false);
  error.value = null;
}

// Save handler
async function saveMetadata() {
  if (!props.track || isSaving.value) return;

  if (form.value.title.trim() === '') {
    invalidField.value = 'title';
    error.value = 'Track title is required. Enter a title before saving.';
    return;
  }
  if (form.value.artist.trim() === '') {
    invalidField.value = 'artist';
    error.value = 'Artist name is required. Enter an artist before saving.';
    return;
  }
  
  isSaving.value = true;
  error.value = null;
  
  try {
    // PL-01/02/03 (#58): solo viajan los campos que el usuario cambió (y no
    // vacíos): enviarlos siempre movía la pista de álbum, borraba la
    // tonalidad o devolvía valores que un refresco ya había actualizado.
    const t = props.track
    const next = form.value
    const base = initial.value
    const text = (value: string, prev: string) =>
      value.trim() !== '' && value.trim() !== prev.trim() ? value : undefined
    const updatedTrack = await metadataApi.updateTrackMetadata(t.id, {
      title: text(next.title, base.title),
      artistName: text(next.artist, base.artist),
      albumName: text(next.album, base.album),
      year: next.year && next.year !== base.year ? next.year : undefined,
      genre: text(next.genre, base.genre),
      isrc: text(next.isrc, base.isrc),
      bpm: next.bpm && next.bpm !== base.bpm ? next.bpm : undefined,
      musicalKey: text(next.musicalKey, base.musicalKey),
      explicit: next.explicit !== base.explicit ? next.explicit : undefined,
    });
    // PL-10: la respuesta no trae archivo ni descarga; se relee la fila canónica.
    const fresh = await libraryApi.getTrackDetail(t.id).then(d => d.track as unknown as LibraryTrack).catch(() => null);

    initial.value = { ...form.value };
    emit('saved', fresh ?? updatedTrack);
    emit('update:modelValue', false);
    error.value = null;
  } catch (err) {
    invalidField.value = 'both';
    error.value = formatActionError(err, 'Failed to save metadata');
  } finally {
    isSaving.value = false;
  }
}
</script>
