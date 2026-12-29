<template>
  <div class="lyrics-page h-full flex flex-col bg-base overflow-hidden">
    <div class="page-top">
      <PageHeader
        :icon="ICONS.nav.lyrics"
        eyebrow="Enrichment"
        title="Lyrics"
        subtitle="Find, sync, and embed time-coded lyrics and LRC sidecars across your library"
      >
        <template #badges>
          <AppBadge tone="accent" data-testid="lyrics-total">{{ tracks.length.toLocaleString() }} tracks</AppBadge>
        </template>
        <template #actions>
          <button @click="openQualityReport" class="btn btn--compact btn--secondary" title="Lyrics Quality Report">
            <AppIcon :name="ICONS.system.coverage" size="sm" />
            Quality Report
          </button>
          <button @click="showProviderSettings = true" class="btn btn--compact btn--secondary" title="Lyrics sources and preferences">
            <AppIcon :name="ICONS.action.tune" size="sm" />
            Sources
          </button>
        </template>
      </PageHeader>

    <!-- Tarjeta de filtros y tira de estado a todo el ancho (Stitch 10). -->
      <!-- Filtros: estándar de la tarjeta de 06 · Downloads (FilterBar). -->
      <FilterBar
        v-model="filterType"
        v-model:query="searchQuery"
        :options="lyricsFilterTabs"
        label="Filter tracks"
        searchable
        search-placeholder="Search tracks..."
        search-label="Search tracks: title, artist or album"
      />
    <!-- Stats strip -->
    <div class="filter-card text-label-sm text-ink-2 tabular-nums">
      <span class="flex items-center gap-1"><span class="w-2 h-2 rounded-full bg-info"></span>{{ lyricsStats.synced_lyrics }} synced</span>
      <span class="flex items-center gap-1"><span class="w-2 h-2 rounded-full bg-ink-3"></span>{{ unsyncedCount }} unsynced</span>
      <span class="flex items-center gap-1"><span class="w-2 h-2 rounded-full bg-error"></span>{{ noLyricsCount }} no lyrics</span>
      <span class="ml-auto flex items-center gap-1"><span class="material-symbols-outlined text-[12px]">save</span>{{ lyricsStats.embedded_lyrics }} embedded</span>
      <button
        @click="scanDiskForLyrics"
        :disabled="isHarvestingLyrics"
        class="target-min text-xs flex items-center gap-1 whitespace-nowrap px-2 py-1 rounded-md bg-surface border border-line-control hover:border-line-hover transition-colors disabled:opacity-50"
        title="Search for lyrics embedded in FLAC files and in .lrc/.txt sidecars next to the audio, for tracks without lyrics"
      >
        <span :class="['material-symbols-outlined text-[12px]', isHarvestingLyrics && 'animate-spin']">{{ isHarvestingLyrics ? 'progress_activity' : 'manage_search' }}</span>
        {{ isHarvestingLyrics ? `Scanning ${sweepLabel('lyrics')}` : 'Scan disk' }}
      </button>
      <button v-if="isHarvestingLyrics" type="button" data-testid="sweep-cancel-lyrics" class="target-min text-xs whitespace-nowrap px-2 py-1 rounded-md border border-line-control text-ink-2 hover:text-error" @click="cancelSweep('lyrics')">Cancel</button>
      <!-- S202: library-wide karaoke refetch (includes tracks that already have lyrics) -->
      <button
        @click="openKaraokeDialog"
        :disabled="isKaraokeRunning"
        class="target-min text-xs flex items-center gap-1 whitespace-nowrap px-2 py-1 rounded-md bg-surface border border-line-control hover:border-line-hover transition-colors disabled:opacity-50"
        title="Re-request lyrics for the WHOLE library, aiming for karaoke-level word-by-word sync. Existing word-synced lyrics are never replaced with a worse version."
      >
        <span :class="['material-symbols-outlined text-[12px]', isKaraokeRunning && 'animate-spin']">{{ isKaraokeRunning ? 'progress_activity' : 'mic' }}</span>
        Re-check all (Karaoke)
      </button>
      <!-- TASK-111: materialize missing .lrc sidecars for downloaded tracks with lyrics in DB -->
      <button
        @click="materializeLrcSidecars"
        :disabled="isMaterializingSidecars"
        class="target-min text-xs flex items-center gap-1 whitespace-nowrap px-2 py-1 rounded-md bg-surface border border-line-control hover:border-line-hover transition-colors disabled:opacity-50"
        title="Write missing .lrc sidecars next to the audio for downloaded tracks that already have lyrics in the database"
      >
        <span :class="['material-symbols-outlined text-[12px]', isMaterializingSidecars && 'animate-spin']">{{ isMaterializingSidecars ? 'progress_activity' : 'subtitles' }}</span>
        {{ isMaterializingSidecars ? `Sidecars ${sweepLabel('lrc_sidecars')}` : 'Sidecars .lrc' }}
      </button>
      <button v-if="isMaterializingSidecars" type="button" data-testid="sweep-cancel-lrc_sidecars" class="whitespace-nowrap px-2 py-1 rounded-md border border-line-control text-ink-2 hover:text-error" @click="cancelSweep('lrc_sidecars')">Cancel</button>
      <!-- TASK-111: materialize missing album cover sidecars from embedded art or cover_art_url -->
      <button
        @click="materializeCoverSidecars"
        :disabled="isMaterializingCovers"
        class="target-min text-xs flex items-center gap-1 whitespace-nowrap px-2 py-1 rounded-md bg-surface border border-line-control hover:border-line-hover transition-colors disabled:opacity-50"
        title="Write cover.jpg next to the audio for downloaded albums without a cover sidecar, using art embedded in the FLAC or the stored cover_art_url"
      >
        <span :class="['material-symbols-outlined text-[12px]', isMaterializingCovers && 'animate-spin']">{{ isMaterializingCovers ? 'progress_activity' : 'image' }}</span>
        {{ isMaterializingCovers ? `Covers ${sweepLabel('covers')}` : 'Cover sidecars' }}
      </button>
      <button v-if="isMaterializingCovers" type="button" data-testid="sweep-cancel-covers" class="target-min text-xs whitespace-nowrap px-2 py-1 rounded-md border border-line-control text-ink-2 hover:text-error" @click="cancelSweep('covers')">Cancel</button>
    </div>
    </div>
    <div class="lyrics-split flex-1 min-h-0 flex mt-(--density-gutter) border-t border-line" :data-has-selection="selectedTrackId ? 'true' : 'false'">
    
    <!-- Left Panel: Track List (35%) -->
    <div class="lyrics-track-list w-[35%] flex flex-col border-r border-line relative">
      
      <!-- Toolbar: la selección en lote aparece solo cuando hay pistas marcadas.
           #884: va encima de la lista (como Library), no en el flujo, para que
           marcar la primera pista no empuje las filas bajo el cursor. -->
      <div v-if="selectedTracks.length > 0" data-testid="batch-selection-overlay" class="absolute inset-x-0 top-0 z-20 px-4 py-3 border-b border-line bg-base shadow-lg">
        <!-- Enhanced Batch Toolbar (shared SelectionBar — C-58) -->
        <SelectionBar
          :count="selectedTracks.length"
          :label="`${selectedTracks.length} track${selectedTracks.length > 1 ? 's' : ''} selected`"
          class="batch-toolbar mt-3"
          @clear="clearSelection"
        >
          <template #actions>
            <!-- Fetch Dropdown -->
            <div class="relative">
              <button @click="showFetchDropdown = !showFetchDropdown" class="flex items-center gap-2 px-3 py-2 bg-accent text-on-accent hover:bg-accent-hover rounded-lg text-xs font-medium transition-colors">
                <span class="material-symbols-outlined text-[14px]">download</span>
                Fetch Lyrics
                <span class="material-symbols-outlined text-[12px]">expand_more</span>
              </button>
              <Teleport to="body">
                <div v-if="showFetchDropdown" class="fixed inset-0 z-20" @click="showFetchDropdown = false"></div>
              </Teleport>
              <Transition name="fade">
                <div v-if="showFetchDropdown" class="absolute top-full left-0 mt-1 w-44 bg-surface rounded-lg shadow-xl border border-line overflow-hidden z-30">
                  <button @click="applyFetchMode('prefer_synced')" class="w-full px-3 py-2 text-left text-xs text-ink-2 hover:bg-elevated">Prefer synced</button>
                  <button @click="applyFetchMode('any')" class="w-full px-3 py-2 text-left text-xs text-ink-2 hover:bg-elevated">Unsynced OK</button>
                  <button @click="applyFetchMode('synced_only')" class="w-full px-3 py-2 text-left text-xs text-ink-2 hover:bg-elevated">Synced only</button>
                </div>
              </Transition>
            </div>

            <!-- Export Dropdown -->
            <div class="relative">
              <button @click="showExportDropdown = !showExportDropdown" class="flex items-center gap-2 px-3 py-2 bg-ok/20 text-ok hover:bg-ok/30 rounded-lg text-xs font-medium transition-colors">
                <span class="material-symbols-outlined text-[14px]">save</span>
                Export
                <span class="material-symbols-outlined text-[12px]">expand_more</span>
              </button>
              <Teleport to="body">
                <div v-if="showExportDropdown" class="fixed inset-0 z-20" @click="showExportDropdown = false"></div>
              </Teleport>
              <Transition name="fade">
                <div v-if="showExportDropdown" class="absolute top-full left-0 mt-1 w-32 bg-surface rounded-lg shadow-xl border border-line overflow-hidden z-30">
                  <button @click="exportSelectedLyrics('lrc')" class="w-full px-3 py-2 text-left text-xs text-ink-2 hover:bg-elevated">LRC Format</button>
                  <button @click="exportSelectedLyrics('ttml')" class="w-full px-3 py-2 text-left text-xs text-ink-2 hover:bg-elevated">TTML Format</button>
                  <button @click="exportSelectedLyrics('txt')" class="w-full px-3 py-2 text-left text-xs text-ink-2 hover:bg-elevated">Plain TXT</button>
                </div>
              </Transition>
            </div>

            <button @click="upgradeSelectedToSynced" :disabled="isUpgrading" class="flex items-center gap-2 px-3 py-2 bg-accent/20 text-accent hover:bg-accent/30 rounded-lg text-xs font-medium transition-colors disabled:opacity-50">
              <span :class="['material-symbols-outlined text-[14px]', isUpgrading && 'animate-spin']">{{ isUpgrading ? 'progress_activity' : 'upgrade' }}</span>
              Upgrade
            </button>

            <button @click="embedSelectedLyrics" :disabled="isEmbeddingBatch" class="flex items-center gap-2 px-3 py-2 bg-info/20 text-info hover:bg-info/30 rounded-lg text-xs font-medium transition-colors disabled:opacity-50" title="Embed lyrics into downloaded FLAC files">
              <span :class="['material-symbols-outlined text-[14px]', isEmbeddingBatch && 'animate-spin']">{{ isEmbeddingBatch ? 'progress_activity' : 'album' }}</span>
              Embed
            </button>

            <button @click="deleteSelectedLyrics" class="flex items-center gap-2 px-3 py-2 bg-error/20 text-error hover:bg-error/30 rounded-lg text-xs font-medium transition-colors">
              <span class="material-symbols-outlined text-[14px]">delete</span>
              Delete
            </button>
          </template>
        </SelectionBar>
      </div>
      
      <!-- Background refresh error (keeps loaded tracks visible) -->
      <div v-if="loadError && tracks.length > 0" data-testid="lyrics-refresh-error" class="mx-4 mt-3 shrink-0">
        <ErrorMessage
          variant="card"
          title="Could not refresh tracks"
          :message="loadError"
          retry-label="Try Again"
          retry-testid="lyrics-load-retry"
          secondary-label="Dismiss"
          @retry="refreshTracks()"
          @secondary="loadError = null"
        />
      </div>

      <!-- Loading State -->
      <div v-if="isLoading && tracks.length === 0" class="flex-1 min-h-0">
        <SkeletonRows :count="10" label="Loading tracks…" />
      </div>

      <!-- Error State -->
      <div v-else-if="loadError && !isLoading && tracks.length === 0" data-testid="lyrics-load-error" class="flex-1 flex items-center justify-center p-6">
        <ErrorMessage
          class="max-w-xl w-full"
          title="Could not load tracks"
          :message="loadError"
          retry-label="Try Again"
          retry-testid="lyrics-load-retry"
          @retry="loadTracks()"
        />
      </div>

      <!-- Empty Library -->
      <div v-else-if="tracks.length === 0 && !loadedQuery" data-testid="lyrics-empty-library" class="flex-1 flex items-center justify-center">
        <EmptyState
          :icon="ICONS.nav.lyrics"
          title="No tracks in library"
          hint="Import music from streaming services or scan local files to get started"
          action-label="Connect Services"
          @action="router?.push('/accounts')"
        />
      </div>

      <!-- Track List: same fixed-row virtual window as DownloadsView -->
      <div
        v-else
        ref="trackListRef"
        @scroll="onTrackListScroll"
        class="flex-1 min-h-0 overflow-y-auto custom-scrollbar relative"
        style="contain: strict;"
      >
        <div v-if="filteredTracks.length === 0" class="p-6">
          <EmptyState
            kind="filtered"
            compact
            title="No results for this filter."
            action-label="Clear filters"
            @action="filterType = 'all'; searchQuery = ''"
          />
        </div>
        <!-- Spacer keeps the full scroll range; only the visible rows are mounted. -->
        <div v-else :style="{ height: totalTrackHeight + 'px', position: 'relative', width: '100%' }">
          <div :style="{ transform: `translateY(${trackOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }">
            <div
              v-for="track in visibleTracks"
              :key="track.id"
              :style="{ height: trackRowHeight + 'px' }"
              @click="handleRowClick(track, $event)"
              :class="[
                'relative flex items-center gap-3 px-4 cursor-pointer transition-colors border-l-2 box-border',
                density === 'compact' ? 'py-0.5' : 'py-3',
                selectedTrackId === track.id ? 'bg-accent-soft border-l-accent' :
                (!track.lyrics_type || track.lyrics_type === 'none') ? 'border-l-error/50 hover:bg-elevated' :
                'border-l-transparent hover:bg-elevated'
              ]"
            >
              <StretchedButton
                :label="`Select ${track.title} by ${track.artist_name || 'Unknown Artist'}`"
              />
              <!-- Checkbox -->
              <input
                type="checkbox"
                :checked="selectedTracks.includes(track.id)"
                :aria-label="`Select ${track.title} for batch action`"
                @click.stop="handleCheckboxClick(track.id, $event)"
                class="relative z-10 w-4 h-4 rounded border-line-strong text-accent focus:ring-accent shrink-0"
              >

              <!-- Album Art -->
              <div :class="['rounded bg-lowest border border-line/60 shrink-0 overflow-hidden', density === 'compact' ? 'w-7 h-7' : 'w-10 h-10']">
                <img v-if="track.cover_art_url" :src="track.cover_art_url" :alt="track.album_name ?? ''" class="w-full h-full object-cover" loading="lazy">
                <div v-else class="w-full h-full bg-lowest flex items-center justify-center">
                  <span class="material-symbols-outlined text-ink-3 text-[18px]">album</span>
                </div>
              </div>

              <!-- Track Info -->
              <div class="flex-1 min-w-0">
                <div class="flex items-center gap-1 min-w-0">
                  <p class="text-sm font-medium text-ink truncate">{{ track.title }}</p>
                  <ExplicitBadge :explicit="track.explicit" />
                </div>
                <p class="text-xs text-ink-2 truncate">{{ track.artist_name || 'Unknown Artist' }}</p>
              </div>

              <!-- Lyrics Status: real type of the active version, or Unknown -->
              <div class="flex flex-col items-end gap-1 shrink-0">
                <LyricsTypeBadge
                  size="xs"
                  :sync-level="track.id === selectedTrackId && !isInstrumentalLyrics(activeLyrics) ? activeLyrics?.sync_level ?? null : null"
                  :lyrics-type="track.id === selectedTrackId && isInstrumentalLyrics(activeLyrics) ? 'instrumental' : track.lyrics_type"
                  :has-content="track.id === selectedTrackId && activeLyrics && !isInstrumentalLyrics(activeLyrics) ? activeLyrics.content.trim().length > 0 : null"
                />
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
    
    <!-- Right Panel: Lyrics Viewer/Editor (65%) -->
    <div class="lyrics-viewer w-[65%] flex flex-col overflow-hidden">
      
      <!-- No Selection State -->
      <div v-if="!selectedTrackId" class="flex-1 flex flex-col items-center justify-center text-center p-8">
        <div class="h-20 w-20 rounded-full bg-elevated flex items-center justify-center mb-4">
          <span class="material-symbols-outlined text-5xl text-ink-2">lyrics</span>
        </div>
        <SectionHeading class="text-xl font-semibold text-ink mb-2">Select a Track</SectionHeading>
        <p class="text-ink-2 max-w-md">Choose a track from the list to view and edit its lyrics</p>
      </div>
      
      <!-- Track Selected -->
      <template v-else>
        <!-- Header -->
        <div class="viewer-header shrink-0 border-b border-line">
          <!-- Track Info Bar -->
          <div class="viewer-header__row px-6 py-4 flex items-center gap-4">
            <button
              type="button"
              class="mobile-pane-back btn btn--ghost btn--compact target-min shrink-0"
              data-testid="lyrics-back-to-list"
              aria-label="Back to tracks"
              @click="leaveSelectedTrack"
            >
              <AppIcon :name="ICONS.nav.wizardBack" size="sm" />
              <span>Tracks</span>
            </button>
            <div class="w-16 h-16 rounded-lg bg-lowest border border-line/60 overflow-hidden shrink-0">
              <img v-if="currentTrack?.coverUrl" :src="currentTrack.coverUrl" :alt="currentTrack.album" class="w-full h-full object-cover">
              <div v-else class="w-full h-full bg-lowest flex items-center justify-center">
                <span class="material-symbols-outlined text-2xl text-ink-3">album</span>
              </div>
            </div>
            <div class="flex-1 min-w-0">
              <h2 class="select-text text-xl font-bold text-ink truncate">{{ currentTrack?.title }}</h2>
              <p class="text-ink-2 truncate">{{ currentTrack?.artist }} · {{ currentTrack?.album }}</p>
            </div>
            <span class="text-lg font-mono text-ink-2">{{ currentTrack?.duration }}</span>
          </div>
          
          <!-- Lyrics Info Bar -->
          <div class="viewer-header__row px-6 py-3 bg-lowest/60 border-t border-line flex flex-wrap items-center justify-between gap-2">
            <div class="flex flex-wrap items-center gap-2 min-w-0">
              <LyricsTypeBadge
                size="sm"
                data-testid="active-lyrics-type"
                :sync-level="isInstrumentalLyrics(activeLyrics) ? null : activeLyrics?.sync_level ?? null"
                :lyrics-type="isInstrumentalLyrics(activeLyrics) ? 'instrumental' : currentTrack?.lyrics_type ?? null"
                :has-content="activeLyrics && !isInstrumentalLyrics(activeLyrics) ? activeLyrics.content.trim().length > 0 : null"
              />
              <!-- #852: ninguna Fuente trae esta letra sin censura y no se pudo
                   descensurar por alineación; se conserva y se marca. -->
              <span
                v-if="(activeLyrics?.censored_words ?? 0) > 0"
                data-testid="active-lyrics-censored"
                class="flex items-center gap-1 px-2 py-1 bg-warn/10 text-warn text-xs font-medium rounded"
                :title="`${activeLyrics?.censored_words} masked ${activeLyrics?.censored_words === 1 ? 'word' : 'words'}. No source had these lyrics uncensored.`"
              >
                <span class="material-symbols-outlined text-[12px]" aria-hidden="true">visibility_off</span>
                Censored
              </span>
              <!-- Persisted active version: the pin (or the rule) is read from
                   the backend listing, never from session-only state. -->
              <span
                v-if="activePersistedVersion"
                data-testid="active-version-badge"
                :class="[
                  'flex items-center gap-1 px-2 py-1 text-xs font-medium rounded truncate max-w-[240px]',
                  activePersistedVersion.pinned ? 'bg-warn/10 text-warn' : 'bg-accent-soft text-accent'
                ]"
                :title="`${activePersistedVersion.source} · ${activePersistedVersion.language ?? 'und'} · ${activePersistedVersion.format}`"
              >
                <span class="material-symbols-outlined text-[12px]">{{ activePersistedVersion.pinned ? 'push_pin' : 'check_circle' }}</span>
                {{ activePersistedVersion.pinned ? 'Pinned' : 'Active' }} · {{ versionSourceLabel(activePersistedVersion) }} · {{ activePersistedVersion.format }}
              </span>
              <span v-if="currentTrack?.source" class="px-2 py-1 bg-accent-soft text-accent text-xs font-medium rounded truncate max-w-[160px]" :title="currentTrack?.source">
                {{ currentTrack?.source }}
              </span>
              <span v-if="currentTrack?.language" class="px-2 py-1 bg-ok/10 text-ok text-xs font-medium rounded uppercase">
                {{ currentTrack?.language }}
              </span>
              <span v-if="currentLyrics?.embedded_in_file" class="flex items-center gap-1 px-2 py-1 bg-info/10 text-info text-xs font-medium rounded">
                <span class="material-symbols-outlined text-[12px]">save</span> Embedded
              </span>
            </div>
            <div class="flex items-center gap-1 shrink-0">
              <button @click="startEditing" :disabled="isLoadingLyrics" :class="[
                'btn btn--icon',
                isEditing ? 'btn--primary' : 'btn--ghost'
              ]" title="Edit">
                <span class="material-symbols-outlined text-[18px]">edit</span>
              </button>
              <!-- LY-01: Toggle timestamps display in listener mode -->
              <button
                v-if="currentTrack?.lyricsStatus === 'synced'"
                @click="showTimestamps = !showTimestamps"
                :class="[
                  'btn btn--icon',
                  showTimestamps ? 'btn--primary' : 'btn--ghost'
                ]"
                :title="showTimestamps ? 'Hide timestamps' : 'Show timestamps'"
                data-testid="toggle-timestamps"
              >
                <span class="material-symbols-outlined text-[18px]">schedule</span>
              </button>
              <button @click="openFetchDialog" class="btn btn--icon btn--ghost" title="Search for lyrics online">
                <span :class="['material-symbols-outlined text-[18px]', isFetching && 'animate-spin']">{{ isFetching ? 'progress_activity' : 'download' }}</span>
              </button>
              <!-- S192: associate an external .lrc/.txt file with the track -->
              <button @click="associateLyricsFile" :disabled="isImportingLyricsFile || !selectedTrackId" class="btn btn--icon btn--ghost" title="Associate .lrc / .txt file">
                <span class="material-symbols-outlined text-[18px]" :class="{ 'animate-spin': isImportingLyricsFile }">{{ isImportingLyricsFile ? 'progress_activity' : 'attach_file' }}</span>
              </button>
              <!-- LY-09: Embed lyrics disabled if not downloaded -->
              <button
                @click="embedSingleLyrics"
                :disabled="isEmbeddingSingle || !currentLyrics || !currentTrack?.filePath || currentTrack?.download_status !== 'downloaded'"
                class="btn btn--icon btn--ghost"
                :title="!currentTrack?.filePath || currentTrack?.download_status !== 'downloaded' ? 'The track must be downloaded to disk to embed its lyrics' : 'Embed lyrics into the FLAC file'"
              >
                <span :class="['material-symbols-outlined text-[18px]', isEmbeddingSingle && 'animate-spin']">{{ isEmbeddingSingle ? 'progress_activity' : 'album' }}</span>
              </button>
              <button @click="exportCurrentLyrics" :disabled="!currentLyrics" class="btn btn--icon btn--ghost" title="Export lyrics in their native format">
                <span class="material-symbols-outlined text-[18px]">save_alt</span>
              </button>
              <button @click="openHistory" :disabled="!selectedTrackId" class="btn btn--icon btn--ghost" title="Saved versions of these lyrics">
                <span class="material-symbols-outlined text-[18px]">history</span>
              </button>
              <!-- LY-12: Delete lyrics with explicit non-destructive confirmation -->
              <button @click="confirmDeleteTrackLyrics" :disabled="!currentLyrics" class="btn btn--icon btn--ghost text-error hover:bg-error/10" title="Delete track lyrics (keeps the audio file)">
                <span class="material-symbols-outlined text-[18px]">delete</span>
              </button>
            </div>
          </div>
          <!-- S192: transient import error banner -->
          <div v-if="importError" class="mx-6 mt-3 px-4 py-2 rounded-lg bg-error/10 border border-error/30 text-error text-sm flex items-center gap-2">
            <span class="material-symbols-outlined text-[16px]">error</span>
            <span class="select-text">{{ importError }}</span>
          </div>
          <!-- Inline action feedback -->
          <div v-if="actionMessage" :class="['mx-6 mt-3 px-4 py-2 rounded-lg text-sm flex items-center gap-2 border', actionMessageType === 'error' ? 'bg-error/10 border-error/30 text-error' : actionMessageType === 'success' ? 'bg-ok/10 border-ok/30 text-ok' : 'bg-info/10 border-info/30 text-info']">
            <span class="material-symbols-outlined text-[16px]">{{ actionMessageType === 'error' ? 'error' : actionMessageType === 'success' ? 'check_circle' : 'info' }}</span>
            {{ actionMessage }}
          </div>
        </div>
        
        <!-- Editor Mode -->
        <div v-if="isEditing" class="lyrics-editor flex-1 flex flex-col overflow-hidden">
          <!-- Editor Toolbar -->
          <div class="px-6 py-3 border-b border-line flex flex-wrap items-center gap-3">
            <button @click="openSyncEditor" class="flex items-center gap-2 px-3 py-2 bg-accent-soft text-accent hover:bg-accent/20 rounded-lg text-sm font-medium transition-colors">
              <span class="material-symbols-outlined text-[16px]">timer</span>
              Sync Timestamps
            </button>
            <span :class="['px-2 py-1 rounded text-xs font-medium', editorFormat === 'lrc' ? 'bg-info/10 text-info' : 'bg-elevated text-ink-3']">
              Format: {{ editorFormat.toUpperCase() }}
            </span>
            <button @click="validateEditor" class="flex items-center gap-2 px-3 py-2 bg-ok/10 text-ok hover:bg-ok/20 rounded-lg text-sm font-medium transition-colors">
              <span class="material-symbols-outlined text-[16px]">check_circle</span>
              Validate
            </button>

            <!-- LY-06: Intuitive Mode Switcher (Visual line-by-line vs Raw text) -->
            <div class="flex items-center bg-elevated p-0.5 rounded-lg border border-line">
              <button
                type="button"
                @click="switchEditorMode('visual')"
                :class="['px-2.5 py-1 text-xs font-medium rounded-md transition-colors flex items-center gap-1', editorMode === 'visual' ? 'bg-surface text-accent shadow-sm' : 'text-ink-2 hover:text-ink']"
              >
                <span class="material-symbols-outlined text-[14px]">view_list</span>
                Visual
              </button>
              <button
                type="button"
                @click="switchEditorMode('text')"
                :class="['px-2.5 py-1 text-xs font-medium rounded-md transition-colors flex items-center gap-1', editorMode === 'text' ? 'bg-surface text-accent shadow-sm' : 'text-ink-2 hover:text-ink']"
              >
                <span class="material-symbols-outlined text-[14px]">code</span>
                LRC Text
              </button>
            </div>

            <div class="flex-1"></div>
            <span
              v-if="isEditDirty"
              data-testid="lyrics-unsaved-indicator"
              class="inline-flex items-center gap-2 text-xs font-medium text-warn"
            >
              <span class="w-1.5 h-1.5 rounded-full bg-warn" aria-hidden="true"></span>
              Unsaved changes
            </span>
            <button @click="cancelLyricsEdit" class="px-4 py-2 bg-elevated hover:bg-highest text-ink-2 rounded-lg text-sm font-medium transition-colors">
              Cancel
            </button>
            <button @click="saveLyricsEdit" :disabled="isSavingEdit || !editableLyrics.trim()" class="px-4 py-2 bg-accent hover:bg-accent-hover text-on-accent rounded-lg text-sm font-medium transition-colors disabled:opacity-50 flex items-center gap-2">
              <span :class="['material-symbols-outlined text-[14px]', isSavingEdit && 'animate-spin']">{{ isSavingEdit ? 'progress_activity' : 'check' }}</span>
              {{ isSavingEdit ? 'Saving…' : 'Save Changes' }}
            </button>
          </div>

          <!-- Validation banner -->
          <div v-if="validationMessage" :class="['mx-6 mt-3 px-4 py-2 rounded-lg text-sm flex items-start gap-2 border', validationOk ? 'bg-ok/10 border-ok/30 text-ok' : 'bg-warn/10 border-warn/30 text-warn']">
            <span class="material-symbols-outlined text-[16px]">{{ validationOk ? 'check_circle' : 'warning' }}</span>
            <span class="whitespace-pre-line">{{ validationMessage }}</span>
          </div>

          <!-- Word/syllable tokens retain the exact surrounding LRC/KRC document. -->
          <div v-if="tokenDocument && editorMode === 'visual'" class="flex-1 fluid-panel-pad overflow-y-auto custom-scrollbar" data-testid="token-editor">
            <div v-for="(line, lineIndex) in tokenDocument.lines" :key="lineIndex" class="mb-3">
              <div v-if="line.tokens.length" class="flex flex-wrap gap-2">
                <label v-for="(token, tokenIndex) in line.tokens" :key="tokenIndex" class="flex gap-1 items-center">
                  <input v-model="token.timestamp" :aria-label="`Timestamp token ${lineIndex + 1}-${tokenIndex + 1}`" class="w-24 p-1 bg-surface border border-line rounded text-xs font-mono text-ink" />
                  <input v-model="token.text" :aria-label="`Text token ${lineIndex + 1}-${tokenIndex + 1}`" class="w-32 p-1 bg-surface border border-line rounded text-sm text-ink" />
                </label>
              </div>
              <span v-else class="text-xs text-ink-2 whitespace-pre-wrap">{{ line.prefix }}</span>
            </div>
          </div>
          <!-- Visual Line Editor (LY-06) -->
          <div v-else-if="editorMode === 'visual'" class="flex-1 fluid-panel-pad pb-3 overflow-y-auto custom-scrollbar">
            <div class="space-y-2 max-w-3xl mx-auto">
              <div
                v-for="(line, idx) in visualLines"
                :key="idx"
                class="flex items-center gap-2 p-2 bg-elevated rounded-xl border border-line"
              >
                <span class="text-xs font-mono text-ink-2 w-6 text-center">{{ idx + 1 }}</span>
                <input
                  v-model="line.label"
                  @input="updateFromVisualLines"
                  type="text"
                  :aria-label="`Line ${idx + 1} timestamp`"
                  placeholder="00:00.00"
                  class="w-24 px-2 py-1 bg-surface border border-line rounded font-mono text-xs text-ink focus-visible:focus-ring"
                />
                <button
                  type="button"
                  @click="nudgeVisualLine(idx, -0.5)"
                  class="px-2 py-1 hover:bg-highest rounded text-xs text-ink-2 hover:text-accent transition-colors"
                  title="Subtract 0.5s"
                >
                  -0.5s
                </button>
                <button
                  type="button"
                  @click="nudgeVisualLine(idx, 0.5)"
                  class="px-2 py-1 hover:bg-highest rounded text-xs text-ink-2 hover:text-accent transition-colors"
                  title="Add 0.5s"
                >
                  +0.5s
                </button>
                <button
                  type="button"
                  @click="setVisualLineFromPlayer(idx)"
                  class="p-1 hover:bg-highest rounded text-ink-2 hover:text-accent transition-colors"
                  title="Set from current player position"
                >
                  <span class="material-symbols-outlined text-[16px]">my_location</span>
                </button>
                <input
                  v-model="line.text"
                  @input="updateFromVisualLines"
                  type="text"
                  :aria-label="`Line ${idx + 1} lyrics text`"
                  placeholder="Verse text..."
                  class="flex-1 px-3 py-1 bg-surface border border-line rounded text-sm text-ink focus-visible:focus-ring"
                />
                <button
                  type="button"
                  @click="insertVisualLineAfter(idx)"
                  class="p-1 hover:bg-highest rounded text-ink-2 hover:text-ok transition-colors"
                  title="Insert verse below"
                >
                  <span class="material-symbols-outlined text-[18px]">add</span>
                </button>
                <button
                  type="button"
                  @click="deleteVisualLine(idx)"
                  class="p-1 hover:bg-highest rounded text-ink-2 hover:text-error transition-colors"
                  title="Delete verse"
                >
                  <span class="material-symbols-outlined text-[18px]">delete</span>
                </button>
              </div>

              <div class="pt-2 flex justify-center">
                <button
                  type="button"
                  @click="addVisualLine"
                  class="px-4 py-2 bg-elevated hover:bg-highest text-ink-2 rounded-lg text-sm font-medium transition-colors flex items-center gap-2"
                >
                  <span class="material-symbols-outlined text-[16px]">add</span>
                  Add new verse
                </button>
              </div>
            </div>
          </div>

          <!-- Editor Textarea (v-show keeps DOM element present for compatibility) -->
          <div v-show="editorMode === 'text'" class="flex-1 fluid-panel-pad pb-3 flex flex-col overflow-hidden">
            <textarea
              v-model="editableLyrics"
              aria-label="Lyrics text"
              @input="onTextareaInput"
              class="w-full flex-1 p-4 bg-elevated border border-line rounded-xl text-sm font-mono text-ink resize-none focus-visible:focus-ring"
              placeholder="Enter lyrics here... (use [mm:ss.xx] for synced lyrics — Ctrl+S saves)"
            ></textarea>
          </div>
          <p class="px-6 pb-4 text-label-sm text-ink-2">Ctrl+S / Cmd+S saves changes.</p>
        </div>

        <!-- Viewer Mode -->
        <div v-else class="select-text lyrics-content flex-1 flex flex-col overflow-hidden">
          <!-- No Lyrics State -->
          <div v-if="currentTrack?.lyricsStatus === 'loading'" class="flex-1 min-h-0">
            <SkeletonRows :count="6" label="Loading lyrics…" />
          </div>

          <!-- PL-61: un solo estado «Instrumental» en todas las vistas. -->
          <div v-else-if="currentTrack?.lyricsStatus === 'instrumental'" data-testid="lyrics-instrumental" class="flex-1 flex flex-col items-center justify-center text-center p-8">
            <div class="h-16 w-16 rounded-full bg-elevated flex items-center justify-center mb-4">
              <span class="material-symbols-outlined text-4xl text-ink-2">music_note</span>
            </div>
            <h3 class="text-lg font-semibold text-ink mb-2">{{ INSTRUMENTAL_LABEL }}</h3>
            <p class="text-ink-2">This track has no vocal lyrics.</p>
          </div>

          <div v-else-if="currentTrack?.lyricsStatus === 'none'" class="flex-1 flex flex-col items-center justify-center text-center p-8">
            <div class="h-16 w-16 rounded-full bg-elevated flex items-center justify-center mb-4">
              <span class="material-symbols-outlined text-4xl text-ink-2">lyrics</span>
            </div>
            <h3 class="text-lg font-semibold text-ink mb-2">No Lyrics Available</h3>
            <p class="text-ink-2 mb-4">This track doesn't have any lyrics yet</p>
            <div class="flex items-center gap-3">
              <button @click="runAutoFetch" :disabled="isFetching" class="px-4 py-2 bg-accent hover:bg-accent-hover text-on-accent rounded-lg text-sm font-medium transition-colors flex items-center gap-2 disabled:opacity-50">
                <span :class="['material-symbols-outlined text-[18px]', isFetching && 'animate-spin']">{{ isFetching ? 'progress_activity' : 'search' }}</span>
                {{ isFetching ? 'Searching…' : 'Search for Lyrics' }}
              </button>
              <button @click="associateLyricsFile" class="px-4 py-2 bg-elevated hover:bg-highest text-ink-2 rounded-lg text-sm font-medium transition-colors flex items-center gap-2">
                <span class="material-symbols-outlined text-[18px]">attach_file</span>
                Associate file
              </button>
            </div>
          </div>

          <!-- Synced Lyrics Display -->
          <div v-else-if="currentTrack?.lyricsStatus === 'synced'" class="flex-1 overflow-y-auto custom-scrollbar fluid-panel-pad" data-testid="synced-lyrics-container">
            <div class="space-y-1 max-w-2xl mx-auto">
              <button
                v-for="(line, index) in syncedLyrics"
                :key="index"
                type="button"
                :data-line-index="index"
                :ref="el => setLineRef(el, index)"
                :dir="textDirection(line.text)"
                :class="[
                  'synced-line w-full text-left flex items-start gap-4 py-2 px-4 rounded-lg transition-colors cursor-pointer appearance-none border-0 bg-transparent focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent',
                  isActiveLine(index) ? 'bg-accent-soft' : 'hover:bg-elevated'
                ]"
                @click="seekToLine(index)"
              >
                <!-- LY-01: Only show timestamps when toggled or in edit mode -->
                <span v-if="showTimestamps" class="timestamp text-xs font-mono text-ink-2 w-16 shrink-0 pt-1">{{ line.label }}</span>
                <p :class="[
                  'text-lg transition-colors',
                  isActiveLine(index) ? 'text-accent font-medium' : 'text-ink-2'
                ]">{{ line.text || '…' }}</p>
              </button>
              <LyricsCredit v-if="lyricsDocument.credit" :credit="lyricsDocument.credit" />
            </div>
          </div>
          
          <!-- Unsynced Lyrics Display -->
          <ScrollRegion v-else label="Unsynced lyrics" class="flex-1 overflow-y-auto custom-scrollbar fluid-panel-pad">
            <div class="max-w-2xl mx-auto">
              <p v-for="(paragraph, index) in unsyncedParagraphs" :key="index" dir="auto" class="text-lg text-ink-2 mb-6 leading-relaxed whitespace-pre-line">{{ paragraph }}</p>
              <LyricsCredit v-if="lyricsDocument.credit" :credit="lyricsDocument.credit" />
            </div>
          </ScrollRegion>
          
          <!-- Playback Controls (for synced lyrics) -->
          <div v-if="currentTrack?.lyricsStatus === 'synced'" class="shrink-0 px-6 py-4 border-t border-line bg-elevated">
            <div class="flex items-center gap-4">
              <button @click="togglePlayback" class="p-2 bg-accent hover:bg-accent-hover text-on-accent rounded-full transition-colors" title="Play the downloaded track">
                <span class="material-symbols-outlined text-[20px]">{{ isPlayingAudio ? 'pause' : 'play_arrow' }}</span>
              </button>
              <div class="flex-1">
                <SeekBar
                  :value="playbackPosition"
                  :max="effectiveDurationSec"
                  label="Playback position"
                  @seek="seekSelected"
                />
              </div>
              <span class="text-sm font-mono text-ink-2 w-28 text-right">{{ currentTimeLabel }} / {{ totalTimeLabel }}</span>
              <button
                type="button"
                @click="autoScroll = !autoScroll"
                :class="[
                  'p-2 rounded-lg transition-colors',
                  autoScroll ? 'bg-accent-soft text-accent' : 'hover:bg-highest text-ink-2'
                ]"
                title="Auto-scroll"
                aria-label="Auto-scroll"
                :aria-pressed="autoScroll"
              >
                <span class="material-symbols-outlined text-[18px]">sync</span>
              </button>
            </div>
          </div>
        </div>
      </template>
    </div>
    
    <!-- Fetch Lyrics Dialog -->
    <BaseModal
      :open="showFetchDialog"
      class="fetch-dialog"
      title="Search for Lyrics"
      :icon="ICONS.library.search"
      size="lg"
      @close="showFetchDialog = false"
    >
      <div>
        <!-- Search Info -->
        <div class="mb-4 p-3 bg-elevated rounded-lg flex items-center gap-3">
          <AppIcon :name="ICONS.library.search" size="md" class="text-accent" />
          <span class="text-sm text-ink">
            Searching for: <span class="font-medium text-ink">{{ currentTrack?.title }}</span> by <span class="font-medium text-ink">{{ currentTrack?.artist }}</span>
          </span>
          <button @click="runLyricsSearch" :disabled="isSearching" type="button" class="btn btn--secondary btn--compact ml-auto">
            <AppIcon :name="isSearching ? ICONS.status.loading : 'refresh'" size="sm" :class="{ 'animate-spin': isSearching }" />
            Retry
          </button>
        </div>

        <!-- Loading -->
        <div v-if="isSearching" class="py-10 text-center text-ink-2 text-sm flex flex-col items-center gap-2">
          <AppIcon :name="ICONS.status.loading" size="lg" class="text-accent animate-spin" />
          Querying providers…
        </div>

        <!-- Error -->
        <div v-else-if="searchError" class="notice-banner is-error">
          <AppIcon :name="ICONS.status.error" size="sm" />
          <span class="select-text">{{ searchError }}</span>
        </div>

        <!-- Empty -->
        <div v-else-if="lyricsResults.length === 0">
          <EmptyState compact :icon="ICONS.library.noResults" title="No results" hint="No provider returned results for this track." />
        </div>

        <!-- Results -->
        <div v-else class="space-y-3">
          <div v-for="(result, ri) in lyricsResults" :key="ri" class="lyrics-result p-4 border border-line rounded-xl hover:border-accent transition-colors">
            <div class="flex items-start justify-between mb-3 gap-2">
              <div class="flex flex-wrap items-center gap-2">
                <span class="text-sm font-medium text-ink">{{ result.source }}</span>
                <AppBadge :tone="result.sync_type === 'WORD_SYNCED' ? 'accent' : result.sync_type === 'LINE_SYNCED' ? 'info' : 'neutral'">
                  {{ syncLevelLabel(result.sync_type === 'WORD_SYNCED' ? 'word' : result.sync_type === 'LINE_SYNCED' ? 'line' : 'none') }}
                </AppBadge>
                <AppBadge v-if="result.instrumental" tone="info">Instrumental</AppBadge>
                <AppBadge v-if="result.album" tone="neutral" class="truncate max-w-[180px]">{{ result.album }}</AppBadge>
              </div>
            </div>
            <p class="text-sm text-ink-2 mb-3 line-clamp-3 whitespace-pre-line">{{ resultPreview(result) }}</p>
            <LyricsCredit v-for="credit in resultCredit(result)" :key="credit.url" :credit="credit" />
            <button @click="applySearchResult(result)" :disabled="isApplyingResult" type="button" class="btn btn--secondary w-full">
              <AppIcon :name="isApplyingResult ? ICONS.status.loading : 'download_done'" size="sm" :class="{ 'animate-spin': isApplyingResult }" />
              Use This
            </button>
          </div>
        </div>
      </div>
      <template #footer>
        <button type="button" class="btn btn--secondary" @click="enterManually">
          <AppIcon :name="ICONS.action.edit" size="sm" />
          Enter Lyrics Manually
        </button>
      </template>
    </BaseModal>
    
    <!-- Batch Fetch Progress Dialog -->
    <BaseModal
      :open="showBatchProgress"
      :title="batchProgress.cancelling ? 'Cancelling Lyrics Fetch' : 'Fetching Lyrics'"
      :icon="ICONS.nav.lyrics"
      size="sm"
      persistent
      hide-close
    >
      <!-- Progress Bar -->
      <div class="mb-4">
        <div class="flex items-center justify-between mb-2">
          <span class="text-sm text-ink-2">Progress</span>
          <span class="text-sm font-medium text-ink">{{ batchProgress.current }} / {{ batchProgress.total }}</span>
        </div>
        <div class="h-2 bg-elevated rounded-full overflow-hidden">
          <div class="h-full bg-accent rounded-full transition-all" :style="{ width: batchProgress.total ? (batchProgress.current / batchProgress.total * 100) + '%' : '0%' }"></div>
        </div>
      </div>

      <!-- Current Track -->
      <p class="text-sm text-ink-2 mb-4 truncate">
        {{ batchProgress.currentTrack || '—' }}
      </p>

      <!-- Stats -->
      <div class="flex items-center gap-4">
        <span class="flex items-center gap-1 text-sm text-ok">
          <AppIcon :name="ICONS.status.success" size="sm" />
          Found: {{ batchProgress.success }}
        </span>
        <span class="flex items-center gap-1 text-sm text-error">
          <AppIcon :name="ICONS.status.error" size="sm" />
          Not found: {{ batchProgress.failed }}
        </span>
        <span v-if="batchProgress.skipped > 0" class="flex items-center gap-1 text-sm text-ink-2">
          <AppIcon :name="ICONS.media.next" size="sm" />
          Skipped: {{ batchProgress.skipped }}
        </span>
      </div>
      <template #footer>
        <!-- The backend stops after the track in progress -->
        <button
          type="button"
          data-testid="batch-cancel"
          class="btn btn--secondary w-full"
          :disabled="batchProgress.cancelling"
          @click="requestCancelBatchFetch"
        >
          {{ batchProgress.cancelling ? 'Cancelling after the current track…' : 'Cancel (stops after the current track)' }}
        </button>
      </template>
    </BaseModal>
    
    <!-- Quality Report Modal -->
    <BaseModal
      :open="showQualityReport"
      class="quality-report"
      title="Lyrics Quality Report"
      :icon="ICONS.status.verified"
      size="lg"
      @close="showQualityReport = false"
    >
      <div>
        <!-- Loading -->
        <div v-if="isReportLoading" class="py-12 text-center text-ink-2 text-sm flex flex-col items-center gap-2">
          <AppIcon :name="ICONS.status.loading" size="lg" class="text-accent animate-spin" />
          Analyzing library…
        </div>

        <template v-else>
          <!-- Stats Overview -->
          <div class="grid grid-cols-3 gap-4 mb-6">
            <div class="p-4 bg-info/10 rounded-xl text-center">
              <p class="text-2xl font-bold text-info">{{ reportData.synced }}</p>
              <p class="text-xs text-ink-2 mt-1">Synced ({{ reportData.syncedPct }}%)</p>
            </div>
            <div class="p-4 bg-elevated rounded-xl text-center">
              <p class="text-2xl font-bold text-ink-2">{{ reportData.unsynced }}</p>
              <p class="text-xs text-ink-2 mt-1">Unsynced ({{ reportData.unsyncedPct }}%)</p>
            </div>
            <div class="p-4 bg-error/10 rounded-xl text-center">
              <p class="text-2xl font-bold text-error">{{ reportData.none }}</p>
              <p class="text-xs text-ink-2 mt-1">No Lyrics ({{ reportData.nonePct }}%)</p>
            </div>
          </div>

          <!-- Sync Level Breakdown -->
          <div class="mb-6" v-if="reportData.withLyrics > 0">
            <SectionHeading class="font-semibold text-ink mb-3">Sync Level Breakdown</SectionHeading>
            <div class="space-y-2">
              <div class="flex items-center justify-between p-3 bg-elevated rounded-lg">
                <span class="text-sm text-ink">Syllable-level</span>
                <span class="px-2 py-0.5 bg-accent-soft text-accent text-xs font-medium rounded">{{ reportData.syllable }} tracks</span>
              </div>
              <div class="flex items-center justify-between p-3 bg-elevated rounded-lg">
                <span class="text-sm text-ink">Word-level</span>
                <span class="px-2 py-0.5 bg-info/10 text-info text-xs font-medium rounded">{{ reportData.word }} tracks</span>
              </div>
              <div class="flex items-center justify-between p-3 bg-elevated rounded-lg">
                <span class="text-sm text-ink">Line-level</span>
                <span class="px-2 py-0.5 bg-ok/10 text-ok text-xs font-medium rounded">{{ reportData.line }} tracks</span>
              </div>
              <div class="flex items-center justify-between p-3 bg-elevated rounded-lg">
                <span class="text-sm text-ink">Embedded in file</span>
                <span class="px-2 py-0.5 bg-info/10 text-info text-xs font-medium rounded">{{ lyricsStats.embedded_lyrics }} tracks</span>
              </div>
            </div>
          </div>

          <!-- Issues Found -->
          <div class="mb-6">
            <SectionHeading class="font-semibold text-ink mb-3">Issues Found</SectionHeading>
            <div class="space-y-2">
              <button @click="filterByIssue('invalid-ts')" :disabled="reportData.invalidTs === 0" class="w-full flex items-center justify-between p-3 bg-warn/5 border border-warn/20 rounded-lg hover:bg-warn/10 transition-colors disabled:opacity-40 disabled:cursor-default">
                <span class="text-sm text-ink">Invalid or out-of-order timestamps (LRC)</span>
                <span class="px-2 py-0.5 bg-warn/10 text-warn text-xs font-medium rounded">{{ reportData.invalidTs }} tracks</span>
              </button>
              <button @click="filterByIssue('missing-ts')" :disabled="reportData.missingTs === 0" class="w-full flex items-center justify-between p-3 bg-warn/5 border border-warn/20 rounded-lg hover:bg-warn/10 transition-colors disabled:opacity-40 disabled:cursor-default">
                <span class="text-sm text-ink">Marked as synced but with no valid timestamps</span>
                <span class="px-2 py-0.5 bg-warn/10 text-warn text-xs font-medium rounded">{{ reportData.missingTs }} tracks</span>
              </button>
              <button @click="filterByIssue('not-embedded')" :disabled="reportData.notEmbedded === 0" class="w-full flex items-center justify-between p-3 bg-warn/5 border border-warn/20 rounded-lg hover:bg-warn/10 transition-colors disabled:opacity-40 disabled:cursor-default">
                <span class="text-sm text-ink">Downloaded with lyrics not yet embedded in the FLAC</span>
                <span class="px-2 py-0.5 bg-warn/10 text-warn text-xs font-medium rounded">{{ reportData.notEmbedded }} tracks</span>
              </button>
            </div>
          </div>

          <!-- Recommendations -->
          <div>
            <SectionHeading class="font-semibold text-ink mb-3">Recommendations</SectionHeading>
            <div class="space-y-3">
              <div class="flex items-center gap-3 p-3 bg-info/5 border border-info/20 rounded-lg">
                <span class="material-symbols-outlined text-info">download</span>
                <span class="text-sm text-ink flex-1">Fetch lyrics for {{ reportData.none }} tracks without lyrics</span>
                <button @click="runFetchMissing()" :disabled="reportData.none === 0 || isRunningAction" class="px-3 py-2 bg-accent text-on-accent rounded-lg text-xs font-medium hover:bg-accent-hover transition-colors disabled:opacity-40">Run</button>
              </div>
              <div class="flex items-center gap-3 p-3 bg-accent-soft border border-accent/20 rounded-lg">
                <span class="material-symbols-outlined text-accent">upgrade</span>
                <span class="text-sm text-ink flex-1">Upgrade {{ reportData.unsynced }} tracks to synced lyrics</span>
                <button @click="runUpgradeUnsynced()" :disabled="reportData.unsynced === 0 || isRunningAction" class="px-3 py-2 bg-accent text-on-accent rounded-lg text-xs font-medium hover:bg-accent-hover transition-colors disabled:opacity-40">Run</button>
              </div>
              <div class="flex items-center gap-3 p-3 bg-info/5 border border-info/20 rounded-lg">
                <span class="material-symbols-outlined text-info">save</span>
                <span class="text-sm text-ink flex-1">Embed {{ reportData.notEmbedded }} lyrics into their files</span>
                <button @click="embedAllEligible()" :disabled="reportData.notEmbedded === 0 || isRunningAction" class="px-3 py-2 bg-accent text-on-accent rounded-lg text-xs font-medium hover:bg-accent-hover transition-colors disabled:opacity-40">Run</button>
              </div>
              <div class="flex items-center gap-3 p-3 bg-info/5 border border-info/20 rounded-lg" data-testid="lyrics-cleanup">
                <span class="material-symbols-outlined text-info" aria-hidden="true">cleaning_services</span>
                <span class="text-sm text-ink flex-1">
                  Clean saved lyrics: title lines, credits, stray HTML codes and impossible times
                  <span class="block text-xs text-ink-2 mt-0.5" role="status">{{ cleanupStatus }}</span>
                </span>
                <button @click="runCleanup()" :disabled="reportData.withLyrics === 0 || isRunningAction" class="px-3 py-2 bg-accent text-on-accent rounded-lg text-xs font-medium hover:bg-accent-hover transition-colors disabled:opacity-40">Run</button>
              </div>
            </div>
          </div>
        </template>
      </div>
      <template #footer>
        <button type="button" class="btn btn--secondary" @click="showQualityReport = false">Close</button>
        <button
          type="button"
          class="btn btn--primary"
          :disabled="isRunningAction"
          @click="autoFixAll"
        >
          <AppIcon :name="isRunningAction ? ICONS.status.loading : ICONS.library.autoFix" size="sm" :class="{ 'animate-spin': isRunningAction }" />
          {{ isRunningAction ? 'Running…' : 'Auto-Fix All' }}
        </button>
      </template>
    </BaseModal>
    
    <!-- Provider Settings Panel -->
    <BaseModal
      :open="showProviderSettings"
      class="provider-settings"
      title="Lyrics Sources"
      :icon="ICONS.nav.lyrics"
      @close="showProviderSettings = false"
    >
      <div>
        <!-- Provider List -->
        <div class="mb-6">
          <SectionHeading class="text-sm font-medium text-ink mb-3">Priority Order (first = highest priority)</SectionHeading>
          <div class="provider-list space-y-2">
            <div v-for="(provider, pi) in providers" :key="provider.provider_id" class="flex items-center gap-2 p-3 bg-elevated rounded-lg">
              <div class="flex flex-col gap-0.5">
                <button @click="moveProvider(pi, -1)" :disabled="pi === 0" class="p-0.5 text-ink-3 hover:text-accent disabled:opacity-30" title="Move up priority">
                  <span class="material-symbols-outlined text-[16px]">arrow_drop_up</span>
                </button>
                <button @click="moveProvider(pi, 1)" :disabled="pi === providers.length - 1" class="p-0.5 text-ink-3 hover:text-accent disabled:opacity-30" title="Move down priority">
                  <span class="material-symbols-outlined text-[16px]">arrow_drop_down</span>
                </button>
              </div>
              <ServiceLogo :service="provider.provider_id" size="md" />
              <div class="flex-1 min-w-0">
                <p class="text-sm font-medium text-ink">{{ provider.provider_name }}</p>
                <p class="text-xs text-ink-2">#{{ provider.priority }} · {{ provider.sync_level }}</p>
              </div>
              <button v-if="provider.test_supported" @click="testProvider(provider)" :disabled="testingProviderId === provider.provider_id" class="min-h-8 px-2 py-1 rounded text-xs font-medium transition-colors flex items-center gap-1"
                :class="testResults[provider.provider_id] === true ? 'bg-ok/10 text-ok' : testResults[provider.provider_id] === false ? 'bg-error/10 text-error' : 'bg-elevated text-ink-2 hover:bg-highest'"
                title="Test provider connection">
                <span :class="['material-symbols-outlined text-[12px]', testingProviderId === provider.provider_id && 'animate-spin']">
                  {{ testingProviderId === provider.provider_id ? 'progress_activity' : testResults[provider.provider_id] === true ? 'check_circle' : testResults[provider.provider_id] === false ? 'cancel' : 'network_check' }}
                </span>
                Test
              </button>
              <button role="switch" :aria-checked="provider.enabled" @click="toggleProvider(provider)" class="target-min relative inline-flex items-center justify-center shrink-0">
                <span :class="['relative inline-flex items-center h-5 w-9 rounded-full transition-colors', provider.enabled ? 'bg-accent' : 'bg-line']">
                  <span :class="['inline-block w-4 h-4 bg-surface rounded-full shadow transition-transform', provider.enabled ? 'translate-x-4' : 'translate-x-0.5']"></span>
                </span>
              </button>
            </div>
            <p v-if="providers.length === 0" class="text-xs text-ink-2 italic">No providers configured in the database.</p>
          </div>
        </div>

        <!-- Preferences -->
        <div class="mb-6" v-if="providerForm">
          <SectionHeading class="text-sm font-medium text-ink mb-3">Preferences</SectionHeading>
          <div class="grid grid-cols-2 gap-3">
            <div>
              <label :for="`${formId}-preferred-language`" class="form-label">Preferred language</label>
              <select :id="`${formId}-preferred-language`" v-model="providerForm.preferred_language" class="form-field">
                <option v-for="opt in lyricsSettingsOptions.languageOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</option>
              </select>
            </div>
            <div>
              <label :for="`${formId}-min-sync-level`" class="form-label">Minimum sync level</label>
              <select :id="`${formId}-min-sync-level`" v-model="providerForm.min_sync_level" class="form-field">
                <option v-for="opt in lyricsSettingsOptions.syncLevelOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</option>
              </select>
            </div>
            <div>
              <label :for="`${formId}-storage-format`" class="form-label">Storage format</label>
              <select :id="`${formId}-storage-format`" v-model="providerForm.storage_format" class="form-field">
                <option v-for="opt in lyricsSettingsOptions.storageFormatOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</option>
              </select>
            </div>
            <div>
              <label :for="`${formId}-retry-frequency`" class="form-label">Retry failures</label>
              <select :id="`${formId}-retry-frequency`" v-model="providerForm.retry_frequency" class="form-field" :disabled="!providerForm.retry_failed">
                <option v-for="opt in lyricsSettingsOptions.retryFrequencyOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</option>
              </select>
            </div>
          </div>
          <div class="mt-3 space-y-2">
            <label class="form-check">
              <input type="checkbox" v-model="providerForm.auto_fetch_on_import">
              <span class="text-sm text-ink">Fetch lyrics automatically on import</span>
            </label>
            <label class="form-check">
              <input type="checkbox" v-model="providerForm.retry_failed">
              <span class="text-sm text-ink">Retry tracks whose search failed</span>
            </label>
          </div>
        </div>
      </div>
      <template #footer>
        <button type="button" class="btn btn--ghost" data-testid="open-lyrics-settings" @click="openLyricsSettings">
          Open Settings &gt; Lyrics
        </button>
        <button type="button" class="btn btn--secondary" @click="showProviderSettings = false">
          Cancel
        </button>
        <button type="button" class="btn btn--primary" :disabled="isSavingProviders || !providerForm" @click="saveProviderSettings">
          <AppIcon :name="isSavingProviders ? ICONS.status.loading : ICONS.status.check" size="sm" :class="{ 'animate-spin': isSavingProviders }" />
          {{ isSavingProviders ? 'Saving…' : 'Save Settings' }}
        </button>
      </template>
    </BaseModal>
    
    <!-- Advanced Sync Editor Modal -->
    <Teleport to="body">
      <Transition name="fade">
        <!-- `data-playback-shortcuts="off"`: this editor owns Space and the
             arrows while it is open; the window playback shortcuts stay out
             (P04, #135). -->
        <div
          v-if="showSyncEditor"
          ref="syncEditorRef"
          role="dialog"
          aria-modal="true"
          aria-labelledby="lyrics-sync-editor-title"
          data-playback-shortcuts="off"
          class="sync-editor fixed inset-0 bg-base flex flex-col z-50"
          tabindex="-1"
          @keydown="onSyncEditorKeydown"
        >
          <!-- Header -->
          <div class="px-6 py-4 border-b border-line flex items-center justify-between bg-shell">
            <div class="flex items-center gap-4">
              <SectionHeading id="lyrics-sync-editor-title" class="text-lg font-semibold text-ink">Advanced Sync Editor</SectionHeading>
              <span class="text-sm text-ink-2">{{ currentTrack?.title }} - {{ currentTrack?.artist }}</span>
            </div>
            <div class="flex items-center gap-2">
              <span
                v-if="isSyncDirty"
                data-testid="sync-unsaved-indicator"
                class="inline-flex items-center gap-2 text-xs font-medium text-warn mr-2"
              >
                <span class="w-1.5 h-1.5 rounded-full bg-warn" aria-hidden="true"></span>
                Unsaved changes
              </span>
              <button @click="cancelSyncEditor" class="px-4 py-2 text-ink-2 hover:bg-elevated rounded-lg font-medium transition-colors">
                Cancel
              </button>
              <button @click="saveSyncEditor" :disabled="isSavingSync" class="px-4 py-2 bg-accent hover:bg-accent-hover text-on-accent rounded-lg font-medium transition-colors disabled:opacity-50 flex items-center gap-2">
                <span :class="['material-symbols-outlined text-[14px]', isSavingSync && 'animate-spin']">{{ isSavingSync ? 'progress_activity' : 'save' }}</span>
                Save &amp; Close
              </button>
            </div>
          </div>
          
          <!-- Timeline: las barras son decorativas, no la onda del audio (PL-69). -->
          <div
            class="waveform-display h-32 bg-shell border-b border-line relative cursor-pointer focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent"
            role="slider"
            tabindex="0"
            aria-label="Seek audio position"
            aria-valuemin="0"
            :aria-valuemax="Math.max(0, Math.round(effectiveDurationSec))"
            :aria-valuenow="Math.round(playbackPosition)"
            :aria-valuetext="`${formatClock(playbackPosition)} of ${formatClock(effectiveDurationSec)}`"
            title="Click or use arrow keys to seek. The bars are decorative, not the audio waveform."
            @click="seekFromWaveform($event)"
            @keydown="handleWaveformKeydown"
          >
            <div aria-hidden="true" class="absolute inset-x-0 top-0 bottom-6 flex items-end gap-0.5 px-2">
              <div v-for="(h, i) in waveformBars" :key="i" class="flex-1 bg-accent/40 rounded-t pointer-events-none" :style="{ height: h + '%' }"></div>
            </div>
            <!-- Timestamp markers -->
            <div
              v-for="(entry, i) in markedSyncEntries"
              :key="'m' + i"
              class="absolute bottom-6 w-0.5 h-4 bg-accent pointer-events-none"
              :style="{ left: linePct(entry.line.t) + '%' }"
            ></div>
            <!-- Playhead -->
            <div class="absolute top-0 bottom-6 w-0.5 bg-accent pointer-events-none" :style="{ left: linePct(playbackPosition) + '%' }"></div>
            <!-- Time ruler -->
            <div class="absolute bottom-0 left-0 right-0 h-6 flex items-center px-4 pointer-events-none">
              <span v-for="t in waveRulerTicks" :key="t" class="flex-1 text-center text-label-sm text-ink-2 tabular-nums">{{ formatClock(t) }}</span>
            </div>
          </div>
          
          <!-- Main Content -->
          <div class="flex-1 flex overflow-hidden">
            <!-- Timestamp Editor -->
            <div class="timestamp-editor flex-1 overflow-y-auto custom-scrollbar bg-shell p-6">
              <div class="space-y-2 max-w-2xl mx-auto">
                <div 
                  v-for="(line, index) in syncLines" 
                  :key="index"
                  @click="syncSelectedIdx = index"
                  :class="['relative flex items-center gap-3 p-3 rounded-lg transition-colors group cursor-pointer', syncSelectedIdx === index ? 'bg-accent-soft ring-1 ring-accent/40' : 'hover:bg-elevated']"
                >
                  <StretchedButton
                    :label="`Select sync line ${index + 1}`"
                    rounded-class="rounded-lg"
                  />
                  <span class="w-6 text-center text-xs text-ink-2">{{ index + 1 }}</span>
                  <input 
                    type="text" 
                    :value="line.t !== null ? formatClock(line.t) : '—'"
                    :aria-label="`Timestamp for line ${index + 1}`"
                    @change="onSyncTimeInput(index, ($event.target as HTMLInputElement).value)"
                    class="relative z-10 w-24 px-2 py-1 bg-elevated border border-line rounded text-sm font-mono text-accent-ink text-center focus-visible:focus-ring"
                  >
                  <input 
                    type="text" 
                    v-model="line.text"
                    :aria-label="`Lyric text for line ${index + 1}`"
                    class="relative z-10 flex-1 px-3 py-1 bg-elevated border border-line rounded text-sm text-ink focus-visible:focus-ring"
                  >
                  <button type="button" @click.stop="markLineAtPlayhead(index)" class="relative z-10 p-2 text-ink-2 hover:text-accent hover:bg-elevated rounded transition-colors opacity-0 group-hover:opacity-100 focus-visible:opacity-100" title="Mark at current position (Space)" :aria-label="`Mark line ${index + 1} at current position`">
                    <span class="material-symbols-outlined text-[18px]" aria-hidden="true">play_arrow</span>
                  </button>
                  <button type="button" @click.stop="clearLineTimestamp(index)" class="relative z-10 p-2 text-ink-2 hover:text-error hover:bg-elevated rounded transition-colors opacity-0 group-hover:opacity-100 focus-visible:opacity-100" title="Remove timestamp" :aria-label="`Remove timestamp for line ${index + 1}`">
                    <span class="material-symbols-outlined text-[18px]" aria-hidden="true">delete</span>
                  </button>
                </div>
                <button @click="addSyncLine" class="w-full py-2 border border-dashed border-line-control rounded-lg text-ink-2 hover:text-accent hover:border-accent transition-colors flex items-center justify-center gap-2">
                  <span class="material-symbols-outlined text-[18px]">add</span>
                  Add Line
                </button>
              </div>
            </div>
            
            <!-- Tools Sidebar -->
            <div class="w-64 border-l border-line bg-shell p-4 overflow-y-auto custom-scrollbar">
              <SectionHeading :level="3" class="text-sm font-medium text-ink-2 mb-4">Tools</SectionHeading>
              <div class="space-y-2">
                <div class="flex items-center gap-2">
                  <input v-model.number="shiftSeconds" type="number" step="0.1" aria-label="Shift timestamps in seconds" class="w-20 px-2 py-2 bg-elevated border border-line rounded text-sm text-ink text-center focus-visible:focus-ring">
                  <button @click="shiftAllTimestamps" class="flex-1 flex items-center gap-2 px-3 py-2 bg-info/10 text-info hover:bg-info/20 rounded-lg text-sm font-medium transition-colors">
                    <span class="material-symbols-outlined text-[18px]">schedule</span>
                    Shift all
                  </button>
                </div>
                <button @click="snapToGrid" class="w-full flex items-center gap-2 px-3 py-2 bg-ok/10 text-ok hover:bg-ok/20 rounded-lg text-sm font-medium transition-colors">
                  <span class="material-symbols-outlined text-[18px]">grid_on</span>
                  Snap to grid (0.5s)
                </button>
                <button @click="validateSyncTiming" class="w-full flex items-center gap-2 px-3 py-2 bg-warn/10 text-warn hover:bg-warn/20 rounded-lg text-sm font-medium transition-colors">
                  <span class="material-symbols-outlined text-[18px]">verified</span>
                  Validate timing
                </button>
                <button @click="clearAllTimestamps" class="w-full flex items-center gap-2 px-3 py-2 bg-error/10 text-error hover:bg-error/20 rounded-lg text-sm font-medium transition-colors">
                  <span class="material-symbols-outlined text-[18px]">backspace</span>
                  Clear timestamps
                </button>
              </div>
              
              <SectionHeading :level="3" class="text-sm font-medium text-ink-2 mt-6 mb-3">Keyboard Shortcuts</SectionHeading>
              <div class="space-y-2 text-xs">
                <div class="flex justify-between text-ink-2">
                  <span>Mark timestamp</span>
                  <span class="text-ink font-medium">Space</span>
                </div>
                <div class="flex justify-between text-ink-2">
                  <span>Next line</span>
                  <span class="text-ink font-medium">Enter</span>
                </div>
                <div class="flex justify-between text-ink-2">
                  <span>Remove last mark</span>
                  <span class="text-ink font-medium">Backspace</span>
                </div>
                <div class="flex justify-between text-ink-2">
                  <span>Navigate</span>
                  <span class="text-ink font-medium">↑↓</span>
                </div>
                <div class="flex justify-between text-ink-2">
                  <span>Save</span>
                  <span class="text-ink font-medium">Ctrl+S</span>
                </div>
              </div>

              <p class="mt-6 text-label-sm text-ink-2 leading-relaxed">
                Mark each line with Space while the downloaded track plays. If nothing is playing, marks use the current player position.
              </p>
            </div>
          </div>
          
          <!-- Playback Controls -->
          <div class="px-6 py-4 border-t border-line bg-shell flex items-center gap-4">
            <button @click="togglePlayback" class="p-3 bg-accent hover:bg-accent-hover text-on-accent rounded-full transition-colors">
              <span class="material-symbols-outlined text-[24px]">{{ isPlayingAudio ? 'pause' : 'play_arrow' }}</span>
            </button>
            <div class="flex-1">
              <SeekBar
                :value="playbackPosition"
                :max="effectiveDurationSec"
                label="Playback position"
                @seek="seekSelected"
              />
            </div>
            <span class="text-sm font-mono text-ink-2 w-24 text-right">{{ currentTimeLabel }} / {{ totalTimeLabel }}</span>
            <div class="flex items-center gap-2">
              <button v-for="r in [0.5, 1, 1.5]" :key="r" type="button" :aria-pressed="playbackRateValue === r" :class="['min-h-8 px-2 py-1 rounded text-xs font-medium transition-colors', playbackRateValue === r ? 'bg-accent text-on-accent' : 'text-ink-2 hover:text-ink']" @click="player.setRate(r)">{{ r }}x</button>
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>
    
    <!-- Lyrics History Panel -->
    <BaseModal
      :open="showLyricsHistory"
      class="lyrics-history"
      title="Saved Versions"
      :icon="ICONS.status.history"
      @close="showLyricsHistory = false"
    >
      <div class="space-y-3" data-testid="lyrics-version-list">
        <p v-if="trackVersions.length === 0" class="text-sm text-ink-2 italic text-center py-6">
          This track has only one stored version (or none).
        </p>
        <div
          v-for="version in versionsByQuality"
          :key="version.id"
          data-testid="lyrics-version-row"
          :class="['p-4 border rounded-xl transition-colors', version.active ? 'border-accent/60 bg-accent-tint' : 'border-line hover:border-accent']"
        >
          <div class="flex items-start justify-between gap-2 mb-2">
            <div class="flex flex-wrap items-center gap-2 min-w-0">
              <ServiceLogo v-if="hasServiceLogo(version.provider_id)" :service="version.provider_id" size="sm" />
              <span class="text-sm font-medium text-ink truncate" :title="version.provider_id">
                {{ versionSourceLabel(version) }}
              </span>
              <AppBadge :tone="version.format === 'lrc' || version.format === 'ttml' ? 'info' : 'neutral'">{{ version.format }} · {{ syncLevelLabel(version.sync_level) }}</AppBadge>
              <AppBadge tone="ok" class="uppercase" :title="version.language ?? 'und'">
                {{ version.language ?? 'und' }}
              </AppBadge>
              <AppBadge v-if="version.pinned" data-testid="version-pinned" tone="warn" :icon="ICONS.library.pin">Pinned</AppBadge>
              <AppBadge v-if="version.active" data-testid="version-active" tone="accent">Current</AppBadge>
            </div>
            <span class="text-xs text-ink-2 shrink-0">{{ version.obtained_at?.slice(0, 19).replace('T', ' ') }}</span>
          </div>
          <button
            v-if="version.pinned"
            type="button"
            data-testid="unpin-version"
            :disabled="isPinningVersion"
            @click="unpinVersion(version)"
            class="btn btn--secondary btn--compact w-full"
          >
            Unpin (use the rule)
          </button>
          <button
            v-else
            type="button"
            data-testid="pin-version"
            :disabled="isPinningVersion"
            @click="pinVersion(version)"
            class="btn btn--primary btn--compact w-full"
          >
            Pin this version
          </button>
        </div>
      </div>
    </BaseModal>
    <!-- S202: Karaoke refetch dialog (LY-03: background-capable) -->
    <BaseModal
      :open="showKaraokeDialog"
      class="karaoke-dialog"
      title="Re-check lyrics (Karaoke)"
      :icon="ICONS.nav.lyrics"
      size="sm"
      close-label="Close window (the process continues if running)"
      @close="showKaraokeDialog = false"
    >
      <div class="space-y-4">
        <p class="form-hint leading-relaxed">
          Re-request lyrics even for tracks that already have them, prioritizing karaoke level (word by word).
          Existing word-synced lyrics are never replaced with a worse version: they are only improved or left unchanged.
        </p>

        <div class="space-y-2" v-if="!isKaraokeRunning && !karaokeResult">
          <label class="form-check">
            <input type="radio" value="downloaded" v-model="karaokeScope"> Downloaded tracks only
          </label>
          <label class="form-check">
            <input type="radio" value="all" v-model="karaokeScope"> Whole library
          </label>
        </div>

        <!-- Live progress -->
        <div v-if="isKaraokeRunning">
          <div class="flex items-center justify-between mb-2 text-sm">
            <span class="text-ink-2">Progress</span>
            <span class="font-medium text-ink">{{ karaokeProgress.current }} / {{ karaokeProgress.total }}</span>
          </div>
          <div class="h-2 bg-elevated rounded-full overflow-hidden">
            <div class="h-full bg-accent rounded-full transition-all" :style="{ width: karaokeProgress.total ? (karaokeProgress.current / karaokeProgress.total * 100) + '%' : '0%' }"></div>
          </div>
          <p class="mt-3 text-sm text-ink-2 truncate">{{ karaokeProgress.currentTrack || '—' }}</p>
          <p v-if="karaokeProgress.message" class="mt-1 text-xs text-ink-2">{{ karaokeProgress.message }}</p>
        </div>

        <!-- Honest final summary -->
        <div v-if="karaokeResult" class="karaoke-summary grid grid-cols-2 gap-2 text-xs">
          <span>Checked: <b>{{ karaokeResult.checked }}</b></span>
          <span class="text-accent">Upgraded to word: <b>{{ karaokeResult.upgraded_to_word }}</b></span>
          <span>Other improvements: <b>{{ karaokeResult.upgraded_other }}</b></span>
          <span>Filled (had none): <b>{{ karaokeResult.filled_from_missing }}</b></span>
          <span>Already optimal: <b>{{ karaokeResult.kept }}</b></span>
          <span class="text-error">Rejected as worse: <b>{{ karaokeResult.downgraded_rejected }}</b></span>
          <span class="text-error">Failed: <b>{{ karaokeResult.failed }}</b></span>
          <span>No FLAC embed: <b>{{ karaokeResult.embed_skipped }}</b></span>
          <span v-if="karaokeResult.cancelled" class="col-span-2 text-warn">Process cancelled by the user.</span>
        </div>
      </div>
      <template #footer>
        <button
          v-if="isKaraokeRunning"
          type="button"
          class="btn btn--ghost"
          title="Continue in the background"
          @click="showKaraokeDialog = false"
        >
          <AppIcon :name="ICONS.action.hide" size="sm" />
          Background
        </button>
        <button v-if="isKaraokeRunning" type="button" class="btn btn--secondary" @click="cancelKaraokeRefetchAction">
          Cancel process
        </button>
        <button v-if="!isKaraokeRunning" type="button" class="btn btn--primary" data-testid="karaoke-run" @click="runKaraokeRefetch">
          {{ karaokeResult ? 'Re-run check' : 'Run' }}
        </button>
      </template>
    </BaseModal>

    <!-- LY-12: Delete confirmation modal -->
    <BaseModal
      :open="showDeleteConfirmModal"
      class="delete-lyrics-modal"
      role="alertdialog"
      title="Delete track lyrics?"
      :icon="ICONS.status.warning"
      size="sm"
      @close="showDeleteConfirmModal = false"
    >
      <p class="text-sm text-ink-2 mb-3 leading-relaxed">
        This action only deletes the lyrics stored in the database for <strong class="text-ink">{{ currentTrack?.title }}</strong>.
      </p>
      <div class="notice-banner">
        <AppIcon :name="ICONS.status.info" size="sm" class="shrink-0" />
        <span>The downloaded audio file and the track in your library <strong>will be kept intact</strong>.</span>
      </div>
      <template #footer>
        <button type="button" class="btn btn--secondary" @click="showDeleteConfirmModal = false">
          Cancel
        </button>
        <button
          type="button"
          class="btn btn--danger-solid"
          data-testid="confirm-delete-lyrics-btn"
          @click="executeDeleteTrackLyrics"
        >
          <AppIcon :name="ICONS.action.delete" size="sm" />
          Delete lyrics only
        </button>
      </template>
    </BaseModal>

    </div>
  </div>
</template>

<script setup lang="ts">
import { rangeIds } from '@/utils/rangeSelection'
import { nextFormId } from '@/utils/formId'

const formId = nextFormId('lyrics-view')
import PageHeader from '@/components/ui/PageHeader.vue'
import SectionHeading from '@/components/ui/SectionHeading.vue'
import { useDensity } from '@/composables/useDensity'
import { useFocusTrap } from '@/composables/useFocusTrap'
import { DENSITY_ROW_HEIGHTS } from '@/design/system'
import ServiceLogo from '@/components/ui/ServiceLogo.vue'
import { hasServiceLogo } from '@/utils/serviceLogos'
import AppBadge from '@/components/ui/AppBadge.vue'
import ExplicitBadge from '@/components/ui/ExplicitBadge.vue'
import SelectionBar from '@/components/ui/SelectionBar.vue'
import { isSelectAllShortcut } from '@/utils/selectAllShortcut'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import ScrollRegion from '@/components/ui/ScrollRegion.vue'
import StretchedButton from '@/components/ui/StretchedButton.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import SeekBar from '@/components/ui/SeekBar.vue'
import { ref, shallowRef, computed, onMounted, onUnmounted, nextTick, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import FilterBar, { type FilterOption } from '@/components/ui/FilterBar.vue'
import { ICONS } from '@/design/icons'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { libraryApi } from '../api/library'
import { lyricsApi, type KaraokeRefetchResult } from '../api/lyrics'
import { parseTokenDocument, validateTokenDocument, serializeTokenDocument, tokenDocumentChanged, type TokenDocument } from '../api/lyricTokens'
import { settingsApi } from '../api/settings'
import { toolsApi } from '../api/tools'
import { TauriEvents } from '@/api/tauri'
import { formatUserError } from '@/api/errorCatalog'
import { usePlayer } from '../composables/usePlayer'
import { useGlobalTasks } from '../composables/useGlobalTasks'
import LyricsTypeBadge from '../components/LyricsTypeBadge.vue'
import { useLyricsSettings } from '../composables/useLyricsSettings'
import { syncLevelLabel } from '../utils/lyricsType'
import { formatClock, lrcOffsetSec } from '../utils/lrcParser'
import { formatClock as formatPlaybackClock } from '@/utils/clock'
import { formatTrackDuration } from '@/utils/playerTrack'
import { buildLyricsDocument, INSTRUMENTAL_LABEL, isInstrumentalLyrics, textDirection } from '../utils/lyricsPresentation'
import { lineWithBacking, ttmlCredit } from '../utils/ttmlParser'
import LyricsCredit from '../components/player/LyricsCredit.vue'
import { orderVersionsByQuality } from '../utils/lyricsVersionChoice'
import type { LibraryTrack, Lyrics, LyricsCleanupTotals, LyricsConfig, LyricsProviderSetting, LyricsSearchResult, LyricsVersion } from '../api/types'
import { confirm, useToast } from '@/composables/useToast'
import {
  normalizeMultilineText,
  normalizeText,
  useUnsavedChangesGuard,
} from '@/composables/useUnsavedChangesGuard'
import { formatActionError, reportActionError } from '@/composables/useActionError'

// ==============================================
// SEARCH AND FILTER
// ==============================================

const searchQuery = ref('')
const filterType = ref('all')
const lyricsFilterTabs: FilterOption[] = [
  { value: 'all', label: 'All', icon: ICONS.system.batches, testid: 'lyrics-filter-all' },
  { value: 'synced', label: 'Synced', icon: ICONS.status.success, testid: 'lyrics-filter-synced' },
  { value: 'unsynced', label: 'Unsynced', icon: ICONS.status.scheduled, testid: 'lyrics-filter-unsynced' },
  { value: 'none', label: 'No lyrics', icon: ICONS.status.warningOutline, testid: 'lyrics-filter-none' },
  { value: 'downloaded', label: 'Downloaded', icon: ICONS.sync.downloaded, testid: 'lyrics-filter-downloaded' },
  { value: 'invalid-ts', label: 'Timestamp issues', icon: ICONS.status.duration, testid: 'lyrics-filter-invalid-ts' },
]

// Selection
const selectedTrackId = ref<number | null>(null)
const selectedTracks = ref<number[]>([])
const activeListeners = new Set<UnlistenFn>()

// UI State
const isEditing = ref(false)
const showTimestamps = ref(false)
const showDeleteConfirmModal = ref(false)
const globalTasks = useGlobalTasks()
const autoScroll = ref(true)
const showFetchDialog = ref(false)
// S192: transient error banner for the file-association flow
const importError = ref<string | null>(null)
const showBatchProgress = ref(false)
const isLoading = ref(false)
const isFetching = ref(false)

// Additional UI State for modals
const showQualityReport = ref(false)
const showProviderSettings = ref(false)
const showSyncEditor = ref(false)
const syncEditorRef = ref<HTMLElement | null>(null)
useFocusTrap(syncEditorRef, showSyncEditor)
const showLyricsHistory = ref(false)
const showFetchDropdown = ref(false)
const showExportDropdown = ref(false)

// Inline feedback banner (single-slot, auto-dismissed)
const actionMessage = ref<string | null>(null)
const actionMessageType = ref<'success' | 'error' | 'info'>('info')
let actionTimer: ReturnType<typeof setTimeout> | null = null
const lyricsToast = useToast()
function notify(message: string, type: 'success' | 'error' | 'info' = 'info'): void {
  // X-30: los errores van al aviso de la app, que no se cierra solo, deja
  // seleccionar el texto y tiene «Copy full message». El banner propio se
  // queda para éxitos e información.
  if (type === 'error') {
    lyricsToast.error('Lyrics', message)
    return
  }
  actionMessage.value = message
  actionMessageType.value = type
  if (actionTimer) clearTimeout(actionTimer)
  actionTimer = setTimeout(() => { actionMessage.value = null }, 5000)
}

// Audio playback via the usePlayer singleton (native player engine)
const player = usePlayer()
const isPlayingAudio = computed(() => player.isPlaying.value)
const playbackRateValue = computed(() => player.playbackRate.value)
const playerTrackId = computed(() => {
  const id = player.current.value?.id
  return id !== undefined && id > 0 ? id : null
})
// PL-36: el reloj del reproductor solo vale para la pista seleccionada si es la
// que suena. Antes la vista resaltaba B con el tiempo de A y tocar una línea
// de B movía A.
const isSelectedPlaying = computed(() =>
  playerTrackId.value !== null && playerTrackId.value === selectedTrackId.value,
)
const playbackPosition = computed(() => (isSelectedPlaying.value ? player.positionSec.value : 0))

// Real data refs
const tracks = ref<LibraryTrack[]>([])
const route = useRoute()
const currentLyrics = ref<Lyrics | null>(null)
const lyricsStats = ref({
  total_tracks: 0,
  with_lyrics: 0,
  synced_lyrics: 0,
  embedded_lyrics: 0,
  syllable_tracks: 0,
  word_tracks: 0,
  line_tracks: 0,
})

// Derived coverage counters for the stats strip
const unsyncedCount = computed(() => Math.max(0, lyricsStats.value.with_lyrics - lyricsStats.value.synced_lyrics))
const noLyricsCount = computed(() => Math.max(0, lyricsStats.value.total_tracks - lyricsStats.value.with_lyrics))

// ==============================================
// LRC PARSING / SERIALIZATION UTILITIES
// ==============================================

interface ParsedLine { t: number; label: string; text: string }

const TIMESTAMP_RE = /\[(\d{1,3}):(\d{2})(?:[.:](\d{1,3}))?\]/g

/** Parses every `[mm:ss.xx] text` pair; multiple timestamps per line are expanded. */
function parseLrc(content: string): ParsedLine[] {
  const out: ParsedLine[] = []
  for (const raw of (content ?? '').split(/\r?\n/)) {
    TIMESTAMP_RE.lastIndex = 0
    const stamps: number[] = []
    let m: RegExpExecArray | null
    while ((m = TIMESTAMP_RE.exec(raw)) !== null) {
      const mm = parseInt(m[1], 10)
      const ss = parseInt(m[2], 10)
      // Fraction digits vary (1–3); normalize to milliseconds first.
      const fracRaw = m[3] ?? ''
      const fracMs = parseInt((fracRaw || '0').padEnd(3, '0').slice(0, 3), 10)
      stamps.push(mm * 60 + ss + fracMs / 1000)
    }
    if (stamps.length === 0) continue
    const text = raw.replace(TIMESTAMP_RE, '').trim()
    for (const t of stamps) {
      out.push({ t, label: formatClock(t), text })
    }
  }
  out.sort((a, b) => a.t - b.t)
  return out
}

/** Word timings (`<mm:ss.xx>`) of enhanced LRC. */
const WORD_TIMESTAMP_RE = /<(\d{1,3}):(\d{2})(?:[.:](\d{1,3}))?>/g
/** LRC header tags (`[ar:…]`, `[offset:…]`): not lyrics, but saving keeps them. */
// Solo las etiquetas conocidas: «[Chorus: All]» es parte de la letra.
const HEADER_TAG_RE = /^\s*\[(?:ar|ti|al|au|by|offset|length|re|ve|tool|la|#):[^\]]*\]\s*$/i

function stripTimestamps(content: string): string {
  return (content ?? '')
    .split(/\r?\n/)
    .map(l => l.replace(TIMESTAMP_RE, '').trim())
    .filter(l => l.length > 0 && !/^\[[a-z]+:/i.test(l))
    .join('\n')
}

/** Detects structural LRC problems: malformed stamps and non-monotonic order. */
function analyzeLrc(content: string): { valid: boolean; problems: string[] } {
  const problems: string[] = []
  const lines = (content ?? '').split(/\r?\n/)
  let prev = -1
  let stamped = 0
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]
    if (!/\[\d/.test(line)) continue
    const parsed = parseLrc(line)
    if (parsed.length === 0) {
      problems.push(`Line ${i + 1}: malformed timestamp`)
      continue
    }
    stamped++
    for (const p of parsed) {
      if (p.t < prev) {
        problems.push(`Line ${i + 1}: timestamp goes backwards (${p.label})`)
        break
      }
      prev = p.t
    }
  }
  return { valid: problems.length === 0, problems }
}

/** True when the payload looks like a TTML document. */
function isTtml(content: string): boolean {
  const c = (content ?? '').trimStart().slice(0, 400).toLowerCase()
  return c.startsWith('<?xml') || c.includes('<tt ') || c.includes('<ttml')
}

function detectFormat(content: string): 'lrc' | 'plain' | 'ttml' {
  if (isTtml(content)) return 'ttml'
  if (parseLrc(content).length > 0) return 'lrc'
  return 'plain'
}

function buildTtml(lines: string[]): string {
  const esc = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
  const body = lines.map(l => `      <p begin="unknown">${esc(l)}</p>`).join('\n')
  return `<?xml version="1.0" encoding="UTF-8"?>\n<tt xmlns="http://www.w3.org/ns/ttml">\n  <body>\n    <div>\n${body}\n    </div>\n  </body>\n</tt>\n`
}

function safeFileName(s: string): string {
  return (s || 'unknown').replace(/[\\/:*?"<>|]/g, '_').slice(0, 120)
}

// ==============================================
// FILTERED TRACK LIST
// ==============================================

const filteredTracks = computed(() => {
  let result = [...tracks.value]
  
  // X-10: el texto ya lo filtra el servidor (título, artista o álbum, sin
  // acentos); repetirlo aquí quitaba aciertos válidos.
  switch (filterType.value) {
    case 'synced':
      result = result.filter(t => mapLyricsType(t.lyrics_type) === 'synced')
      break
    case 'unsynced':
      result = result.filter(t => ['unsynced', 'instrumental'].includes(mapLyricsType(t.lyrics_type)))
      break
    case 'none':
      result = result.filter(t => mapLyricsType(t.lyrics_type) === 'none')
      break
    case 'downloaded':
      result = result.filter(t => t.download_status === 'downloaded')
      break
    case 'invalid-ts':
      result = result.filter(t => invalidTimestampTrackIds.value.has(t.id))
      break
    case 'missing-ts':
      result = result.filter(t => missingTimestampTrackIds.value.has(t.id))
      break
    case 'not-embedded':
      result = result.filter(t => notEmbeddedTrackIds.value.has(t.id))
      break
  }
  
  return result
})

// Same fixed-height spacer/window/overscan pattern as the Downloads queue.
// Row height follows Cozy/Compact; art and padding shrink with it in the template.
const { density } = useDensity()
const trackRowHeight = computed(() => DENSITY_ROW_HEIGHTS.lyricsTrack[density.value])
const TRACK_OVERSCAN = 10
const trackListRef = ref<HTMLElement | null>(null)
const trackScrollTop = ref(0)
const trackViewportHeight = ref(520)

const totalTrackHeight = computed(() => filteredTracks.value.length * trackRowHeight.value)
const trackStartIndex = computed(() => Math.max(0, Math.floor(trackScrollTop.value / trackRowHeight.value) - TRACK_OVERSCAN))
const trackEndIndex = computed(() => Math.min(
  filteredTracks.value.length,
  Math.ceil((trackScrollTop.value + trackViewportHeight.value) / trackRowHeight.value) + TRACK_OVERSCAN
))
const trackOffsetY = computed(() => trackStartIndex.value * trackRowHeight.value)
const visibleTracks = computed(() => filteredTracks.value.slice(trackStartIndex.value, trackEndIndex.value))

function onTrackListScroll(e: Event) {
  const target = e.target as HTMLElement
  trackScrollTop.value = target.scrollTop
  trackViewportHeight.value = target.clientHeight || 520
  maybeLoadMoreTracks(target)
}

watch(trackListRef, (element, _, onCleanup) => {
  if (!element) return
  const measureViewport = () => { trackViewportHeight.value = element.clientHeight || 520 }
  measureViewport()
  // Unlike Downloads' fixed max-height queue, this flex panel can resize.
  if (typeof ResizeObserver !== 'undefined') {
    const observer = new ResizeObserver(measureViewport)
    observer.observe(element)
    onCleanup(() => observer.disconnect())
  }
})

watch([searchQuery, filterType], () => {
  if (trackListRef.value) trackListRef.value.scrollTop = 0
  trackScrollTop.value = 0
})

watch(filterType, (val) => {
  if (
    (val === 'invalid-ts' || val === 'missing-ts' || val === 'not-embedded')
    && !qualityReportLoaded
  ) {
    void loadQualityReport()
  }
})

// A refreshed/filter-dependent list may become shorter while scrolled near its end.
watch(filteredTracks, () => {
  const element = trackListRef.value
  if (!element) return
  void nextTick(() => maybeLoadMoreTracks(element))
  const maxScrollTop = Math.max(0, totalTrackHeight.value - (element.clientHeight || trackViewportHeight.value))
  if (trackScrollTop.value > maxScrollTop) {
    element.scrollTop = maxScrollTop
    trackScrollTop.value = maxScrollTop
  }
})

// The active version belongs to the selected track: while a new selection is
// loading, the previous track's lyrics must not label it.
const activeLyrics = computed<Lyrics | null>(() => (
  currentLyrics.value && currentLyrics.value.track_id === selectedTrackId.value
    ? currentLyrics.value
    : null
))

// PL-45: la fila elegida se recuerda aunque una recarga o una búsqueda la
// dejen fuera de las páginas cargadas; la cabecera no se queda en blanco.
const selectedRow = ref<LibraryTrack | null>(null)

const isLoadingLyrics = ref(false)

watch(tracks, (rows) => {
  const row = rows.find(t => t.id === selectedTrackId.value)
  if (row) selectedRow.value = row
})

// PL-37: lo que se pinta sale de la versión cargada (el mismo modelo que el
// reproductor), no del `lyrics_type` de la fila, que puede estar atrasado.
const lyricsDocument = computed(() => buildLyricsDocument(activeLyrics.value))

const lyricsStatus = computed<'loading' | 'instrumental' | 'synced' | 'unsynced' | 'none'>(() => {
  if (!activeLyrics.value) return isLoadingLyrics.value ? 'loading' : 'none'
  if (isInstrumentalLyrics(activeLyrics.value)) return 'instrumental'
  if (lyricsDocument.value.lines.length > 0) return 'synced'
  return lyricsDocument.value.plainText ? 'unsynced' : 'none'
})

// Current track
const currentTrack = computed(() => {
  const track = tracks.value.find(t => t.id === selectedTrackId.value)
    ?? (selectedRow.value?.id === selectedTrackId.value ? selectedRow.value : null)
  if (!track) return null;
  
  // Map to expected format for template
  return {
    ...track,
    artist: track.artist_name ?? 'Unknown Artist',
    album: track.album_name ?? 'Unknown Album',
    duration: formatTrackDuration(track.duration_ms, { empty: '0:00', showHours: false }),
    filePath: track.file_path,
    coverUrl: track.cover_art_url,
    lyricsStatus: lyricsStatus.value,
    syncLevel: activeLyrics.value?.sync_level ?? '',
    source: activeLyrics.value?.source ?? '',
    language: activeLyrics.value?.language ?? ''
  }
})

// Parsed synced lyrics lines
const syncedLyrics = computed<ParsedLine[]>(() => (
  lyricsDocument.value.lines.map(l => ({ t: l.timeSec, label: l.label, text: lineWithBacking(l) }))
))

// Unsynced lyrics paragraphs
const unsyncedParagraphs = computed<string[]>(() => {
  const content = lyricsDocument.value.plainText
  if (!content) return []
  if (content.includes('\n\n')) {
    return content.split('\n\n').map(p => p.trim()).filter(Boolean)
  }
  return content.split('\n').map(l => l.trimEnd())
})

/** Minimal TTML → text extraction for the plain-text export. */
function extractTtmlText(xml: string): string {
  return xml
    .replace(/<[^p][^>]*>/gi, '')
    .replace(/<\/p>/gi, '\n')
    .replace(/<p[^>]*begin="([^"]*)"[^>]*>/gi, (_, _b) => '')
    .trim()
}

// ==============================================
// PLAYBACK INTEGRATION
// ==============================================

const effectiveDurationSec = computed(() => {
  if (player.durationSec.value > 0 && playerTrackId.value === selectedTrackId.value) return player.durationSec.value
  return (currentTrack.value?.duration_ms ?? 0) / 1000
})

const currentTimeLabel = computed(() => formatPlaybackClock(playbackPosition.value, { showHours: false }))
const totalTimeLabel = computed(() => formatPlaybackClock(effectiveDurationSec.value, { showHours: false }))

const activeLineIndex = computed(() => {
  const lines = syncedLyrics.value
  if (lines.length === 0) return -1
  const pos = playbackPosition.value
  let idx = -1
  for (let i = 0; i < lines.length; i++) {
    if (lines[i].t <= pos + 0.05) idx = i
    else break
  }
  return idx
})

/** PL-67: las líneas del mismo instante que la activa también lo están. */
function isActiveLine(index: number): boolean {
  const active = activeLineIndex.value
  return active >= 0 && syncedLyrics.value[index]?.t === syncedLyrics.value[active]?.t
}

// Auto-scroll the active line into view
const lineRefs = new Map<number, HTMLElement>()
function setLineRef(el: unknown, index: number): void {
  if (el instanceof HTMLElement) lineRefs.set(index, el)
}
watch(activeLineIndex, async (idx) => {
  if (!autoScroll.value || idx < 0) return
  await nextTick()
  const el = lineRefs.get(syncedLyrics.value.findIndex(line => line.t === syncedLyrics.value[idx]?.t))
  // jsdom (tests) does not implement scrollIntoView
  if (el && typeof el.scrollIntoView === 'function') {
    el.scrollIntoView({ behavior: 'smooth', block: 'center' })
  }
})

async function togglePlayback(): Promise<void> {
  if (!currentTrack.value) return
  if (playerTrackId.value === currentTrack.value.id) {
    player.toggle()
    return
  }
  await playCurrentTrack()
}

async function playCurrentTrack(): Promise<void> {
  const track = currentTrack.value
  if (!track) return
  if (!track.filePath) {
    notify('This track has no downloaded file; the lyrics view works without playback.', 'info')
    return
  }
  try {
    await player.play({
      id: track.id,
      title: track.title,
      artist: track.artist,
      album: track.album,
      coverUrl: track.coverUrl,
    })
  } catch (err) {
    notify(formatActionError(err), 'error')
  }
}

// PL-36: si suena otra pista, tocar una línea o la barra reproduce primero la
// seleccionada y después busca en ella.
async function seekSelected(sec: number): Promise<void> {
  if (!isSelectedPlaying.value) {
    await playCurrentTrack()
    if (!isSelectedPlaying.value) return
  }
  player.seek(sec)
}

function seekToLine(index: number): void {
  const line = syncedLyrics.value[index]
  if (!line) return
  void seekSelected(line.t)
}

function onSeekPercent(pct: number): void {
  const dur = effectiveDurationSec.value
  if (dur > 0) void seekSelected((pct / 100) * dur)
}

function requireSelectedPlaying(): boolean {
  if (isSelectedPlaying.value) return true
  notify('Play this track to sync its lyrics.', 'info')
  return false
}

// ==============================================
// DATA LOADING
// ==============================================

// #27 (pruebas v0.6.6): igual que Metadata, la lista cargaba una sola tanda de
// 500 pistas y al bajar no traía más, y el buscador solo miraba lo cargado.
// Ahora pide páginas al acercarse al final y el texto se busca en el servidor
// (query_library, el mismo texto libre que Library > Tracks).
const LYRICS_PAGE_SIZE = 500
const tracksHasMore = ref(false)
const tracksLoadingMore = ref(false)
let tracksLoadSeq = 0

async function fetchLyricsTracksPage(offset: number) {
  const text = searchQuery.value.trim()
  if (!text) return libraryApi.getLibrary(offset, LYRICS_PAGE_SIZE)
  return libraryApi.queryLibrary({
    text,
    serviceIds: [],
    accountIds: [],
    collections: [],
    favoritesOnly: false,
    downloadStatuses: [],
    qualityBuckets: [],
    inPlaylists: null,
    duplicates: null,
    quarantine: 'exclude',
    genre: [],
    sort: 'title',
    direction: 'asc',
    offset,
    limit: LYRICS_PAGE_SIZE,
  })
}

/** Texto de búsqueda con el que se pidió la lista cargada. */
const loadedQuery = ref('')
const loadError = ref<string | null>(null)

async function loadTracks() {
  const seq = ++tracksLoadSeq
  const query = searchQuery.value.trim()
  isLoading.value = true
  loadError.value = null
  try {
    const result = await fetchLyricsTracksPage(0)
    if (seq !== tracksLoadSeq) return
    loadedQuery.value = query
    tracks.value = result.tracks
    tracksHasMore.value = result.tracks.length < result.total
  } catch (err) {
    if (seq !== tracksLoadSeq) return
    loadError.value = formatActionError(err)
    console.error('Failed to load tracks:', err)
  } finally {
    if (seq === tracksLoadSeq) isLoading.value = false
  }
}

/**
 * PL-45: tras cambiar letras se releen las mismas páginas que ya había y se
 * sustituyen de una vez; la pista elegida y el desplazamiento se conservan.
 */
async function refreshTracks() {
  const seq = ++tracksLoadSeq
  const wanted = Math.max(tracks.value.length, 1)
  loadError.value = null
  try {
    let rows: LibraryTrack[] = []
    let total = 0
    do {
      const result = await fetchLyricsTracksPage(rows.length)
      if (seq !== tracksLoadSeq) return
      if (result.tracks.length === 0) break
      rows = rows.concat(result.tracks)
      total = result.total
    } while (rows.length < wanted && rows.length < total)
    tracks.value = rows
    tracksHasMore.value = rows.length < total
    loadedQuery.value = searchQuery.value.trim()
  } catch (err) {
    if (seq !== tracksLoadSeq) return
    loadError.value = formatActionError(err)
    console.error('Failed to refresh tracks:', err)
  } finally {
    if (seq === tracksLoadSeq) isLoading.value = false
  }
}

async function loadMoreTracks() {
  if (tracksLoadingMore.value || !tracksHasMore.value || isLoading.value) return
  const seq = tracksLoadSeq
  tracksLoadingMore.value = true
  try {
    const result = await fetchLyricsTracksPage(tracks.value.length)
    if (seq !== tracksLoadSeq) return
    tracks.value = tracks.value.concat(result.tracks)
    tracksHasMore.value = result.tracks.length > 0 && tracks.value.length < result.total
  } catch (err) {
    console.error('Failed to load more tracks:', err)
  } finally {
    tracksLoadingMore.value = false
  }
}

function maybeLoadMoreTracks(element: HTMLElement | null) {
  if (!element || !element.clientHeight) return
  if (element.scrollHeight - element.scrollTop - element.clientHeight < 600) void loadMoreTracks()
}

let lyricsSearchTimer: ReturnType<typeof setTimeout> | null = null
watch(searchQuery, () => {
  if (lyricsSearchTimer) clearTimeout(lyricsSearchTimer)
  lyricsSearchTimer = setTimeout(() => {
    lyricsSearchTimer = null
    void loadTracks()
  }, 250)
})

async function loadLyricsStats() {
  try {
    lyricsStats.value = await lyricsApi.getLyricsStats()
  } catch (err) {
    console.error('Failed to load lyrics stats:', err)
  }
}

let qualityReportLoadSeq = 0

async function loadQualityReport(): Promise<void> {
  const seq = ++qualityReportLoadSeq
  try {
    const report = await lyricsApi.getLyricsQualityReport()
    if (seq !== qualityReportLoadSeq) return
    invalidTimestampTrackIds.value = new Set(report.invalid_timestamp_track_ids)
    missingTimestampTrackIds.value = new Set(report.missing_timestamp_track_ids)
    notEmbeddedTrackIds.value = new Set(report.not_embedded_track_ids)
    qualityReportLoaded = true
  } catch (err) {
    if (seq !== qualityReportLoadSeq) return
    console.error('Failed to load lyrics quality report:', err)
    invalidTimestampTrackIds.value = new Set()
    missingTimestampTrackIds.value = new Set()
    notEmbeddedTrackIds.value = new Set()
    qualityReportLoaded = false
  }
}

/** Tracks already probed on disk this session (avoids re-reading files). */
const diskProbedTracks = new Set<number>()

/** PL-38: solo la carga más reciente puede pintar o rellenar el editor. */
let lyricsLoadSeq = 0

async function loadTrackLyrics(trackId: number) {
  const seq = ++lyricsLoadSeq
  const stale = () => seq !== lyricsLoadSeq || selectedTrackId.value !== trackId
  if (currentLyrics.value?.track_id !== trackId) {
    currentLyrics.value = null
    editableLyrics.value = ''
    trackVersions.value = []
  }
  isLoadingLyrics.value = true
  try {
    let lyrics = await lyricsApi.getLyrics(trackId)
    if (stale()) return
    // S200: nothing in the DB → probe the local file (embedded FLAC tags or a
    // sidecar next to the audio). Persists what it finds for next time.
    // Each track is probed at most once per session.
    let probedSource: string | null = null
    if (!lyrics && !diskProbedTracks.has(trackId)) {
      diskProbedTracks.add(trackId)
      try {
        const probed = await lyricsApi.probeTrackLyrics(trackId)
        if (probed && probed.content) {
          lyrics = probed
          probedSource = probed.source ?? ''
        }
      } catch {
        /* no downloaded file or no local lyrics — silent */
      }
    }
    if (probedSource !== null) {
      notify(
        probedSource === 'sidecar'
          ? 'Lyrics found as an .lrc file next to the audio'
          : 'Lyrics found embedded in the file',
        'success'
      )
      // Refresh the list so lyrics_type / coverage reflect the find.
      void Promise.all([refreshTracks(), loadLyricsStats()])
    }
    if (stale()) return
    currentLyrics.value = lyrics
    if (!isEditing.value) editableLyrics.value = lyrics?.content ?? ''
    await loadTrackVersions(trackId)
  } catch (err) {
    console.error('Failed to load lyrics for track:', trackId, err)
    if (!stale()) currentLyrics.value = null
  } finally {
    if (seq === lyricsLoadSeq) isLoadingLyrics.value = false
  }
}

/**
 * Pinta `lyrics` solo si su pista sigue elegida. Anula cualquier carga en
 * curso, que traería la versión de antes de esta escritura.
 */
function showSavedLyrics(trackId: number, lyrics: Lyrics | null): boolean {
  if (selectedTrackId.value !== trackId) return false
  lyricsLoadSeq++
  isLoadingLyrics.value = false
  currentLyrics.value = lyrics
  editableLyrics.value = lyrics?.content ?? ''
  return true
}

/** S200: sweep the disk for lyrics this app never saw (sidecars + embedded). */
type SweepKind = 'lyrics' | 'covers' | 'lrc_sidecars'
const SWEEP_TASK: Record<SweepKind, { id: string; name: string }> = {
  lyrics: { id: 'library-sweep-lyrics', name: 'Scan disk for lyrics' },
  covers: { id: 'library-sweep-covers', name: 'Write cover sidecars' },
  lrc_sidecars: { id: 'library-sweep-lrc-sidecars', name: 'Write .lrc sidecars' },
}
const sweepProgress = ref<Record<SweepKind, { current: number; total: number }>>({
  lyrics: { current: 0, total: 0 },
  covers: { current: 0, total: 0 },
  lrc_sidecars: { current: 0, total: 0 },
})

function sweepLabel(kind: SweepKind): string {
  const { current, total } = sweepProgress.value[kind]
  return total > 0 ? `${current.toLocaleString()} / ${total.toLocaleString()}` : '…'
}

/**
 * #885: los barridos largos avisan de su progreso, salen en la barra global de
 * tareas y se pueden parar. Lo procesado antes de Cancel queda guardado.
 */
async function runLibrarySweep<T extends { cancelled?: boolean }>(kind: SweepKind, run: () => Promise<T>): Promise<T> {
  const task = SWEEP_TASK[kind]
  sweepProgress.value[kind] = { current: 0, total: 0 }
  globalTasks.addTask({ id: task.id, type: 'lyrics', name: task.name, description: 'Starting…', status: 'running', progress: 0, current: 0, total: 0 })
  let unlisten: UnlistenFn | null = null
  let ok = false
  let cancelled = false
  try {
    unlisten = await listen<{ kind: string; current: number; total: number }>(TauriEvents.LIBRARY_SWEEP_PROGRESS, (event) => {
      const p = event.payload
      if (p.kind !== kind) return
      sweepProgress.value[kind] = { current: p.current, total: p.total }
      const pct = p.total > 0 ? Math.round((p.current / p.total) * 100) : 0
      globalTasks.updateTaskProgress(task.id, pct, p.current, p.total, `${p.current.toLocaleString()} of ${p.total.toLocaleString()}`)
    })
    activeListeners.add(unlisten)
    const result = await run()
    ok = true
    cancelled = result.cancelled === true
    return result
  } finally {
    if (unlisten) {
      activeListeners.delete(unlisten)
      unlisten()
    }
    globalTasks.completeTask(task.id, ok && !cancelled, cancelled ? 'Cancelled by the user' : ok ? undefined : 'Error during the scan')
  }
}

async function cancelSweep(kind: SweepKind) {
  try {
    await lyricsApi.cancelLibrarySweep(kind)
    notify('Stopping after the current item…', 'info')
  } catch (err) {
    notify(formatActionError(err), 'error')
  }
}

const isHarvestingLyrics = ref(false)
async function scanDiskForLyrics() {
  if (isHarvestingLyrics.value) return
  isHarvestingLyrics.value = true
  try {
    const r = await runLibrarySweep('lyrics', () => lyricsApi.harvestMissingLyrics())
    const found = r.sidecar_found + r.embedded_found
    notify(
      r.cancelled
        ? `Scan stopped: ${found} lyrics recovered from ${r.scanned} tracks`
        : found > 0
        ? `Scan: ${found} lyrics recovered (${r.sidecar_found} sidecar, ${r.embedded_found} embedded) from ${r.scanned} tracks`
        : `Scan complete: no new lyrics in ${r.scanned} tracks`,
      found > 0 ? 'success' : 'info'
    )
    await Promise.all([refreshTracks(), loadLyricsStats()])
  } catch (err) {
    console.error('Harvest failed:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isHarvestingLyrics.value = false
  }
}

/** TASK-111: write missing .lrc sidecars for downloaded tracks with lyrics in DB. */
const isMaterializingSidecars = ref(false)
async function materializeLrcSidecars() {
  if (isMaterializingSidecars.value) return
  isMaterializingSidecars.value = true
  try {
    const r = await runLibrarySweep('lrc_sidecars', () => lyricsApi.materializeMissingLrcSidecars())
    notify(
      r.cancelled
        ? `.lrc sidecars stopped: ${r.materialized} written before Cancel (${r.scanned} checked)`
        : r.materialized > 0
        ? `.lrc sidecars: ${r.materialized} written, ${r.already_present} already present, ${r.failed} failed`
        : `.lrc sidecars: nothing to write (${r.scanned} tracks checked, ${r.failed} failed)`,
      r.materialized > 0 ? 'success' : 'info'
    )
    await loadLyricsStats()
  } catch (err) {
    console.error('LRC sidecar materialization failed:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isMaterializingSidecars.value = false
  }
}

/** TASK-111: write missing album cover sidecars from embedded art or stored URLs. */
const isMaterializingCovers = ref(false)
async function materializeCoverSidecars() {
  if (isMaterializingCovers.value) return
  isMaterializingCovers.value = true
  try {
    const r = await runLibrarySweep('covers', () => lyricsApi.materializeMissingCovers())
    const written = r.materialized_from_embedded + r.materialized_from_url
    notify(
      r.cancelled
        ? `Cover sidecars stopped: ${written} written before Cancel`
        : written > 0
        ? `Cover sidecars: ${written} written (${r.materialized_from_embedded} from FLAC, ${r.materialized_from_url} from URL), ${r.already_present} already present, ${r.failed} failed`
        : `Cover sidecars: nothing to write (${r.scanned_albums} albums checked, ${r.missing_cover_url} with no source)`,
      written > 0 ? 'success' : 'info'
    )
  } catch (err) {
    console.error('Cover sidecar materialization failed:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isMaterializingCovers.value = false
  }
}

// ==============================================
// S202: LIBRARY-WIDE KARAOKE REFETCH + ANIMATED COVER SWEEP
// ==============================================

const showKaraokeDialog = ref(false)
const isKaraokeRunning = ref(false)
const karaokeScope = ref<'all' | 'downloaded'>('downloaded')
const karaokeResult = ref<KaraokeRefetchResult | null>(null)
const karaokeProgress = ref({ current: 0, total: 0, currentTrack: '', message: '' })

function openKaraokeDialog(): void {
  if (!isKaraokeRunning.value) {
    karaokeResult.value = null
  }
  showKaraokeDialog.value = true
}

async function runKaraokeRefetch(): Promise<void> {
  if (isKaraokeRunning.value) return
  isKaraokeRunning.value = true
  karaokeResult.value = null
  karaokeProgress.value = { current: 0, total: 0, currentTrack: '', message: '' }
  globalTasks.addTask({
    id: 'karaoke-refetch',
    type: 'lyrics',
    name: 'Karaoke Re-check',
    description: 'Re-checking library lyrics...',
    status: 'running',
    progress: 0,
    current: 0,
    total: tracks.value.length || 0,
  })
  let unlisten: UnlistenFn | null = null
  let finalResult: KaraokeRefetchResult | null = null
  try {
    unlisten = await listen<{ status: string; current: number; total: number; track: string; message: string }>(
      TauriEvents.KARAOKE_REFETCH_PROGRESS,
      (event) => {
        const p = event.payload
        karaokeProgress.value.current = p.current
        karaokeProgress.value.total = p.total
        karaokeProgress.value.currentTrack = p.track
        karaokeProgress.value.message = p.message ?? ''
        const pct = p.total > 0 ? Math.round((p.current / p.total) * 100) : 0
        globalTasks.updateTaskProgress(
          'karaoke-refetch',
          pct,
          p.current,
          p.total,
          p.track ? `${p.track}: ${p.message || 'Checking'}` : p.message
        )
      }
    )
    activeListeners.add(unlisten)
    const res = await lyricsApi.refetchKaraokeLyrics({ scope: karaokeScope.value })
    finalResult = res
    karaokeResult.value = res
    const r = res
    notify(
      r.cancelled
        ? 'Re-check cancelled'
        : `Re-check: ${r.checked} checked, ${r.upgraded_to_word} upgraded to word, ${r.upgraded_other} improved otherwise, ${r.kept} already optimal, ${r.downgraded_rejected} rejected as worse, ${r.failed} failed`,
      r.upgraded_to_word + r.upgraded_other > 0 ? 'success' : 'info'
    )
    await refreshAfterBatch()
  } catch (err) {
    console.error('Karaoke refetch failed:', err)
    notify(formatActionError(err), 'error')
  } finally {
    if (unlisten) {
      activeListeners.delete(unlisten)
      unlisten()
    }
    isKaraokeRunning.value = false
    if (finalResult && finalResult.cancelled) {
      globalTasks.completeTask('karaoke-refetch', false, 'Cancelled by the user')
    } else if (finalResult) {
      globalTasks.completeTask('karaoke-refetch', true)
    } else {
      globalTasks.completeTask('karaoke-refetch', false, 'Error during re-check')
    }
  }
}

async function cancelKaraokeRefetchAction(): Promise<void> {
  try {
    await lyricsApi.cancelKaraokeRefetch()
    notify('Cancelling after the current track…', 'info')
  } catch (err) {
    reportActionError({
      title: 'Could not cancel karaoke refetch',
      error: err,
      context: 'Cancel failed:',
      retry: () => cancelKaraokeRefetchAction(),
    })
  }
}

// ==============================================
// SINGLE-TRACK ACTIONS
// ==============================================

/** Direct auto-fetch (best-effort, first acceptable provider hit). */
async function runAutoFetch() {
  const trackId = selectedTrackId.value
  if (!trackId) return
  isFetching.value = true
  try {
    const result = await lyricsApi.fetchLyrics(trackId)
    if (result) {
      showSavedLyrics(trackId, result)
      notify(`Lyrics fetched from ${result.source ?? 'provider'}`, 'success')
    } else {
      notify('No provider has lyrics for this track.', 'error')
    }
    await Promise.all([refreshTracks(), loadLyricsStats()])
  } catch (err) {
    console.error('Failed to fetch lyrics:', err)
    notify(formatUserError(err, 'Could not fetch lyrics. Please try again.'), 'error')
  } finally {
    isFetching.value = false
  }
}

/** S192: associate an external .lrc / .txt file with the selected track. */
const isImportingLyricsFile = ref(false)
async function associateLyricsFile() {
  const trackId = selectedTrackId.value
  if (!trackId || isImportingLyricsFile.value) return
  try {
    const selection = await toolsApi.pickOpenFilePath({
      filters: [{ name: 'Lyrics', extensions: ['lrc', 'txt'] }]
    })
    if (!selection) return
    isImportingLyricsFile.value = true
    const result = await lyricsApi.importLyricsFile(trackId, selection.path, selection.grantToken)
    if (showSavedLyrics(trackId, result)) isEditing.value = false
    await Promise.all([refreshTracks(), loadLyricsStats()])
    notify('Lyrics file associated successfully', 'success')
  } catch (err) {
    console.error('Failed to associate lyrics file:', err)
    importError.value = formatUserError(err, 'Could not import the lyrics file. Please try again.')
    setTimeout(() => { importError.value = null }, 6000)
  } finally {
    isImportingLyricsFile.value = false
  }
}

/** Embed the current lyrics into the downloaded FLAC. */
const isEmbeddingSingle = ref(false)
async function embedSingleLyrics() {
  const trackId = selectedTrackId.value
  if (!trackId || !activeLyrics.value || isEmbeddingSingle.value) return
  isEmbeddingSingle.value = true
  try {
    await lyricsApi.embedLyrics(trackId)
    const embedded = await lyricsApi.getLyrics(trackId)
    if (selectedTrackId.value === trackId) currentLyrics.value = embedded
    await loadLyricsStats()
    notify('Lyrics embedded and verified in the file', 'success')
  } catch (err) {
    console.error('Failed to embed lyrics:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isEmbeddingSingle.value = false
  }
}

/** Export the current lyrics in their native format (.lrc/.txt/.ttml). */
async function exportCurrentLyrics() {
  const track = currentTrack.value
  const lyr = activeLyrics.value
  if (!track || !lyr) return
  const libTrack = tracks.value.find(t => t.id === track.id) || (track as unknown as LibraryTrack)
  await exportLyricsRecords([{ track: libTrack, lyrics: lyr }], detectExportFormat(lyr.format))
}

function confirmDeleteTrackLyrics() {
  if (!selectedTrackId.value || !activeLyrics.value) return
  showDeleteConfirmModal.value = true
}

async function executeDeleteTrackLyrics() {
  const trackId = selectedTrackId.value
  if (!trackId) return
  showDeleteConfirmModal.value = false
  try {
    await lyricsApi.deleteLyrics(trackId)
    showSavedLyrics(trackId, null)
    await Promise.all([refreshTracks(), loadLyricsStats()])
    notify('Lyrics deleted (the music file and the track are kept)', 'success')
  } catch (err) {
    console.error('Failed to delete lyrics:', err)
    notify(formatActionError(err), 'error')
  }
}

async function deleteTrackLyrics() {
  confirmDeleteTrackLyrics()
}

// ==============================================
// EDITOR
// ==============================================

const editableLyrics = ref('')
const isSavingEdit = ref(false)
const validationMessage = ref<string | null>(null)
const validationOk = ref(false)

interface VisualLine {
  label: string
  text: string
  /** A blank line came before it (stanza break): saving keeps it. */
  blankBefore?: boolean
}
const visualLines = ref<VisualLine[]>([])
const tokenDocument = ref<TokenDocument | null>(null)
const editorMode = ref<'visual' | 'text'>('visual')

function parseTimestampSec(label: string): number {
  const clean = label.replace(/[[\]]/g, '').trim()
  const match = clean.match(/^(\d{1,3}):(\d{2})(?:[.:](\d{1,3}))?$/)
  if (!match) return 0
  const m = parseInt(match[1], 10)
  const s = parseInt(match[2], 10)
  const cs = match[3] ? parseInt(match[3].padEnd(2, '0').slice(0, 2), 10) : 0
  return m * 60 + s + cs / 100
}

/** Header tags of the text the visual lines were read from. */
let visualHeader: string[] = []

function parseVisualLines(content: string): VisualLine[] {
  const rows = (content || '').split(/\r?\n/)
  visualHeader = rows.filter(row => HEADER_TAG_RE.test(row))
  const timed = parseLrc(content).length > 0
  const out: VisualLine[] = []
  let blank = false
  for (const row of rows) {
    if (row.trim() === '') { blank = out.length > 0; continue }
    if (HEADER_TAG_RE.test(row)) continue
    let parsed = timed
      ? parseLrc(row).map(l => ({ label: l.label, text: l.text }))
      : [{ label: '00:00.00', text: row }]
    // PL-40: una línea sin marcar (del editor de sincronía) se conserva.
    if (parsed.length === 0) parsed = [{ label: '', text: row.trim() }]
    out.push(...parsed.map((line, i) => ({ ...line, blankBefore: blank && i === 0 })))
    blank = false
  }
  if (!timed) return out
  // Repeated stamps on one row expand into several lines: keep time order.
  // Unmarked rows stay where they are.
  const stamped = out.filter(l => l.label).sort((a, b) => parseTimestampSec(a.label) - parseTimestampSec(b.label))
  return out.map(l => (l.label ? stamped.shift()! : l))
}

function updateVisualLinesFromText() {
  visualLines.value = parseVisualLines(editableLyrics.value)
}

function updateTextFromVisualLines() {
  if (visualLines.value.length === 0) return
  const body = visualLines.value.map(l => {
    const cleanLabel = l.label.replace(/[[\]]/g, '').trim()
    return `${l.blankBefore ? '\n' : ''}${cleanLabel ? `[${cleanLabel}] ` : ''}${l.text}`
  })
  editableLyrics.value = [...visualHeader, ...body].join('\n')
}

function updateFromVisualLines() {
  updateTextFromVisualLines()
}

function onTextareaInput() {
  editorMode.value = 'text'
}

function switchEditorMode(mode: 'visual' | 'text') {
  if (tokenDocument.value) {
    if (mode === 'text') {
      const error = validateTokenDocument(tokenDocument.value)
      if (error) { validationOk.value = false; validationMessage.value = error; return }
      editableLyrics.value = serializeTokenDocument(tokenDocument.value)
    } else {
      tokenDocument.value = parseTokenDocument(editableLyrics.value, currentLyrics.value?.sync_level === 'syllable' ? 'syllable' : 'word')
    }
  } else if (mode === 'visual') {
    updateVisualLinesFromText()
  }
  editorMode.value = mode
}

function nudgeVisualLine(idx: number, delta: number) {
  const line = visualLines.value[idx]
  if (!line) return
  const cur = parseTimestampSec(line.label)
  line.label = formatClock(cur + delta, { centisecondRounding: 'floor' })
  updateTextFromVisualLines()
}

function setVisualLineFromPlayer(idx: number) {
  const line = visualLines.value[idx]
  if (!line || !requireSelectedPlaying()) return
  // The editor shows stored stamps; `[offset:]` is applied on top when playing.
  const t = (player.positionSec.value || 0) + lrcOffsetSec(editableLyrics.value)
  line.label = formatClock(t, { centisecondRounding: 'floor' })
  updateTextFromVisualLines()
}

function insertVisualLineAfter(idx: number) {
  const prevLine = visualLines.value.slice(0, idx + 1).reverse().find(l => l.label)
  const newTime = prevLine ? parseTimestampSec(prevLine.label) + 2.0 : 0
  visualLines.value.splice(idx + 1, 0, {
    label: formatClock(newTime, { centisecondRounding: 'floor' }),
    text: '',
  })
  updateTextFromVisualLines()
}

function deleteVisualLine(idx: number) {
  visualLines.value.splice(idx, 1)
  updateTextFromVisualLines()
}

function addVisualLine() {
  const last = [...visualLines.value].reverse().find(l => l.label)
  const newTime = last ? parseTimestampSec(last.label) + 3.0 : 0
  visualLines.value.push({
    label: formatClock(newTime, { centisecondRounding: 'floor' }),
    text: '',
  })
  updateTextFromVisualLines()
}

const editorFormat = computed<'lrc' | 'plain' | 'ttml'>(() => detectFormat(editableLyrics.value))
const editBaselineLyrics = ref('')
const syncBaselineSnapshot = ref('')

function serializeSyncLinesState(lines: readonly SyncLine[]): string {
  return JSON.stringify(
    lines.map((line) => ({
      t: line.t === null || !Number.isFinite(line.t) ? null : Math.round(line.t * 1000) / 1000,
      text: normalizeText(line.text),
    })),
  )
}

const isEditDirty = computed(() => {
  if (!isEditing.value) return false
  if (tokenDocument.value && editorMode.value === 'visual' && tokenDocumentChanged(tokenDocument.value)) {
    return true
  }
  return normalizeMultilineText(editableLyrics.value) !== normalizeMultilineText(editBaselineLyrics.value)
})

const isSyncDirty = computed(() => {
  if (!showSyncEditor.value) return false
  return serializeSyncLinesState(syncLines.value) !== syncBaselineSnapshot.value
})

const isDirty = computed(() => isEditDirty.value || isSyncDirty.value)
const { confirmDiscard } = useUnsavedChangesGuard(isDirty)

function startEditing() {
  validationMessage.value = null
  editableLyrics.value = currentLyrics.value?.content ?? ''
  editBaselineLyrics.value = editableLyrics.value
  const level = currentLyrics.value?.sync_level
  tokenDocument.value = level === 'word' || level === 'syllable'
    ? parseTokenDocument(editableLyrics.value, level) : null
  if (tokenDocument.value) {
    editorMode.value = tokenDocument.value.lines.some(line => line.tokens.length) ? 'visual' : 'text'
  } else {
    updateVisualLinesFromText()
    editorMode.value = detectFormat(editableLyrics.value) === 'lrc' ? 'visual' : 'text'
  }
  isEditing.value = true
}

async function cancelLyricsEdit() {
  if (isEditDirty.value) {
    const confirmed = await confirmDiscard()
    if (!confirmed) return
  }
  editableLyrics.value = currentLyrics.value?.content ?? ''
  editBaselineLyrics.value = editableLyrics.value
  tokenDocument.value = null
  validationMessage.value = null
  isEditing.value = false
}

function validateEditor() {
  if (tokenDocument.value && editorMode.value === 'visual') {
    const error = validateTokenDocument(tokenDocument.value)
    validationOk.value = !error
    validationMessage.value = error ?? 'Valid timed tokens.'
    return
  }
  const fmt = editorFormat.value
  if (fmt !== 'lrc') {
    validationOk.value = true
    validationMessage.value = fmt === 'plain'
      ? 'Valid plain text: no timestamps.'
      : 'TTML document detected: saved as-is.'
    return
  }
  const analysis = analyzeLrc(editableLyrics.value)
  validationOk.value = analysis.valid
  validationMessage.value = analysis.valid
    ? `Valid LRC · ${parseLrc(editableLyrics.value).length} synced lines`
    : `Problems found:\n· ${analysis.problems.slice(0, 8).join('\n· ')}`
}

async function saveLyricsEdit() {
  if (tokenDocument.value && editorMode.value === 'visual') {
    const error = validateTokenDocument(tokenDocument.value)
    if (error) { validationOk.value = false; validationMessage.value = error; return }
    editableLyrics.value = tokenDocumentChanged(tokenDocument.value)
      ? serializeTokenDocument(tokenDocument.value) : tokenDocument.value.original
  }
  if (tokenDocument.value && editorMode.value === 'text') {
    const parsed = parseTokenDocument(editableLyrics.value, currentLyrics.value?.sync_level === 'syllable' ? 'syllable' : 'word')
    const error = validateTokenDocument(parsed)
    if (error) { validationOk.value = false; validationMessage.value = error; return }
  }
  const trackId = selectedTrackId.value
  const content = editableLyrics.value
  const previous = activeLyrics.value
  if (!trackId || !content.trim() || isLoadingLyrics.value) return
  isSavingEdit.value = true
  try {
    const timedTokens = tokenDocument.value?.lines.some(line => line.tokens.length)
    const { format, syncLevel } = timedTokens && previous
      ? { format: previous.format === 'instrumental' ? 'lrc' as const : previous.format, syncLevel: previous.sync_level ?? 'word' }
      : describeContent(content, previous?.sync_level)
    const result = await lyricsApi.saveLyrics({
      trackId,
      format,
      content,
      syncLevel,
      // PL-41: un texto cambiado es una edición manual y gana a la del proveedor.
      source: previous && previous.content === content ? previous.source ?? 'manual' : 'manual',
      language: previous?.language ?? undefined,
    })
    if (showSavedLyrics(trackId, result)) {
      editBaselineLyrics.value = content
      tokenDocument.value = null
      isEditing.value = false
    }
    await Promise.all([refreshTracks(), loadLyricsStats()])
    notify('Lyrics saved', 'success')
  } catch (err) {
    console.error('Failed to save lyrics:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isSavingEdit.value = false
  }
}

/** PL-39: formato y Nivel salen de lo que se guarda, no de la versión anterior. */
function describeContent(content: string, previousLevel: Lyrics['sync_level'] | undefined): { format: 'lrc' | 'plain' | 'ttml'; syncLevel: NonNullable<Lyrics['sync_level']> } {
  const ttml = isTtml(content)
  const doc = buildLyricsDocument({ content, format: ttml ? 'ttml' : 'lrc', sync_level: previousLevel ?? null })
  if (doc.lines.length === 0) return { format: ttml ? 'ttml' : 'plain', syncLevel: 'none' }
  return {
    format: ttml ? 'ttml' : 'lrc',
    syncLevel: doc.quality === 'word' || doc.quality === 'syllable' ? doc.quality : 'line',
  }
}

function onGlobalKeydown(e: KeyboardEvent): void {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
    if (showSyncEditor.value) {
      e.preventDefault()
      // A time field commits on `change`, which only fires on leaving it.
      ;(document.activeElement as HTMLElement | null)?.blur()
      void saveSyncEditor()
    } else if (isEditing.value) {
      e.preventDefault()
      void saveLyricsEdit()
    }
  }
  if (showSyncEditor.value) {
    onSyncEditorShortcuts(e)
    return
  }
  if (!isEditing.value && filteredTracks.value.length > 0 && isSelectAllShortcut(e)) {
    e.preventDefault()
    selectedTracks.value = filteredTracks.value.map(t => t.id)
  }
}

// ==============================================
// FETCH DIALOG
// ==============================================

const isSearching = ref(false)
const searchError = ref<string | null>(null)
const isApplyingResult = ref(false)
const lyricsResults = ref<LyricsSearchResult[]>([])

function openFetchDialog() {
  lyricsResults.value = []
  searchError.value = null
  showFetchDialog.value = true
  void runLyricsSearch()
}

let lyricsSearchSeq = 0

async function runLyricsSearch() {
  const track = currentTrack.value
  if (!track) return
  const seq = ++lyricsSearchSeq
  isSearching.value = true
  searchError.value = null
  try {
    const results = await lyricsApi.searchLyrics({
      title: track.title,
      artist: track.artist,
      album: track.album === 'Unknown Album' ? undefined : track.album,
      durationMs: track.duration_ms ?? undefined,
      trackId: track.id,
    })
    if (seq === lyricsSearchSeq) lyricsResults.value = results
  } catch (err) {
    console.error('Lyrics search failed:', err)
    if (seq === lyricsSearchSeq) searchError.value = formatActionError(err)
  } finally {
    if (seq === lyricsSearchSeq) isSearching.value = false
  }
}

function resultPreview(result: LyricsSearchResult): string {
  const content = result.synced_lyrics ?? result.plain_lyrics ?? ''
  if (content) return stripTimestamps(content).split('\n').slice(0, 3).join('\n')
  return result.instrumental ? 'Instrumental track (no vocal text).' : 'No preview available.'
}

function resultCredit(result: LyricsSearchResult): NonNullable<ReturnType<typeof ttmlCredit>>[] {
  const credit = result.vocal_ttml ? ttmlCredit(result.vocal_ttml) : null
  return credit ? [credit] : []
}

async function applySearchResult(result: LyricsSearchResult) {
  const trackId = selectedTrackId.value
  if (!trackId || isApplyingResult.value) return
  isApplyingResult.value = true
  try {
    const content = result.synced_lyrics || result.plain_lyrics || ''
    if (!content) {
      if (result.instrumental) {
        const saved = await lyricsApi.saveLyrics({
          trackId,
          format: 'plain',
          content: '[Instrumental]',
          syncLevel: 'none',
          source: result.source,
        })
        showSavedLyrics(trackId, saved)
      } else {
        notify('The result contains no usable content.', 'error')
        return
      }
    } else {
      const saved = await lyricsApi.saveLyrics({
        trackId,
        format: result.synced_lyrics ? 'lrc' : 'plain',
        content,
        syncLevel: result.sync_type === 'WORD_SYNCED' ? 'word' : result.synced_lyrics ? 'line' : 'none',
        source: result.source,
        vocalTtml: result.vocal_ttml,
      })
      showSavedLyrics(trackId, saved)
    }
    if (selectedTrackId.value === trackId) showFetchDialog.value = false
    await Promise.all([refreshTracks(), loadLyricsStats()])
    notify(`Lyrics applied from ${result.source}`, 'success')
  } catch (err) {
    console.error('Failed to apply search result:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isApplyingResult.value = false
  }
}

function enterManually() {
  showFetchDialog.value = false
  editableLyrics.value = ''
  startEditing()
}

// ==============================================
// BATCH OPERATIONS
// ==============================================

type FetchMode = 'prefer_synced' | 'any' | 'synced_only'

const batchProgress = ref({
  current: 0,
  total: 0,
  currentTrack: '',
  success: 0,
  failed: 0,
  skipped: 0,
  cancelling: false,
})
const isBatchRunning = ref(false)
const isUpgrading = ref(false)
const isEmbeddingBatch = ref(false)
/** Id of the batch the cancel button targets; 0 while no run is live. */
let activeBatchRunId = 0

/** Asks the backend to stop the batch after the track currently in flight. */
async function requestCancelBatchFetch(): Promise<void> {
  if (!isBatchRunning.value || batchProgress.value.cancelling) return
  batchProgress.value.cancelling = true
  try {
    await lyricsApi.cancelBatchFetchLyrics(activeBatchRunId)
    notify('Cancelling after the current track…', 'info')
  } catch (err) {
    console.error('Cancel failed:', err)
    batchProgress.value.cancelling = false
    notify(formatActionError(err), 'error')
  }
}

/**
 * PL-44: el modo elegido vale solo para esta corrida; el mínimo de
 * Settings > Lyrics queda como estaba.
 */
async function applyFetchMode(mode: FetchMode) {
  showFetchDropdown.value = false
  await batchFetchSelectedLyrics(mode)
}

const FETCH_MODE_LEVEL: Record<FetchMode, 'line' | 'none' | 'word'> = { prefer_synced: 'line', any: 'none', synced_only: 'word' }

async function batchFetchSelectedLyrics(mode: FetchMode = 'prefer_synced') {
  if (isBatchRunning.value) return
  const targets = selectedTracks.value.length > 0 ? [...selectedTracks.value] : selectedTrackId.value ? [selectedTrackId.value] : []
  if (targets.length === 0) return
  const runId = lyricsApi.newBatchRunId()
  activeBatchRunId = runId
  isBatchRunning.value = true
  batchProgress.value = {
    current: 0,
    total: targets.length,
    currentTrack: '',
    success: 0,
    failed: 0,
    skipped: 0,
    cancelling: false,
  }
  
  // Subscribe to progress events
  let unlisten: UnlistenFn | null = null
  try {
    unlisten = await listen<{
      status: string
      current: number
      total: number
      track: string
      message: string
    }>(TauriEvents.LYRICS_FETCH_PROGRESS, (event) => {
      const payload = event.payload
      batchProgress.value.current = payload.current
      batchProgress.value.total = payload.total
      batchProgress.value.currentTrack = payload.track
      if (payload.status === 'found') {
        batchProgress.value.success++
      } else if (payload.status === 'error' || payload.status === 'not_found') {
        batchProgress.value.failed++
      } else if (payload.status === 'skipped') {
        batchProgress.value.skipped++
      }
    })
    activeListeners.add(unlisten)

    // The dialog (and its Cancel button) appears only once the listener is
    // live; the backend additionally keeps a cancel that names this run even
    // if it lands before the command does.
    showBatchProgress.value = true

    const result = await lyricsApi.batchFetchLyricsWithProgress(
      targets,
      runId,
      FETCH_MODE_LEVEL[mode],
      { syncedOnly: mode === 'synced_only' },
    )
    batchProgress.value.success = result.fetched
    batchProgress.value.failed = result.failed
    batchProgress.value.skipped = result.skipped

    // Enforce "Synced only": Rust rejects unsynced fetches and prunes
    // non-manual unsynced rows on completed runs without frontend loops.
    if (!result.cancelled && mode === 'synced_only' && (result.pruned ?? 0) > 0) {
      notify(`${result.pruned} unsynced result(s) dropped by the "Synced only" preference`, 'info')
    }

    if (result.cancelled) {
      notify(`Lyrics fetch cancelled after ${batchProgress.value.current} of ${batchProgress.value.total} tracks`, 'info')
    }

    await refreshAfterBatch()
  } catch (err) {
    console.error('Batch fetch failed:', err)
    notify(formatActionError(err), 'error')
  } finally {
    // Clean up listener
    if (unlisten) {
      activeListeners.delete(unlisten)
      unlisten()
    }
    isBatchRunning.value = false
    activeBatchRunId = 0
    showBatchProgress.value = false
    clearSelection()
  }
}

async function refreshAfterBatch() {
  await Promise.all([refreshTracks(), loadLyricsStats()])
  if (selectedTrackId.value) await loadTrackLyrics(selectedTrackId.value)
}

/** Re-fetches unsynced tracks aiming for a synced payload. */
async function upgradeSelectedToSynced() {
  const targets = selectedTracks.value.length > 0 ? [...selectedTracks.value] : []
  if (targets.length === 0) return
  isUpgrading.value = true
  try {
    const runId = lyricsApi.newBatchRunId()
    const res = await lyricsApi.batchFetchLyricsWithProgress(targets, runId, 'line', {
      upgradeUnsynced: true,
    })
    const upgraded = res.fetched
    const alreadySynced = res.skipped
    const failed = res.failed
    await refreshAfterBatch()
    notify(`Upgrade finished: ${upgraded} synced, ${alreadySynced} already were, ${failed} unchanged`, upgraded > 0 ? 'success' : 'info')
  } catch (err) {
    console.error('Upgrade failed:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isUpgrading.value = false
    clearSelection()
  }
}

async function embedSelectedLyrics() {
  if (selectedTracks.value.length === 0) return
  isEmbeddingBatch.value = true
  try {
    const res = await lyricsApi.batchEmbedLyrics(selectedTracks.value)
    await loadLyricsStats()
    notify(`Embed: ${res.embedded} ok, ${res.failed} failed, ${res.skipped} skipped`, res.embedded > 0 ? 'success' : 'info')
  } catch (err) {
    console.error('Batch embed failed:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isEmbeddingBatch.value = false
  }
}

async function deleteSelectedLyrics() {
  if (selectedTracks.value.length === 0) return
  // X-02: borrar quita letras y archivos .lrc; antes iba sin confirmar e
  // incluía pistas ocultas por el filtro. Solo cuenta lo que se ve.
  const visible = new Set(filteredTracks.value.map(t => t.id))
  const ids = selectedTracks.value.filter(id => visible.has(id))
  if (ids.length === 0) return
  const hidden = selectedTracks.value.length - ids.length
  const ok = await confirm(
    `Delete lyrics from ${ids.length} track${ids.length === 1 ? '' : 's'}? This also removes their .lrc files.`
      + (hidden > 0 ? ` ${hidden} selected track${hidden === 1 ? ' is' : 's are'} hidden by the filter and won't be touched.` : ''),
    { title: 'Delete Lyrics', variant: 'danger' },
  )
  if (ok !== true) return
  try {
    const res = await lyricsApi.batchDeleteLyrics(ids)
    await refreshAfterBatch()
    if (res.failed === 0) {
      notify(`Lyrics deleted from ${res.deleted} track${res.deleted === 1 ? '' : 's'}`, 'success')
      clearSelection()
    } else {
      const firstError = res.errors[0]?.error ?? 'Unknown error'
      notify(`Deleted lyrics from ${res.deleted} of ${ids.length} tracks. ${res.failed} failed: ${firstError}`, 'error')
    }
  } catch (err) {
    console.error('Failed to delete lyrics:', err)
    notify(formatActionError(err), 'error')
  }
}

// ==============================================
// EXPORT (single + batch, native formats)
// ==============================================

interface ExportItem { track: LibraryTrack; lyrics: Lyrics }

function buildExportContent(item: ExportItem, fmt: 'lrc' | 'txt' | 'ttml'): string | null {
  if (fmt === 'lrc') {
    return item.lyrics.format === 'lrc' ? item.lyrics.content : null
  }
  if (fmt === 'ttml') {
    if (item.lyrics.format === 'ttml') return item.lyrics.content
    const lines = item.lyrics.format === 'lrc'
      ? parseLrc(item.lyrics.content).map(l => l.text)
      : stripTimestamps(item.lyrics.content).split('\n')
    return buildTtml(lines.filter(Boolean))
  }
  // txt
  return item.lyrics.format === 'lrc' ? stripTimestamps(item.lyrics.content) : extractTtmlText(item.lyrics.content) || item.lyrics.content
}

/** Native export format for a stored lyrics record. */
function detectExportFormat(format: Lyrics['format']): 'lrc' | 'txt' | 'ttml' {
  if (format === 'lrc') return 'lrc'
  if (format === 'ttml') return 'ttml'
  return 'txt'
}

/** Writes the given records to disk through the dialog-resolved destinations. */
async function exportLyricsRecords(items: ExportItem[], fmt: 'lrc' | 'txt' | 'ttml'): Promise<void> {
  const ext = fmt === 'txt' ? 'txt' : fmt
  const built: { name: string; content: string }[] = []
  let skipped = 0
  for (const item of items) {
    const content = buildExportContent(item, fmt)
    if (!content || !content.trim()) { skipped++; continue }
    built.push({
      name: `${safeFileName(item.track.artist_name ?? '')} - ${safeFileName(item.track.title)}.${ext}`,
      content,
    })
  }
  if (built.length === 0) {
    notify(`No track has lyrics in exportable ${fmt.toUpperCase()} format.`, 'info')
    return
  }

  try {
    if (built.length === 1) {
      const target = await toolsApi.pickSaveFilePath({
        defaultPath: built[0].name,
        filters: [{ name: ext.toUpperCase(), extensions: [ext] }],
      })
      if (!target) return
      await toolsApi.writeTextFile(target.path, built[0].content, target.grantToken)
      notify(`Exportado: ${target.path}`, 'success')
    } else {
      const dir = await toolsApi.pickExportDirectoryPath()
      if (!dir) return
      const sep = dir.path.includes('\\') && !dir.path.includes('/') ? '\\' : '/'
      const baseDir = dir.path.replace(new RegExp(`${sep === '\\' ? '\\\\' : '/'}+$`), '')
      let written = 0
      for (const f of built) {
        await toolsApi.writeTextFile(`${baseDir}${sep}${f.name}`, f.content, dir.grantToken)
        written++
      }
      notify(`${written} files exported to ${dir.path}${skipped ? ` (${skipped} skipped)` : ''}`, written > 0 ? 'success' : 'info')
    }
  } catch (err) {
    console.error('Lyrics export failed:', err)
    notify(formatActionError(err), 'error')
  }
}

async function exportSelectedLyrics(fmt: 'lrc' | 'txt' | 'ttml') {
  showExportDropdown.value = false
  const ids = selectedTracks.value.length > 0
    ? [...selectedTracks.value]
    : selectedTrackId.value
      ? [selectedTrackId.value]
      : []
  if (ids.length === 0) {
    notify('Select tracks with lyrics to export.', 'info')
    return
  }
  if (ids.length === 1) {
    const track = tracks.value.find(t => t.id === ids[0])
    if (!track) {
      notify('Select tracks with lyrics to export.', 'info')
      return
    }
    const lyr = await lyricsApi.getLyrics(ids[0])
    if (!lyr) {
      notify('Select tracks with lyrics to export.', 'info')
      return
    }
    await exportLyricsRecords([{ track, lyrics: lyr }], fmt)
    return
  }

  try {
    const dir = await toolsApi.pickExportDirectoryPath()
    if (!dir) return
    const res = await lyricsApi.batchExportLyrics(ids, fmt, dir.path, dir.grantToken)
    if (res.written === 0 && res.failed === 0) {
      notify(`No track has lyrics in exportable ${fmt.toUpperCase()} format.`, 'info')
      return
    }
    if (res.failed > 0 && res.written === 0) {
      notify(res.errors[0] ?? 'Lyrics export failed', 'error')
      return
    }
    notify(
      `${res.written} files exported to ${dir.path}${res.skipped ? ` (${res.skipped} skipped)` : ''}${res.failed ? ` (${res.failed} failed)` : ''}`,
      res.failed > 0 ? 'error' : res.written > 0 ? 'success' : 'info',
    )
  } catch (err) {
    console.error('Lyrics export failed:', err)
    notify(formatActionError(err), 'error')
  }
}

// ==============================================
// QUALITY REPORT (real numbers)
// ==============================================

const isReportLoading = ref(false)
const isRunningAction = ref(false)
let qualityReportLoaded = false

const invalidTimestampTrackIds = shallowRef<Set<number>>(new Set())
const missingTimestampTrackIds = shallowRef<Set<number>>(new Set())
const notEmbeddedTrackIds = shallowRef<Set<number>>(new Set())

async function openQualityReport() {
  showQualityReport.value = true
  isReportLoading.value = true
  await Promise.all([loadQualityReport(), loadLyricsStats()])
  isReportLoading.value = false
}

const reportData = computed(() => {
  const total = lyricsStats.value.total_tracks
  const synced = lyricsStats.value.synced_lyrics
  const withLyrics = lyricsStats.value.with_lyrics
  const unsynced = Math.max(0, withLyrics - synced)
  const none = Math.max(0, total - withLyrics)
  const pct = (n: number) => (total > 0 ? Math.round((n / total) * 100) : 0)

  return {
    total,
    withLyrics,
    synced,
    unsynced,
    none,
    syncedPct: pct(synced),
    unsyncedPct: pct(unsynced),
    nonePct: pct(none),
    // PL-64: pistas por su mejor Nivel, contadas en el backend sin tope
    // (antes, versiones de las primeras 5.000 filas).
    syllable: lyricsStats.value.syllable_tracks,
    word: lyricsStats.value.word_tracks,
    line: lyricsStats.value.line_tracks,
    invalidTs: invalidTimestampTrackIds.value.size,
    missingTs: missingTimestampTrackIds.value.size,
    notEmbedded: notEmbeddedTrackIds.value.size,
  }
})

function filterByIssue(kind: 'invalid-ts' | 'missing-ts' | 'not-embedded') {
  filterType.value = kind
  showQualityReport.value = false
}

async function runFetchMissing(limit = 100) {
  isRunningAction.value = true
  try {
    const res = await lyricsApi.fetchMissingLyrics(limit)
    await refreshAfterBatch()
    notify(`Bulk fetch: ${res.fetched} found, ${res.failed} with no result`, res.fetched > 0 ? 'success' : 'info')
  } catch (err) {
    console.error('fetch_missing_lyrics failed:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isRunningAction.value = false
  }
}

async function runUpgradeUnsynced(cap = 100) {
  isRunningAction.value = true
  try {
    const targets = tracks.value
      .filter(t => mapLyricsType(t.lyrics_type) === 'unsynced')
      .slice(0, cap)
      .map(t => t.id)
    let upgraded = 0
    if (targets.length > 0) {
      const runId = lyricsApi.newBatchRunId()
      const res = await lyricsApi.batchFetchLyricsWithProgress(targets, runId, 'line', {
        upgradeUnsynced: true,
      })
      upgraded = res.fetched
    }
    await refreshAfterBatch()
    notify(`Upgrade: ${upgraded}/${targets.length} tracks now synced`, upgraded > 0 ? 'success' : 'info')
  } catch (err) {
    console.error('Upgrade unsynced failed:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isRunningAction.value = false
  }
}

async function embedAllEligible(cap = 100) {
  isRunningAction.value = true
  try {
    const targets = [...notEmbeddedTrackIds.value].slice(0, cap)
    const res = await lyricsApi.batchEmbedLyrics(targets)
    await loadQualityReport()
    await loadLyricsStats()
    notify(`Embed: ${res.embedded} ok, ${res.failed} failed`, res.embedded > 0 ? 'success' : 'info')
  } catch (err) {
    console.error('Massive embed failed:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isRunningAction.value = false
  }
}

// The result stays on the row: the action banner belongs to the open track and
// this dialog covers it.
const cleanupStatus = ref('Works offline. Lyrics you edited or pinned stay as they are.')

async function cleanSavedLyrics(): Promise<LyricsCleanupTotals> {
  const res = await lyricsApi.cleanStoredLyrics(({ checked, cleaned }) => {
    cleanupStatus.value = `Checked ${checked} tracks, cleaned ${cleaned}…`
  })
  cleanupStatus.value = [
    res.cleaned > 0 ? `Cleaned the lyrics of ${res.cleaned} tracks` : 'No saved lyrics needed cleaning',
    res.kept_user > 0 && `${res.kept_user} edited or pinned by you left alone`,
    res.kept_empty > 0 && `${res.kept_empty} with only credits left alone`,
    res.failed > 0 && `${res.failed} failed`,
  ].filter(Boolean).join(' · ')
  return res
}

// Las dos acciones reescriben ficheros del usuario: se dice qué antes de empezar.
const CLEANUP_REWRITES =
  'Saved lyrics are rewritten in the database, in the LYRICS tags of your FLAC files and in their .lrc files. '
  + 'A .lrc left without usable times is deleted; its words stay in Syncify. Lyrics you edited or pinned stay as they are.'

async function confirmRewrite(title: string, message: string, confirmLabel: string): Promise<boolean> {
  return (await confirm(message, { title, variant: 'warning', confirmLabel })) === true
}

async function runCleanup() {
  if (!await confirmRewrite('Clean saved lyrics?', CLEANUP_REWRITES, 'Clean lyrics')) return
  isRunningAction.value = true
  try {
    const res = await cleanSavedLyrics()
    if (res.cleaned > 0) {
      await refreshAfterBatch()
      await loadQualityReport()
    }
  } catch (err) {
    console.error('clean_stored_lyrics failed:', err)
    cleanupStatus.value = 'Stopped before the end. Run it again to continue.'
    notify(formatActionError(err), 'error')
  } finally {
    isRunningAction.value = false
  }
}

async function autoFixAll() {
  const ok = await confirmRewrite(
    'Run Auto-Fix All?',
    `${CLEANUP_REWRITES} It then downloads lyrics for up to 50 tracks without them and up to 50 upgrades to synced, writing them the same way.`,
    'Run Auto-Fix',
  )
  if (!ok) return
  isRunningAction.value = true
  try {
    const cleaned = await cleanSavedLyrics()
    const fetched = await lyricsApi.fetchMissingLyrics(50)
    await refreshTracks()
    const upgraded = await runUpgradeUnsyncedQuiet(50)
    await loadQualityReport()
    await loadLyricsStats()
    if (cleaned.cleaned === 0 && fetched.fetched === 0 && upgraded === 0) notify('Auto-Fix found nothing to fix right now.', 'info')
    else notify(`Auto-Fix: ${cleaned.cleaned} cleaned, ${fetched.fetched} new lyrics, ${upgraded} upgrades to synced`, 'success')
  } catch (err) {
    console.error('Auto-fix failed:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isRunningAction.value = false
  }
}

async function runUpgradeUnsyncedQuiet(cap: number): Promise<number> {
  const targets = tracks.value
    .filter(t => mapLyricsType(t.lyrics_type) === 'unsynced')
    .slice(0, cap)
    .map(t => t.id)
  if (targets.length === 0) return 0
  const runId = lyricsApi.newBatchRunId()
  const res = await lyricsApi.batchFetchLyricsWithProgress(targets, runId, 'line', {
    upgradeUnsynced: true,
  })
  return res.fetched
}

// ==============================================
// PROVIDER SETTINGS (real backend config)
// ==============================================

// PL-63: las mismas opciones que Settings > Lyrics, para que un valor guardado
// en un sitio no salga en blanco (ni se pise) en el otro.
const lyricsSettingsOptions = useLyricsSettings()
const router = useRouter()

function openLyricsSettings(): void {
  showProviderSettings.value = false
  void router?.push({ path: '/settings', query: { tab: 'lyrics' } })
}

const providers = ref<LyricsProviderSetting[]>([])
const providerForm = ref<LyricsConfig | null>(null)
const testingProviderId = ref<string | null>(null)
const testResults = ref<Record<string, boolean>>({})
const isSavingProviders = ref(false)

function defaultConfig(): LyricsConfig {
  return {
    id: 1,
    min_sync_level: 'none',
    preferred_language: 'original',
    storage_format: 'lrc',
    auto_fetch_on_import: false,
    retry_failed: false,
    retry_frequency: 'weekly',
  }
}

async function loadProviderSettings() {
  try {
    providers.value = await settingsApi.getLyricsProviders()
  } catch (err) {
    console.error('Failed to load lyrics providers:', err)
    providers.value = []
  }
  try {
    const cfg = await settingsApi.getLyricsConfig()
    providerForm.value = {
      ...defaultConfig(),
      ...cfg,
      // '' y «any» eran del diálogo antiguo y valen lo mismo que «original».
      preferred_language: ['', 'any'].includes(cfg.preferred_language ?? '') ? 'original' : cfg.preferred_language,
      // Mismos valores que Ajustes → Letras (#761); los antiguos «ttml»/«plain» se guardaban como LRC.
      storage_format: ['lrc', 'embedded', 'database'].includes(cfg.storage_format) ? cfg.storage_format : 'lrc',
    }
  } catch (err) {
    console.warn('Lyrics config unavailable, using defaults:', err)
    providerForm.value = defaultConfig()
  }
}

async function toggleProvider(provider: LyricsProviderSetting) {
  const next = !provider.enabled
  provider.enabled = next
  try {
    const saved = await settingsApi.updateLyricsProvider(provider.provider_id, next, provider.priority)
    Object.assign(provider, saved)
  } catch (err) {
    provider.enabled = !next
    console.error('Failed to toggle provider:', err)
    notify(formatActionError(err), 'error')
  }
}

async function moveProvider(index: number, dir: -1 | 1) {
  const target = index + dir
  if (target < 0 || target >= providers.value.length) return
  const ids = providers.value.map(p => p.provider_id)
  const tmp = ids[index]
  ids[index] = ids[target]
  ids[target] = tmp
  try {
    providers.value = await settingsApi.reorderLyricsProviders(ids)
  } catch (err) {
    console.error('Failed to reorder providers:', err)
    notify(formatActionError(err), 'error')
  }
}

async function testProvider(provider: LyricsProviderSetting) {
  testingProviderId.value = provider.provider_id
  try {
    testResults.value[provider.provider_id] = await settingsApi.testLyricsProvider(provider.provider_id)
  } catch (err) {
    testResults.value[provider.provider_id] = false
    // La sonda dice qué falta (credencial, red): sin esto solo se vería una cruz.
    notify(`${provider.provider_name}: ${formatActionError(err)}`, 'error')
  } finally {
    testingProviderId.value = null
  }
}

async function saveProviderSettings() {
  if (!providerForm.value) return
  isSavingProviders.value = true
  try {
    providerForm.value = { ...(await settingsApi.updateLyricsConfig(providerForm.value)) }
    notify('Lyrics preferences saved', 'success')
    showProviderSettings.value = false
  } catch (err) {
    console.error('Failed to save lyrics config:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isSavingProviders.value = false
  }
}

// ==============================================
// VERSIONS + PIN (persisted, not session state)
// ==============================================

/**
 * Persisted versions of the selected track, as returned by the backend. The
 * listing is the source of truth for the pin and for the active-version badge:
 * it is re-read after every pin/unpin instead of trusting the row just clicked.
 */
const trackVersions = ref<LyricsVersion[]>([])
const isPinningVersion = ref(false)

/** #793: the saved-versions list reads best quality first (syllable, word, line, plain). */
const versionsByQuality = computed(() => orderVersionsByQuality(trackVersions.value))

const activePersistedVersion = computed<LyricsVersion | null>(() => (
  trackVersions.value.find(version => version.active) ?? null
))

function versionSourceLabel(version: LyricsVersion): string {
  const provider = providers.value.find(p => p.provider_id === version.provider_id)
  return provider?.provider_name || version.source || version.provider_id || 'unknown'
}

async function loadTrackVersions(trackId: number | null = selectedTrackId.value) {
  if (!trackId) {
    trackVersions.value = []
    return
  }
  try {
    const versions = await lyricsApi.getLyricsVersions(trackId)
    // A slower response for a previous selection must not overwrite the badge.
    if (selectedTrackId.value === trackId) trackVersions.value = versions
  } catch (err) {
    console.error('Failed to load lyrics versions:', err)
    if (selectedTrackId.value === trackId) trackVersions.value = []
  }
}

async function openHistory() {
  showLyricsHistory.value = true
  await loadTrackVersions()
}

/** Re-read the active version so the badge and editor show persisted state. */
async function refreshPersistedActiveVersion(trackId: number) {
  await loadTrackLyrics(trackId)
}

async function pinVersion(version: LyricsVersion) {
  if (!selectedTrackId.value || isPinningVersion.value) return
  isPinningVersion.value = true
  try {
    trackVersions.value = await lyricsApi.pinLyricsVersion(version.track_id, version.id)
    await refreshPersistedActiveVersion(version.track_id)
    notify('Version pinned: it is now the active version', 'success')
  } catch (err) {
    console.error('Failed to pin lyrics version:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isPinningVersion.value = false
  }
}

async function unpinVersion(version: LyricsVersion) {
  if (!selectedTrackId.value || isPinningVersion.value) return
  isPinningVersion.value = true
  try {
    trackVersions.value = await lyricsApi.unpinLyricsVersion(version.track_id)
    await refreshPersistedActiveVersion(version.track_id)
    notify('Version unpinned: the rule chooses the active version again', 'success')
  } catch (err) {
    console.error('Failed to unpin lyrics version:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isPinningVersion.value = false
  }
}

// ==============================================
// ADVANCED SYNC EDITOR
// ==============================================

interface SyncLine {
  t: number | null
  text: string
  /** Stored line time the word timings belong to: they move with the line. */
  wordsAt?: number
}
interface MarkedSyncEntry { line: SyncLine & { t: number }; index: number }
const syncLines = ref<SyncLine[]>([])
let syncHeader: string[] = []
let syncTrackId: number | null = null
const syncSelectedIdx = ref(0)
const shiftSeconds = ref(0)
const isSavingSync = ref(false)
const waveformBars = Array.from({ length: 80 }, (_, i) => 25 + Math.abs(Math.sin(i * 1.7) * 55) + (i % 7) * 3)

/** Marked lines with their position in the full list, so timestamps can be cleared safely. */
const markedSyncEntries = computed<MarkedSyncEntry[]>(() => {
  const out: MarkedSyncEntry[] = []
  syncLines.value.forEach((line, index) => {
    if (line.t !== null) out.push({ line: line as SyncLine & { t: number }, index })
  })
  return out
})

const waveRulerTicks = computed(() => {
  const dur = Math.max(effectiveDurationSec.value, 1)
  const n = 8
  return Array.from({ length: n }, (_, i) => (dur * i) / (n - 1))
})

function linePct(sec: number): number {
  const dur = effectiveDurationSec.value
  if (dur <= 0) return 0
  return Math.min(100, Math.max(0, (sec / dur) * 100))
}

/**
 * Every row of the stored text, timed or not. Times are shown as they play
 * (`[offset:]` applied), so that tag is not written back.
 */
function readSyncLines(content: string): SyncLine[] {
  if (isTtml(content)) {
    syncHeader = []
    return readTtmlLines(content)
  }
  const rows = content.split(/\r?\n/)
  syncHeader = rows.filter(row => HEADER_TAG_RE.test(row) && !/^\s*\[offset:/i.test(row))
  const offset = lrcOffsetSec(content)
  const lines: SyncLine[] = []
  for (const row of rows) {
    if (HEADER_TAG_RE.test(row)) continue
    const stamped = parseLrc(row)
    if (stamped.length === 0) {
      if (row.trim()) lines.push({ t: null, text: row.trim() })
      continue
    }
    for (const line of stamped) {
      lines.push({ t: Math.max(0, line.t - offset), text: line.text, wordsAt: line.t })
    }
  }
  // Rows with several stamps expand out of order; untimed rows stay where they are.
  const timed = lines.filter(line => line.t !== null).sort((a, b) => (a.t ?? 0) - (b.t ?? 0))
  return lines.map(line => (line.t === null ? line : timed.shift()!))
}

function readTtmlLines(content: string): SyncLine[] {
  return buildLyricsDocument({ content, format: 'ttml', sync_level: null })
    .lines.map(line => ({ t: line.timeSec, text: line.text }))
}

function openSyncEditor() {
  if (!currentTrack.value || isLoadingLyrics.value) return
  const source = editableLyrics.value.trim() ? editableLyrics.value : activeLyrics.value?.content ?? ''
  syncLines.value = readSyncLines(source)
  if (syncLines.value.length === 0) syncLines.value = [{ t: null, text: '' }]
  syncBaselineSnapshot.value = serializeSyncLinesState(syncLines.value)
  syncTrackId = selectedTrackId.value
  syncSelectedIdx.value = 0
  showSyncEditor.value = true
}

async function cancelSyncEditor() {
  if (isSyncDirty.value) {
    const confirmed = await confirmDiscard()
    if (!confirmed) return
  }
  showSyncEditor.value = false
}

function addSyncLine() {
  syncLines.value.push({ t: null, text: '' })
  syncSelectedIdx.value = syncLines.value.length - 1
}

function markLineAtPlayhead(index?: number) {
  const idx = index ?? syncSelectedIdx.value
  const line = syncLines.value[idx]
  if (!line || !requireSelectedPlaying()) return
  line.t = Math.max(0, Math.round(playbackPosition.value * 100) / 100)
  if (idx < syncLines.value.length - 1) syncSelectedIdx.value = idx + 1
}

function clearLineTimestamp(index: number) {
  const line = syncLines.value[index]
  if (line) line.t = null
}

function clearAllTimestamps() {
  for (const l of syncLines.value) l.t = null
  notify('All timestamps cleared', 'info')
}

function shiftAllTimestamps() {
  const delta = Number(shiftSeconds.value)
  if (!Number.isFinite(delta) || delta === 0) return
  for (const l of syncLines.value) {
    if (l.t !== null) l.t = Math.max(0, Math.round((l.t + delta) * 100) / 100)
  }
}

function snapToGrid() {
  for (const l of syncLines.value) {
    if (l.t !== null) l.t = Math.round(l.t * 2) / 2
  }
}

function validateSyncTiming() {
  const marked = markedSyncEntries.value
  if (marked.length === 0) {
    notify('No timestamps marked yet', 'info')
    return
  }
  let bad = 0
  for (let i = 1; i < marked.length; i++) {
    if (marked[i].line.t < marked[i - 1].line.t) bad++
  }
  notify(bad === 0
    ? `Valid timing: ${marked.length} marks in monotonic order`
    : `${bad} backward jump(s) detected — check the marked lines`,
    bad === 0 ? 'success' : 'error')
}

function onSyncTimeInput(index: number, value: string) {
  const line = syncLines.value[index]
  if (!line) return
  const m = value.trim().match(/^(\d{1,2}):(\d{2})(?:\.(\d{1,3}))?$/)
  if (!m) {
    notify(`Invalid timestamp: "${value}" (use mm:ss.xx)`, 'error')
    return
  }
  const fracRaw = m[3] ?? '0'
  const frac = parseInt(fracRaw.padEnd(3, '0').slice(0, 3), 10) / 1000
  line.t = parseInt(m[1], 10) * 60 + parseInt(m[2], 10) + frac
}

function onSyncEditorKeydown(_e: KeyboardEvent) {
  // Handled centrally in onGlobalKeydown (see below) so shortcuts work
  // even when focus sits on an inner input.
}

function onSyncEditorShortcuts(e: KeyboardEvent) {
  const tag = (e.target as HTMLElement)?.tagName
  const inTextField = tag === 'INPUT' || tag === 'TEXTAREA'

  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') return // handled elsewhere
  // Never hijack typing keys while the user edits a field
  if (inTextField && e.key !== 'Escape') {
    if (e.key === ' ' || e.key === 'Enter' || e.key === 'Backspace' || e.key.startsWith('Arrow')) return
  }
  switch (e.key) {
    case ' ':
      e.preventDefault()
      markLineAtPlayhead()
      break
    case 'Enter':
      e.preventDefault()
      syncSelectedIdx.value = Math.min(syncSelectedIdx.value + 1, syncLines.value.length - 1)
      break
    case 'Backspace': {
      e.preventDefault()
      const entries = markedSyncEntries.value
      if (entries.length > 0) {
        syncLines.value[entries[entries.length - 1].index].t = null
      }
      break
    }
    case 'ArrowDown':
      e.preventDefault()
      syncSelectedIdx.value = Math.min(syncSelectedIdx.value + 1, syncLines.value.length - 1)
      break
    case 'ArrowUp':
      e.preventDefault()
      syncSelectedIdx.value = Math.max(syncSelectedIdx.value - 1, 0)
      break
  }
}

function seekFromWaveform(e: MouseEvent) {
  const target = e.currentTarget as HTMLElement
  const rect = target.getBoundingClientRect()
  const ratio = rect.width > 0 ? (e.clientX - rect.left) / rect.width : 0
  onSeekPercent(ratio * 100)
}

function handleWaveformKeydown(e: KeyboardEvent) {
  const dur = effectiveDurationSec.value
  if (dur <= 0) return
  const stepSec = 5
  const largeStepSec = 15
  let nextSec: number | null = null
  if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') {
    nextSec = Math.max(0, playbackPosition.value - stepSec)
  } else if (e.key === 'ArrowRight' || e.key === 'ArrowUp') {
    nextSec = Math.min(dur, playbackPosition.value + stepSec)
  } else if (e.key === 'PageDown') {
    nextSec = Math.max(0, playbackPosition.value - largeStepSec)
  } else if (e.key === 'PageUp') {
    nextSec = Math.min(dur, playbackPosition.value + largeStepSec)
  } else if (e.key === 'Home') {
    nextSec = 0
  } else if (e.key === 'End') {
    nextSec = dur
  }
  if (nextSec !== null) {
    e.preventDefault()
    e.stopPropagation()
    onSeekPercent((nextSec / dur) * 100)
  }
}

/** Stored form of the editor rows: unmarked ones keep their place, without a stamp. */
function buildSyncContent(): string {
  // Marked lines go in time order into the marked slots.
  const timed = [...markedSyncEntries.value].map(e => e.line).sort((a, b) => a.t - b.t)
  const body = syncLines.value.flatMap(line => {
    if (line.t === null) {
      const text = line.text.replace(WORD_TIMESTAMP_RE, '').trim()
      return text ? [text] : []
    }
    const next = timed.shift()!
    const delta = next.wordsAt === undefined ? 0 : next.t - next.wordsAt
    const text = delta === 0 ? next.text : next.text.replace(WORD_TIMESTAMP_RE, (_, m, sec, frac = '') => (
      `<${formatClock(parseInt(m, 10) * 60 + parseInt(sec, 10) + Number(`0.${frac || 0}`) + delta)}>`
    ))
    return [`[${formatClock(next.t)}]${text}`]
  })
  return [...syncHeader, ...body].join('\n')
}

async function saveSyncEditor() {
  const trackId = selectedTrackId.value
  if (!trackId || trackId !== syncTrackId || isSavingSync.value) return
  const marked = markedSyncEntries.value.length
  if (marked === 0) {
    notify('Mark at least one line before saving', 'info')
    return
  }
  const previous = activeLyrics.value
  isSavingSync.value = true
  try {
    const content = buildSyncContent()
    const unmarked = syncLines.value.filter(line => line.t === null && line.text.trim()).length
    const { syncLevel } = describeContent(content, previous?.sync_level)
    const result = await lyricsApi.saveLyrics({
      trackId,
      format: 'lrc',
      content,
      syncLevel,
      source: 'manual',
      language: previous?.language ?? undefined,
    })
    if (showSavedLyrics(trackId, result)) {
      editBaselineLyrics.value = content
      syncBaselineSnapshot.value = serializeSyncLinesState(syncLines.value)
      tokenDocument.value = null
      showSyncEditor.value = false
      isEditing.value = false
    }
    await Promise.all([refreshTracks(), loadLyricsStats()])
    notify(
      unmarked > 0
        ? `Sync saved: ${marked} marked lines. ${unmarked} unmarked kept in the text.`
        : `Sync saved: ${marked} marked lines`,
      'success'
    )
  } catch (err) {
    console.error('Failed to save sync:', err)
    notify(formatActionError(err), 'error')
  } finally {
    isSavingSync.value = false
  }
}

// ==============================================
// SELECTION + HELPERS
// ==============================================

function hasUnsavedLyricsEdit(): boolean {
  if (!isEditing.value) return false
  const persisted = currentLyrics.value?.content ?? ''
  if (tokenDocument.value && editorMode.value === 'visual') {
    if (!tokenDocumentChanged(tokenDocument.value)) {
      return tokenDocument.value.original !== persisted
    }
    if (validateTokenDocument(tokenDocument.value) !== null) return true
    return serializeTokenDocument(tokenDocument.value) !== persisted
  }
  return editableLyrics.value !== persisted
}

let confirmingBackToList = false

async function leaveSelectedTrack() {
  if (confirmingBackToList) return
  if (hasUnsavedLyricsEdit()) {
    confirmingBackToList = true
    try {
      const ok = await confirm(
        'Discard unsaved lyrics changes and return to the track list?',
        {
          title: 'Unsaved Lyrics Changes',
          variant: 'warning',
          confirmLabel: 'Discard',
        },
      )
      if (ok !== true) return
    } finally {
      confirmingBackToList = false
    }
  }
  lyricsLoadSeq++
  isEditing.value = false
  tokenDocument.value = null
  validationMessage.value = null
  selectedTrackId.value = null
}

// PL-38: nada de la pista anterior sigue abierto ni se puede guardar en la nueva.
function applyTrackSelection(track: LibraryTrack) {
  if (selectedTrackId.value !== track.id) {
    selectedTrackId.value = track.id
    tokenDocument.value = null
    validationMessage.value = null
    importError.value = null
    lyricsResults.value = []
    lyricsSearchSeq++
    isSearching.value = false
    showFetchDialog.value = false
    showSyncEditor.value = false
    showLyricsHistory.value = false
    showDeleteConfirmModal.value = false
  }
  selectedRow.value = track
  isEditing.value = false
  void loadTrackLyrics(track.id)
}

function selectTrack(track: LibraryTrack) {
  if (selectedTrackId.value === track.id && (isEditing.value || showSyncEditor.value)) {
    return
  }
  if (!isDirty.value) {
    applyTrackSelection(track)
    return
  }
  void confirmDiscard().then((confirmed) => {
    if (confirmed) applyTrackSelection(track)
  })
}

function toggleTrackSelection(trackId: number) {
  const index = selectedTracks.value.indexOf(trackId)
  if (index === -1) {
    selectedTracks.value.push(trackId)
  } else {
    selectedTracks.value.splice(index, 1)
  }
}

function clearSelection() {
  selectedTracks.value = []
}

// #747: Shift+clic marca desde la última pista marcada; Ctrl/Cmd+clic alterna una.
let selectionAnchorId: number | null = null

function selectRange(trackId: number) {
  const ids = rangeIds(filteredTracks.value.map(t => t.id), selectionAnchorId, trackId)
  ids.filter(id => !selectedTracks.value.includes(id)).forEach(toggleTrackSelection)
  selectionAnchorId = trackId
}

function handleRowClick(track: LibraryTrack, event: MouseEvent) {
  if (event.shiftKey) return selectRange(track.id)
  if (event.ctrlKey || event.metaKey) toggleTrackSelection(track.id)
  else selectTrack(track)
  selectionAnchorId = track.id
}

// El navegador ya ha volteado la casilla: se repone según la selección.
function handleCheckboxClick(trackId: number, event: MouseEvent) {
  if (event.shiftKey) selectRange(trackId)
  else {
    toggleTrackSelection(trackId)
    selectionAnchorId = trackId
  }
  ;(event.target as HTMLInputElement).checked = selectedTracks.value.includes(trackId)
}

function mapLyricsType(type: string | null): 'synced' | 'unsynced' | 'instrumental' | 'none' {
  if (type === 'instrumental') return 'instrumental'
  if (type === 'synced' || type === 'timed' || type === 'lrc' || type === 'ttml') return 'synced'
  if (type === 'plain') return 'unsynced'
  return 'none'
}

// Initialize
onMounted(async () => {
  window.addEventListener('keydown', onGlobalKeydown)
  await Promise.all([loadTracks(), loadLyricsStats(), loadProviderSettings()])
  // Con ?trackId (abrir las letras de una pista desde otra vista) se siguen
  // pidiendo páginas hasta encontrarla, y se selecciona y se trae a la vista.
  const targetId = Number(route?.query?.trackId)
  if (Number.isFinite(targetId) && targetId > 0) {
    let found = tracks.value.find(t => t.id === targetId)
    for (let page = 0; !found && tracksHasMore.value && page < 80; page++) {
      await loadMoreTracks()
      found = tracks.value.find(t => t.id === targetId)
    }
    if (found) {
      selectTrack(found)
      await nextTick()
      const index = filteredTracks.value.findIndex(t => t.id === targetId)
      if (index >= 0 && trackListRef.value) {
        trackListRef.value.scrollTop = Math.max(0, (index - 1) * trackRowHeight.value)
        trackScrollTop.value = trackListRef.value.scrollTop
      }
    }
  }
})

onUnmounted(() => {
  window.removeEventListener('keydown', onGlobalKeydown)
  if (lyricsSearchTimer) clearTimeout(lyricsSearchTimer)
  if (actionTimer) clearTimeout(actionTimer)
  for (const unlisten of activeListeners) {
    try {
      unlisten()
    } catch (e) {
      console.error('Error cleaning up listener:', e)
    }
  }
  activeListeners.clear()
})
</script>

<style scoped>
.custom-scrollbar::-webkit-scrollbar {
  width: 8px;
  height: 8px;
}

.custom-scrollbar::-webkit-scrollbar-track {
  background: transparent;
}

.custom-scrollbar::-webkit-scrollbar-thumb {
  background: var(--border);
  border-radius: 4px;
}

.custom-scrollbar::-webkit-scrollbar-thumb:hover {
  background: var(--border-strong);
}

/* Fade transition */
.fade-enter-active,
.fade-leave-active {
  transition: opacity 0.2s ease;
}
.fade-enter-from,
.fade-leave-to {
  opacity: 0;
}

/* Slide down transition */
.slide-down-enter-active,
.slide-down-leave-active {
  transition: all 0.2s ease;
}
.slide-down-enter-from,
.slide-down-leave-to {
  opacity: 0;
  transform: translateY(-10px);
}

/* Line clamp utility */
.line-clamp-2 {
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
}

.line-clamp-3 {
  display: -webkit-box;
  -webkit-line-clamp: 3;
  -webkit-box-orient: vertical;
  overflow: hidden;
}

/* X-46: stack on tablet widths and switch to two-step list/viewer on narrow panes. */
.mobile-pane-back {
  display: none;
}

@container page-content (min-width: 641px) and (max-width: 840px) {
  .lyrics-split {
    flex-direction: column;
  }

  .lyrics-track-list {
    width: 100%;
    flex: 0 0 42%;
    min-height: 180px;
    border-right: 0;
    border-bottom: 1px solid var(--border);
  }

  .lyrics-viewer {
    width: 100%;
    flex: 1 1 0%;
    min-height: 0;
  }
}

@container page-content (max-width: 640px) {
  .lyrics-split {
    flex-direction: column;
  }

  .lyrics-split[data-has-selection="false"] .lyrics-track-list {
    width: 100%;
    flex: 1 1 0%;
    min-height: 0;
    border-right: 0;
  }

  .lyrics-split[data-has-selection="false"] .lyrics-viewer {
    display: none;
  }

  .lyrics-split[data-has-selection="true"] .lyrics-track-list {
    display: none;
  }

  .lyrics-split[data-has-selection="true"] .lyrics-viewer {
    width: 100%;
    flex: 1 1 0%;
    min-height: 0;
  }

  .mobile-pane-back {
    display: inline-flex;
  }

  .viewer-header__row {
    padding-inline: var(--space-3);
    gap: var(--space-2);
  }
}
</style>
