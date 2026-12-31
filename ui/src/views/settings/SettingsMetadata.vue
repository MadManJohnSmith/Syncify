<template>
  <div class="space-y-8 animate-in fade-in duration-300">
    <section class="space-y-4">
      <div class="flex items-center justify-between pb-2 border-b border-line">
        <h3 class="text-lg font-semibold text-ink">
          Metadata Sources
        </h3>
        <span class="text-xs text-ink-2">Library enrichment</span>
      </div>
      <div class="p-3 bg-surface border border-line rounded-xl text-xs text-ink-2">
        <p>Canonical metadata sources for enriching your library. Direct streaming downloads get their metadata from the provider (Tidal/Qobuz); these settings govern cataloging and later enrichment.</p>
      </div>
      <BaseToggle
        title="Enable MusicBrainz lookups"
        subtitle="Use ISRC to fetch canonical metadata during library enrichment"
        tooltip="Queries the open MusicBrainz database for ISRC, year, and canonical tags. Runs in the background during library enrichment."
        :checked="metadataSettings.settings.enable_musicbrainz"
        @click="metadataSettings.settings.enable_musicbrainz = !metadataSettings.settings.enable_musicbrainz; metadataSettings.saveSettings()"
      />
      <BaseToggle
        title="Enable Last.fm tags"
        subtitle="Genre and mood tag enrichment only (requires Last.fm API key)"
        tooltip="Queries Last.fm to fill in secondary genres and moods in your library. Does not control playback scrobbling."
        :checked="metadataSettings.settings.enable_lastfm"
        @click="metadataSettings.settings.enable_lastfm = !metadataSettings.settings.enable_lastfm; metadataSettings.saveSettings()"
      />
      <p class="text-xs text-ink-2" data-testid="metadata-scrobbling-helper">
        This toggle controls Last.fm genre and mood tag enrichment only. For playback scrobbling, open
        <button
          type="button"
          class="text-xs font-medium text-accent-ink hover:underline cursor-pointer"
          data-testid="metadata-scrobbling-link"
          @click="openScrobblingSettings"
        >
          Settings → Scrobbling
        </button>.
      </p>
    </section>

    <!-- Offline MusicBrainz Catalog -->
    <section class="space-y-4" data-testid="offline-mb-catalog">
      <div class="flex items-center justify-between pb-2 border-b border-line">
        <h3 class="text-lg font-semibold text-ink">
          Offline MusicBrainz Catalog
        </h3>
        <span class="text-xs text-ink-2">Local archive</span>
      </div>

      <div class="p-4 bg-surface border border-line rounded-xl space-y-4">
        <p class="text-xs text-ink-2">
          Import a local MusicBrainz catalog archive (.tar, .tar.bz2, or .tar.xz) to speed up offline metadata enrichment without waiting on public API rate limits.
        </p>

        <div class="flex flex-wrap items-center gap-3">
          <button
            type="button"
            @click="chooseMbDumpArchive"
            :disabled="mbDumpImporting || mbDumpBrowsing"
            data-testid="mb-catalog-choose-archive"
            class="min-h-8 px-4 py-2 bg-elevated border border-line-control hover:bg-shell text-ink rounded-lg text-xs font-medium transition-colors disabled:opacity-50 disabled:cursor-not-allowed flex items-center gap-2 shrink-0 cursor-pointer"
          >
            <span class="material-symbols-outlined text-[16px]" aria-hidden="true">folder_open</span>
            <span>{{ mbDumpBrowsing ? 'Selecting…' : 'Choose archive…' }}</span>
          </button>

          <span
            v-if="mbDumpPath"
            data-testid="mb-catalog-selected-file"
            :title="mbDumpPath"
            class="text-xs text-ink font-mono truncate max-w-md"
          >
            {{ mbDumpFileName }}
          </span>
          <span v-else class="text-xs text-ink-2">
            No archive selected
          </span>

          <button
            type="button"
            @click="startMbDumpImport"
            :disabled="mbDumpImporting || !mbDumpPath"
            data-testid="mb-catalog-import"
            class="btn btn--compact btn--primary ml-auto"
          >
            <span :class="['material-symbols-outlined text-[16px]', mbDumpImporting && 'animate-spin']" aria-hidden="true">
              {{ mbDumpImporting ? 'progress_activity' : 'upload_file' }}
            </span>
            <span>{{ mbDumpImporting ? 'Importing…' : 'Import catalog' }}</span>
          </button>
        </div>

        <!-- Live import progress -->
        <div
          v-if="mbDumpImporting || mbDumpProgress"
          data-testid="mb-catalog-progress"
          class="p-3 bg-shell border border-line rounded-lg space-y-2"
        >
          <div class="flex items-center justify-between gap-2 text-xs text-ink">
            <span class="font-medium">{{ mbDumpProgressSummary }}</span>
            <span v-if="mbDumpProgressPercent !== null" class="text-accent-ink font-semibold tabular-nums">
              {{ mbDumpProgressPercent }}%
            </span>
          </div>
          <ProgressBar
            v-if="mbDumpProgressPercent !== null"
            :value="mbDumpProgressPercent"
            label="Offline MusicBrainz catalog import progress"
          />
        </div>

        <!-- Completion message -->
        <div
          v-if="mbDumpSuccessMessage"
          data-testid="mb-catalog-success"
          class="p-3 bg-ok/10 border border-ok/30 rounded-lg text-xs text-ink flex items-center gap-2"
        >
          <span class="material-symbols-outlined text-[18px] text-ok shrink-0" aria-hidden="true">check_circle</span>
          <span>{{ mbDumpSuccessMessage }}</span>
        </div>

        <!-- Error message -->
        <div
          v-if="mbDumpErrorMessage"
          data-testid="mb-catalog-error"
          class="p-3 bg-error/10 border border-error/30 rounded-lg text-xs text-ink flex items-center gap-2"
        >
          <span class="material-symbols-outlined text-[18px] text-error shrink-0" aria-hidden="true">error</span>
          <span class="break-words select-text">{{ mbDumpErrorMessage }}</span>
        </div>

        <!-- Plain-language summary of last import -->
        <div
          v-if="mbDumpState"
          data-testid="mb-catalog-summary"
          class="p-3 bg-shell border border-line rounded-lg space-y-2 text-xs"
        >
          <div class="flex flex-wrap items-center justify-between gap-2">
            <span class="font-medium text-ink">
              Catalog status:
              <strong
                data-testid="mb-catalog-status"
                :class="mbDumpState.status === 'completed' ? 'text-ok' : mbDumpState.status === 'failed' ? 'text-error' : 'text-accent-ink'"
              >
                {{ mbDumpStatusLabel }}
              </strong>
            </span>
            <span v-if="mbDumpLastImportTime" data-testid="mb-catalog-last-import" class="text-ink-2">
              Last imported {{ mbDumpLastImportTime }}
            </span>
          </div>
          <p data-testid="mb-catalog-counts" class="text-ink-2 tabular-nums">
            {{ mbDumpState.recording_rows.toLocaleString() }} recordings · {{ mbDumpState.artist_credit_name_rows.toLocaleString() }} artist credits · {{ mbDumpState.isrc_rows.toLocaleString() }} ISRCs
          </p>
          <p v-if="mbDumpState.error" class="text-error break-words select-text">
            {{ mbDumpState.error }}
          </p>
        </div>
      </div>
    </section>

    <!-- Cat B: Tagging Behavior -->
    <section class="space-y-4">
      <h3 class="text-lg font-semibold text-ink pb-2 border-b border-line">Tagging Behavior</h3>
      <BaseToggle
        title="Overwrite existing tags on re-import"
        subtitle="Overwrite local tags when tracks are re-imported"
        tooltip="When re-importing a track that already existed, replaces the existing tags with the most recent values."
        :checked="metadataSettings.settings.overwrite_on_reimport"
        @click="metadataSettings.settings.overwrite_on_reimport = !metadataSettings.settings.overwrite_on_reimport; metadataSettings.saveSettings()"
      />
      <BaseToggle
        title="Preserve custom tags"
        subtitle="Keep user-edited tags when refreshing metadata"
        tooltip="Keeps manual user edits (titles, custom genres) when refreshing metadata."
        :checked="metadataSettings.settings.preserve_custom_tags"
        @click="metadataSettings.settings.preserve_custom_tags = !metadataSettings.settings.preserve_custom_tags; metadataSettings.saveSettings()"
      />

      <BaseToggle
        title="Write enriched tags to downloaded files"
        subtitle="After enrichment, update genre, label, MusicBrainz ID, ReplayGain and similar tags in files Syncify downloaded"
        tooltip="The audio is never touched: Syncify writes the tags to a temporary copy, verifies them and only then replaces the file. Supported for FLAC and M4A."
        :checked="metadataSettings.settings.write_enriched_tags_to_downloads"
        @click="metadataSettings.settings.write_enriched_tags_to_downloads = !metadataSettings.settings.write_enriched_tags_to_downloads; metadataSettings.saveSettings()"
      />
      <BaseToggle
        title="Also write enriched tags to external files"
        subtitle="Files imported from your own library folders (off by default)"
        tooltip="Applies the same safe write to files Syncify did not download. Leave it off if another tool manages those tags."
        :checked="metadataSettings.settings.write_enriched_tags_to_external"
        @click="metadataSettings.settings.write_enriched_tags_to_external = !metadataSettings.settings.write_enriched_tags_to_external; metadataSettings.saveSettings()"
      />

      <div class="max-w-md">
        <div class="flex items-center gap-2 mb-2">
          <label :for="separatorSelectId" class="block text-sm font-medium text-ink">Multi-value separator</label>
          <span
            class="relative group/sep-tip inline-flex items-center"
          >
            <span class="inline-flex items-center justify-center w-4 h-4 rounded-full bg-elevated text-ink-2 text-[10px] font-bold cursor-help">?</span>
            <span id="multi-value-separator-tip" role="tooltip" class="absolute left-1/2 -translate-x-1/2 bottom-full mb-2 hidden group-hover/sep-tip:block z-40 w-56 p-2 text-xs font-normal text-ink bg-surface border border-line rounded-lg shadow-xl pointer-events-none">
              Separates the values of a field that holds several (genres, labels, composers and other credits) in M4A and MP3 files. FLAC stores each value as its own field.
            </span>
          </span>
        </div>
        <select
          :id="separatorSelectId"
          aria-describedby="multi-value-separator-tip"
          v-model="metadataSettings.settings.multi_value_separator"
          @change="metadataSettings.saveSettings()"
          class="w-full px-3 py-2 bg-surface border border-line rounded-lg text-ink text-sm focus-visible:focus-ring focus:border-accent"
        >
          <option value=";">Semicolon (;)</option>
          <option value="/">Forward slash (/)</option>
          <option value=";;">Double semicolon (;;)</option>
          <option value="|">Pipe (|)</option>
        </select>
      </div>
    </section>

    <!-- Cat B: Symfonium-Specific Tags -->
    <section class="space-y-4">
      <div class="flex items-center justify-between pb-2 border-b border-line">
        <h3 class="text-lg font-semibold text-ink">Symfonium-Specific Tags</h3>
        <span class="px-2 py-0.5 text-[10px] font-bold rounded-full bg-ok/10 text-ok border border-ok/20">
          Vorbis FLAC Standard
        </span>
      </div>
      <p class="text-xs text-ink-2">Standard tags for compatibility with players such as Symfonium. The FLAC engine includes them automatically when available.</p>
      <BaseToggle
        title="Write RELEASETYPE tag"
        subtitle="Album / Single / EP / Compilation / Live"
        tooltip="Classifies the release type (Album, Single, EP, Compilation, Live) for type-based sorting in mobile players."
        :checked="metadataSettings.settings.write_releasetype"
        @click="metadataSettings.settings.write_releasetype = !metadataSettings.settings.write_releasetype; metadataSettings.saveSettings()"
      />
      <BaseToggle
        title="Write LABEL tag"
        subtitle="Record label and organization"
        tooltip="Writes the record label or publisher into the LABEL and RECORDLABEL tags."
        :checked="metadataSettings.settings.write_label"
        @click="metadataSettings.settings.write_label = !metadataSettings.settings.write_label; metadataSettings.saveSettings()"
      />
      <BaseToggle
        title="Write WORK and COMPOSER tags"
        subtitle="For classical music organization"
        tooltip="Writes the WORK and COMPOSER tags for organizing movements and classical works."
        :checked="metadataSettings.settings.write_work_composer"
        @click="metadataSettings.settings.write_work_composer = !metadataSettings.settings.write_work_composer; metadataSettings.saveSettings()"
      />
      <BaseToggle
        title="Write MusicBrainz IDs"
        subtitle="MUSICBRAINZ_TRACKID, MUSICBRAINZ_RELEASEID, etc."
        tooltip="Embeds canonical MusicBrainz UUIDs (Recording, Release, Artist) to link the track with mathematical precision."
        :checked="metadataSettings.settings.write_musicbrainz_ids"
        @click="metadataSettings.settings.write_musicbrainz_ids = !metadataSettings.settings.write_musicbrainz_ids; metadataSettings.saveSettings()"
      />
    </section>

    <!-- Cat B: Custom App Tags -->
    <section class="space-y-4">
      <div class="flex items-center justify-between pb-2 border-b border-line">
        <h3 class="text-lg font-semibold text-ink">Custom App Tags</h3>
        <span class="px-2 py-0.5 text-[10px] font-bold rounded-full bg-accent-soft text-accent-ink border border-accent/20">
          Internal Audit
        </span>
      </div>
      <p class="text-xs text-ink-2">Syncify's extended cataloging tags. Applied during export and library maintenance operations.</p>
      <BaseToggle
        title="Write DOWNLOAD_SOURCE tag"
        subtitle="Which service the file was downloaded from (e.g. tidal, qobuz)"
        tooltip="Stores the original download service identifier in the Vorbis metadata."
        :checked="metadataSettings.settings.write_download_source"
        @click="metadataSettings.settings.write_download_source = !metadataSettings.settings.write_download_source; metadataSettings.saveSettings()"
      />
      <BaseToggle
        title="Write DOWNLOAD_DATE tag"
        subtitle="Timestamp of when the track was downloaded"
        tooltip="Records the exact download date and time in standard ISO format."
        :checked="metadataSettings.settings.write_download_date"
        @click="metadataSettings.settings.write_download_date = !metadataSettings.settings.write_download_date; metadataSettings.saveSettings()"
      />
      <BaseToggle
        title="Write ONLY_AVAILABLE_ON tag"
        subtitle="Mark tracks exclusive to one service"
        tooltip="Identifies exclusive tracks that exist on only one streaming provider."
        :checked="metadataSettings.settings.write_only_available_on"
        @click="metadataSettings.settings.write_only_available_on = !metadataSettings.settings.write_only_available_on; metadataSettings.saveSettings()"
      />
      <BaseToggle
        title="Write NOT_AVAILABLE_STREAMING tag"
        subtitle="Mark tracks that are not available in streaming"
        tooltip="Marks tracks that have been delisted or are not available for streaming."
        :checked="metadataSettings.settings.write_not_available_streaming"
        @click="metadataSettings.settings.write_not_available_streaming = !metadataSettings.settings.write_not_available_streaming; metadataSettings.saveSettings()"
      />
      <BaseToggle
        title="Write METADATA_QUALITY_SCORE tag"
        subtitle="0-100 completeness score"
        tooltip="Writes the calculated metadata quality score (0-100) inside the physical file."
        :checked="metadataSettings.settings.write_quality_score"
        @click="metadataSettings.settings.write_quality_score = !metadataSettings.settings.write_quality_score; metadataSettings.saveSettings()"
      />
      <BaseToggle
        title="Write LYRICS_TYPE and LYRICS_SOURCE tags"
        subtitle="Record lyrics provider and sync format"
        tooltip="Writes whether the lyrics are synced or unsynced, and the provider that supplied them."
        :checked="metadataSettings.settings.write_lyrics_tags"
        @click="metadataSettings.settings.write_lyrics_tags = !metadataSettings.settings.write_lyrics_tags; metadataSettings.saveSettings()"
      />
    </section>

    <!-- Metadata Quality Scoring (SC-01, SC-02, SC-03, SC-04) -->
    <section class="space-y-4">
      <div class="flex items-center justify-between pb-2 border-b border-line">
        <div>
          <h3 class="text-lg font-semibold text-ink flex items-center gap-2">
            <span>Metadata Quality Scoring</span>
            <span class="px-2 py-0.5 text-[10px] font-bold rounded-full bg-accent-soft text-accent-ink border border-accent/20">
              Same score for local and streaming
            </span>
          </h3>
          <p class="text-xs text-ink-2 mt-0.5">Weights used to score metadata completeness (0-100%). Applies the same formula to downloads and to the local library.</p>
        </div>
      </div>

      <div v-if="metadataSettings.isLoading.value" class="flex items-center gap-2 text-ink-2 py-4">
        <span class="material-symbols-outlined animate-spin text-[18px]">progress_activity</span>
        <span class="text-sm">Loading scoring settings...</span>
      </div>
      <div v-else class="space-y-4">
        <div class="text-xs text-ink-2 pb-1">
          <span>Adjust the relative importance of each field (0 to 10).</span>
        </div>

        <SliderInput
          label="Album Weight"
          v-model="metadataSettings.settings.weight_album"
          @update:modelValue="metadataSettings.saveDebounced()"
          unit="of 10"
          subtitle="Weight for album presence"
          tooltip="Weight of the Album field. Higher weight penalizes songs with no album assigned."
        />
        <SliderInput
          label="ISRC Weight"
          v-model="metadataSettings.settings.weight_isrc"
          @update:modelValue="metadataSettings.saveDebounced()"
          unit="of 10"
          subtitle="Weight for ISRC identifier code"
          tooltip="Weight of the international ISRC code. Essential for unambiguous canonical identification."
        />
        <SliderInput
          label="MusicBrainz ID Weight"
          v-model="metadataSettings.settings.weight_mb_id"
          @update:modelValue="metadataSettings.saveDebounced()"
          unit="of 10"
          subtitle="Weight for MusicBrainz recording ID"
          tooltip="Weight of the MusicBrainz match. Key for audited, canonical metadata."
        />
        <SliderInput
          label="Cover Art Weight"
          v-model="metadataSettings.settings.weight_cover"
          @update:modelValue="metadataSettings.saveDebounced()"
          unit="of 10"
          subtitle="Weight for cover art availability"
          tooltip="Weight of high-quality cover art availability."
        />
        <SliderInput
          label="Release Year Weight"
          v-model="metadataSettings.settings.weight_year"
          @update:modelValue="metadataSettings.saveDebounced()"
          unit="of 10"
          subtitle="Weight for release year"
          tooltip="Weight of the original release year of the album or track."
        />
        <SliderInput
          label="Genre Weight"
          v-model="metadataSettings.settings.weight_genre"
          @update:modelValue="metadataSettings.saveDebounced()"
          unit="of 10"
          subtitle="Weight for genre metadata"
          tooltip="Weight of the tagged music genre."
        />

        <!-- Live Score Simulation Card (SC-02, SC-03) -->
        <div class="p-3 bg-surface border border-line rounded-xl flex items-center justify-between text-xs">
          <div>
            <span class="font-medium text-ink block">Sample track simulation (Title + Artist + Album + Year + Cover + Genre)</span>
            <span class="text-ink-2 text-[11px]">Resulting score: <strong>{{ simulatedScore }}%</strong> · Applies the same way to the local library and streaming</span>
          </div>
          <div class="text-base font-bold text-accent-ink px-3 py-1 bg-accent-soft rounded-lg">
            {{ simulatedScore }}%
          </div>
        </div>
      </div>
    </section>

    <!-- S144: Incremental Library Enrichment Section -->
    <section class="space-y-4 pt-4 border-t border-line">
      <div class="flex items-center justify-between">
        <div>
          <h3 class="text-lg font-semibold text-ink flex items-center gap-2">
            <span class="material-symbols-outlined text-accent-ink text-[22px]">auto_fix_high</span>
            Enrich Existing Library
          </h3>
          <p class="text-xs text-ink-2 mt-0.5">
            Process existing tracks to resolve missing metadata without renames, data degradation, or audio downloads.
          </p>
        </div>
        <button
          v-if="enrichment.isRunning.value"
          type="button"
          @click="enrichment.cancelEnrichment"
          class="btn btn--compact btn--danger"
        >
          <span class="material-symbols-outlined text-[16px]">cancel</span>
          Cancel Job
        </button>
      </div>

      <!-- Mode Selector -->
      <div class="flex items-center gap-2 p-1 bg-surface rounded-xl max-w-lg border border-line">
        <button
          type="button"
          @click="changeEnrichmentMode('incomplete_only')"
          :class="[
            'flex-1 min-h-8 py-1 px-3 rounded-lg text-xs font-medium transition-all text-center',
            enrichment.selectedMode.value === 'incomplete_only'
              ? 'bg-accent text-on-accent shadow-sm'
              : 'text-ink-2 hover:text-ink'
          ]"
        >
          Only Incomplete
        </button>
        <button
          type="button"
          @click="changeEnrichmentMode('revalidate_all')"
          :class="[
            'flex-1 min-h-8 py-1 px-3 rounded-lg text-xs font-medium transition-all text-center',
            enrichment.selectedMode.value === 'revalidate_all'
              ? 'bg-accent text-on-accent shadow-sm'
              : 'text-ink-2 hover:text-ink'
          ]"
        >
          Revalidate All
        </button>
        <button
          type="button"
          disabled
          aria-describedby="enrichment-selection-hint"
          data-testid="enrichment-mode-selection"
          class="flex-1 min-h-8 py-1 px-3 rounded-lg text-xs font-medium text-center text-ink-3 cursor-not-allowed"
        >
          Current Selection
        </button>
      </div>
      <p id="enrichment-selection-hint" class="text-[11px] text-ink-2">
        Settings has no track selection. To enrich specific tracks, select them in Library and use "Enrich Metadata".
      </p>
      <p
        v-if="enrichment.errorMessage.value"
        data-testid="enrichment-error"
        class="p-3 rounded-lg border border-error/30 bg-error/10 text-xs text-ink break-words select-text"
      >
        {{ enrichment.errorMessage.value }}
      </p>

      <!-- Preview Breakdown Card -->
      <div class="grid grid-cols-2 sm:grid-cols-4 gap-3">
        <div class="p-3.5 rounded-xl bg-surface border border-line">
          <span class="text-[11px] font-medium text-ink-2 block">Eligible Tracks</span>
          <span class="text-xl font-bold text-accent-ink mt-1 block">
            {{ enrichment.preview.value?.totalEligible ?? '—' }}
          </span>
        </div>
        <div class="p-3.5 rounded-xl bg-surface border border-line">
          <span class="text-[11px] font-medium text-ink-2 block">Complete (Skipped)</span>
          <span class="text-xl font-bold text-ok mt-1 block">
            {{ enrichment.preview.value?.totalComplete ?? '—' }}
          </span>
        </div>
        <div class="p-3.5 rounded-xl bg-surface border border-line">
          <span class="text-[11px] font-medium text-ink-2 block">Precedence Protected</span>
          <span class="text-xl font-bold text-warn mt-1 block">
            {{ enrichment.preview.value?.totalSkippedPrecedence ?? '—' }}
          </span>
        </div>
        <div class="p-3.5 rounded-xl bg-surface border border-line">
          <span class="text-[11px] font-medium text-ink-2 block">Available Sources</span>
          <span class="text-xs font-medium text-ink mt-1 block truncate" data-testid="enrichment-sources">
            {{ enrichment.preview.value?.availableSources?.join(', ') || '—' }}
          </span>
        </div>
      </div>

      <!-- Progress Section (when running) -->
      <div v-if="enrichment.isRunning.value" class="p-4 rounded-xl bg-accent-soft border border-accent/20 space-y-3">
        <div class="flex items-center justify-between text-xs font-medium text-ink">
          <div class="flex items-center gap-2">
            <span class="material-symbols-outlined animate-spin text-accent-ink text-[18px]">progress_activity</span>
            <span>Phase: <strong class="text-accent-ink">{{ enrichment.jobSummary.value?.currentPhase || 'Resolving' }}</strong></span>
          </div>
          <span class="text-accent-ink font-bold">{{ enrichment.progressPercent.value }}%</span>
        </div>
        
        <!-- Progress Bar -->
        <ProgressBar :value="enrichment.progressPercent.value" label="Metadata enrichment progress" />

        <div class="flex items-center justify-between text-[11px] text-ink-2">
          <span class="truncate max-w-[280px]">
            {{ enrichment.jobSummary.value?.currentTrack || 'Processing tracks...' }}
          </span>
          <span>
            {{ enrichment.jobSummary.value?.processedTracks ?? 0 }} / {{ enrichment.jobSummary.value?.totalTracks ?? 0 }}
          </span>
        </div>
      </div>

      <!-- Start Button & Final Summary Card -->
      <div class="flex items-center justify-between pt-2">
        <button
          type="button"
          @click="enrichment.startEnrichment()"
          :disabled="enrichment.isRunning.value || enrichment.isPreviewLoading.value"
          class="btn btn--compact btn--primary"
        >
          <span :class="['material-symbols-outlined text-[16px]', enrichment.isRunning.value && 'animate-spin']">
            {{ enrichment.isRunning.value ? 'progress_activity' : 'play_arrow' }}
          </span>
          {{ enrichment.isRunning.value ? 'Enriching...' : 'Start Incremental Enrichment' }}
        </button>

        <span v-if="enrichment.jobSummary.value?.status === 'completed'" class="text-xs text-ok font-medium flex items-center gap-1">
          <span class="material-symbols-outlined text-[16px]">check_circle</span>
          Enriched {{ enrichment.jobSummary.value.modifiedTracks }} tracks ({{ enrichment.jobSummary.value.skippedCompleteTracks }} skipped)
        </span>
      </div>

      <!-- Detailed Report Breakdown Modal / Expandable -->
      <div 
        v-if="enrichment.jobSummary.value && enrichment.jobSummary.value.items.length > 0 && !enrichment.isRunning.value" 
        class="p-4 rounded-xl bg-surface border border-line space-y-3"
      >
        <div class="flex items-center justify-between">
          <h4 class="text-xs font-semibold text-ink flex items-center gap-2">
            <span class="material-symbols-outlined text-[16px] text-accent-ink">analytics</span>
            Last Execution Summary (Job {{ enrichment.jobSummary.value.jobId.slice(0, 8) }})
          </h4>
          <span class="text-[11px] text-ink-2">
            Status: <strong
              data-testid="enrichment-status"
              class="uppercase"
              :class="enrichment.jobSummary.value.status === 'completed' ? 'text-ok' : enrichment.jobSummary.value.status === 'failed' ? 'text-error' : 'text-warn'"
            >{{ enrichment.jobSummary.value.status }}</strong>
          </span>
        </div>

        <div class="max-h-48 overflow-y-auto space-y-2 pr-1 divide-y divide-line">
          <div 
            v-for="item in enrichment.jobSummary.value.items.slice(0, 20)" 
            :key="item.trackId"
            class="pt-2 flex items-center justify-between gap-2 text-xs"
            data-testid="enrichment-item"
          >
            <div class="flex items-center gap-2 min-w-0 flex-1">
              <StatusIndicator
                :tone="enrichmentStatusTone(item.status)"
                :label="enrichmentStatusLabel(item.status)"
                size="xs"
                class="shrink-0"
                data-testid="enrichment-item-status"
              />
              <span class="truncate text-ink">{{ item.artistName }} - {{ item.trackTitle }}</span>
            </div>
            <div v-if="item.modifiedFields.length > 0" class="flex items-center gap-2 text-[11px] shrink-0">
              <span class="px-2 py-0.5 bg-ok/10 text-ok rounded text-[10px]">
                +{{ item.modifiedFields.join(', ') }}
              </span>
            </div>
          </div>
        </div>
      </div>
    </section>

    <!-- S173: Local BPM & TEMPO Analysis -->
    <section class="space-y-4 pt-4 border-t border-line">
      <div class="flex items-center justify-between">
        <div>
          <h3 class="text-lg font-semibold text-ink flex items-center gap-2">
            <span>Local BPM & TEMPO Analysis</span>
            <span class="px-2 py-0.5 text-[10px] font-bold rounded-full bg-ok/10 text-ok border border-ok/20">Symfonium Parity</span>
          </h3>
          <p class="text-xs text-ink-2">Accurately extract BPM and harmonic tempo from local audio without redownloading or altering audio payload.</p>
        </div>
      </div>

      <div class="p-4 bg-surface border border-line rounded-xl space-y-4">
        <AnalyzeBpmOnDownloadToggle />
        <div class="grid grid-cols-1 md:grid-cols-2 gap-4">
          <BaseToggle 
            title="Only analyze missing BPM" 
            subtitle="Skip tracks that already have verified BPM" 
            :checked="tempo.onlyMissing.value"
            @click="toggleTempoScope(tempo.onlyMissing, tempo.forceReanalyze)"
          />
          <BaseToggle 
            title="Force re-analyze existing" 
            subtitle="Override existing non-manual BPM values" 
            :checked="tempo.forceReanalyze.value"
            @click="toggleTempoScope(tempo.forceReanalyze, tempo.onlyMissing)"
          />
        </div>

        <p class="text-xs text-ink-2">The two switches and the threshold below apply to the next analysis run; they are not saved.</p>

        <SliderInput 
          label="Confidence Threshold (%)" 
          v-model="tempo.confidenceThreshold.value" 
          :min="10"
          :max="90"
          unit="%"
          subtitle="Reject ambiguous rhythm or noise below this confidence (recommended: 40%)" 
        />

        <!-- Progress Box -->
        <div v-if="tempo.isAnalyzing.value && tempo.currentProgress.value" class="space-y-2 p-3 bg-shell rounded-lg border border-line">
          <div class="flex justify-between text-xs text-ink">
            <span class="font-medium truncate max-w-xs">Analyzing: {{ tempo.currentProgress.value.track_title }}</span>
            <span>{{ tempo.currentProgress.value.current_index }} / {{ tempo.currentProgress.value.total }}</span>
          </div>
          <ProgressBar
            :value="(tempo.currentProgress.value.current_index / tempo.currentProgress.value.total) * 100"
            tone="ok"
            label="Tempo analysis progress"
          />
        </div>

        <!-- Summary Banner -->
        <div v-if="tempo.lastSummary.value" class="p-3 bg-ok/10 border border-ok/30 rounded-lg text-xs text-ink flex items-center justify-between">
          <div class="flex items-center gap-2">
            <span class="material-symbols-outlined text-[18px] text-ok">check_circle</span>
            <span>Analysis complete: <strong>{{ tempo.lastSummary.value.analyzed }}</strong> tagged, <strong>{{ tempo.lastSummary.value.low_confidence }}</strong> low confidence, <strong>{{ tempo.lastSummary.value.skipped }}</strong> skipped.</span>
          </div>
        </div>

        <!-- Error Banner -->
        <div v-if="tempo.errorMessage.value" class="p-3 bg-error/10 border border-error/30 rounded-lg text-xs text-ink flex items-center justify-between">
          <div class="flex items-center gap-2">
            <span class="material-symbols-outlined text-[18px] text-error">error</span>
            <span class="select-text">{{ tempo.errorMessage.value }}</span>
          </div>
        </div>

        <!-- Actions -->
        <div class="flex items-center justify-end gap-3 pt-2">
          <button
            v-if="tempo.isAnalyzing.value"
            type="button"
            @click="tempo.cancel()"
            class="btn btn--compact btn--danger"
          >
            <span class="material-symbols-outlined text-[16px]">cancel</span>
            Cancel
          </button>
          <button
            v-else
            type="button"
            @click="tempo.startAnalysis()"
            class="btn btn--compact btn--primary"
          >
            <span class="material-symbols-outlined text-[16px]">graphic_eq</span>
            Analyze Library BPM
          </button>
        </div>
      </div>
    </section>
  </div>
</template>

<script setup lang="ts">
import ProgressBar from '@/components/ui/ProgressBar.vue'
import StatusIndicator, { type StatusTone } from '@/components/ui/StatusIndicator.vue'
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useLiveAnnouncer } from '@/composables/useLiveAnnouncer'
import { open } from '@tauri-apps/plugin-dialog'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { TauriEvents } from '@/api/tauri'
import {
  importMbDump,
  getMbDumpImportState,
  type MbDumpImportState,
  type MbDumpProgress,
} from '@/api/library'
import { formatActionError } from '@/composables/useActionError'
import { useRouter } from 'vue-router'
import { useMetadataSettings } from '@/composables/useMetadataSettings'
import { useIncrementalEnrichment } from '@/composables/useIncrementalEnrichment'
import { useTempoAnalysis } from '@/composables/useTempoAnalysis'
import type { EnrichmentMode, TrackEnrichmentStatus } from '@/api/types'
import BaseToggle from '@/components/settings/BaseToggle.vue'
import AnalyzeBpmOnDownloadToggle from '@/components/settings/AnalyzeBpmOnDownloadToggle.vue'
import SliderInput from './SliderInput.vue'
import { nextFormId } from '@/utils/formId'

const separatorSelectId = nextFormId('settings-metadata-separator')
const router = useRouter()

function openScrobblingSettings() {
  void router.push({ path: '/settings', query: { tab: 'scrobbling' } })
}

const metadataSettings = useMetadataSettings()
const enrichment = useIncrementalEnrichment()
const tempo = useTempoAnalysis()
const { announcePolite, announceAssertive } = useLiveAnnouncer()

watch(
  () => tempo.lastSummary.value,
  (summary) => {
    if (!summary) return
    announcePolite(
      `Analysis complete: ${summary.analyzed} tagged, ${summary.low_confidence} low confidence, ${summary.skipped} skipped.`,
    )
  },
)

watch(
  () => tempo.errorMessage.value,
  (msg) => {
    if (msg) announceAssertive(msg)
  },
)

watch(
  () => enrichment.errorMessage.value,
  (msg) => {
    if (msg) announceAssertive(msg)
  },
)

watch(
  () => enrichment.jobSummary.value?.status,
  (status, prevStatus) => {
    const summary = enrichment.jobSummary.value
    if (status === 'completed' && status !== prevStatus && summary) {
      announcePolite(
        `Enriched ${summary.modifiedTracks} tracks (${summary.skippedCompleteTracks} skipped).`,
      )
    }
  },
)

function enrichmentStatusTone(status: TrackEnrichmentStatus): StatusTone {
  if (status === 'persisted' || status === 'partial') return 'ok'
  if (status === 'skipped_complete') return 'info'
  if (status === 'skipped_precedence') return 'warn'
  if (status === 'cancelled') return 'neutral'
  if (status === 'queued' || status === 'resolving' || status === 'enriching') return 'info'
  return 'error'
}

function enrichmentStatusLabel(status: TrackEnrichmentStatus): string {
  switch (status) {
    case 'persisted':
      return 'Persisted'
    case 'partial':
      return 'Partial'
    case 'skipped_complete':
      return 'Skipped (complete)'
    case 'skipped_precedence':
      return 'Skipped (precedence)'
    case 'failed':
      return 'Failed'
    case 'cancelled':
      return 'Cancelled'
    case 'queued':
      return 'Queued'
    case 'resolving':
      return 'Resolving'
    case 'enriching':
      return 'Enriching'
    default:
      return String(status).replace(/_/g, ' ')
  }
}

// Offline MusicBrainz Catalog (mbdump)
const mbDumpPath = ref('')
const mbDumpBrowsing = ref(false)
const mbDumpImporting = ref(false)
const mbDumpProgress = ref<MbDumpProgress | null>(null)
const mbDumpSuccessMessage = ref('')
const mbDumpErrorMessage = ref('')
const mbDumpState = ref<MbDumpImportState | null>(null)

watch(mbDumpSuccessMessage, (msg) => {
  if (msg) announcePolite(msg)
})

watch(mbDumpErrorMessage, (msg) => {
  if (msg) announceAssertive(msg)
})

let unlistenMbDumpProgress: UnlistenFn | null = null
let unmounted = false

const MB_TABLE_LABELS: Record<string, string> = {
  recording: 'Recordings',
  artist: 'Artists',
  artist_credit_name: 'Artist credits',
  isrc: 'ISRCs',
}

function isValidMbDumpState(value: unknown): value is MbDumpImportState {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false
  const candidate = value as Partial<MbDumpImportState>
  return (
    typeof candidate.status === 'string' &&
    typeof candidate.recording_rows === 'number' &&
    typeof candidate.artist_credit_name_rows === 'number' &&
    typeof candidate.isrc_rows === 'number'
  )
}

const mbDumpFileName = computed(() => {
  if (!mbDumpPath.value) return ''
  const parts = mbDumpPath.value.split(/[\\/]/)
  return parts[parts.length - 1] || mbDumpPath.value
})

const mbDumpStatusLabel = computed(() => {
  switch (mbDumpState.value?.status) {
    case 'completed':
      return 'Completed'
    case 'importing':
      return 'Importing'
    case 'failed':
      return 'Failed'
    default:
      return ''
  }
})

const mbDumpLastImportTime = computed(() => {
  const raw = mbDumpState.value?.imported_at || mbDumpState.value?.dump_timestamp
  if (!raw) return ''
  const parsed = new Date(raw)
  return Number.isNaN(parsed.getTime()) ? raw : parsed.toLocaleString()
})

const mbDumpProgressSummary = computed(() => {
  const p = mbDumpProgress.value
  if (!p) return 'Preparing catalog import…'
  const label = MB_TABLE_LABELS[p.table] ?? p.table.replace(/_/g, ' ')
  if (p.expected > 0) {
    return `Importing ${label}: ${p.rows.toLocaleString()} of ${p.expected.toLocaleString()} entries`
  }
  return `Importing ${label}: ${p.rows.toLocaleString()} entries`
})

const mbDumpProgressPercent = computed<number | null>(() => {
  const p = mbDumpProgress.value
  if (!p || p.expected <= 0) return null
  return Math.min(100, Math.round((p.rows / p.expected) * 100))
})

async function refreshMbDumpState() {
  try {
    const state = await getMbDumpImportState()
    mbDumpState.value = isValidMbDumpState(state) ? state : null
  } catch {
    mbDumpState.value = null
  }
}

async function chooseMbDumpArchive() {
  if (mbDumpBrowsing.value || mbDumpImporting.value) return
  mbDumpBrowsing.value = true
  try {
    const selected = await open({
      multiple: false,
      directory: false,
      title: 'Select MusicBrainz catalog archive',
      filters: [
        { name: 'MusicBrainz Archive', extensions: ['tar', 'bz2', 'xz'] },
      ],
    })
    if (typeof selected === 'string' && selected.trim()) {
      mbDumpPath.value = selected.trim()
      mbDumpErrorMessage.value = ''
      mbDumpSuccessMessage.value = ''
    }
  } catch (err) {
    mbDumpErrorMessage.value = `Could not open file picker: ${formatActionError(err)}`
  } finally {
    mbDumpBrowsing.value = false
  }
}

async function startMbDumpImport() {
  if (mbDumpImporting.value || !mbDumpPath.value.trim()) return
  mbDumpImporting.value = true
  mbDumpErrorMessage.value = ''
  mbDumpSuccessMessage.value = ''
  mbDumpProgress.value = null
  try {
    const counts = await importMbDump(mbDumpPath.value.trim())
    mbDumpSuccessMessage.value = `Catalog imported: ${counts.recording.toLocaleString()} recordings, ${counts.artist_credit_name.toLocaleString()} artist credits, and ${counts.isrc.toLocaleString()} ISRCs.`
  } catch (err) {
    mbDumpErrorMessage.value = `Import failed: ${formatActionError(err)}`
  } finally {
    mbDumpImporting.value = false
    mbDumpProgress.value = null
    await refreshMbDumpState()
  }
}

async function listenToMbDumpProgress() {
  try {
    const unlisten = await listen<MbDumpProgress>(
      TauriEvents.MB_DUMP_PROGRESS,
      (event) => {
        if (event.payload) {
          mbDumpProgress.value = event.payload
        }
      }
    )
    if (unmounted) unlisten()
    else unlistenMbDumpProgress = unlisten
  } catch {
    // Non-blocking when Tauri event bridge is unavailable
  }
}

onBeforeUnmount(() => {
  unmounted = true
  unlistenMbDumpProgress?.()
  unlistenMbDumpProgress = null
})

// «Only missing» y «Force re-analyze» se contradicen: encender uno apaga el otro.
function toggleTempoScope(toggled: { value: boolean }, other: { value: boolean }) {
  toggled.value = !toggled.value
  if (toggled.value) other.value = false
}

// Misma cuenta que `services/metadata_score.rs`: cada campo vale sus puntos base
// por su peso, y entre todos se reparten 80. Título y artista valen 10 cada uno.
const simulatedScore = computed(() => {
  const w = metadataSettings.settings
  const points = (base: number, weight: number | undefined) => base * Math.max(0, weight ?? 1)
  const present = points(10, w.weight_album) + points(10, w.weight_cover)
    + points(10, w.weight_year) + points(10, w.weight_genre)
  const missing = points(20, w.weight_isrc) + points(20, w.weight_mb_id)
  if (present + missing === 0) return 100
  return Math.round(20 + (present / (present + missing)) * 80)
})

async function changeEnrichmentMode(mode: EnrichmentMode) {
  enrichment.selectedMode.value = mode
  await enrichment.fetchPreview(mode)
}

onMounted(async () => {
  void listenToMbDumpProgress()
  void refreshMbDumpState()
  try {
    await metadataSettings.loadSettings()
  } catch (err) {
    console.error('Failed to load metadata settings in isolated component:', err)
  }
})
</script>


