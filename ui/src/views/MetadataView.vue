<template>
  <div class="metadata-page h-full flex flex-col bg-base overflow-hidden">
    <div class="page-top">
      <PageHeader
        :icon="ICONS.nav.metadata"
        eyebrow="Enrichment"
        title="Metadata"
        subtitle="Score, fix, and verify catalog tags, identifiers, and embedded file metadata"
      >
        <template #badges>
          <AppBadge tone="accent" data-testid="metadata-total">{{ totalTracks.toLocaleString() }} tracks</AppBadge>
        </template>
        <template #actions>
          <button @click="showQualityReport = true" class="btn btn--compact btn--secondary" title="Analyze Quality">
            <AppIcon :name="ICONS.system.quality" size="sm" />
            Analyze Quality
          </button>
          <!-- MET-03 / LY-04: cover sweep for downloaded albums -->
          <button
            @click="openCoverSweepDialog"
            :disabled="isCoverSweepRunning"
            data-testid="open-cover-sweep"
            class="btn btn--compact btn--secondary"
            title="Animated cover sweep for downloaded albums: saves cover.webp and cover.animated.webp next to the audio without modifying the FLAC CoverFront."
          >
            <AppIcon :name="isCoverSweepRunning ? ICONS.status.loading : ICONS.library.animatedCover" size="sm" :class="isCoverSweepRunning && 'animate-spin'" />
            Animated Covers
          </button>
        </template>
      </PageHeader>

      <!-- Tarjeta de filtros a todo el ancho (Stitch 09): filtros, búsqueda, orden y revisiones. -->
      <!-- Filtros: estándar de la tarjeta de 06 · Downloads (FilterBar). -->
      <FilterBar
        v-model="filterType"
        v-model:query="searchQuery"
        :options="metadataFilterTabs"
        label="Filter tracks"
        searchable
        search-placeholder="Search tracks..."
        search-label="Search tracks: title, artist or album"
      >
        <template #controls>
          <select v-model="sortBy" aria-label="Sort tracks by" class="filter-field">
            <option value="title">Title</option>
            <option value="artist">Artist</option>
            <option value="album">Album</option>
            <option value="score">Metadata Score</option>
            <option value="date">Date Added</option>
          </select>
          <span v-if="isRefreshing" class="material-symbols-outlined text-accent text-[16px] animate-spin" title="Refreshing tracks..." aria-label="Refreshing tracks">sync</span>
        </template>
        <template #trailing>
          <!-- Analyze Quality y Animated Covers viven en la cabecera de página. -->

          <!-- S158: Tidal Repair Dry-Run Review Button -->
          <button @click="showTidalRepairModal = true" class="btn btn--icon btn--secondary text-info" title="Review Tidal Repair Dry-Run Plan" aria-label="Review Tidal Repair Dry-Run Plan">
            <span class="material-symbols-outlined text-[20px]">build_circle</span>
          </button>

          <!-- S163: Applied Repairs History Button -->
          <button @click="showRepairHistoryModal = true" class="btn btn--icon btn--secondary text-accent-ink" title="View Applied Repairs History" aria-label="View Applied Repairs History">
            <span class="material-symbols-outlined text-[20px]">history_edu</span>
          </button>

          <!-- 80c (#437): contradicciones de metadatos pendientes de decisión -->
          <button
            @click="openMetadataReviews"
            data-testid="open-metadata-reviews"
            class="btn btn--icon btn--secondary relative text-warn"
            title="Review metadata contradictions"
            aria-label="Review metadata contradictions"
          >
            <span class="material-symbols-outlined text-[20px]">rule</span>
            <span
              v-if="pendingMetadataReviewCount > 0"
              data-testid="metadata-review-count"
              class="absolute -top-1 -right-1 min-w-4 h-4 px-1 rounded-full bg-warn text-on-accent text-label-sm font-semibold leading-4 text-center tabular-nums"
            >{{ pendingMetadataReviewCount }}</span>
          </button>
        </template>
      </FilterBar>
    </div>
    <div class="metadata-split flex-1 min-h-0 flex mt-(--density-gutter) border-t border-line" :data-detail-open="narrowDetailOpen && (selectedTracks.length > 0 || showAutoFixPanel) ? 'true' : 'false'">

    <!-- Left Panel: Track Selector (40%) -->
    <div class="track-selector w-2/5 flex flex-col border-r border-line relative">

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
            <button type="button" data-testid="metadata-open-detail" @click="narrowDetailOpen = true" class="mobile-batch-edit btn btn--compact btn--primary">
              <span class="material-symbols-outlined text-[14px]">edit</span>
              Edit
            </button>
            <button @click="showAutoFixPanel = !showAutoFixPanel; if (showAutoFixPanel) narrowDetailOpen = true" class="btn btn--compact btn--secondary text-accent-ink">
              <span class="material-symbols-outlined text-[14px]">auto_fix_high</span>
              Auto-Fix
            </button>
            <button @click="exportSelectedMetadata" :disabled="isExportingMetadata" class="btn btn--compact btn--secondary text-info">
              <span :class="['material-symbols-outlined text-[14px]', isExportingMetadata && 'animate-spin']">{{ isExportingMetadata ? 'progress_activity' : 'download' }}</span>
              Export
            </button>
            <button @click="selectAll" class="btn btn--ghost btn--compact target-min text-xs text-accent hover:underline">Select All</button>
            <button @click="fetchMissingArtwork()" :disabled="isFetchingArt" class="btn btn--compact btn--secondary text-ok" title="Whole library, not only the selection: up to 100 albums without a cover per run">
              <span :class="['material-symbols-outlined text-[14px]', isFetchingArt && 'animate-spin']">{{ isFetchingArt ? 'progress_activity' : 'image' }}</span>
              Fetch Art (library)
            </button>
            <button @click="reconcileMbTags()" :disabled="isReconcilingMbTags" class="btn btn--compact btn--secondary text-info" title="Whole library, not only the selection. Reconciles Vorbis MUSICBRAINZ_TRACKID comments in physical FLACs with tracks.musicbrainz_id in the database">
              <span :class="['material-symbols-outlined text-[14px]', isReconcilingMbTags && 'animate-spin']">{{ isReconcilingMbTags ? 'progress_activity' : 'sync' }}</span>
              Reconcile MB (library)
            </button>
          </template>
        </SelectionBar>
      </div>

      <!-- Library metadata completeness strip (real get_metadata_stats data) -->
      <div
        v-if="metadataStats"
        class="mx-4 mt-3 shrink-0 flex flex-wrap items-center gap-x-4 gap-y-1 rounded-xl bg-lowest border border-line px-4 py-2 text-label-sm text-ink-2 tabular-nums"
      >
        <span class="font-medium text-ink">{{ metadataStats.total_tracks }} tracks</span>
        <span :class="statPct(metadataStats.with_isrc, metadataStats.total_tracks) >= 90 ? 'text-ok' : ''">ISRC {{ statPct(metadataStats.with_isrc, metadataStats.total_tracks) }}%</span>
        <span :class="statPct(metadataStats.with_musicbrainz_id, metadataStats.total_tracks) >= 90 ? 'text-ok' : ''">MBID {{ statPct(metadataStats.with_musicbrainz_id, metadataStats.total_tracks) }}%</span>
        <span :class="statPct(metadataStats.with_art, metadataStats.total_tracks) >= 90 ? 'text-ok' : ''">Album Art {{ statPct(metadataStats.with_art, metadataStats.total_tracks) }}%</span>
        <span>Genre {{ statPct(metadataStats.with_genre, metadataStats.total_tracks) }}%</span>
        <span>Year {{ statPct(metadataStats.with_year, metadataStats.total_tracks) }}%</span>
        <span class="ml-auto font-mono">Average completeness {{ metadataStats.average_completeness.toFixed(1) }}%</span>
      </div>

      <!-- Background refresh error (keeps loaded tracks visible) -->
      <div v-if="loadError && tracks.length > 0" data-testid="metadata-refresh-error" class="mx-4 mt-3 shrink-0">
        <ErrorMessage
          variant="card"
          title="Could not refresh tracks"
          :message="loadError"
          retry-label="Try Again"
          retry-testid="metadata-load-retry"
          secondary-label="Dismiss"
          @retry="loadTracks(true)"
          @secondary="loadError = null"
        />
      </div>

      <!-- Loading State (initial only) -->
      <div v-if="(isLoading || isSearchPending) && tracks.length === 0" class="flex-1 min-h-0">
        <SkeletonRows :count="10" label="Loading tracks…" />
      </div>

      <!-- Error State (initial load failed) -->
      <div v-else-if="loadError && !isLoading && tracks.length === 0" data-testid="metadata-load-error" class="flex-1 flex items-center justify-center p-6">
        <ErrorMessage
          class="max-w-xl w-full"
          title="Could not load tracks"
          :message="loadError"
          retry-label="Try Again"
          retry-testid="metadata-load-retry"
          @retry="loadTracks()"
        />
      </div>

      <!-- Empty State -->
      <div v-else-if="!isLoading && tracks.length === 0 && !isNarrowed" data-testid="metadata-empty-library" class="flex-1 flex items-center justify-center">
        <EmptyState
          :icon="ICONS.nav.library"
          title="No tracks in library"
          hint="Import music from streaming services or scan local files to get started"
          action-label="Connect Services"
          @action="router?.push('/accounts')"
        />
      </div>

      <div v-else-if="!isLoading && tracks.length === 0" data-testid="metadata-no-matches" class="flex-1 p-6">
        <EmptyState
          kind="filtered"
          compact
          title="No tracks match your search or filters"
          action-label="Clear filters"
          @action="clearSearchAndFilters"
        />
      </div>

      <!-- Track List with High-Performance Virtual Scrolling -->
      <div
        v-else
        ref="trackContainerRef"
        @scroll="onTrackScroll"
        class="track-list flex-1 overflow-y-auto custom-scrollbar relative"
      >
        <div v-if="filteredTracks.length === 0" data-testid="metadata-no-matches" class="p-6">
          <EmptyState
            kind="filtered"
            compact
            title="No tracks match current filters"
            action-label="Clear filters"
            @action="clearSearchAndFilters"
          />
        </div>
        <!-- Virtual scroll spacer -->
        <div v-else :style="{ height: totalVirtualHeight + 'px', position: 'relative', width: '100%' }">
          <!-- Rendered visible items window -->
          <div :style="{ transform: `translateY(${virtualOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }">
            <div
              v-for="track in visibleTracks"
              :key="track.id"
              @click="handleRowClick(track, $event)"
              @contextmenu.prevent="openActionMenu(track, $event)"
              :style="{ height: rowHeight + 'px' }"
              :class="[
                'track-row relative flex items-center gap-3 px-4 cursor-pointer transition-colors border-l-2 box-border',
                density === 'compact' ? 'py-0.5' : 'py-3',
                selectedTracks.includes(track.id) ? 'bg-accent-soft border-l-accent' :
                track.issues > 0 ? 'border-l-warn hover:bg-elevated' :
                'border-l-transparent hover:bg-elevated'
              ]"
            >
              <StretchedButton
                :label="`Select ${track.title} by ${track.artist}`"
              />
              <!-- Checkbox -->
              <input
                type="checkbox"
                :checked="selectedTracks.includes(track.id)"
                :aria-label="`Select ${track.title} for batch edit`"
                @click.stop="handleCheckboxClick(track.id, $event)"
                class="relative z-10 w-4 h-4 rounded border-line-control text-accent focus:ring-accent shrink-0"
              >

              <!-- Album Art -->
              <div :class="['rounded bg-lowest border border-line/60 shrink-0 overflow-hidden', density === 'compact' ? 'w-7 h-7' : 'w-10 h-10']">
                <img v-if="track.coverUrl" :src="track.coverUrl" :alt="track.album" class="w-full h-full object-cover" loading="lazy">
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
                <p class="text-xs text-ink-2 truncate">{{ track.artist }}</p>
              </div>

              <!-- Metadata Score -->
              <div class="flex items-center gap-2 shrink-0">
                <div :class="['relative rounded-full flex items-center justify-center', density === 'compact' ? 'w-7 h-7' : 'w-9 h-9', getScoreBackground(track.score)]">
                  <svg class="absolute inset-0" viewBox="0 0 36 36">
                    <circle cx="18" cy="18" r="15" fill="none" stroke="currentColor" stroke-width="3" class="opacity-20" />
                    <circle
                      cx="18" cy="18" r="15" fill="none" stroke="currentColor" stroke-width="3"
                      :stroke-dasharray="`${track.score} 100`"
                      stroke-linecap="round"
                      transform="rotate(-90 18 18)"
                    />
                  </svg>
                  <span class="text-label-sm font-bold tabular-nums">{{ track.score }}%</span>
                </div>

                <!-- Issues Badge -->
                <AppBadge v-if="track.issues > 0" tone="error">{{ track.issues }}</AppBadge>

                <!-- Inline Action Menu -->
                <div class="relative z-10 group/menu">
                  <button type="button" :aria-label="`Actions for ${track.title}`" @click.stop="openActionMenu(track, $event)" class="p-1 hover:bg-highest rounded text-ink-3 hover:text-ink">
                    <span class="material-symbols-outlined text-[20px]" aria-hidden="true">more_vert</span>
                  </button>
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- Right Panel: Metadata Editor (60%) -->
    <div class="metadata-editor w-3/5 flex flex-col overflow-hidden">
      <div v-if="narrowDetailOpen && (selectedTracks.length > 0 || showAutoFixPanel)" class="mobile-pane-bar px-3 py-2 border-b border-line bg-shell shrink-0">
        <button
          type="button"
          class="btn btn--ghost btn--compact target-min"
          data-testid="metadata-back-to-list"
          aria-label="Back to tracks"
          @click="narrowDetailOpen = false"
        >
          <AppIcon :name="ICONS.nav.wizardBack" size="sm" />
          <span>Tracks</span>
        </button>
      </div>

      <!-- Auto-Fix Tools Panel (Collapsible) -->
      <Transition name="slide-down">
        <div v-if="showAutoFixPanel" class="autofix-panel shrink-0 border-b border-line">
          <button @click="showAutoFixPanel = false" class="w-full px-6 py-3 flex items-center justify-between bg-accent-soft hover:bg-accent-soft transition-colors">
            <div class="flex items-center gap-2">
              <span class="material-symbols-outlined text-accent text-[20px]">auto_fix_high</span>
              <span class="font-semibold text-ink">Auto-Fix Tools</span>
              <span class="px-2 py-0.5 bg-accent/20 text-accent text-xs font-medium rounded-full">{{ selectedTracks.length }} selected</span>
            </div>
            <span class="material-symbols-outlined text-ink-3">expand_less</span>
          </button>

          <div class="autofix-grid fluid-card-pad grid grid-cols-2 gap-3">
            <!-- MusicBrainz Lookup -->
            <div class="fix-tool-card fluid-card-pad rounded-xl bg-surface border border-line hover:border-accent/50 transition-colors">
              <div class="flex items-start gap-3">
                <div class="h-10 w-10 rounded-xl bg-info/10 text-info flex items-center justify-center shrink-0">
                  <span class="material-symbols-outlined text-[20px]">database</span>
                </div>
                <div class="flex-1 min-w-0">
                  <SectionHeading class="font-medium text-ink text-sm">MusicBrainz Lookup</SectionHeading>
                  <p class="text-xs text-ink-2 mt-1">Fetch canonical metadata using ISRC</p>
                  <p class="text-xs text-ok mt-1">Available for {{ tracksWithIsrcNoMb }} tracks with ISRC</p>
                </div>
              </div>
              <button
                @click="runMusicBrainzEnrichment"
                :disabled="isEnriching || tracksWithIsrcNoMb === 0"
                class="btn btn--secondary btn--compact w-full mt-3 text-info"
              >
                <span v-if="isEnriching" class="material-symbols-outlined text-[14px] animate-spin">progress_activity</span>
                {{ isEnriching ? 'Enriching...' : 'Fix Selected' }}
              </button>
              <div v-if="enrichProgress && enrichProgress.total > 0" class="mt-2">
                <div class="flex justify-between text-label-sm text-ink-2 mb-1 tabular-nums">
                  <span class="truncate">{{ enrichProgress.currentTrack || 'Enriching…' }}</span>
                  <span>{{ enrichProgress.current }}/{{ enrichProgress.total }}</span>
                </div>
                <div class="h-1 bg-lowest rounded-full overflow-hidden">
                  <div class="h-full bg-accent rounded-full transition-all" :style="{ width: Math.round((enrichProgress.current / enrichProgress.total) * 100) + '%' }"></div>
                </div>
              </div>
            </div>

            <!-- AcoustID Fingerprint -->
            <div class="fix-tool-card fluid-card-pad rounded-xl bg-surface border border-line hover:border-accent/50 transition-colors">
              <div class="flex items-start gap-3">
                <div class="h-10 w-10 rounded-xl bg-ok/10 text-ok flex items-center justify-center shrink-0">
                  <span class="material-symbols-outlined text-[20px]">fingerprint</span>
                </div>
                <div class="flex-1 min-w-0">
                  <SectionHeading class="font-medium text-ink text-sm">AcoustID Fingerprint</SectionHeading>
                  <p class="text-xs text-ink-2 mt-1">Identify tracks using audio fingerprint · up to 25 per run</p>
                  <p :class="['text-xs mt-1', unidentifiedWithFiles > 0 ? 'text-warn' : 'text-ok']">
                    {{ unidentifiedWithFiles }} track(s) without MBID with a local file
                  </p>
                </div>
              </div>
              <button
                @click="batchIdentifyAcoustID"
                :disabled="isBatchIdentifying || unidentifiedWithFiles === 0"
                class="btn btn--secondary btn--compact w-full mt-3 text-ok"
              >
                <span v-if="isBatchIdentifying" class="material-symbols-outlined text-[14px] animate-spin">progress_activity</span>
                {{ isBatchIdentifying ? `Identifying ${batchIdentifyProgress.done}/${batchIdentifyProgress.total}…` : 'Analyze Selected' }}
              </button>
            </div>

            <!-- Last.fm Tags -->
            <div class="fix-tool-card fluid-card-pad rounded-xl bg-surface border border-line hover:border-accent/50 transition-colors">
              <div class="flex items-start gap-3">
                <div class="h-10 w-10 rounded-xl bg-error/10 text-error flex items-center justify-center shrink-0">
                  <span class="material-symbols-outlined text-[20px]">sell</span>
                </div>
                <div class="flex-1 min-w-0">
                  <SectionHeading class="font-medium text-ink text-sm">Last.fm Tags</SectionHeading>
                  <p class="text-xs text-ink-2 mt-1">Fetch community genre tags for the whole library</p>
                  <p class="text-xs mt-1" :class="tracksWithoutGenre > 0 ? 'text-warn' : 'text-ok'">
                    {{ tracksWithoutGenre }} track(s) without genre · only fills empty ones
                  </p>
                </div>
              </div>
              <button
                @click="runLastfmEnrichment"
                :disabled="isLastfmRunning || tracksWithoutGenre === 0"
                class="btn btn--secondary btn--compact w-full mt-3 text-error"
              >
                <span v-if="isLastfmRunning" class="material-symbols-outlined text-[14px] animate-spin">progress_activity</span>
                {{ isLastfmRunning ? 'Fetching…' : 'Fetch Tags' }}
              </button>
              <!-- S200: API key management (DB first, then env) -->
              <div class="mt-3 pt-3 border-t border-line rounded-lg bg-lowest p-3">
                <label :for="`${formId}-lastfm-key`" class="block text-label-sm text-ink-2 mb-1">Last.fm API key</label>
                <div class="flex gap-2">
                  <input
                    :id="`${formId}-lastfm-key`"
                    v-model="lastfmKeyInput"
                    type="password"
                    :placeholder="lastfmKeyStatus?.configured ? `Configured (${lastfmKeyStatus.masked})` : 'Paste your API key…'"
                    class="flex-1 min-w-0 px-2 py-2 text-xs bg-surface border border-line-control rounded-lg focus-visible:focus-ring"
                    autocomplete="off"
                  >
                  <button
                    @click="saveLastfmKey"
                    :disabled="isSavingLastfmKey || !lastfmKeyInput.trim()"
                    class="btn btn--secondary btn--compact text-error shrink-0"
                  >
                    {{ isSavingLastfmKey ? '…' : 'Save' }}
                  </button>
                </div>
                <p v-if="lastfmKeyStatus?.configured" class="text-label-sm text-ok mt-1">
                  Configured ({{ lastfmKeyStatus.source === 'env' ? 'environment variable' : 'saved in the app' }})
                </p>
                <p v-else class="text-label-sm text-ink-2 mt-1">
                  Get one free at last.fm/api — required for genres.
                </p>
                <p class="text-xs text-ink-2 mt-2" data-testid="metadata-view-scrobbling-helper">
                  Used for Last.fm genre tags only. To scrobble playback history, go to
                  <button
                    type="button"
                    class="text-xs font-medium text-accent-ink hover:underline cursor-pointer"
                    data-testid="metadata-view-scrobbling-link"
                    @click="router.push({ path: '/settings', query: { tab: 'scrobbling' } })"
                  >
                    Settings → Scrobbling
                  </button>.
                </p>
              </div>
            </div>

            <!-- Album Art Search -->
            <div class="fix-tool-card fluid-card-pad rounded-xl bg-elevated border border-line hover:border-accent/50 transition-colors">
              <div class="flex items-start gap-3">
                <div class="h-10 w-10 rounded-xl bg-warn/10 text-warn flex items-center justify-center shrink-0">
                  <span class="material-symbols-outlined text-[20px]">image</span>
                </div>
                <div class="flex-1 min-w-0">
                  <SectionHeading class="font-medium text-ink text-sm">Album Art Search</SectionHeading>
                  <p class="text-xs text-ink-2 mt-0.5">Cover Art Archive via ISRC → release-group · whole library, up to 100 albums per run</p>
                  <p :class="['text-xs mt-1', tracksWithoutArt > 0 ? 'text-error' : 'text-ok']">
                    {{ tracksWithoutArt }} track(s) without album art
                  </p>
                </div>
              </div>
              <button
                @click="fetchMissingArtwork()"
                :disabled="isFetchingArt || tracksWithoutArt === 0"
                class="w-full mt-3 px-3 py-2 bg-warn/10 text-warn hover:bg-warn/20 rounded-lg text-xs font-medium transition-colors disabled:opacity-50 disabled:cursor-not-allowed flex items-center justify-center gap-1"
              >
                <span v-if="isFetchingArt" class="material-symbols-outlined text-[14px] animate-spin">progress_activity</span>
                {{ isFetchingArt ? 'Fetching…' : 'Find All Missing' }}
              </button>
            </div>

            <!-- Fix Common Issues (full width) -->
            <div class="fix-tool-card autofix-span-full col-span-2 fluid-card-pad rounded-xl bg-elevated border border-line hover:border-accent/50 transition-colors">
              <div class="flex items-start gap-3">
                <div class="h-10 w-10 rounded-xl bg-accent-soft text-accent flex items-center justify-center shrink-0">
                  <span class="material-symbols-outlined text-[20px]">build</span>
                </div>
                <div class="flex-1">
                  <SectionHeading class="font-medium text-ink text-sm">Fix Common Issues</SectionHeading>
                  <p class="text-xs text-ink-2 mt-0.5">
                    Auto-correct over {{ fixTargets.length }} track(s) ({{ selectedTracks.length > 0 ? 'selection' : 'filtered list' }})
                  </p>
                  <div class="mt-2 grid grid-cols-2 gap-2">
                    <label class="flex items-center gap-2 text-xs text-ink-2 cursor-pointer">
                      <input type="checkbox" v-model="fixOptions.trackNumbering" class="w-3 h-3 rounded border-line-control text-accent focus:ring-accent">
                      Fix track numbering (01, 02...)
                    </label>
                    <label class="flex items-center gap-2 text-xs text-ink-2 cursor-pointer">
                      <input type="checkbox" v-model="fixOptions.capitalizeArtists" class="w-3 h-3 rounded border-line-control text-accent focus:ring-accent">
                      Capitalize artist names
                    </label>
                    <label class="flex items-center gap-2 text-xs text-ink-2 cursor-pointer">
                      <input type="checkbox" v-model="fixOptions.stripJunkTitles" class="w-3 h-3 rounded border-line-control text-accent focus:ring-accent">
                      Remove "(Official Audio)"
                    </label>
                    <label class="flex items-center gap-2 text-xs text-ink-2 cursor-pointer">
                      <input type="checkbox" v-model="fixOptions.standardizeFeat" class="w-3 h-3 rounded border-line-control text-accent focus:ring-accent">
                      Standardize feat. vs ft.
                    </label>
                  </div>
                </div>
                <button @click="applyCommonFixes" :disabled="isFixingCommon || fixTargets.length === 0" class="px-4 py-2 bg-accent hover:bg-accent-hover text-on-accent rounded-lg text-xs font-medium transition-colors shrink-0 disabled:opacity-50 disabled:cursor-not-allowed flex items-center gap-2 self-start">
                  <span v-if="isFixingCommon" class="material-symbols-outlined text-[14px] animate-spin">progress_activity</span>
                  {{ isFixingCommon ? 'Applying…' : 'Apply Fixes' }}
                </button>
              </div>
            </div>
          </div>
        </div>
      </Transition>

      <!-- No Selection State -->
      <div v-if="selectedTracks.length === 0" class="flex-1 flex flex-col items-center justify-center text-center p-8">
        <div class="h-20 w-20 rounded-full bg-elevated flex items-center justify-center mb-4">
          <span class="material-symbols-outlined text-5xl text-ink-2">edit_note</span>
        </div>
        <SectionHeading class="text-xl font-semibold text-ink mb-2">Select a Track</SectionHeading>
        <p class="text-ink-2 max-w-md">Choose a track from the list to view and edit its metadata</p>
      </div>

      <!-- Batch Edit Mode -->
      <div v-else-if="selectedTracks.length > 1" class="flex-1 overflow-y-auto custom-scrollbar">
        <div class="p-6">
          <!-- Batch Header -->
          <div class="mb-6 p-4 bg-accent-soft border border-accent/20 rounded-xl">
            <div class="flex items-center gap-3">
              <div class="h-12 w-12 rounded-xl bg-accent-soft flex items-center justify-center">
                <span class="material-symbols-outlined text-accent text-2xl">library_music</span>
              </div>
              <div>
                <SectionHeading class="text-lg font-semibold text-ink">Editing {{ selectedTracks.length }} tracks</SectionHeading>
                <p class="text-sm text-ink-2">Changes will apply to all selected tracks</p>
              </div>
            </div>
          </div>

          <!-- Batch Fields -->
          <div class="editor-form space-y-6">
            <div class="form-section">
              <SectionHeading :level="3" class="text-sm font-semibold text-ink mb-3 flex items-center gap-2">
                <span class="material-symbols-outlined text-[18px] text-ink-3">album</span>
                Common Fields
              </SectionHeading>
              <div class="space-y-4">
                <div class="flex items-start gap-3">
                  <input type="checkbox" v-model="batchFields.album" aria-label="Apply Album to selected tracks" class="mt-2.5 w-4 h-4 rounded border-line-strong text-accent focus:ring-accent">
                  <div class="flex-1">
                    <label :for="`${formId}-batch-album`" class="block text-xs text-ink-2 mb-1">Album</label>
                    <input :id="`${formId}-batch-album`" v-model="batchEditForm.album" type="text" placeholder="Album name..." class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                  </div>
                </div>
                <div class="flex items-start gap-3">
                  <input type="checkbox" v-model="batchFields.year" aria-label="Apply Year to selected tracks" class="mt-2.5 w-4 h-4 rounded border-line-strong text-accent focus:ring-accent">
                  <div class="flex-1">
                    <label :for="`${formId}-batch-year`" class="block text-xs text-ink-2 mb-1">Year</label>
                    <input :id="`${formId}-batch-year`" v-model="batchEditForm.year" type="number" placeholder="2024" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                  </div>
                </div>
                <div class="flex items-start gap-3">
                  <input type="checkbox" v-model="batchFields.genre" aria-label="Apply Genre to selected tracks" class="mt-2.5 w-4 h-4 rounded border-line-strong text-accent focus:ring-accent">
                  <div class="flex-1">
                    <label :for="`${formId}-batch-genre`" class="block text-xs text-ink-2 mb-1">Genre</label>
                    <input :id="`${formId}-batch-genre`" v-model="batchEditForm.genre" type="text" placeholder="Rock, Pop..." class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                  </div>
                </div>
              </div>
            </div>
          </div>

          <!-- Batch Actions -->
          <div class="mt-8 flex items-center gap-3">
            <button
              @click="saveBatchEdits"
              :disabled="isBatchSaving || !Object.values(batchFields).some(v => v)"
              class="flex-1 px-4 py-2.5 bg-accent hover:bg-accent-hover text-on-accent rounded-lg text-sm font-medium transition-colors disabled:opacity-50 disabled:cursor-not-allowed flex items-center justify-center gap-2"
            >
              <span v-if="isBatchSaving" class="material-symbols-outlined text-[16px] animate-spin">progress_activity</span>
              {{ isBatchSaving ? 'Saving...' : `Save to All ${selectedTracks.length} Tracks` }}
            </button>
            <button @click="clearSelection" class="px-4 py-2.5 bg-elevated hover:bg-highest text-ink-2 rounded-lg text-sm font-medium transition-colors">
              Cancel
            </button>
          </div>
        </div>
      </div>

      <!-- Single Track Editor -->
      <div v-else class="flex-1 overflow-y-auto custom-scrollbar">
        <div class="p-6">
          <!-- Album Art -->
          <div class="metadata-hero flex items-start gap-6 mb-6">
            <div class="album-art-picker relative group">
              <div class="metadata-hero__cover w-48 h-48 rounded-xl bg-lowest border border-line/60 overflow-hidden">
                <img v-if="currentTrack?.coverUrl" :src="currentTrack.coverUrl" :alt="currentTrack.album" class="w-full h-full object-cover">
                <div v-else class="w-full h-full bg-lowest flex items-center justify-center">
                  <span class="material-symbols-outlined text-6xl text-ink-3">album</span>
                </div>
              </div>
              <button @click="openArtPicker" class="absolute inset-0 bg-base/70 opacity-0 group-hover:opacity-100 transition-opacity rounded-xl flex items-center justify-center">
                <span class="text-ink text-sm font-medium">Change Art</span>
              </button>
            </div>

            <div class="flex-1 min-w-0">
              <h2 class="text-2xl font-bold text-ink mb-1 break-words">{{ currentTrack?.title }}</h2>
              <p class="text-lg text-ink-2 mb-4 break-words">{{ currentTrack?.artist }}</p>

              <!-- Quick Stats -->
              <div class="flex items-center gap-4">
                <div :class="['flex items-center gap-2 px-3 py-2 rounded-full text-sm font-medium', getScoreBackground(currentTrack?.score || 0)]">
                  <span class="material-symbols-outlined text-[16px]">analytics</span>
                  {{ currentTrack?.score }}% complete
                </div>
                <span v-if="currentTrack?.issues" class="flex items-center gap-1 px-3 py-2 bg-error/10 text-error rounded-full text-sm font-medium">
                  <span class="material-symbols-outlined text-[16px]">warning</span>
                  {{ currentTrack?.issues }} issues
                </span>
              </div>
              <p v-if="currentTrack && missingFieldsForMetadataTrack(currentTrack).length" class="mt-2 text-sm text-error" data-testid="metadata-issues-detail">
                Missing: {{ missingFieldsForMetadataTrack(currentTrack).join(', ') }}
              </p>
            </div>
          </div>

          <!-- Editor Form -->
          <div class="editor-form space-y-6">

            <!-- Basic Info -->
            <div class="form-section">
              <SectionHeading :level="3" class="text-sm font-semibold text-ink mb-3 flex items-center gap-2">
                <span class="material-symbols-outlined text-[18px] text-ink-3">info</span>
                Basic Info
              </SectionHeading>
              <div class="grid grid-cols-2 gap-4">
                <div>
                  <label :for="`${formId}-title`" class="block text-xs text-ink-2 mb-1">Title</label>
                  <input :id="`${formId}-title`" type="text" v-model="editForm.title" data-testid="edit-title" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                  <p v-if="currentTrack && currentTrack.title !== currentTrack.canonicalTitle" class="mt-1 text-label-sm text-ink-2 break-words">Shown in lists as “{{ currentTrack.title }}”</p>
                </div>
                <div>
                  <label :for="`${formId}-artist`" class="block text-xs text-ink-2 mb-1">Artist</label>
                  <input :id="`${formId}-artist`" type="text" v-model="editForm.artist" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                </div>
                <div>
                  <label :for="`${formId}-album`" class="block text-xs text-ink-2 mb-1">Album</label>
                  <input :id="`${formId}-album`" type="text" v-model="editForm.album" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                </div>
                <div>
                  <label :for="`${formId}-album-artist`" class="block text-xs text-ink-2 mb-1">Album Artist</label>
                  <input :id="`${formId}-album-artist`" type="text" v-model="editForm.albumArtist" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                </div>
                <div>
                  <label :for="`${formId}-year`" class="block text-xs text-ink-2 mb-1">Year</label>
                  <input :id="`${formId}-year`" type="number" v-model="editForm.year" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                </div>
                <div class="flex gap-2">
                  <div class="flex-1">
                    <label :for="`${formId}-track-number`" class="block text-xs text-ink-2 mb-1">Track #</label>
                    <input :id="`${formId}-track-number`" type="text" v-model="editForm.trackNumber" placeholder="3 / 12" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                  </div>
                  <div class="flex-1">
                    <label :for="`${formId}-disc-number`" class="block text-xs text-ink-2 mb-1">Disc #</label>
                    <input :id="`${formId}-disc-number`" type="text" v-model="editForm.discNumber" placeholder="1 / 1" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                  </div>
                </div>
              </div>
            </div>

            <!-- Details -->
            <div class="form-section">
              <SectionHeading :level="3" class="text-sm font-semibold text-ink mb-3 flex items-center gap-2">
                <span class="material-symbols-outlined text-[18px] text-ink-3">tune</span>
                Details
              </SectionHeading>
              <div class="grid grid-cols-2 gap-4">
                <div>
                  <label :for="`${formId}-genre`" class="block text-xs text-ink-2 mb-1">Genre</label>
                  <input :id="`${formId}-genre`" type="text" v-model="editForm.genre" placeholder="Rock, Pop..." class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                </div>
                <div>
                  <label :for="`${formId}-subgenre`" class="block text-xs text-ink-2 mb-1">Subgenre</label>
                  <input :id="`${formId}-subgenre`" type="text" v-model="editForm.subgenre" placeholder="Alternative, Indie..." class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                </div>
                <div>
                  <label :for="`${formId}-composer`" class="block text-xs text-ink-2 mb-1">Composer</label>
                  <input :id="`${formId}-composer`" type="text" v-model="editForm.composer" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                </div>
                <div>
                  <label :for="`${formId}-label`" class="block text-xs text-ink-2 mb-1">Label</label>
                  <input :id="`${formId}-label`" type="text" v-model="editForm.label" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                </div>
                <div>
                  <label :for="`${formId}-release-type`" class="block text-xs text-ink-2 mb-1">Release Type</label>
                  <select :id="`${formId}-release-type`" v-model="editForm.releaseType" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                    <option value="album">Album</option>
                    <option value="single">Single</option>
                    <option value="ep">EP</option>
                    <option value="compilation">Compilation</option>
                    <option value="live">Live</option>
                  </select>
                </div>
                <div class="flex items-center gap-3">
                  <label class="flex items-center gap-2 cursor-pointer">
                    <input type="checkbox" v-model="editForm.explicit" class="w-4 h-4 rounded border-line-control text-error focus:ring-error">
                    <span class="text-sm text-ink-2">Explicit Content</span>
                  </label>
                </div>
              </div>
            </div>

            <!-- Audio Analysis -->
            <div class="form-section">
              <SectionHeading :level="3" class="text-sm font-semibold text-ink mb-3 flex items-center gap-2">
                <span class="material-symbols-outlined text-[18px] text-ink-3">equalizer</span>
                Audio Analysis
              </SectionHeading>
              <div class="grid grid-cols-2 gap-4">
                <div>
                  <label :for="`${formId}-bpm`" class="block text-xs text-ink-2 mb-1">BPM</label>
                  <input :id="`${formId}-bpm`" type="number" v-model="editForm.bpm" placeholder="—" step="0.1" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                </div>
                <div>
                  <label :for="`${formId}-musical-key`" class="block text-xs text-ink-2 mb-1">Musical Key</label>
                  <select :id="`${formId}-musical-key`" v-model="editForm.musicalKey" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink focus-visible:focus-ring">
                    <option value="">Unknown</option>
                    <option value="C">C Major</option>
                    <option value="Cm">C Minor</option>
                    <option value="C#">C# Major</option>
                    <option value="C#m">C# Minor</option>
                    <option value="D">D Major</option>
                    <option value="Dm">D Minor</option>
                    <option value="D#">D# Major</option>
                    <option value="D#m">D# Minor</option>
                    <option value="E">E Major</option>
                    <option value="Em">E Minor</option>
                    <option value="F">F Major</option>
                    <option value="Fm">F Minor</option>
                    <option value="F#">F# Major</option>
                    <option value="F#m">F# Minor</option>
                    <option value="G">G Major</option>
                    <option value="Gm">G Minor</option>
                    <option value="G#">G# Major</option>
                    <option value="G#m">G# Minor</option>
                    <option value="A">A Major</option>
                    <option value="Am">A Minor</option>
                    <option value="A#">A# Major</option>
                    <option value="A#m">A# Minor</option>
                    <option value="B">B Major</option>
                    <option value="Bm">B Minor</option>
                  </select>
                </div>
              </div>
              <!-- Audio Feature Meters (Read-only from Spotify enrichment) -->
              <div v-if="currentTrack?.energy || currentTrack?.danceability" class="mt-4 fluid-card-pad bg-elevated rounded-xl">
                <div class="grid grid-cols-3 gap-4">
                  <div v-if="currentTrack?.energy">
                    <span class="text-xs text-ink-2">Energy</span>
                    <div class="mt-1 h-2 bg-elevated rounded-full overflow-hidden">
                      <div class="h-full bg-warn rounded-full" :style="{ width: `${(currentTrack.energy || 0) * 100}%` }"></div>
                    </div>
                  </div>
                  <div v-if="currentTrack?.danceability">
                    <span class="text-xs text-ink-2">Danceability</span>
                    <div class="mt-1 h-2 bg-elevated rounded-full overflow-hidden">
                      <div class="h-full bg-accent rounded-full" :style="{ width: `${(currentTrack.danceability || 0) * 100}%` }"></div>
                    </div>
                  </div>
                  <div v-if="currentTrack?.valence">
                    <span class="text-xs text-ink-2">Mood (Valence)</span>
                    <div class="mt-1 h-2 bg-elevated rounded-full overflow-hidden">
                      <div class="h-full bg-warn rounded-full" :style="{ width: `${(currentTrack.valence || 0) * 100}%` }"></div>
                    </div>
                  </div>
                </div>
              </div>
            </div>

            <!-- Identifiers -->
            <div class="form-section">
              <SectionHeading :level="3" class="text-sm font-semibold text-ink mb-3 flex items-center gap-2">
                <span class="material-symbols-outlined text-[18px] text-ink-3">fingerprint</span>
                Identifiers
              </SectionHeading>
              <div class="space-y-4">
                <div class="flex gap-2">
                  <div class="flex-1">
                    <label :for="`${formId}-isrc`" class="block text-xs text-ink-2 mb-1">ISRC</label>
                    <input :id="`${formId}-isrc`" type="text" v-model="editForm.isrc" readonly class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink-2 cursor-not-allowed">
                  </div>
                  <button @click="fetchFromMusicBrainz" :disabled="!currentTrack" class="self-end px-3 py-2 bg-accent-soft text-accent hover:bg-accent/20 rounded-lg text-sm font-medium transition-colors whitespace-nowrap disabled:opacity-40">
                    Fetch from MusicBrainz
                  </button>
                </div>
                <div class="grid grid-cols-2 gap-4">
                  <div>
                    <label :for="`${formId}-mb-track-id`" class="block text-xs text-ink-2 mb-1">MusicBrainz Track ID</label>
                    <input :id="`${formId}-mb-track-id`" type="text" v-model="editForm.mbTrackId" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink font-mono text-xs focus-visible:focus-ring">
                  </div>
                  <div>
                    <label :for="`${formId}-mb-release-id`" class="block text-xs text-ink-2 mb-1">MusicBrainz Release ID</label>
                    <input :id="`${formId}-mb-release-id`" type="text" v-model="editForm.mbReleaseId" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink font-mono text-xs focus-visible:focus-ring">
                  </div>
                  <div>
                    <label :for="`${formId}-upc`" class="block text-xs text-ink-2 mb-1">UPC (Album Barcode)</label>
                    <input :id="`${formId}-upc`" type="text" v-model="editForm.upc" placeholder="000000000000" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink font-mono text-xs focus-visible:focus-ring">
                  </div>
                  <div>
                    <label :for="`${formId}-copyright`" class="block text-xs text-ink-2 mb-1">Copyright</label>
                    <input :id="`${formId}-copyright`" type="text" v-model="editForm.copyright" placeholder="© 2024 Label Name" class="w-full px-3 py-2 bg-elevated border border-line-control rounded-lg text-sm text-ink text-xs focus-visible:focus-ring">
                  </div>
                </div>
              </div>
            </div>

            <!-- Provider Provenance & Availability -->
            <div class="form-section">
              <div class="flex items-center justify-between mb-3">
                <SectionHeading :level="3" class="text-sm font-semibold text-ink flex items-center gap-2">
                  <span class="material-symbols-outlined text-[18px] text-ink-3">hub</span>
                  Provider Provenance &amp; Availability
                </SectionHeading>
              </div>

              <div class="fluid-card-pad bg-elevated rounded-xl space-y-4">
                <!-- Provenance Overview -->
                <div class="grid grid-cols-2 gap-4 pb-3 border-b border-line">
                  <div>
                    <span class="text-xs text-ink-2">Historical Import Source</span>
                    <p class="text-sm font-semibold text-ink flex items-center gap-2 mt-0.5">
                      <span class="material-symbols-outlined text-[16px] text-info">history</span>
                      {{ currentTrack?.importedFrom || 'Library Import' }}
                    </p>
                  </div>
                  <div>
                    <span class="text-xs text-ink-2">Effective Download Provider</span>
                    <p class="text-sm font-semibold text-ink flex items-center gap-2 mt-0.5">
                      <span class="material-symbols-outlined text-[16px] text-ok">download_done</span>
                      {{ currentTrack?.downloadedFrom || (currentTrack?.filePath ? 'Local File' : 'Not Downloaded') }}
                    </p>
                  </div>
                </div>

                <!-- Provider Availability Matrix -->
                <div>
                  <span class="text-xs text-ink-2 font-medium">Linked Provider Sources</span>
                  <div v-if="trackSources.length > 0" class="mt-2 space-y-2">
                    <div
                      v-for="src in trackSources"
                      :key="src.id"
                      class="flex items-center justify-between p-2.5 bg-surface border border-line rounded-lg text-xs"
                    >
                      <div class="flex items-center gap-2.5">
                        <span :class="['w-6 h-6 rounded-full flex items-center justify-center font-bold text-label-sm', getServiceBadgeClass(src.serviceName)]">
                          {{ src.serviceName.charAt(0).toUpperCase() }}
                        </span>
                        <div>
                          <p class="font-medium text-ink capitalize">{{ src.serviceName }}</p>
                          <p class="text-ink-2 font-mono text-label-sm">ID: {{ src.serviceTrackId }}</p>
                        </div>
                      </div>

                      <div class="flex items-center gap-3">
                        <span v-if="src.format" class="text-ink-3 font-mono">
                          {{ src.format }} {{ src.bitDepth ? src.bitDepth + 'b' : '' }} {{ src.sampleRate ? (src.sampleRate / 1000) + 'kHz' : '' }}
                        </span>
                        <span :class="['px-2 py-0.5 rounded-full font-medium text-label-sm border', getAvailabilityBadgeClass(src.availabilityStatus)]" :title="src.availabilityReason || src.availabilityStatus">
                          {{ formatAvailabilityLabel(src.availabilityStatus) }}
                        </span>
                      </div>
                    </div>
                  </div>
                  <div v-else class="mt-2 text-xs text-ink-3 italic">
                    No linked streaming provider sources found for this track.
                  </div>
                </div>
              </div>
            </div>

            <!-- Audio Info (Read-only) -->
            <div class="form-section">
              <SectionHeading :level="3" class="text-sm font-semibold text-ink mb-3 flex items-center gap-2">
                <span class="material-symbols-outlined text-[18px] text-ink-3">graphic_eq</span>
                Audio Info
              </SectionHeading>
              <div class="fluid-card-pad bg-elevated rounded-xl">
                <div class="grid grid-cols-3 gap-4">
                  <div>
                    <span class="text-xs text-ink-2">Format</span>
                    <p class="text-sm font-medium text-ink">{{ currentTrack?.fileFormat || currentTrack?.quality?.split(' ')[0] || '—' }}</p>
                  </div>
                  <div>
                    <span class="text-xs text-ink-2">Quality</span>
                    <p class="text-sm font-medium text-ink">{{ currentTrack?.bitDepth ? `${currentTrack.bitDepth}-bit` : currentTrack?.quality || '—' }}</p>
                  </div>
                  <div>
                    <span class="text-xs text-ink-2">Bitrate</span>
                    <p class="text-sm font-medium text-ink">{{ formatBitrate(currentTrack?.bitrate) }}</p>
                  </div>
                  <div>
                    <span class="text-xs text-ink-2">Duration</span>
                    <p class="text-sm font-medium text-ink">{{ formatTrackDuration(currentTrack?.durationMs, { showHours: false }) }}</p>
                  </div>
                  <div>
                    <span class="text-xs text-ink-2">File Size</span>
                    <p class="text-sm font-medium text-ink">{{ formatBytes(currentTrack?.fileSize, { empty: '—', minUnit: 'B' }) }}</p>
                  </div>
                  <div>
                    <span class="text-xs text-ink-2">Sample Rate</span>
                    <p class="text-sm font-medium text-ink">{{ formatSampleRate(currentTrack?.sampleRate) }}</p>
                  </div>
                </div>
                <div v-if="currentTrack?.filePath" class="mt-4 pt-4 border-t border-line">
                  <span class="text-xs text-ink-2">File Path</span>
                  <div class="flex items-center gap-2 mt-1">
                    <p class="select-text text-sm font-mono text-ink-2 truncate flex-1 min-w-0" :title="currentTrack.filePath">{{ currentTrack.filePath }}</p>
                    <button @click="copyPath(currentTrack.filePath)" class="p-2 hover:bg-highest rounded transition-colors" :title="pathCopied ? 'Copied' : 'Copy path'" aria-label="Copy file path">
                      <AppIcon :name="pathCopied ? ICONS.status.success : ICONS.action.copy" size="sm" />
                    </button>
                    <button @click="openInFolder" class="p-2 hover:bg-highest rounded transition-colors" title="Open Folder">
                      <span class="material-symbols-outlined text-[18px] text-ink-3">folder_open</span>
                    </button>
                  </div>
                </div>
                <div v-else class="mt-4 pt-4 border-t border-line text-center">
                  <span class="text-xs text-ink-2 italic">No local file (streaming only)</span>
                </div>
              </div>
            </div>
          </div>

          <!-- S191: File Tag Editor (FLAC facets written by the container) -->
          <div class="form-section mt-8 fluid-card-pad border border-line rounded-xl">
            <div class="flex items-center justify-between mb-3">
              <SectionHeading :level="3" class="text-sm font-semibold text-ink flex items-center gap-2">
                <span class="material-symbols-outlined text-[18px] text-ink-3">sell</span>
                File Tags
              </SectionHeading>
              <button @click="readTrackFileTags" :disabled="isReadingFileTags || !currentTrack?.filePath" :title="currentTrack?.filePath ? undefined : NEEDS_FILE" data-testid="read-file-tags" class="px-3 py-2 bg-info/10 text-info hover:bg-info/20 rounded-lg text-xs font-medium transition-colors disabled:opacity-40 flex items-center gap-2">
                <span v-if="isReadingFileTags" class="material-symbols-outlined text-[14px] animate-spin">progress_activity</span>
                <span v-else class="material-symbols-outlined text-[14px]">visibility</span>
                {{ isReadingFileTags ? 'Reading…' : 'Read file tags' }}
              </button>
            </div>
            <p v-if="!fileTagsSnapshot && !fileTagsError" class="text-xs text-ink-2">
              Reads ALL real tags from the downloaded file: full Vorbis facets in FLAC (editable with roundtrip verification); in M4A/MP3 and other formats via ffprobe (read-only).
            </p>
            <div v-if="fileTagsError" class="select-text mb-3 px-3 py-2 rounded-lg bg-error/10 border border-error/30 text-error text-xs">{{ fileTagsError }}</div>

            <!-- S202: country/region tag repair (dry run + apply, FLAC only) -->
            <div class="mb-4">
              <div class="flex items-center gap-2 flex-wrap">
                <button @click="planCountryTagRepair" :disabled="isPlanningCountryRepair || isApplyingCountryRepair || !isFlacPath(currentTrack?.filePath)" :title="isFlacPath(currentTrack?.filePath) ? undefined : 'Needs a downloaded FLAC file'" data-testid="review-country-tags" class="px-3 py-2 bg-info/10 text-info hover:bg-info/20 rounded-lg text-xs font-medium transition-colors disabled:opacity-40 flex items-center gap-2">
                  <span v-if="isPlanningCountryRepair" class="material-symbols-outlined text-[14px] animate-spin">progress_activity</span>
                  <span v-else class="material-symbols-outlined text-[14px]">fact_check</span>
                  {{ isPlanningCountryRepair ? 'Calculating…' : 'Review country/region' }}
                </button>
                <button v-if="countryRepairReport?.needs_repair" @click="applyCountryTagRepair" :disabled="isApplyingCountryRepair || !currentTrack" class="px-3 py-2 bg-warn/10 text-warn hover:bg-warn/20 rounded-lg text-xs font-medium transition-colors disabled:opacity-40 flex items-center gap-2">
                  <span v-if="isApplyingCountryRepair" class="material-symbols-outlined text-[14px] animate-spin">progress_activity</span>
                  <span v-else class="material-symbols-outlined text-[14px]">build</span>
                  {{ isApplyingCountryRepair ? 'Repairing…' : 'Repair in File' }}
                </button>
              </div>
              <div v-if="countryRepairReport" class="mt-2 px-3 py-2 rounded-lg text-xs bg-elevated text-ink-2">
                <p v-if="countryRepairReport.applied" class="mb-1 text-ok">Writes verified on disk</p>
                <p v-if="!countryRepairReport.needs_repair" class="mb-1">Country/region tags are already correct — nothing to repair.</p>
                <template v-else>
                  <p v-if="countryRepairReport.plan.reason" class="mb-1">{{ countryRepairReport.plan.reason }}</p>
                  <p class="font-mono">RELEASECOUNTRY: {{ countryRepairReport.plan.original_country || '∅' }} → {{ countryRepairReport.plan.target_country || '∅' }}</p>
                  <p class="font-mono">RELEASEREGION: {{ countryRepairReport.plan.original_region || '∅' }} → {{ countryRepairReport.plan.target_region || '∅' }}</p>
                </template>
              </div>
            </div>

            <template v-if="fileTagsSnapshot">
              <p class="select-text text-xs text-ink-2 mb-3 truncate" :title="fileTagsSnapshot.file_path">{{ fileTagsSnapshot.file_path }}</p>
              <!-- Editable facets -->
              <div class="grid grid-cols-2 gap-x-4 gap-y-3 mb-4">
                <label v-for="field in editableTagFields" :key="field.key" class="text-xs">
                  <span class="text-ink-2 block mb-1">{{ field.label }}</span>
                  <input v-model="editableFileTags[field.key]" type="text" class="w-full px-2.5 py-2 rounded-lg border border-line-control bg-transparent text-ink focus-visible:focus-ring" />
                </label>
                <label class="text-xs">
                  <span class="text-ink-2 block mb-1">Track #</span>
                  <input v-model="editableFileTags.track_number" type="number" min="0" class="w-full px-2.5 py-2 rounded-lg border border-line-control bg-transparent text-ink focus-visible:focus-ring" />
                </label>
                <label class="text-xs">
                  <span class="text-ink-2 block mb-1">BPM</span>
                  <input v-model="editableFileTags.bpm" type="number" min="0" class="w-full px-2.5 py-2 rounded-lg border border-line-control bg-transparent text-ink focus-visible:focus-ring" />
                </label>
              </div>
              <button v-if="isFlacPath(fileTagsSnapshot.file_path)" @click="writeTrackFileTags" :disabled="isWritingFileTags || !currentTrack" data-testid="write-file-tags" class="mb-4 px-4 py-2 bg-accent hover:bg-accent-hover text-on-accent rounded-lg text-xs font-medium transition-colors disabled:opacity-50 flex items-center gap-2">
                <span v-if="isWritingFileTags" class="material-symbols-outlined text-[14px] animate-spin">progress_activity</span>
                {{ isWritingFileTags ? 'Writing and verifying…' : 'Write to file (roundtrip)' }}
              </button>
              <p v-else class="mb-4 text-xs text-ink-2">Read-only: tags can only be written to FLAC files.</p>
              <div v-if="tagVerification" :class="['mb-3 px-3 py-2 rounded-lg text-xs', tagVerification.tags_match ? 'bg-ok/10 border border-ok/30 text-ok' : 'bg-error/10 border border-error/30 text-error']">
                Roundtrip {{ tagVerification.tags_match ? 'verified' : 'FAILED' }} · cover: {{ tagVerification.cover_present ? 'present' : 'missing' }} · lyrics: {{ tagVerification.unsynced_lyrics_present ? 'yes' : 'no' }}
              </div>
              <!-- Raw facet dump (all container-written keys, always visible — S200) -->
              <div class="text-xs">
                <p class="text-ink-2 select-none">All raw facets ({{ Object.keys(fileTagsSnapshot.all_tags).length }} keys)</p>
                <div class="mt-2 max-h-64 overflow-y-auto custom-scrollbar space-y-1 font-mono border-t border-line pt-2">
                  <div v-for="(values, key) in fileTagsSnapshot.all_tags" :key="key" class="flex gap-2">
                    <span class="text-accent shrink-0 w-40 truncate" :title="String(key)">{{ key }}</span>
                    <span class="text-ink-2 break-all" :title="values.join('; ')">{{ values.join('; ') }}</span>
                  </div>
                </div>
              </div>
            </template>
          </div>

          <!-- Actions -->
          <div class="mt-8 flex items-center gap-3">
            <button
              @click="saveTrackMetadata"
              :disabled="isSaving"
              class="px-5 py-2.5 bg-accent hover:bg-accent-hover text-on-accent rounded-lg text-sm font-medium transition-colors shadow-lg shadow-accent/20 disabled:opacity-50 disabled:cursor-not-allowed flex items-center gap-2"
            >
              <span v-if="isSaving" class="material-symbols-outlined text-[16px] animate-spin">progress_activity</span>
              {{ isSaving ? 'Saving...' : 'Save Changes' }}
            </button>
            <span
              v-if="isDirty"
              data-testid="metadata-unsaved-indicator"
              class="inline-flex items-center gap-2 text-xs font-medium text-warn"
            >
              <span class="w-1.5 h-1.5 rounded-full bg-warn" aria-hidden="true"></span>
              Unsaved changes
            </span>
            <button @click="revertChanges" class="px-5 py-2.5 bg-elevated hover:bg-highest text-ink-2 rounded-lg text-sm font-medium transition-colors">
              Revert Changes
            </button>
            <button @click="showEditModal = true" class="px-5 py-2.5 bg-elevated hover:bg-highest text-ink-2 rounded-lg text-sm font-medium transition-colors">
              Edit in Modal
            </button>
            <button @click="openComparison" :disabled="!currentTrack?.filePath" :title="currentTrack?.filePath ? undefined : NEEDS_FILE" class="px-5 py-2.5 bg-elevated hover:bg-highest text-ink-2 rounded-lg text-sm font-medium transition-colors disabled:opacity-40">
              Compare Sources
            </button>
            <div class="relative ml-auto">
              <button @click="showAutoFix = !showAutoFix" class="flex items-center gap-2 px-4 py-2.5 bg-accent-soft text-accent hover:bg-accent/20 rounded-lg text-sm font-medium transition-colors">
                <span class="material-symbols-outlined text-[18px]">auto_fix_high</span>
                Auto-fix
                <span class="material-symbols-outlined text-[16px]">expand_more</span>
              </button>

              <!-- Auto-fix Dropdown -->
              <Transition name="fade">
                <div v-if="showAutoFix" class="absolute right-0 top-full mt-2 w-56 bg-surface rounded-xl shadow-xl border border-line overflow-hidden z-10">
                  <button @click="fetchFromMusicBrainz(); showAutoFix = false" class="w-full px-4 py-3 text-left text-sm text-ink-2 hover:bg-elevated flex items-center gap-3">
                    <span class="material-symbols-outlined text-[18px] text-accent">search</span>
                    Fetch from MusicBrainz
                  </button>
                  <button @click="runLastfmEnrichment(); showAutoFix = false" :disabled="isLastfmRunning" class="w-full px-4 py-3 text-left text-sm text-ink-2 hover:bg-elevated flex items-center gap-3 disabled:opacity-50 disabled:cursor-not-allowed">
                    <span :class="['material-symbols-outlined text-[18px] text-error', isLastfmRunning && 'animate-spin']">{{ isLastfmRunning ? 'progress_activity' : 'music_note' }}</span>
                    {{ isLastfmRunning ? 'Fetching from Last.fm…' : 'Fetch from Last.fm' }}
                  </button>
                  <button @click="identifyWithAcoustID(); showAutoFix = false" :disabled="isIdentifying || !currentTrack?.filePath" class="w-full px-4 py-3 text-left text-sm text-ink-2 hover:bg-elevated flex items-center gap-3 disabled:opacity-50 disabled:cursor-not-allowed">
                    <span :class="['material-symbols-outlined text-[18px] text-info', isIdentifying && 'animate-spin']">{{ isIdentifying ? 'progress_activity' : 'fingerprint' }}</span>
                    {{ isIdentifying ? 'Identifying...' : 'Identify with AcoustID' }}
                  </button>
                  <button @click="fetchMissingArtwork(); showAutoFix = false" :disabled="isFetchingArt" class="w-full px-4 py-3 text-left text-sm text-ink-2 hover:bg-elevated flex items-center gap-3 disabled:opacity-50 disabled:cursor-not-allowed">
                    <span :class="['material-symbols-outlined text-[18px] text-ok', isFetchingArt && 'animate-spin']">{{ isFetchingArt ? 'progress_activity' : 'image' }}</span>
                    {{ isFetchingArt ? 'Fetching Album Art…' : 'Fetch Album Art' }}
                  </button>
                </div>
              </Transition>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- Album Art Picker Modal -->
    <BaseModal
      :open="showArtPicker"
      title="Choose Album Art"
      subtitle="The selection is saved to the album shared by this track."
      :icon="ICONS.media.image"
      @close="showArtPicker = false"
    >
      <label class="form-label" for="album-art-url">Image URL</label>
      <input
        id="album-art-url"
        v-model="artUrlInput"
        type="url"
        placeholder="https://example.com/cover.jpg"
        class="form-field"
      >
      <p class="form-hint">Use a direct HTTP(S) image URL.</p>
      <div v-if="artUrlInput" class="mt-5 flex justify-center">
        <img :src="artUrlInput" alt="Album art preview" class="w-48 h-48 rounded-xl object-cover bg-elevated" @error="artPreviewFailed = true" @load="artPreviewFailed = false">
      </div>
      <p v-if="artPreviewFailed" class="mt-2 text-sm text-error">The image preview could not be loaded.</p>
      <template #footer>
        <button type="button" class="btn btn--secondary" @click="showArtPicker = false">Cancel</button>
        <button
          type="button"
          class="btn btn--primary"
          :disabled="isApplyingArt || artPreviewFailed || !isValidArtUrl"
          @click="applyAlbumArt"
        >
          {{ isApplyingArt ? 'Saving…' : 'Use This Image' }}
        </button>
      </template>
    </BaseModal>

    <!-- Quality Report Modal -->
    <BaseModal
      :open="showQualityReport"
      class="quality-report"
      title="Metadata Quality Report"
      :icon="ICONS.status.verified"
      size="lg"
      @close="showQualityReport = false"
    >
      <div>
        <!-- Overall Score -->
        <div class="flex items-center gap-6 mb-8">
          <div class="relative w-28 h-28">
            <svg class="w-full h-full transform -rotate-90" viewBox="0 0 100 100">
              <circle cx="50" cy="50" r="45" stroke="currentColor" stroke-width="8" fill="none" class="text-line-strong" />
              <circle cx="50" cy="50" r="45" stroke="currentColor" stroke-width="8" fill="none"
                :class="qualityReportData.averageScore >= 80 ? 'text-ok' : qualityReportData.averageScore >= 60 ? 'text-warn' : 'text-error'"
                stroke-dasharray="283"
                :stroke-dashoffset="283 - (283 * qualityReportData.averageScore / 100)"
                stroke-linecap="round"
              />
            </svg>
            <div class="absolute inset-0 flex items-center justify-center">
              <span :class="['text-3xl font-bold', qualityReportData.averageScore >= 80 ? 'text-ok' : qualityReportData.averageScore >= 60 ? 'text-warn' : 'text-error']">{{ qualityReportData.averageScore }}%</span>
            </div>
          </div>
          <div>
            <SectionHeading class="text-xl font-semibold text-ink">Overall Quality</SectionHeading>
            <p class="text-ink-2 mt-1">{{ qualityReportData.averageScore >= 80 ? 'Your library metadata is in great shape!' : qualityReportData.averageScore >= 60 ? 'Your library has some metadata gaps that can be improved' : 'Your library needs metadata attention' }}</p>
            <div class="flex items-center gap-4 mt-3">
              <span class="flex items-center gap-1 text-sm text-ok"><span class="w-2 h-2 rounded-full bg-ok"></span> {{ qualityReportData.complete }} complete</span>
              <span class="flex items-center gap-1 text-sm text-warn"><span class="w-2 h-2 rounded-full bg-warn"></span> {{ qualityReportData.partial }} partial</span>
              <span class="flex items-center gap-1 text-sm text-error"><span class="w-2 h-2 rounded-full bg-error"></span> {{ qualityReportData.poor }} poor</span>
            </div>
          </div>
        </div>

        <!-- Issues Breakdown -->
        <div class="mb-8">
          <SectionHeading class="font-semibold text-ink mb-3">Issues Found</SectionHeading>
          <div class="space-y-2">
            <button @click="setQualityFilter('no-art')" class="w-full flex items-center justify-between p-3 bg-elevated rounded-lg hover:bg-highest transition-colors">
              <div class="flex items-center gap-3">
                <span class="material-symbols-outlined text-warn text-[20px]">image</span>
                <span class="text-sm text-ink">Missing album art</span>
              </div>
              <span class="px-2 py-0.5 bg-warn/10 text-warn text-xs font-medium rounded">{{ qualityReportData.missingArt }} tracks</span>
            </button>
            <button @click="setQualityFilter('no-isrc')" class="w-full flex items-center justify-between p-3 bg-elevated rounded-lg hover:bg-highest transition-colors">
              <div class="flex items-center gap-3">
                <span class="material-symbols-outlined text-info text-[20px]">qr_code</span>
                <span class="text-sm text-ink">No ISRC</span>
              </div>
              <span class="px-2 py-0.5 bg-info/10 text-info text-xs font-medium rounded">{{ qualityReportData.missingIsrc }} tracks</span>
            </button>
            <button @click="setQualityFilter('no-genre')" class="w-full flex items-center justify-between p-3 bg-elevated rounded-lg hover:bg-highest transition-colors">
              <div class="flex items-center gap-3">
                <span class="material-symbols-outlined text-accent text-[20px]">sell</span>
                <span class="text-sm text-ink">No genre tags</span>
              </div>
              <span class="px-2 py-0.5 bg-accent-soft text-accent text-xs font-medium rounded">{{ qualityReportData.missingGenre }} tracks</span>
            </button>
            <button @click="setQualityFilter('no-year')" class="w-full flex items-center justify-between p-3 bg-elevated rounded-lg hover:bg-highest transition-colors">
              <div class="flex items-center gap-3">
                <span class="material-symbols-outlined text-ok text-[20px]">calendar_month</span>
                <span class="text-sm text-ink">Missing year</span>
              </div>
              <span class="px-2 py-0.5 bg-ok/10 text-ok text-xs font-medium rounded">{{ qualityReportData.missingYear }} tracks</span>
            </button>
            <button @click="setQualityFilter('no-mb')" class="w-full flex items-center justify-between p-3 bg-elevated rounded-lg hover:bg-highest transition-colors">
              <div class="flex items-center gap-3">
                <span class="material-symbols-outlined text-error text-[20px]">database</span>
                <span class="text-sm text-ink">Missing MusicBrainz IDs</span>
              </div>
              <span class="px-2 py-0.5 bg-error/10 text-error text-xs font-medium rounded">{{ qualityReportData.missingMbId }} tracks</span>
            </button>
          </div>
        </div>

        <!-- Recommendations -->
        <div class="mb-6">
          <SectionHeading class="font-semibold text-ink mb-3">Recommendations</SectionHeading>
          <div class="space-y-3">
            <div class="flex items-center gap-3 p-3 bg-info/5 border border-info/20 rounded-lg">
              <span class="material-symbols-outlined text-info">database</span>
              <span class="text-sm text-ink flex-1">Run MusicBrainz lookup for {{ tracksWithIsrcNoMb }} tracks with ISRC</span>
              <button @click="runMusicBrainzEnrichment(); showQualityReport = false" :disabled="isEnriching || tracksWithIsrcNoMb === 0" class="px-3 py-2 bg-info text-on-accent rounded-lg text-xs font-medium hover:bg-accent-hover transition-colors disabled:opacity-40">Run</button>
            </div>
            <div class="flex items-center gap-3 p-3 bg-ok/5 border border-ok/20 rounded-lg">
              <span class="material-symbols-outlined text-ok">fingerprint</span>
              <span class="text-sm text-ink flex-1">Use AcoustID for {{ unidentifiedWithFiles }} unidentified track(s)</span>
              <button @click="batchIdentifyAcoustID(); showQualityReport = false" :disabled="isBatchIdentifying || unidentifiedWithFiles === 0" class="min-h-8 px-3 py-1 bg-ok text-on-accent rounded-lg text-xs font-medium hover:brightness-95 transition-colors disabled:opacity-40">Run</button>
            </div>
            <div class="flex items-center gap-3 p-3 bg-warn/5 border border-warn/20 rounded-lg">
              <span class="material-symbols-outlined text-warn">image</span>
              <span class="text-sm text-ink flex-1">Fetch album art for {{ tracksWithoutArt }} track(s)</span>
              <button @click="fetchMissingArtwork(); showQualityReport = false" :disabled="isFetchingArt || tracksWithoutArt === 0" class="min-h-8 px-3 py-1 bg-warn text-on-accent rounded-lg text-xs font-medium hover:brightness-95 transition-colors disabled:opacity-40">Run</button>
            </div>
          </div>
        </div>
      </div>
      <template #footer>
        <button type="button" class="btn btn--secondary" @click="showQualityReport = false">Close</button>
        <button
          type="button"
          class="btn btn--primary"
          :disabled="isEnriching"
          @click="runMusicBrainzEnrichment(); showQualityReport = false"
        >
          <AppIcon :name="isEnriching ? ICONS.status.loading : ICONS.library.autoFix" size="sm" :class="{ 'animate-spin': isEnriching }" />
          {{ isEnriching ? 'Enriching...' : 'Auto-Fix All Issues' }}
        </button>
      </template>
    </BaseModal>

    <!-- Comparison Modal: file tags vs database -->
    <BaseModal
      :open="showComparison"
      class="comparison-modal"
      title="Compare Sources"
      :subtitle="currentTrack ? `${currentTrack.title} — ${currentTrack.artist}` : undefined"
      :icon="ICONS.sync.twoWay"
      size="lg"
      @close="showComparison = false"
    >
      <div>
        <!-- Loading -->
        <div v-if="isComparingSources" class="py-14 text-center text-sm text-ink-2 flex flex-col items-center gap-2">
          <AppIcon :name="ICONS.status.loading" size="lg" class="text-accent animate-spin" />
          Reading file tags…
        </div>

        <!-- Error -->
        <div v-else-if="comparisonError" class="notice-banner is-error select-text">
          {{ comparisonError }}
        </div>

        <!-- Diff table -->
        <DataTable
          v-else-if="comparisonRows.length > 0"
          class="text-sm"
          caption="Database and file tag comparison"
          :columns="comparisonColumns"
          :rows="comparisonRows"
          :row-key="(row) => row.field"
          sticky-header
          thead-class="bg-elevated"
          header-cell-class="px-4 py-3 font-medium text-ink-2"
          tbody-class="divide-y divide-line"
          :row-class="(row) => ['hover:bg-elevated cursor-pointer', row.differs ? 'bg-warn/5' : '']"
          :row-attrs="(row) => ({ 'data-testid': 'comparison-diff-row', 'data-diff-field': row.field, 'data-differs': row.differs })"
          @row-click="(row) => adoptComparisonValue(row)"
        >
          <template #cell-field="{ row }">
            <button
              type="button"
              class="w-full text-left font-medium text-ink hover:text-accent-ink appearance-none bg-transparent border-0 p-0 cursor-pointer focus-visible:outline-2 focus-visible:outline-accent rounded"
              :aria-label="`Adopt file value for ${row.field}`"
              @click.stop="adoptComparisonValue(row)"
            >
              {{ row.field }}
            </button>
          </template>
          <template #cell-db="{ row }">
            {{ row.dbDisplay || '—' }}
            <AppBadge v-if="row.adoptedFromFile" tone="accent" class="ml-2">from file</AppBadge>
          </template>
          <template #cell-file="{ row }">
            {{ row.fileDisplay || '—' }}
          </template>
          <template #cell-differs="{ row }">
            <AppBadge v-if="row.differs" tone="warn" :icon="ICONS.status.warning">Differs</AppBadge>
            <AppBadge v-else tone="neutral" :icon="ICONS.status.check">Same</AppBadge>
          </template>
        </DataTable>

        <p v-else class="py-12 text-center text-sm text-ink-2 italic">
          Select a track to compare its sources.
        </p>
      </div>
      <template #footer>
        <div class="flex w-full flex-wrap items-center justify-between gap-2">
          <p class="text-xs text-ink-2">Click a row to adopt the file value in the form · see the Differs column for mismatches</p>
          <button type="button" class="btn btn--primary shrink-0" @click="showComparison = false; notifyComparisonHint()">
            Done
          </button>
        </div>
      </template>
    </BaseModal>

    <!-- MET-03 / LY-04: animated cover sweep for downloaded albums -->
    <BaseModal
      :open="showCoverSweepDialog"
      class="cover-sweep-dialog"
      title="Animated Covers"
      :icon="ICONS.library.animatedCover"
      size="sm"
      :persistent="isCoverSweepRunning"
      :hide-close="isCoverSweepRunning"
      close-label="Close cover sweep"
      @close="showCoverSweepDialog = false"
    >
      <div class="space-y-4">
        <p class="form-hint leading-relaxed">
          Looks for animated covers on Apple Music and, as a fallback, on Tidal for downloaded albums.
          If one is found, saves the cover.webp and cover.animated.webp sidecars next to the audio;
          it does not modify the FLAC CoverFront. Skips albums that already have a valid animated cover.
          Public sources may fail; the summary will show "Source unavailable" if that happens.
        </p>

        <label v-if="!isCoverSweepRunning && !coverSweepResult" class="form-check">
          <input type="checkbox" v-model="coverSweepForce"> Re-download even if cover.webp already exists
        </label>

        <div v-if="isCoverSweepRunning">
          <div class="flex items-center justify-between mb-2 text-sm">
            <span class="text-ink-2">Progress</span>
            <span class="font-medium text-ink">{{ coverSweepProgress.current }} / {{ coverSweepProgress.total }}</span>
          </div>
          <div class="h-2 bg-elevated rounded-full overflow-hidden">
            <div class="h-full bg-accent rounded-full transition-all" :style="{ width: coverSweepProgress.total ? (coverSweepProgress.current / coverSweepProgress.total * 100) + '%' : '0%' }"></div>
          </div>
          <p class="mt-3 text-sm text-ink-2 truncate">{{ coverSweepProgress.currentAlbum || '—' }}</p>
          <p v-if="coverSweepProgress.message" class="mt-1 text-xs text-ink-2">{{ coverSweepProgress.message }}</p>
        </div>

        <div v-if="coverSweepResult" class="cover-sweep-summary grid grid-cols-2 gap-2 text-xs">
          <span>Albums: <b>{{ coverSweepResult.scanned_albums }}</b></span>
          <span class="text-ok">Already animated: <b>{{ coverSweepResult.already_animated }}</b></span>
          <span class="text-ok">Downloaded: <b>{{ coverSweepResult.downloaded }}</b></span>
          <span>No animation available: <b>{{ coverSweepResult.not_found }}</b></span>
          <span>Source unavailable: <b>{{ coverSweepResult.source_unavailable }}</b></span>
          <span class="text-error">Failures: <b>{{ coverSweepResult.failed }}</b></span>
          <span v-if="coverSweepResult.cancelled" class="col-span-2 text-warn">Sweep cancelled by the user.</span>
        </div>
      </div>
      <template #footer>
        <button v-if="isCoverSweepRunning" type="button" class="btn btn--secondary" @click="cancelCoverSweepAction">
          Cancel Process
        </button>
        <button v-else type="button" class="btn btn--primary" data-testid="cover-sweep-run" @click="runCoverSweep">
          {{ coverSweepResult ? 'Run Again' : 'Run' }}
        </button>
      </template>
    </BaseModal>
    <!-- PL-15: preview before «Fix Common Issues» writes anything -->
    <BaseModal
      :open="!!fixPreview"
      data-testid="fix-preview-modal"
      title="Review fixes"
      :subtitle="`${fixesToApply.length} track(s) will change, out of ${fixPreviewScope}.`"
      size="lg"
      close-label="Close fix preview"
      @close="fixPreview = null"
    >
      <ul class="space-y-2">
        <li v-for="fix in fixPreview ?? []" :key="fix.id" class="rounded-lg bg-elevated border border-line px-3 py-2">
          <label class="flex items-start gap-3 cursor-pointer">
            <input type="checkbox" v-model="fix.apply" class="mt-1 w-4 h-4 rounded border-line-control text-accent focus:ring-accent shrink-0">
            <span class="min-w-0">
              <span v-for="change in fix.changes" :key="change" class="block text-sm text-ink break-words">{{ change }}</span>
            </span>
          </label>
        </li>
      </ul>
      <template #footer>
        <button type="button" class="btn btn--secondary" @click="fixPreview = null">Cancel</button>
        <button type="button" class="btn btn--primary" data-testid="fix-preview-confirm" :disabled="fixesToApply.length === 0" @click="confirmCommonFixes">
          Apply to {{ fixesToApply.length }} track(s)
        </button>
      </template>
    </BaseModal>

    <!-- Metadata Edit Modal -->
    <MetadataEditModal
      v-model="showEditModal"
      :track="currentTrack"
      @saved="onTrackSaved"
    />

    <!-- MusicBrainz Match Modal -->
    <MusicBrainzMatchModal
      v-model="showMatchModal"
      :track="currentTrack"
      @saved="onTrackSaved"
    />

    <!-- S158: Tidal Repair Dry-Run Review Modal -->
    <TidalRepairReviewModal
      v-model="showTidalRepairModal"
    />

    <!-- S163: Applied Repairs History Modal -->
    <RepairHistoryModal
      v-model="showRepairHistoryModal"
    />

    <!-- 80c (#437): revisión de contradicciones de metadatos -->
    <BaseModal
      :open="showMetadataReviews"
      data-testid="metadata-reviews-modal"
      title="Metadata contradiction reviews"
      subtitle="Both values are frozen when the contradiction is detected. Accepting the provider value rewrites the catalog; every decision stays in the review row as a trace."
      :icon="ICONS.nav.reviews"
      size="xl"
      close-label="Close metadata reviews"
      @close="closeMetadataReviews"
    >
      <div class="flex items-center gap-2">
        <select
          v-model="metadataReviewFilter"
          aria-label="Filter metadata reviews"
          data-testid="metadata-review-filter"
          @change="changeMetadataReviewFilter"
          class="form-field w-auto"
        >
          <option value="pending">Pending</option>
          <option value="closed">Closed</option>
          <option value="all">All</option>
        </select>
        <button
          @click="loadMetadataReviews"
          :disabled="metadataReviewsLoading"
          data-testid="refresh-metadata-reviews"
          type="button"
          class="btn btn--secondary btn--compact"
        >
          Refresh
        </button>
        <AppIcon v-if="metadataReviewsLoading" :name="ICONS.status.loading" size="sm" class="text-accent animate-spin" />
      </div>
      <p
        v-if="metadataReviewNotice"
        data-testid="metadata-review-notice"
        class="notice-banner is-ok mt-3"
      >{{ metadataReviewNotice }}</p>
      <p
        v-if="metadataReviewsError"
        data-testid="metadata-review-error"
        class="notice-banner is-error select-text mt-3"
      >{{ metadataReviewsError }}</p>
      <div class="mt-4 space-y-3">
        <p v-if="metadataReviewsLoading && metadataReviews.length === 0" class="py-10 text-center text-sm text-ink-2">
          Loading reviews…
        </p>
        <p
          v-else-if="metadataReviews.length === 0"
          data-testid="metadata-review-empty"
          class="py-10 text-center text-sm text-ink-2"
        >
          No metadata reviews in this view.
        </p>
        <article
          v-for="review in metadataReviews"
          :key="review.id"
          data-testid="metadata-review"
          :data-review-id="review.id"
          tabindex="-1"
          class="rounded-xl border border-line bg-elevated p-4"
        >
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="flex items-center gap-2 min-w-0">
              <span class="material-symbols-outlined text-[18px] text-warn">rule</span>
              <span class="text-sm font-semibold text-ink">{{ metadataFieldLabel(review.field) }}</span>
              <span class="text-xs text-ink-2 truncate">
                {{ [review.track_title, review.track_artist].filter(Boolean).join(' — ') || `Track #${review.track_id}` }}
              </span>
            </div>
            <span
              :class="['px-2 py-0.5 rounded-full text-label-sm font-medium', review.status === 'pending' ? 'bg-warn/10 text-warn' : 'bg-elevated text-ink-2']"
              data-testid="metadata-review-status"
            >{{ metadataStatusLabel(review.status) }}</span>
          </div>

          <p class="mt-1 text-label-sm text-ink-2">
            <span>{{ review.service_name }}</span>
            <template v-if="review.account_name">
              <span> · {{ review.account_name }}</span>
            </template>
            <template v-if="review.service_track_id.trim()">
              <span class="font-mono"> · item {{ review.service_track_id }}</span>
            </template>
          </p>

          <div class="mt-3 grid grid-cols-1 sm:grid-cols-2 gap-2">
            <div class="rounded-lg bg-surface border border-line px-3 py-2">
              <p class="text-label-sm uppercase tracking-wider text-ink-2">Local value</p>
              <p data-testid="metadata-review-local" class="mt-1 text-sm text-ink break-words">{{ metadataValue(review.local_value) }}</p>
            </div>
            <div class="rounded-lg bg-surface border border-line px-3 py-2">
              <p class="text-label-sm uppercase tracking-wider text-ink-2">Provider value</p>
              <p data-testid="metadata-review-provider" class="mt-1 text-sm text-ink break-words">{{ metadataValue(review.provider_value) }}</p>
            </div>
          </div>

          <div
            v-if="review.status !== 'pending'"
            data-testid="metadata-review-trace"
            class="mt-3 rounded-lg bg-lowest border border-line px-3 py-2 text-label-sm text-ink-2"
          >
            <span class="font-medium text-ink">Decision: {{ metadataStatusLabel(review.status) }}</span>
            <span v-if="review.resolved_value"> · Value: {{ review.resolved_value }}</span>
            <span v-if="review.resolved_at"> · {{ review.resolved_at }}</span>
          </div>

          <div v-if="review.status === 'pending'" class="mt-3 flex flex-wrap items-center gap-2">
            <button
              @click="resolveMetadataReview(review, 'keep_local')"
              :disabled="metadataReviewResolvingId !== null"
              data-testid="metadata-review-keep-local"
              class="px-3 py-2 bg-accent-soft text-accent hover:bg-accent/20 rounded-lg text-xs font-medium transition-colors disabled:opacity-50"
              title="Keep the local catalog value; the decision is recorded in the review"
            >Keep local</button>
            <button
              @click="resolveMetadataReview(review, 'accept_provider')"
              :disabled="metadataReviewResolvingId !== null"
              data-testid="metadata-review-accept-provider"
              class="px-3 py-2 bg-warn/10 text-warn hover:bg-warn/20 rounded-lg text-xs font-medium transition-colors disabled:opacity-50"
              title="Write the provider value into the catalog; the review row keeps the trace"
            >Accept provider</button>
            <button
              @click="resolveMetadataReview(review, 'dismiss')"
              :disabled="metadataReviewResolvingId !== null"
              data-testid="metadata-review-dismiss"
              class="px-3 py-2 bg-elevated text-ink-2 hover:bg-highest rounded-lg text-xs font-medium transition-colors disabled:opacity-50"
              title="Close the review without choosing a value"
            >Dismiss</button>
          </div>
        </article>
      </div>
    </BaseModal>
    <!-- #49/#58: menú contextual central, con las acciones de Metadata delante -->
    <ContextMenu
      :open="contextMenu.visible && !!contextMenu.track"
      :x="contextMenu.x"
      :y="contextMenu.y"
      :items="metadataTrackMenu"
      testid-prefix="metadata-context"
      @close="closeContextMenu"
    />
    </div>
  </div>
</template>

<script setup lang="ts">
import { rangeIds } from '@/utils/rangeSelection'
import { getServiceBadgeClass } from '@/utils/serviceMetadata'
import { formatTrackDuration } from '@/utils/playerTrack'
import { formatBytes } from '@/utils/downloadRow'
import { nextFormId } from '@/utils/formId'

const formId = nextFormId('metadata-view')
import { capitalizeArtistName, standardizeFeaturing, stripJunkFromTitle } from '@/utils/metadataFixes'
import { useCopy } from '@/composables/useCopy'
import PageHeader from '@/components/ui/PageHeader.vue'
import SectionHeading from '@/components/ui/SectionHeading.vue'
import { useDensity } from '@/composables/useDensity'
import { DENSITY_ROW_HEIGHTS } from '@/design/system'
import AppBadge from '@/components/ui/AppBadge.vue'
import ExplicitBadge from '@/components/ui/ExplicitBadge.vue'
import SelectionBar from '@/components/ui/SelectionBar.vue'
import { isSelectAllShortcut } from '@/utils/selectAllShortcut'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import StretchedButton from '@/components/ui/StretchedButton.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import DataTable, { type DataTableColumn } from '@/components/ui/DataTable.vue'
import ContextMenu from '@/components/ui/ContextMenu.vue'
import { trackMenu, type MenuItem } from '@/actions/contextMenu'
import { useEntityActions } from '@/composables/useEntityActions'
import { ref, reactive, computed, nextTick, onMounted, onUnmounted, watch } from 'vue'
import { clampContextMenuPosition, measureAndClampContextMenu } from '@/composables/useContextMenuPosition'
import FilterBar, { type FilterOption } from '@/components/ui/FilterBar.vue'
import { ICONS } from '@/design/icons'
import { listen as listenEvent, type UnlistenFn } from '@tauri-apps/api/event'
import { useRoute, useRouter, type LocationQueryRaw } from 'vue-router'
import { useVirtualWindow } from '@/composables/useVirtualWindow'
import { useTrackBrowser } from '@/composables/useTrackBrowser'
import type { BrowserSourcePage } from '@/composables/useTrackBrowser'
import { libraryApi } from '@/api/library'
import { lyricsApi, type AnimatedCoverSweepResult } from '@/api/lyrics'
import { metadataApi } from '@/api/metadata'
import { startLibraryEnrichment } from '@/api/enrichment'
import type { CountryTagRepairReport, TagVerification, TrackTagsSnapshot } from '@/api/metadata'
import {
  listMetadataReviews,
  resolveMetadataReviews,
  type MetadataReview,
  type MetadataReviewFilter,
  type MetadataReviewResolution,
} from '@/api/metadataReviews'
import { settingsApi } from '@/api/settings'
import { toolsApi } from '@/api/tools'
import { TauriEvents } from '@/api/tauri'
import { useEnrichmentProgress } from '@/composables/useEnrichmentProgress'
import { useRouteQuery } from '@/composables/useRouteQuery'
import { useToast } from '@/composables/useToast'
import {
  normalizeNumber,
  normalizeText,
  useUnsavedChangesGuard,
} from '@/composables/useUnsavedChangesGuard'
import { formatActionError, reportActionError } from '@/composables/useActionError'
import type { LibraryTrack, TrackSourceAvailability } from '@/api/types'
import type { MetadataIssueFilter } from '@/api/types/library'
import MetadataEditModal from '@/components/MetadataEditModal.vue'
import MusicBrainzMatchModal from '@/components/MusicBrainzMatchModal.vue'
import TidalRepairReviewModal from '@/components/TidalRepairReviewModal.vue'
import RepairHistoryModal from '@/components/RepairHistoryModal.vue'

const route = useRoute()
const router = useRouter()
const toast = useToast()
const showTidalRepairModal = ref(false)
const showRepairHistoryModal = ref(false)

// ==============================================
// TYPES
// ==============================================

interface MetadataTrack {
  id: number
  /** What the list shows: `display_title` when there is one. */
  title: string
  /** PL-49: `tracks.title`, the only title the editors write. */
  canonicalTitle: string
  artist: string
  album: string
  albumArtist: string
  year: number | null
  trackNumber: number | null
  discNumber: number | null
  genre: string
  subgenre: string | null
  composer: string | null
  label: string | null
  mbReleaseId: string | null
  isrc: string | null
  musicbrainzId: string | null
  coverUrl: string | null
  quality: string
  score: number
  issues: number
  downloadStatus: string
  durationMs: number | null
  filePath: string | null
  importedFrom: string | null
  downloadedFrom: string | null
  availableServices: string[]
  availabilitySummary: string | null
  explicit: boolean
  bpm: number | null
  musicalKey: string | null
  energy: number | null
  danceability: number | null
  valence: number | null
  upc: string | null
  copyright: string | null
  displayTitle?: string | null
  sourceTitle?: string | null
  fileDisambiguator?: string | null
  // Audio file info
  bitrate: number | null
  sampleRate: number | null
  bitDepth: number | null
  fileFormat: string | null
  fileSize: number | null
}

interface MetadataStats {
  total_tracks: number
  with_isrc: number
  with_musicbrainz_id: number
  with_album: number
  with_art: number
  with_year: number
  with_genre: number
  average_completeness: number
  missing_art: number
  missing_year: number
  missing_genre: number
}

// ==============================================
// STATE
// ==============================================

// Lifecycle & Safety (R1 / MT-02)
let isMounted = true

// Loading state (MET-01). `isLoading` vive en el composable del navegador
// (ADR-0025); `isRefreshing` es política visual de esta vista: solo marca
// refresco cuando ya hay filas que conservar.
const METADATA_PAGE_SIZE = 500

// Navegador de pistas (ADR-0025, decisiones 2 y 3): la vista declara la fuente
// de página fija (se elige al cargar según `filterType`), el mapeo y el límite;
// el composable posee la carga, el mapeo y la selección por ids.
const browser = useTrackBrowser<LibraryTrack, MetadataTrack>({
  source: { kind: 'paged', load: fetchMetadataPage },
  mapRow: mapToMetadataTrack,
  pageSize: METADATA_PAGE_SIZE,
  onLoadError: () => {
    if (!isMounted) return
    showToast('Failed to load tracks', 'error')
  },
})
const isLoading = browser.isLoading
const loadError = browser.loadError
const isRefreshing = ref(false)
let loadTracksSeq = 0
/** PL-11: the row being edited survives a refresh that no longer returns it. */
const heldTrack = ref<MetadataTrack | null>(null)
const isSaving = ref(false)
const isEnriching = ref(false)
let unlistenBg: UnlistenFn | null = null
let bgRefreshTimer: ReturnType<typeof setTimeout> | undefined
let hasPendingBatchRefresh = false
const {
  progress: enrichProgress,
  start: startEnrichmentProgress,
  stop: stopEnrichmentProgress,
} = useEnrichmentProgress()

// Virtual Scrolling: kernel compartido useVirtualWindow (ADR-0025).
// Overscan 5, sin footer ni throttle; el alto de fila sigue a Cozy/Compact.
const { density } = useDensity()
const rowHeight = computed(() => DENSITY_ROW_HEIGHTS.metadataTrack[density.value])
const OVERSCAN = 5

// Background enrichment status
interface BackgroundEnrichmentStatus {
  type: 'musicbrainz' | 'spotify' | 'lastfm' | 'idle'
  status: 'running' | 'completed' | 'error' | 'waiting'
  pending?: number
  enriched?: number
  processed?: number
  message: string
  nextRunIn?: number
}
const backgroundEnrichment = ref<BackgroundEnrichmentStatus | null>(null)

// Search and Filter
const searchQuery = ref('')
const filterType = ref('all')
const metadataFilterTabs: FilterOption[] = [
  { value: 'all', label: 'All', icon: ICONS.system.batches, testid: 'metadata-filter-all' },
  { value: 'needs_work', label: 'Needs work', icon: ICONS.action.tools, testid: 'metadata-filter-needs-work' },
  { value: 'downloaded', label: 'Downloaded', icon: ICONS.sync.downloaded, testid: 'metadata-filter-downloaded' },
  { value: 'low-quality', label: 'Low quality (<70%)', icon: ICONS.system.quality, testid: 'metadata-filter-low-quality' },
  { value: 'missing', label: 'Missing metadata', icon: ICONS.status.warningOutline, testid: 'metadata-filter-missing' },
  { value: 'no-art', label: 'No art', icon: ICONS.status.blocked, testid: 'metadata-filter-no-art' },
]
const sortBy = ref('score')

// Selection: los ids viven en el composable (ADR-0025, decisión 3); la vista
// expone el mismo nombre para template y watches.
const selectedTracks = browser.selection.selectedIds

// UI State - Modals
const showQualityReport = ref(false)
const showAutoFixPanel = ref(false)
const narrowDetailOpen = ref(false)
const showComparison = ref(false)
const showAutoFix = ref(false)
const showArtPicker = ref(false)
const artUrlInput = ref('')
const artPreviewFailed = ref(false)
const isApplyingArt = ref(false)
const isValidArtUrl = computed(() => /^https?:\/\//i.test(artUrlInput.value.trim()))
const showEditModal = ref(false)
const showMatchModal = ref(false)

// 80c (#437): revisión de contradicciones de metadatos. La evidencia de los
// dos lados es la congelada por el backend; la vista no la recalcula.
const showMetadataReviews = ref(false)
const metadataReviews = ref<MetadataReview[]>([])
const metadataReviewFilter = ref<MetadataReviewFilter>('pending')
const metadataReviewsLoading = ref(false)
const metadataReviewsError = ref<string | null>(null)
const metadataReviewResolvingId = ref<number | null>(null)
const metadataReviewNotice = ref<string | null>(null)
const pendingMetadataReviewCount = ref(0)

const metadataFieldLabels: Record<string, string> = {
  artist: 'Artist',
  album: 'Album',
  year: 'Year',
}

const metadataStatusLabels: Record<string, string> = {
  pending: 'Pending',
  resolved_local: 'Kept local value',
  resolved_provider: 'Accepted provider value',
  dismissed: 'Dismissed',
}

function metadataFieldLabel(field: string): string {
  return metadataFieldLabels[field] ?? field
}

function metadataStatusLabel(status: string): string {
  return metadataStatusLabels[status] ?? status
}

function metadataValue(value: string | null | undefined): string {
  const trimmed = value?.trim()
  return trimmed ? trimmed : '—'
}

// Context Menu
const contextMenuRef = ref<HTMLElement | null>(null)
const contextMenu = reactive({
  visible: false,
  x: 0,
  y: 0,
  track: null as MetadataTrack | null
})

// Tracks from library (filas mapeadas por el composable; siguen siendo MetadataTrack)
const tracks = browser.rows
const totalTracks = browser.total

// Metadata stats for quality report
const metadataStats = ref<MetadataStats | null>(null)

// Quality scoring weights (Sprint 15)
const scoreWeights = ref({
  weight_album: 1, weight_isrc: 1, weight_mb_id: 1,
  weight_cover: 1, weight_year: 1, weight_genre: 1,
})

// ==============================================
// DATA LOADING
// ==============================================

// Helper: calculate issues from track data
function calculateIssues(track: LibraryTrack): number {
  return missingMetadataFields(track).length
}

// Helper: the same missing fields as calculateIssues, named so the badge can
// say WHICH field is missing instead of only counting them.
function missingMetadataFields(track: {
  album_name?: string | null
  isrc?: string | null
  musicbrainz_id?: string | null
  cover_art_url?: string | null
  release_year?: number | null
  genre?: string | null
}): string[] {
  const fields: Array<[string, unknown]> = [
    ['Album', track.album_name],
    ['ISRC', track.isrc],
    ['MusicBrainz ID', track.musicbrainz_id],
    ['Cover art', track.cover_art_url],
    ['Release year', track.release_year],
    ['Genre', track.genre],
  ]
  return fields.filter(([, value]) => !value).map(([label]) => label)
}

// Helper: the same list expressed on a mapped MetadataTrack, which already
// carries the values but not the count's provenance.
function missingFieldsForMetadataTrack(track: MetadataTrack): string[] {
  return missingMetadataFields({
    album_name: track.album,
    isrc: track.isrc,
    musicbrainz_id: track.musicbrainzId,
    cover_art_url: track.coverUrl,
    release_year: track.year,
    genre: track.genre,
  })
}

// Helper: map LibraryTrack to MetadataTrack
function mapToMetadataTrack(item: LibraryTrack): MetadataTrack {
  const score = item.metadata_score ?? 0
  // The server marks a download whose file is gone as not downloaded but keeps
  // its path: none of what describes that file applies any more.
  const fileMissing = item.download_status === 'not_downloaded' && !!item.file_path
  const file = fileMissing ? null : item
  return {
    id: item.id,
    title: item.display_title || item.title,
    canonicalTitle: item.title,
    artist: item.artist_name || 'Unknown Artist',
    album: item.album_name || '',
    albumArtist: item.album_artist_name || item.artist_name || '',
    displayTitle: item.display_title || null,
    sourceTitle: item.source_title || item.title,
    fileDisambiguator: item.file_disambiguator || null,
    year: item.release_year,
    trackNumber: item.track_number,
    discNumber: item.disc_number,
    genre: item.genre || '',
    subgenre: item.subgenre ?? null,
    composer: item.composer ?? null,
    label: item.record_label ?? null,
    mbReleaseId: item.album_musicbrainz_id ?? null,
    isrc: item.isrc,
    // Lookup sentinels are not identifiers: they must not show up as one.
    musicbrainzId: item.musicbrainz_id === 'NOT_FOUND' || item.musicbrainz_id === 'MISMATCH' ? null : item.musicbrainz_id,
    coverUrl: item.cover_art_url,
    importedFrom: item.imported_from || null,
    downloadedFrom: file?.downloaded_from || null,
    availableServices: item.available_services ? item.available_services.split(',').map(s => s.trim()).filter(Boolean) : [],
    availabilitySummary: item.availability_summary || null,
    quality: item.quality || '—',
    score: score,
    issues: calculateIssues(item),
    downloadStatus: item.download_status || 'not_downloaded',
    durationMs: item.duration_ms,
    filePath: file?.file_path ?? null,
    explicit: item.explicit ?? false,
    bpm: item.bpm,
    musicalKey: item.musical_key,
    energy: item.energy ?? null,
    danceability: item.danceability ?? null,
    valence: item.valence ?? null,
    upc: item.album_upc ?? null,
    copyright: null,
    // Audio file info (only downloaded tracks have it)
    bitrate: file?.file_size_bytes && item.duration_ms ? Math.round((file.file_size_bytes * 8) / item.duration_ms) : null,
    sampleRate: file?.file_sample_rate ?? null,
    bitDepth: file?.file_bit_depth ?? null,
    fileFormat: file?.file_format ?? null,
    fileSize: file?.file_size_bytes ?? null,
  }
}

// #25 (pruebas v0.6.6): la lista cargaba una sola tanda de 500 pistas y al
// bajar no traía más. Ahora es paginada como Library > Tracks y la ventana
// virtual pide la página siguiente al acercarse al final. «Missing» usa su
// endpoint especializado, que solo acepta un límite: se pide hasta el final
// de la página y se recorta.
/** PL-13: filtros de la vista que el servidor evalúa sobre toda la biblioteca. */
const METADATA_ISSUE_FILTERS: Record<string, MetadataIssueFilter | undefined> = {
  needs_work: 'needs_work',
  'low-quality': 'low_score',
  'no-art': 'missing_art',
  'no-isrc': 'missing_isrc',
  'no-mb': 'missing_mbid',
  'no-genre': 'missing_genre',
  'no-year': 'missing_year',
}

async function fetchMetadataPage(offset: number, limit: number): Promise<BrowserSourcePage<LibraryTrack>> {
  if (filterType.value === 'missing') {
    const rawTracks = await metadataApi.getTracksNeedingMetadata(offset + limit)
    const pageTracks = rawTracks.slice(offset, offset + limit)
    return {
      tracks: pageTracks,
      total: rawTracks.length, // Estimate
      offset,
      has_more: rawTracks.length >= offset + limit,
    }
  }
  // #24/#26: el buscador consulta toda la biblioteca en el servidor (mismo
  // `query_library` y mismo texto libre que Library > Tracks), no solo las
  // filas ya cargadas. PL-13: los filtros de huecos también.
  const text = searchQuery.value.trim()
  const issue = METADATA_ISSUE_FILTERS[filterType.value]
  const page = text || issue
    ? await libraryApi.queryLibrary({
      text: text || null,
      metadataIssues: issue ? [issue] : [],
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
      limit,
    })
    : await libraryApi.getLibrary(offset, limit)
  return {
    tracks: page.tracks,
    total: page.total,
    offset,
    has_more: offset + page.tracks.length < page.total,
  }
}

// Load tracks from backend (MET-01: supports silent background refresh).
// PL-19: a newer call always wins; the composable drops stale responses.
// PL-11: `isRefresh` marks a reload nobody asked for by navigating, so the
// track being edited stays selected even if it is not in the reloaded page.
async function loadTracks(isRefresh = false) {
  if (!isMounted) return
  const seq = ++loadTracksSeq

  if (isRefresh && currentTrack.value) heldTrack.value = currentTrack.value
  if (isRefresh && tracks.value.length > 0) {
    isRefreshing.value = true
  } else {
    isLoading.value = true
  }

  try {
    await browser.load()
    if (!isMounted || seq !== loadTracksSeq) return

    // Preserve selections for tracks that still exist (solo tras una carga
    // con éxito: en fallo, el composable conserva las filas y su selección).
    if (browser.loadError.value === null) {
      const liveIds = tracks.value.map(t => t.id)
      const editing = isRefresh ? heldTrack.value : null
      if (editing && !liveIds.includes(editing.id)) {
        liveIds.push(editing.id)
        void refreshHeldTrack(editing.id)
      }
      browser.selection.preserve(liveIds)
    }
  } finally {
    if (isMounted && seq === loadTracksSeq) {
      isLoading.value = false
      isRefreshing.value = false
    }
  }
}

async function refreshHeldTrack(trackId: number) {
  try {
    const detail = await libraryApi.getTrackDetail(trackId)
    if (isMounted && heldTrack.value?.id === trackId && detail?.track) {
      heldTrack.value = mapToMetadataTrack(detail.track as unknown as LibraryTrack)
    }
  } catch (error) {
    console.warn('Failed to refresh the track being edited:', error)
  }
}

// Load metadata stats
async function loadMetadataStats() {
  if (!isMounted) return
  try {
    const stats = await metadataApi.getMetadataStats()
    if (!isMounted) return
    metadataStats.value = {
      total_tracks: stats.total_tracks,
      with_isrc: stats.with_isrc,
      with_musicbrainz_id: stats.with_musicbrainz_id,
      with_album: stats.with_album,
      with_art: stats.with_art,
      with_year: stats.with_year,
      with_genre: stats.with_genre,
      average_completeness: stats.average_completeness,
      // Calculate missing counts from totals
      missing_art: stats.total_tracks - stats.with_art,
      missing_year: stats.total_tracks - stats.with_year,
      missing_genre: stats.total_tracks - stats.with_genre,
    }
  } catch (error) {
    if (!isMounted) return
    console.error('Failed to load metadata stats:', error)
  }
}

// 80c (#437): lista la cola de revisión con los dos valores congelados.
async function loadMetadataReviews() {
  if (!isMounted) return
  metadataReviewsLoading.value = true
  metadataReviewsError.value = null
  try {
    const reviews = await listMetadataReviews(metadataReviewFilter.value)
    if (!isMounted) return
    metadataReviews.value = reviews
    if (metadataReviewFilter.value === 'pending') {
      pendingMetadataReviewCount.value = reviews.length
    }
  } catch (error) {
    if (!isMounted) return
    metadataReviewsError.value = formatActionError(error)
  } finally {
    if (isMounted) metadataReviewsLoading.value = false
  }
}

async function refreshPendingMetadataReviewCount() {
  if (!isMounted) return
  try {
    const pending = await listMetadataReviews('pending')
    if (isMounted) pendingMetadataReviewCount.value = pending.length
  } catch {
    if (isMounted) pendingMetadataReviewCount.value = 0
  }
}

function openMetadataReviews() {
  showMetadataReviews.value = true
  metadataReviewFilter.value = 'pending'
  metadataReviewNotice.value = null
  void loadMetadataReviews()
}

// S-52: la bandeja de revisiones abre el modal en la fila pedida
// (/metadata?reviews=pending&review=N). Los parámetros se consumen.
async function consumeReviewsQuery() {
  if (route?.query?.reviews !== 'pending') return
  const id = Number(route.query.review)
  const rest: LocationQueryRaw = { ...route.query }
  delete rest.reviews
  delete rest.review
  await router.replace({ query: rest })
  showMetadataReviews.value = true
  metadataReviewFilter.value = 'pending'
  metadataReviewNotice.value = null
  await loadMetadataReviews()
  await nextTick()
  const row = document.querySelector<HTMLElement>(`[data-review-id="${id}"]`)
  row?.scrollIntoView?.({ block: 'center' })
  row?.focus({ preventScroll: true })
}

watch(() => route?.query?.reviews, (value) => {
  if (value !== undefined) void consumeReviewsQuery()
})

function closeMetadataReviews() {
  showMetadataReviews.value = false
}

async function changeMetadataReviewFilter() {
  metadataReviewNotice.value = null
  await loadMetadataReviews()
}

async function resolveMetadataReview(
  review: MetadataReview,
  resolution: MetadataReviewResolution,
) {
  if (metadataReviewResolvingId.value !== null) return
  metadataReviewResolvingId.value = review.id
  metadataReviewsError.value = null
  metadataReviewNotice.value = null
  try {
    const [resolved] = await resolveMetadataReviews([
      { review_id: review.id, resolution },
    ])
    if (!isMounted) return
    if (resolved) {
      const value = resolved.resolved_value ? `: ${resolved.resolved_value}` : ''
      metadataReviewNotice.value = `Review #${review.id} — ${metadataStatusLabel(resolved.status)}${value}`
    } else {
      metadataReviewNotice.value = `Review #${review.id} closed`
    }
    await loadMetadataReviews()
    await refreshPendingMetadataReviewCount()
    // `accept_provider` es la única decisión que reescribe el catálogo: la
    // lista y las estadísticas visibles se vuelven a leer.
    if (resolution === 'accept_provider') {
      await Promise.all([loadTracks(true), loadMetadataStats()])
    }
  } catch (error) {
    if (!isMounted) return
    metadataReviewsError.value = formatActionError(error)
  } finally {
    if (isMounted) metadataReviewResolvingId.value = null
  }
}

// Load scoring weights from preferences
async function loadScoreWeights() {
  if (!isMounted) return
  try {
    const prefs = await settingsApi.getMetadataPreferences()
    if (!isMounted) return
    scoreWeights.value = {
      weight_album: prefs.weight_album ?? 1,
      weight_isrc:  prefs.weight_isrc  ?? 1,
      weight_mb_id: prefs.weight_mb_id ?? 1,
      weight_cover: prefs.weight_cover ?? 1,
      weight_year:  prefs.weight_year  ?? 1,
      weight_genre: prefs.weight_genre  ?? 1,
    }
  } catch (error) {
    if (!isMounted) return
    console.error('Failed to load score weights:', error)
  }
}

// Schedule consolidated batch refresh (MET-01: batches per-track events)
function scheduleBatchRefresh(delayMs = 15000) {
  if (!isMounted) return
  hasPendingBatchRefresh = true
  if (bgRefreshTimer) {
    if (delayMs < 1000) {
      clearTimeout(bgRefreshTimer)
      bgRefreshTimer = undefined
    } else {
      return
    }
  }
  bgRefreshTimer = setTimeout(async () => {
    bgRefreshTimer = undefined
    if (!isMounted || !hasPendingBatchRefresh) return
    hasPendingBatchRefresh = false
    await Promise.all([loadTracks(true), loadMetadataStats()])
  }, delayMs)
}

function handleBackgroundStatus(status: BackgroundEnrichmentStatus) {
  if (!isMounted) return
  backgroundEnrichment.value = status

  if (status.status === 'waiting') {
    // Whole queue drained/batch finished: prompt refresh
    scheduleBatchRefresh(500)
  } else if (status.status === 'completed' && status.enriched && status.enriched > 0) {
    // Individual track completed: consolidate at batch level (interim refresh)
    scheduleBatchRefresh(15000)
  }
}

// Synchronous lifecycle hook registered at setup root (MT-02 fix)
onUnmounted(() => {
  isMounted = false
  if (bgRefreshTimer) {
    clearTimeout(bgRefreshTimer)
    bgRefreshTimer = undefined
  }
  if (unlistenBg) {
    unlistenBg()
    unlistenBg = null
  }
  window.removeEventListener('resize', closeContextMenu)
  window.removeEventListener('keydown', onContextMenuKeydown)
  if (coverSweepUnlisten) {
    coverSweepUnlisten()
    coverSweepUnlisten = null
  }
  if (batchIdentifyUnlisten) {
    batchIdentifyUnlisten()
    batchIdentifyUnlisten = null
  }
})

function onContextMenuKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape' && contextMenu.visible) {
    closeContextMenu()
    return
  }
  if (filteredTracks.value.length > 0 && isSelectAllShortcut(event)) {
    event.preventDefault()
    selectAll()
  }
}

let initialMetadataLoad: Promise<void> | null = null
let trackLookupToken = 0

// #24 (pruebas v0.6.6): «Show metadata» abre esta vista con ?trackId. La
// pista puede no estar en la primera página: se siguen pidiendo páginas
// hasta encontrarla (con tope), y entonces se selecciona y se trae a la vista.
async function applyTrackIdQuery(rawTrackId: string) {
  const targetId = Number(rawTrackId)
  if (!Number.isFinite(targetId) || targetId <= 0) return

  const token = ++trackLookupToken
  if (initialMetadataLoad) {
    await initialMetadataLoad
  }
  if (!isMounted || token !== trackLookupToken) return

  let found = tracks.value.find(t => t.id === targetId)
  for (let page = 0; !found && browser.hasMore.value && page < 80 && isMounted && token === trackLookupToken; page++) {
    await browser.loadMore()
    if (!isMounted || token !== trackLookupToken) return
    found = tracks.value.find(t => t.id === targetId)
  }
  if (found && isMounted && token === trackLookupToken) {
    if (filterType.value !== 'all' && !filteredTracks.value.some(t => t.id === targetId)) {
      filterType.value = 'all'
    }
    selectTrack(found)
    await nextTick()
    if (!isMounted || token !== trackLookupToken) return
    scrollToTrack(targetId)
  }
}

// Initialize on mount
onMounted(async () => {
  isMounted = true
  window.addEventListener('resize', closeContextMenu)
  window.addEventListener('keydown', onContextMenuKeydown)
  initialMetadataLoad = Promise.all([loadTracks(), loadMetadataStats(), loadScoreWeights()])
    .then(() => undefined)
    .catch((err) => {
      console.error('Failed to load initial metadata:', err)
    })
  await initialMetadataLoad
  if (!isMounted) return

  void loadLastfmKeyStatus()
  void refreshPendingMetadataReviewCount()
  void consumeReviewsQuery()

  if (trackContainerRef.value && trackContainerRef.value.clientHeight > 0) {
    trackViewportHeight.value = trackContainerRef.value.clientHeight
  }

  const filterParam = route?.query?.filter
  if (filterParam === 'needs_work') {
    filterType.value = 'needs_work'
  }

  // Subscribe to background enrichment status events
  try {
    const { listen } = await import('@tauri-apps/api/event')
    if (!isMounted) return
    const unlisten = await listen<BackgroundEnrichmentStatus>(TauriEvents.BACKGROUND_ENRICHMENT_STATUS, (event) => {
      if (!isMounted) return
      handleBackgroundStatus(event.payload)
    })
    if (!isMounted) {
      unlisten()
    } else {
      unlistenBg = unlisten
    }
  } catch (err) {
    console.warn('background-enrichment-status listener unavailable:', err)
  }
})

// ==============================================
// COMPUTED
// ==============================================

const fold = (value: string) => value.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()

/** X-11: an empty result with a query or filter is not an empty library. */
const isNarrowed = computed(() => searchQuery.value.trim() !== '' || filterType.value !== 'all')

function clearSearchAndFilters() {
  filterType.value = 'all'
  searchQuery.value = ''
}

// Filtered tracks
const filteredTracks = computed(() => {
  let result = [...tracks.value]

  // X-09: the server already searched (accents, genre, ISRC, several fields).
  // Only «Missing metadata» comes from an endpoint that takes no text.
  if (filterType.value === 'missing' && searchQuery.value.trim()) {
    const words = fold(searchQuery.value).split(/\s+/).filter(Boolean)
    result = result.filter(t => {
      const haystack = fold([t.title, t.artist, t.album, t.genre, t.isrc ?? ''].join(' '))
      return words.every(word => haystack.includes(word))
    })
  }

  // Type filter
  switch (filterType.value) {
    case 'downloaded':
      result = result.filter(t => t.downloadStatus === 'downloaded')
      break
    case 'needs_work':
      result = result.filter(t => t.score < 90 || t.issues > 0)
      break
    case 'low-quality':
      result = result.filter(t => t.score < 70)
      break
    case 'missing':
      result = result.filter(t => t.issues > 2)
      break
    case 'no-art':
      result = result.filter(t => !t.coverUrl)
      break
    case 'no-isrc':
      result = result.filter(t => !t.isrc)
      break
    case 'no-mb':
      result = result.filter(t => !t.musicbrainzId)
      break
    case 'no-genre':
      result = result.filter(t => !t.genre || t.genre.trim() === '')
      break
    case 'no-year':
      result = result.filter(t => !t.year)
      break
  }

  // Sort
  switch (sortBy.value) {
    case 'artist':
      result.sort((a, b) => a.artist.localeCompare(b.artist))
      break
    case 'album':
      result.sort((a, b) => a.album.localeCompare(b.album))
      break
    case 'score':
      result.sort((a, b) => b.score - a.score)
      break
    default:
      result.sort((a, b) => a.title.localeCompare(b.title))
  }

  return result
})

// ==============================================
// Ventana virtual: kernel compartido (useVirtualWindow, ADR-0025). Los
// nombres históricos se conservan como alias; el template no cambia.
// ==============================================
const {
  containerRef: trackContainerRef,
  scrollTop: trackScrollTop,
  viewportHeight: trackViewportHeight,
  totalHeight: totalVirtualHeight,
  startIndex: virtualStartIndex,
  endIndex: virtualEndIndex,
  offsetY: virtualOffsetY,
  visibleItems: visibleTracks,
  handleScroll: onTrackScroll,
  reset: resetVirtualScroll,
  scrollToOffset,
} = useVirtualWindow(filteredTracks, {
  rowHeight,
  overscan: OVERSCAN,
  emptyViewportHeight: 800,
  onScrollMeasured: (scrollBottom) => {
    if (scrollBottom < 600 && !isLoading.value) void browser.loadMore()
  },
})

function scrollToTrack(trackId: number) {
  const index = filteredTracks.value.findIndex(t => t.id === trackId)
  if (index !== -1) {
    scrollToOffset(Math.max(0, (index - 1) * rowHeight.value))
  }
}

watch([searchQuery, filterType, sortBy], () => {
  resetVirtualScroll()
})

// La búsqueda y el filtro «missing» cambian la fuente: se recarga desde la
// primera página (con la misma espera de 250 ms que Library al teclear).
let searchReloadTimer: ReturnType<typeof setTimeout> | null = null
/** True while a typed query waits for its reload: the rows are still the old ones. */
const isSearchPending = ref(false)
watch(searchQuery, () => {
  if (searchReloadTimer) clearTimeout(searchReloadTimer)
  isSearchPending.value = true
  searchReloadTimer = setTimeout(() => {
    searchReloadTimer = null
    isSearchPending.value = false
    if (isMounted) void loadTracks()
  }, 250)
})
watch(filterType, (next, previous) => {
  const serverSide = (kind: string) => kind === 'missing' || METADATA_ISSUE_FILTERS[kind] !== undefined
  if (serverSide(next) || serverSide(previous)) void loadTracks()
})
onUnmounted(() => {
  if (searchReloadTimer) clearTimeout(searchReloadTimer)
})

// Current track being edited
const currentTrack = computed(() => {
  if (selectedTracks.value.length === 1) {
    const id = selectedTracks.value[0]
    return tracks.value.find(t => t.id === id) ?? (heldTrack.value?.id === id ? heldTrack.value : undefined)
  }
  return null
})

// ==============================================
// S191: File Tag Editor (FLAC roundtrip via syncify-flac-writer)
// ==============================================

const fileTagsSnapshot = ref<TrackTagsSnapshot | null>(null)
const fileTagsError = ref<string | null>(null)
const isReadingFileTags = ref(false)
const isWritingFileTags = ref(false)
const tagVerification = ref<TagVerification | null>(null)

// Human-curated facet subset; technical facets (replaygain, r128,
// musicbrainz ids) stay visible through the raw dump but are not edited here.
const editableTagFields = [
  { key: 'title', label: 'Title' },
  { key: 'artist', label: 'Artist' },
  { key: 'album', label: 'Album' },
  { key: 'album_artist', label: 'Album Artist' },
  { key: 'composer', label: 'Composer' },
  { key: 'genre', label: 'Genre' },
  { key: 'style', label: 'Style' },
  { key: 'mood', label: 'Mood' },
  { key: 'grouping', label: 'Grouping' },
  { key: 'language', label: 'Language' },
  { key: 'label', label: 'Label' },
  { key: 'catalog_number', label: 'Catalog' },
  { key: 'isrc', label: 'ISRC' },
  { key: 'release_year', label: 'Year' },
  { key: 'initial_key', label: 'Key' },
  { key: 'comment', label: 'Comment' },
] as const

const editableFileTags = reactive<Record<string, string>>({})

/** PL-46: the writer only handles FLAC; other containers are read-only. */
const isFlacPath = (path: string | null | undefined) => !!path && path.toLowerCase().endsWith('.flac')
const NEEDS_FILE = 'Needs a downloaded file'
function resetFileTagEditor() {
  fileTagsSnapshot.value = null
  fileTagsError.value = null
  tagVerification.value = null
  Object.keys(editableFileTags).forEach(k => delete editableFileTags[k])
}
// Keyed by track id: a refresh rebuilds the selection array and must not wipe
// tags being edited (PL-11), and toggling rows mutates it in place (PL-09).
watch(() => currentTrack.value?.id, () => resetFileTagEditor())

async function readTrackFileTags() {
  if (!currentTrack.value || isReadingFileTags.value) return
  isReadingFileTags.value = true
  fileTagsError.value = null
  tagVerification.value = null
  try {
    const trackId = currentTrack.value.id
    const snap = await metadataApi.readTrackTags(trackId)
    if (currentTrack.value?.id !== trackId) return
    fileTagsSnapshot.value = snap
    // Prefill editable fields from the raw facets (first value wins).
    const first = (k: string) => (snap.all_tags[k] && snap.all_tags[k][0]) ?? ''
    // Multi-value facets are shown whole, so writing them back drops nothing.
    const multiValue = new Set(['COMPOSER', 'GENRE', 'STYLE', 'MOOD'])
    for (const f of editableTagFields) {
      const keyMap: Record<string, string> = {
        album_artist: 'ALBUMARTIST', composer: 'COMPOSER', genre: 'GENRE',
        style: 'STYLE', mood: 'MOOD', grouping: 'GROUPING', language: 'LANGUAGE',
        label: 'LABEL', catalog_number: 'CATALOGNUMBER', isrc: 'ISRC',
        release_year: 'YEAR', initial_key: 'INITIALKEY', comment: 'COMMENT',
      }
      const rawKey = (keyMap as Record<string, string>)[f.key] ?? f.key.toUpperCase()
      editableFileTags[f.key] = multiValue.has(rawKey) ? (snap.all_tags[rawKey] ?? []).join('; ') : first(rawKey)
    }
    editableFileTags['track_number'] = first('TRACKNUMBER')
    editableFileTags['bpm'] = first('BPM')
  } catch (err) {
    console.error('Failed to read file tags:', err)
    fileTagsError.value = formatActionError(err)
  } finally {
    isReadingFileTags.value = false
  }
}

async function writeTrackFileTags() {
  if (!currentTrack.value || !fileTagsSnapshot.value || isWritingFileTags.value) return
  isWritingFileTags.value = true
  fileTagsError.value = null
  tagVerification.value = null
  try {
    const opt = (v: string | undefined): string | undefined => {
      const t = (v ?? '').trim()
      return t.length > 0 ? t : undefined
    }
    const num = (v: string | undefined): number | undefined => {
      const n = parseInt(v ?? '', 10)
      return Number.isFinite(n) && n > 0 ? n : undefined
    }
    // The box shows the first ARTIST only: untouched, all of them go back.
    const fileArtists = fileTagsSnapshot.value.all_tags['ARTIST']
    const artistUntouched = (editableFileTags['artist'] ?? '').trim() === (fileArtists?.[0] ?? '').trim()
    const verification = await metadataApi.writeTrackTags(currentTrack.value.id, {
      artists: artistUntouched ? fileArtists : undefined,
      title: opt(editableFileTags['title']) ?? currentTrack.value.title,
      artist: opt(editableFileTags['artist']) ?? currentTrack.value.artist,
      album: opt(editableFileTags['album']) ?? currentTrack.value.album ?? '',
      album_artist: opt(editableFileTags['album_artist']),
      composer: opt(editableFileTags['composer']),
      genre: opt(editableFileTags['genre']),
      style: opt(editableFileTags['style']),
      mood: opt(editableFileTags['mood']),
      grouping: opt(editableFileTags['grouping']),
      language: opt(editableFileTags['language']),
      copyright: opt(editableFileTags['copyright']),
      label: opt(editableFileTags['label']),
      catalog_number: opt(editableFileTags['catalog_number']),
      isrc: opt(editableFileTags['isrc']),
      release_year: opt(editableFileTags['release_year']),
      comment: opt(editableFileTags['comment']),
      track_number: num(editableFileTags['track_number']),
      track_total: undefined,
      disc_number: undefined,
      disc_total: undefined,
      bpm: num(editableFileTags['bpm']),
      initial_key: opt(editableFileTags['initial_key']),
    })
    tagVerification.value = verification
    // Re-read so the raw dump reflects what actually landed in the file.
    await readTrackFileTags()
    tagVerification.value = verification
  } catch (err) {
    console.error('Failed to write file tags:', err)
    fileTagsError.value = formatActionError(err)
  } finally {
    isWritingFileTags.value = false
  }
}

// ---- Country/region tag repair (FLAC) ----
// RELEASECOUNTRY / COUNTRY / RELEASEREGION are written by the tag pipeline from
// the track's release country, so a file tagged before the canonical-country
// contract drifts. The backend plan is the dry run and the apply re-reads the
// file to confirm every tag landed.
const countryRepairReport = ref<CountryTagRepairReport | null>(null)
const isPlanningCountryRepair = ref(false)
const isApplyingCountryRepair = ref(false)

watch(() => currentTrack.value?.id, () => { countryRepairReport.value = null })

async function planCountryTagRepair() {
  if (!currentTrack.value || isPlanningCountryRepair.value) return
  isPlanningCountryRepair.value = true
  countryRepairReport.value = null
  fileTagsError.value = null
  try {
    countryRepairReport.value = await metadataApi.planCountryTagRepair(currentTrack.value.id)
  } catch (err) {
    console.error('Failed to plan country tag repair:', err)
    fileTagsError.value = formatActionError(err)
  } finally {
    isPlanningCountryRepair.value = false
  }
}

async function applyCountryTagRepair() {
  if (!currentTrack.value || isApplyingCountryRepair.value) return
  isApplyingCountryRepair.value = true
  fileTagsError.value = null
  try {
    countryRepairReport.value = await metadataApi.applyCountryTagRepair(currentTrack.value.id)
    // Re-read so the raw dump reflects what actually landed in the file.
    await readTrackFileTags()
  } catch (err) {
    console.error('Failed to apply country tag repair:', err)
    fileTagsError.value = formatActionError(err)
  } finally {
    isApplyingCountryRepair.value = false
  }
}

/** Percentage helper for the completeness strip (0 when the library is empty). */
function statPct(part: number, total: number): number {
  if (!total) return 0
  return Math.round((part / total) * 100)
}

// Counts for auto-fix tools
/** The selected rows, including one being edited that left the loaded page. */
const selectedRows = computed(() => {
  const selected = new Set(selectedTracks.value)
  const rows = tracks.value.filter(t => selected.has(t.id))
  const held = heldTrack.value
  if (held && selected.has(held.id) && !rows.some(t => t.id === held.id)) rows.push(held)
  return rows
})

/** Actions that run on the selection count over the selection. */
const selectionScope = computed(() => selectedTracks.value.length === 0 ? tracks.value : selectedRows.value)

const tracksWithIsrcNoMb = computed(() => {
  return selectionScope.value.filter(t => t.isrc && !t.musicbrainzId).length
})

const tracksWithoutArt = computed(() => {
  return tracks.value.filter(t => !t.coverUrl).length
})

const tracksWithoutGenre = computed(() => {
  return tracks.value.filter(t => !t.genre || t.genre.trim() === '').length
})

// Tracks that can actually be fingerprinted: no MBID and a local file
const unidentifiedWithFiles = computed(() => {
  return selectionScope.value.filter(t => !t.musicbrainzId && !!t.filePath).length
})

// ==============================================
// AUTO-FIX TOOL IMPLEMENTATIONS
// ==============================================

// ---- AcoustID batch identification ----
/** PL-07: below this fingerprint score a match is a guess, not an identification. */
const ACOUSTID_MIN_SCORE = 0.9
const ACOUSTID_BATCH_LIMIT = 25
const isBatchIdentifying = ref(false)
const batchIdentifyProgress = ref({ done: 0, total: 0 })
let batchIdentifyUnlisten: UnlistenFn | null = null

async function batchIdentifyAcoustID() {
  if (isBatchIdentifying.value) return
  const eligible = selectionScope.value.filter(t => !t.musicbrainzId && !!t.filePath)
  const targets = eligible.slice(0, ACOUSTID_BATCH_LIMIT)
  if (targets.length === 0) {
    showToast('No tracks eligible for fingerprinting (requires a local file and no MBID)', 'warning')
    return
  }

  isBatchIdentifying.value = true
  batchIdentifyProgress.value = { done: 0, total: targets.length }
  let identified = 0
  try {
    try {
      batchIdentifyUnlisten = await listenEvent<{
        operation?: string
        status?: string
        current?: number
        total?: number
      }>(TauriEvents.PROGRESS, (event) => {
        if (event.payload?.operation !== 'acoustid') return
        if (event.payload.status === 'progress') {
          batchIdentifyProgress.value = {
            done: event.payload.current ?? batchIdentifyProgress.value.done,
            total: event.payload.total || targets.length,
          }
        }
      })
    } catch (err) {
      console.warn('AcoustID progress listener unavailable:', err)
    }

    const batch = await metadataApi.batchIdentifyAudio(targets.map(t => t.filePath as string))

    for (const item of batch.results) {
      const track = targets[item.index]
      if (!track) continue
      if (item.success) {
        const match = item.matches[0]
        // Nobody reviews a batch: only the MBID is filled, never the title,
        // and the backend refuses to replace one that is already there.
        if (match?.recording_id && match.score >= ACOUSTID_MIN_SCORE) {
          try {
            const applied = await metadataApi.applyMusicBrainzMatch(track.id, match.recording_id, { onlyIfMissing: true })
            if (applied) identified++
          } catch (err) {
            console.warn(`Failed to apply AcoustID match for track ${track.id}:`, err)
          }
        }
      } else if (item.error) {
        console.warn(`AcoustID failed for track ${track.id}:`, item.error)
      }
    }

    const firstError = batch.results[0]?.error ?? null
    const allFailedWithStartupError =
      identified === 0 &&
      batch.results.length > 0 &&
      !!firstError &&
      batch.results.every(r => !r.success && r.error === firstError) &&
      (firstError.includes('ACOUSTID_API_KEY') || firstError.includes('fpcalc'))

    if (allFailedWithStartupError && firstError) {
      showToast(firstError, 'error')
      return
    }

    if (identified > 0) await loadTracks(true)
    const rest = eligible.length - targets.length
    showToast(
      `AcoustID: ${identified}/${targets.length} track(s) identified${rest > 0 ? ` (${rest} more: run it again)` : ''}`,
      identified > 0 ? 'success' : 'info',
    )
  } catch (err) {
    console.warn('Batch AcoustID failed:', err)
    showToast(formatActionError(err), 'error')
  } finally {
    if (batchIdentifyUnlisten) {
      batchIdentifyUnlisten()
      batchIdentifyUnlisten = null
    }
    isBatchIdentifying.value = false
    batchIdentifyProgress.value = { done: 0, total: 0 }
  }
}

// ---- Last.fm genre enrichment (backend fills empty genres only) ----
const isLastfmRunning = ref(false)
async function runLastfmEnrichment() {
  if (isLastfmRunning.value) return
  isLastfmRunning.value = true
  try {
    const summary = await metadataApi.enrichGenreLastfm()
    showToast(summary || 'Genre enrichment finished', 'info')
    await loadTracks(true)
  } catch (error) {
    console.error('Last.fm enrichment failed:', error)
    showToast(formatActionError(error), 'error')
  } finally {
    isLastfmRunning.value = false
  }
}

// ---- S200: Last.fm API key management ----
const lastfmKeyInput = ref('')
const isSavingLastfmKey = ref(false)
const lastfmKeyStatus = ref<Awaited<ReturnType<typeof settingsApi.getLastfmApiKeyStatus>> | null>(null)
async function loadLastfmKeyStatus() {
  try {
    lastfmKeyStatus.value = await settingsApi.getLastfmApiKeyStatus()
  } catch (err) {
    console.warn('Failed to load lastfm key status:', err)
  }
}
async function saveLastfmKey() {
  const key = lastfmKeyInput.value.trim()
  if (!key || isSavingLastfmKey.value) return
  isSavingLastfmKey.value = true
  try {
    await settingsApi.setLastfmApiKey(key)
    lastfmKeyInput.value = ''
    await loadLastfmKeyStatus()
    showToast('Last.fm API key saved — you can now fetch genres', 'success')
  } catch (err) {
    showToast(formatActionError(err), 'error')
  } finally {
    isSavingLastfmKey.value = false
  }
}

// ---- Cover art backfill (MB → Cover Art Archive) ----
const isFetchingArt = ref(false)
async function fetchMissingArtwork() {
  if (isFetchingArt.value) return
  isFetchingArt.value = true
  try {
    const res = await metadataApi.fetchMissingCoverArt(100)
    if (res.updated > 0) await loadTracks(true)
    showToast(`Album art: ${res.updated} updated, ${res.skipped} unavailable, ${res.failed} errors`, res.updated > 0 ? 'success' : 'info')
  } catch (error) {
    console.error('Cover art backfill failed:', error)
    showToast(formatActionError(error), 'error')
  } finally {
    isFetchingArt.value = false
  }
}

/** TASK-84: reconcile physical FLAC MUSICBRAINZ_TRACKID comments with tracks.musicbrainz_id. */
const isReconcilingMbTags = ref(false)
async function reconcileMbTags() {
  if (isReconcilingMbTags.value) return
  isReconcilingMbTags.value = true
  try {
    const res = await metadataApi.reconcileMusicbrainzTags()
    const rec = res as Record<string, unknown>
    const summary = typeof rec.summary === 'string' ? rec.summary : 'MusicBrainz tag reconciliation completed'
    showToast(summary, 'success')
    await loadTracks(true)
  } catch (error) {
    console.error('MusicBrainz tag reconciliation failed:', error)
    showToast(formatActionError(error), 'error')
  } finally {
    isReconcilingMbTags.value = false
  }
}

// ---- Fix Common Issues (deterministic client-side transforms) ----
const fixOptions = reactive({
  trackNumbering: true,
  capitalizeArtists: true,
  stripJunkTitles: true,
  standardizeFeat: false,
})
const isFixingCommon = ref(false)

const fixTargets = computed(() => {
  return selectedTracks.value.length > 0 ? selectedRows.value : filteredTracks.value
})

/** Computes DB field updates for one track according to the enabled fixes. */
function computeFixUpdates(track: MetadataTrack): Partial<Parameters<typeof metadataApi.updateTrackMetadata>[1]> | null {
  const updates: Record<string, unknown> = {}

  if (fixOptions.trackNumbering && track.trackNumber !== null && (!Number.isInteger(track.trackNumber) || track.trackNumber < 1)) {
    const n = Math.max(1, Math.round(track.trackNumber))
    updates.trackNumber = n
  }

  if (fixOptions.capitalizeArtists) {
    const artist = track.artist.trim()
    const fixed = capitalizeArtistName(artist)
    if (fixed && fixed !== artist) updates.artistName = fixed
  }

  let title = track.canonicalTitle
  if (fixOptions.stripJunkTitles) title = stripJunkFromTitle(title)
  if (fixOptions.standardizeFeat) title = standardizeFeaturing(title)
  if (title !== track.canonicalTitle) updates.title = title

  return Object.keys(updates).length > 0 ? (updates as Parameters<typeof metadataApi.updateTrackMetadata>[1]) : null
}

interface PlannedFix {
  id: number
  updates: NonNullable<ReturnType<typeof computeFixUpdates>>
  changes: string[]
  apply: boolean
}

/** PL-15: what «Apply Fixes» would write; nothing is written until confirmed. */
const fixPreview = ref<PlannedFix[] | null>(null)
const fixPreviewScope = ref('')
const fixesToApply = computed(() => fixPreview.value?.filter(fix => fix.apply) ?? [])

function applyCommonFixes() {
  if (isFixingCommon.value || fixTargets.value.length === 0) return
  const planned: PlannedFix[] = []
  for (const track of fixTargets.value) {
    const updates = computeFixUpdates(track)
    if (!updates) continue
    const changes: string[] = []
    if (updates.artistName !== undefined) changes.push(`Artist: ${track.artist} → ${updates.artistName}`)
    if (updates.title !== undefined) changes.push(`Title: ${track.canonicalTitle} → ${updates.title}`)
    if (updates.trackNumber !== undefined) changes.push(`Track #: ${track.trackNumber} → ${updates.trackNumber}`)
    planned.push({ id: track.id, updates, changes, apply: true })
  }
  if (planned.length === 0) {
    showToast('Nothing to fix in these tracks', 'info')
    return
  }
  fixPreviewScope.value = selectedTracks.value.length > 0
    ? 'the selected tracks'
    : 'every track in the filtered list (nothing is selected)'
  fixPreview.value = planned
}

async function confirmCommonFixes() {
  const planned = fixesToApply.value
  if (planned.length === 0 || isFixingCommon.value) return
  fixPreview.value = null
  isFixingCommon.value = true
  try {
    const items = planned.map(fix => ({ trackId: fix.id, metadata: fix.updates }))
    const { updated: changed, failed } = await metadataApi.batchUpdateTrackMetadata(items)
    if (changed > 0) await loadTracks(true)
    showToast(`Common fixes: ${changed} track(s) fixed${failed ? `, ${failed} errors` : ''}`, changed > 0 ? 'success' : 'info')
  } catch (error) {
    console.error('Common fixes failed:', error)
    showToast(`Common fixes: 0 track(s) fixed, ${planned.length} errors`, 'info')
  } finally {
    isFixingCommon.value = false
  }
}

// ---- Metadata JSON export of the selection ----
const isExportingMetadata = ref(false)
async function exportSelectedMetadata() {
  if (isExportingMetadata.value) return
  const ids = selectedTracks.value.length > 0 ? selectedTracks.value : filteredTracks.value.map(t => t.id)
  if (ids.length === 0) {
    showToast('No tracks to export', 'info')
    return
  }
  isExportingMetadata.value = true
  try {
    const rows = selectedTracks.value.length > 0 ? selectedRows.value : filteredTracks.value
    const items = rows.map(t => ({
      id: t.id,
      title: t.title,
      artist: t.artist,
      album: t.album,
      albumArtist: t.albumArtist,
      year: t.year,
      trackNumber: t.trackNumber,
      discNumber: t.discNumber,
      genre: t.genre,
      isrc: t.isrc,
      musicbrainzId: t.musicbrainzId,
      bpm: t.bpm,
      musicalKey: t.musicalKey,
      explicit: t.explicit,
      quality: t.quality,
      score: t.score,
      filePath: t.filePath,
    }))
    const target = await toolsApi.pickSaveFilePath({
      defaultPath: 'metadata-export.json',
      filters: [{ name: 'JSON', extensions: ['json'] }],
    })
    if (!target) return
    const bytes = await toolsApi.writeTextFile(target.path, JSON.stringify(items, null, 2), target.grantToken)
    showToast(`${items.length} track(s) exported (${bytes} bytes) → ${target.path}`, 'success')
  } catch (error) {
    console.error('Metadata export failed:', error)
    showToast(formatActionError(error), 'error')
  } finally {
    isExportingMetadata.value = false
  }
}

const { copied: pathCopied, copy: copyPath } = useCopy()

// ---- Open containing folder ----
async function openInFolder() {
  if (!currentTrack.value) return
  try {
    await libraryApi.showInFolder(currentTrack.value.id)
  } catch (err) {
    console.error('Failed to reveal file:', err)
    showToast(formatActionError(err), 'error')
  }
}

// ==============================================
// EDIT FORM
// ==============================================

// Edit form - reactive to selected track
const editForm = reactive({
  title: '',
  artist: '',
  album: '',
  albumArtist: '',
  year: null as number | null,
  trackNumber: '',
  discNumber: '',
  genre: '',
  subgenre: '',
  composer: '',
  label: '',
  releaseType: 'album',
  isrc: '',
  mbTrackId: '',
  mbReleaseId: '',
  explicit: false,
  bpm: null as number | null,
  musicalKey: '',
  upc: '',
  copyright: '',
})
const editFormState = { ...editForm }

/** PL-09: every field comes from the row, so nothing carries over between tracks. */
function formFromTrack(track: MetadataTrack): typeof editFormState {
  return {
    title: track.canonicalTitle,
    artist: track.artist,
    album: track.album,
    albumArtist: track.albumArtist,
    year: track.year,
    trackNumber: track.trackNumber?.toString() || '',
    discNumber: track.discNumber?.toString() || '',
    genre: track.genre,
    subgenre: track.subgenre || '',
    composer: track.composer || '',
    label: track.label || '',
    releaseType: 'album',
    isrc: track.isrc || '',
    mbTrackId: track.musicbrainzId || '',
    mbReleaseId: track.mbReleaseId || '',
    explicit: track.explicit,
    bpm: track.bpm,
    musicalKey: track.musicalKey || '',
    upc: track.upc || '',
    copyright: track.copyright || '',
  }
}

/** What the form was last filled with: a field that differs has unsaved edits. */
const formBaseline = ref<typeof editFormState>({ ...editFormState })
const formTrackId = ref<number | null>(null)

const isDirty = computed(() => {
  if (!currentTrack.value || formTrackId.value !== currentTrack.value.id) return false
  const base = formBaseline.value
  return (
    normalizeText(editForm.title) !== normalizeText(base.title)
    || normalizeText(editForm.artist) !== normalizeText(base.artist)
    || normalizeText(editForm.album) !== normalizeText(base.album)
    || normalizeText(editForm.albumArtist) !== normalizeText(base.albumArtist)
    || normalizeNumber(editForm.year) !== normalizeNumber(base.year)
    || normalizeText(editForm.trackNumber) !== normalizeText(base.trackNumber)
    || normalizeText(editForm.discNumber) !== normalizeText(base.discNumber)
    || normalizeText(editForm.genre) !== normalizeText(base.genre)
    || normalizeText(editForm.subgenre) !== normalizeText(base.subgenre)
    || normalizeText(editForm.composer) !== normalizeText(base.composer)
    || normalizeText(editForm.label) !== normalizeText(base.label)
    || normalizeText(editForm.releaseType) !== normalizeText(base.releaseType)
    || normalizeText(editForm.isrc) !== normalizeText(base.isrc)
    || normalizeText(editForm.mbTrackId) !== normalizeText(base.mbTrackId)
    || normalizeText(editForm.mbReleaseId) !== normalizeText(base.mbReleaseId)
    || Boolean(editForm.explicit) !== Boolean(base.explicit)
    || normalizeNumber(editForm.bpm) !== normalizeNumber(base.bpm)
    || normalizeText(editForm.musicalKey) !== normalizeText(base.musicalKey)
    || normalizeText(editForm.upc) !== normalizeText(base.upc)
    || normalizeText(editForm.copyright) !== normalizeText(base.copyright)
  )
})

const { confirmDiscard } = useUnsavedChangesGuard(isDirty)

/**
 * Fills the form from `track`. For the track already in the form (a refreshed
 * row) only untouched fields change (PL-11), unless `replace` is set.
 */
function loadForm(track: MetadataTrack, replace = false) {
  const next = formFromTrack(track)
  const keepEdits = !replace && track.id === formTrackId.value
  const target = editForm as Record<string, unknown>
  const prevBaseline = formBaseline.value
  for (const key of Object.keys(next) as Array<keyof typeof next>) {
    if (!keepEdits || editForm[key] === prevBaseline[key]) target[key] = next[key]
  }
  formBaseline.value = next
  formTrackId.value = track.id
}

// Track Sources & Availability
const trackSources = ref<TrackSourceAvailability[]>([])

// Watch for track selection to populate form
watch(currentTrack, async (track) => {
  if (!track) {
    trackSources.value = []
    return
  }
  loadForm(track)
  let sources: TrackSourceAvailability[] = []
  try {
    sources = await libraryApi.getTrackSourcesAvailability(track.id)
  } catch {
    sources = []
  }
  if (currentTrack.value?.id === track.id) trackSources.value = sources
})

function getAvailabilityBadgeClass(status: string): string {
  switch (status) {
    case 'available':
      return 'bg-ok/10 text-ok border-ok/30'
    case 'stale_404':
      return 'bg-error/10 text-error border-error/30'
    case 'region_unavailable':
      return 'bg-warn/10 text-warn border-warn/30'
    case 'requires_auth':
      return 'bg-info/10 text-info border-info/30'
    default:
      return 'bg-elevated text-ink-2 border-line'
  }
}

function formatAvailabilityLabel(status: string): string {
  switch (status) {
    case 'available':
      return 'Available'
    case 'stale_404':
      return 'Stale (404)'
    case 'region_unavailable':
      return 'Region Restricted'
    case 'requires_auth':
      return 'Auth Required'
    default:
      return 'Unchecked'
  }
}

// Watch for filter query changes
watch(() => route?.query?.filter, (newFilter) => {
  if (newFilter === 'needs_work') {
    filterType.value = 'needs_work'
  } else if (newFilter === 'all' || !newFilter) {
    filterType.value = 'all'
  }
})

useRouteQuery('trackId', applyTrackIdQuery)

// Batch fields
const batchFields = reactive({
  album: false,
  year: false,
  genre: false,
})

// ==============================================
// ACTIONS
// ==============================================

// Selección por ids del composable (ADR-0025, decisión 3); los nombres
// externos se conservan porque el template los consume.
async function selectTrack(track: MetadataTrack): Promise<boolean> {
  if (selectedTracks.value.length === 1 && currentTrack.value?.id === track.id) {
    narrowDetailOpen.value = true
    return true
  }
  if (isDirty.value) {
    const confirmed = await confirmDiscard()
    if (!confirmed) return false
  }
  browser.selection.selectOnly(track.id)
  narrowDetailOpen.value = true
  return true
}

function toggleTrackSelection(trackId: number) {
  browser.selection.toggle(trackId)
}

// #747: Shift+clic marca desde la última pista marcada; Ctrl/Cmd+clic alterna una.
let selectionAnchorId: number | null = null

function selectRange(trackId: number) {
  const ids = rangeIds(filteredTracks.value.map(t => t.id), selectionAnchorId, trackId)
  ids.filter(id => !selectedTracks.value.includes(id)).forEach(toggleTrackSelection)
  selectionAnchorId = trackId
}

async function handleRowClick(track: MetadataTrack, event: MouseEvent) {
  if (event.shiftKey) return selectRange(track.id)
  if (event.ctrlKey || event.metaKey) toggleTrackSelection(track.id)
  else {
    const switched = await selectTrack(track)
    if (!switched) return
  }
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

async function clearSelection() {
  if (isDirty.value) {
    const confirmed = await confirmDiscard()
    if (!confirmed) return
  }
  browser.selection.clear()
  formTrackId.value = null
  narrowDetailOpen.value = false
}

async function selectAll() {
  if (isDirty.value) {
    const confirmed = await confirmDiscard()
    if (!confirmed) return
  }
  browser.selection.selectAll(filteredTracks.value)
}

function openArtPicker() {
  artUrlInput.value = currentTrack.value?.coverUrl || ''
  artPreviewFailed.value = false
  showArtPicker.value = true
}

async function applyAlbumArt() {
  if (!currentTrack.value || !isValidArtUrl.value || artPreviewFailed.value) return
  isApplyingArt.value = true
  try {
    const updatedTrack = await metadataApi.updateTrackMetadata(currentTrack.value.id, {
      coverArtUrl: artUrlInput.value.trim(),
    })
    onTrackSaved(updatedTrack)
    showArtPicker.value = false
    showToast('Album art saved successfully', 'success')
  } catch (error) {
    console.error('Failed to save album art:', error)
    showToast('Failed to save album art', 'error')
  } finally {
    isApplyingArt.value = false
  }
}

/**
 * PL-18: campos que tenían valor y el usuario vació. Antes un campo vacío
 * se omitía y el valor viejo volvía; ahora el servidor los pone a NULL.
 */
function clearedFields(before: { label?: string | null; genre?: string | null; subgenre?: string | null; isrc?: string | null; year?: number | null; bpm?: number | null; musicalKey?: string | null; musicbrainzId?: string | null; trackNumber?: number | null; discNumber?: number | null }): string[] {
  const had = (value: unknown) => value !== null && value !== undefined && String(value).trim() !== '' && value !== 0
  const empty = (value: unknown) => value === null || value === undefined || String(value).trim() === ''
  const pairs: Array<[string, unknown, unknown]> = [
    ['genre', before.genre, editForm.genre],
    ['label', before.label, editForm.label],
    ['subgenre', before.subgenre, editForm.subgenre],
    ['isrc', before.isrc, editForm.isrc],
    ['year', before.year, editForm.year],
    ['bpm', before.bpm, editForm.bpm],
    ['musicalKey', before.musicalKey, editForm.musicalKey],
    ['mbTrackId', before.musicbrainzId, editForm.mbTrackId],
    ['trackNumber', before.trackNumber, editForm.trackNumber],
    ['discNumber', before.discNumber, editForm.discNumber],
  ]
  return pairs.filter(([, prev, next]) => had(prev) && empty(next)).map(([field]) => field)
}

// Save single track metadata
async function saveTrackMetadata() {
  if (!currentTrack.value) return

  isSaving.value = true
  try {
    // PL-01/PL-02 (#58): artista y álbum solo viajan si cambiaron. Enviarlos
    // siempre volvía a enlazar la pista aunque solo se editara el género.
    const before = currentTrack.value
    const changed = (next: string | null | undefined, prev: string | null | undefined) =>
      (next ?? '').trim() !== (prev ?? '').trim()
    const formSnapshot = { ...editForm }
    // A tag the user did not edit keeps the file's own value: the library only
    // knows the primary artist, and may not know the album artist at all.
    const edited = (key: 'artist' | 'album' | 'albumArtist') => changed(editForm[key], before[key]) ? editForm[key] : ''
    const identityTags = { artist: edited('artist'), album: edited('album'), albumArtist: edited('albumArtist') }
    const trackId = before.id
    const wasDownloaded = !!before.filePath
    // PL-49: the field edits `tracks.title`; it only travels when it changed.
    const titleChanged = changed(editForm.title, before.canonicalTitle) && editForm.title.trim() !== ''
    await metadataApi.updateTrackMetadata(trackId, {
      title: titleChanged ? editForm.title : undefined,
      artistName: changed(editForm.artist, before.artist) && editForm.artist.trim() ? editForm.artist : undefined,
      albumName: changed(editForm.album, before.album) && editForm.album.trim() ? editForm.album : undefined,
      trackNumber: editForm.trackNumber ? parseInt(editForm.trackNumber) : undefined,
      discNumber: editForm.discNumber ? parseInt(editForm.discNumber) : undefined,
      isrc: editForm.isrc || undefined,
      genre: editForm.genre || undefined,
      year: editForm.year || undefined,
      bpm: editForm.bpm || undefined,
      musicalKey: editForm.musicalKey || undefined,
      explicit: editForm.explicit,
      mbTrackId: editForm.mbTrackId || undefined,
      label: editForm.label || undefined,
      subgenre: changed(editForm.subgenre, before.subgenre) && editForm.subgenre.trim() ? editForm.subgenre : undefined,
      clear: clearedFields(before),
    })

    // PL-10: la respuesta del guardado no trae archivo, descarga ni origen;
    // se relee la fila canónica de la biblioteca para no mostrar la pista
    // como «Not Downloaded» tras guardar.
    const fresh = await libraryApi.getTrackDetail(trackId).then(d => d.track).catch(() => null)
    if (fresh) onTrackSaved(fresh as unknown as LibraryTrack, { replaceForm: true })
    else if (currentTrack.value?.id === trackId) formBaseline.value = { ...editForm }

    // #58: con la pista descargada, lo editado también se escribe en el
    // archivo. Se parte de las etiquetas que ya tiene el archivo para no
    // borrar las que este formulario no edita (compositor, comentario…).
    if (wasDownloaded && !isFlacPath(before.filePath)) {
      showToast('Saved to the library. Tags can only be written to FLAC files, so the audio file was not changed.', 'info')
    } else if (wasDownloaded) {
      try {
        // An unchanged title keeps the file's own (maybe disambiguated) TITLE.
        await syncLibraryEditToFile(trackId, { ...formSnapshot, ...identityTags, title: titleChanged ? formSnapshot.title : '' })
        showToast('Saved to the library and the audio file', 'success')
      } catch (fileError) {
        showToast(`Saved to the library, but the audio file could not be updated: ${formatActionError(fileError)}`, 'warning')
      }
    } else {
      showToast('Saved to the library. The track is not downloaded, so there is no file to update yet.', 'success')
    }
  } catch (error) {
    console.error('Failed to save metadata:', error)
    showToast('Failed to save metadata', 'error')
  } finally {
    isSaving.value = false
  }
}

/** #58: escribe en el archivo los campos del formulario de biblioteca. */
async function syncLibraryEditToFile(trackId: number, editForm: typeof editFormState) {
  const snap = await metadataApi.readTrackTags(trackId)
  const first = (key: string) => snap.all_tags[key]?.[0] ?? undefined
  // A facet with several values keeps them all: the writer splits on «;».
  const all = (key: string) => snap.all_tags[key]?.join('; ') || undefined
  const text = (edited: string | null | undefined, key: string, fromFile: (key: string) => string | undefined = first) => {
    const t = (edited ?? '').trim()
    return t.length > 0 ? t : fromFile(key)
  }
  const int = (edited: string | number | null | undefined, key: string) => {
    const n = parseInt(String(edited ?? ''), 10)
    if (Number.isFinite(n) && n > 0) return n
    const fromFile = parseInt(first(key) ?? '', 10)
    return Number.isFinite(fromFile) && fromFile > 0 ? fromFile : undefined
  }
  const verification = await metadataApi.writeTrackTags(trackId, {
    title: text(editForm.title, 'TITLE') ?? '',
    artist: text(editForm.artist, 'ARTIST') ?? '',
    // Unedited artist: every ARTIST value goes back, featured artists included.
    artists: (editForm.artist ?? '').trim() ? undefined : snap.all_tags['ARTIST'],
    album: text(editForm.album, 'ALBUM') ?? '',
    album_artist: text(editForm.albumArtist, 'ALBUMARTIST'),
    composer: all('COMPOSER'),
    genre: text(editForm.genre, 'GENRE', all),
    style: all('STYLE'),
    mood: all('MOOD'),
    grouping: first('GROUPING'),
    language: first('LANGUAGE'),
    copyright: text(editForm.copyright, 'COPYRIGHT'),
    label: text(editForm.label, 'LABEL'),
    catalog_number: first('CATALOGNUMBER'),
    isrc: text(editForm.isrc, 'ISRC'),
    release_year: text(editForm.year ? String(editForm.year) : '', 'YEAR'),
    comment: first('COMMENT'),
    track_number: int(editForm.trackNumber, 'TRACKNUMBER'),
    track_total: int(undefined, 'TRACKTOTAL'),
    disc_number: int(editForm.discNumber, 'DISCNUMBER'),
    disc_total: int(undefined, 'DISCTOTAL'),
    bpm: int(editForm.bpm, 'BPM'),
    initial_key: text(editForm.musicalKey, 'INITIALKEY'),
  })
  if (verification && (verification as { tags_match?: boolean }).tags_match === false) {
    throw new Error('the file was written but some tags did not read back as expected')
  }
}

// Revert changes to form
function revertChanges() {
  if (currentTrack.value) loadForm(currentTrack.value, true)
}

/**
 * Puts a saved row back in the list. Only «Save Changes» replaces the form:
 * after a modal or a cover change, unsaved edits stay (PL-11).
 */
function onTrackSaved(updatedTrack: LibraryTrack, options: { replaceForm?: boolean } = {}) {
  const metaTrack = mapToMetadataTrack(updatedTrack)
  const index = tracks.value.findIndex(t => t.id === updatedTrack.id)
  if (index !== -1) tracks.value[index] = metaTrack
  else if (heldTrack.value?.id === updatedTrack.id) heldTrack.value = metaTrack
  else return
  if (options.replaceForm && currentTrack.value?.id === updatedTrack.id) revertChanges()
}

// ==============================================
// AUTO-FIX TOOLS
// ==============================================

// Run MusicBrainz enrichment on selected tracks (or all if none)
async function runMusicBrainzEnrichment() {
  isEnriching.value = true
  await startEnrichmentProgress()

  try {
    let result: { total: number; enriched: number; failed: number }
    let firstError: string | undefined
    let cancelled = false

    if (selectedTracks.value.length > 0) {
      // Selection-scoped: el mismo trabajo nativo que Settings. Guarda lo que
      // encuentra, respeta lo editado a mano y devuelve cada fallo.
      const summary = await startLibraryEnrichment('selection', [...selectedTracks.value])
      cancelled = summary.status === 'cancelled'
      result = { total: summary.totalTracks, enriched: summary.modifiedTracks, failed: summary.failedTracks }
      firstError = summary.items.find((item) => item.error)?.error ?? undefined
    } else {
      // Global sweep: backend batches ISRC → MBID lookups with progress events.
      result = await metadataApi.enrichMetadataMusicBrainz()
    }

    console.log(`Enriched ${result.enriched}/${result.total} tracks (${result.failed} failed)`)

    // Show toast
    const enriched = `Enriched ${result.enriched} of ${result.total} ${result.total === 1 ? 'track' : 'tracks'}`
    if (cancelled) {
      showToast(`${enriched} before it was cancelled`, 'info')
    } else if (result.failed > 0) {
      toast.error(`${enriched}, ${result.failed} failed`, firstError)
    } else if (result.enriched === 0) {
      showToast('No new metadata found', 'info')
    } else {
      showToast(enriched, 'success')
    }

    // Reload tracks to show updated scores
    if (result.enriched > 0 || result.failed > 0) {
      await loadTracks(true)
    }
  } catch (error) {
    console.error('Failed to enrich metadata:', error)
    showToast('Failed to enrich metadata', 'error')
  } finally {
    stopEnrichmentProgress()
    isEnriching.value = false
  }
}

// Single track MusicBrainz lookup - Open Modal
function fetchFromMusicBrainz() {
  if (currentTrack.value) showMatchModal.value = true
}

/** PL-04: a row action targets that row, whatever else is selected. */
async function focusTrack(track: MetadataTrack) {
  if (currentTrack.value?.id !== track.id && isDirty.value) {
    const confirmed = await confirmDiscard()
    if (!confirmed) return
  }
  browser.selection.clear()
  browser.selection.selectOnly(track.id)
}

const entityActions = useEntityActions()
const metadataTrackMenu = computed<MenuItem[]>(() => {
  const track = contextMenu.track
  if (!track) return []
  const subject = {
    id: track.id,
    title: track.title,
    artist: track.artist,
    album: track.album,
    downloadStatus: track.downloadStatus,
  }
  return trackMenu(subject, {
    ...entityActions.trackHandlers(subject),
    // Ya estamos en Metadata: en lugar de «Show Metadata» se edita aquí.
    showMetadata: undefined,
    leading: [
      { id: 'edit', label: 'Edit Metadata', icon: 'edit', run: () => { focusTrack(track); showEditModal.value = true } },
      { id: 'fetch-musicbrainz', label: 'Fetch from MusicBrainz', icon: 'search', run: () => { focusTrack(track); showMatchModal.value = true } },
      {
        id: 'identify-acoustid',
        label: 'Identify with AcoustID',
        icon: 'graphic_eq',
        disabled: !track.filePath,
        title: track.filePath ? undefined : 'Needs a downloaded file',
        run: () => { focusTrack(track); void identifyWithAcoustID() },
      },
    ],
  })
})

function openActionMenu(track: MetadataTrack, event: MouseEvent) {
  event.preventDefault()
  const initial = clampContextMenuPosition({
    anchorX: event.clientX,
    anchorY: event.clientY,
    menuWidth: 200,
    menuHeight: 160,
    viewportWidth: window.innerWidth || 1200,
    viewportHeight: window.innerHeight || 800,
    padding: 8,
  })
  contextMenu.track = track
  contextMenu.x = initial.x
  contextMenu.y = initial.y
  contextMenu.visible = true

  void nextTick(() => {
    if (!contextMenu.visible || contextMenu.track !== track) return
    const clamped = measureAndClampContextMenu(
      contextMenuRef.value,
      event.clientX,
      event.clientY,
      200,
      160,
      8,
    )
    contextMenu.x = clamped.x
    contextMenu.y = clamped.y
  })
}

// Close context menu on click outside
function closeContextMenu() {
  contextMenu.visible = false
  contextMenu.track = null
}

// AcoustID fingerprint identification
const isIdentifying = ref(false)
async function identifyWithAcoustID() {
  if (!currentTrack.value?.filePath) {
    showToast('No audio file path available for fingerprinting', 'warning')
    return
  }

  isIdentifying.value = true
  try {
    // Bridge contract: identify_audio -> data.matches[] (see scripts/fingerprint_bridge.py).
    const trackId = currentTrack.value.id
    const matches = await metadataApi.identifyAudio(currentTrack.value.filePath)
    const match = matches[0]
    // The form may show another track by now.
    if (currentTrack.value?.id !== trackId) return

    if (match?.recording_id) {
      editForm.mbTrackId = match.recording_id
      if (match.title) editForm.title = match.title
      if (match.artist) editForm.artist = match.artist
      showToast('Track identified via AcoustID!', 'success')
    } else {
      showToast('Could not identify track', 'warning')
    }
  } catch (error) {
    // #566: el puente ya manda un mensaje corto y accionable (p. ej. falta
    // ACOUSTID_API_KEY); se pinta tal cual en vez de un genérico. Un fallo de
    // configuración esperado no ensucia la consola como error.
    console.warn('AcoustID identification failed:', error)
    showToast(formatActionError(error), 'error')
  } finally {
    isIdentifying.value = false
  }
}

// ==============================================
// BATCH EDITING
// ==============================================

// Batch edit form
const batchEditForm = reactive({
  album: '',
  year: null as number | null,
  genre: '',
})

// Save batch edits
const isBatchSaving = ref(false)
async function saveBatchEdits() {
  if (selectedTracks.value.length < 2) return

  isBatchSaving.value = true

  try {
    const updates: Parameters<typeof metadataApi.updateTrackMetadata>[1] = {}

    if (batchFields.album && batchEditForm.album) {
      updates.albumName = batchEditForm.album
    }
    if (batchFields.year && batchEditForm.year) {
      updates.year = batchEditForm.year
    }
    if (batchFields.genre && batchEditForm.genre) {
      updates.genre = batchEditForm.genre
    }

    let successCount = 0
    let failCount = 0

    if (Object.keys(updates).length > 0) {
      const items = selectedTracks.value.map(trackId => ({ trackId, metadata: updates }))
      const result = await metadataApi.batchUpdateTrackMetadata(items)
      successCount = result.updated
      failCount = result.failed
    }

    if (successCount > 0) {
      showToast(`Updated ${successCount} tracks`, 'success')
      await loadTracks(true)
    }
    if (failCount > 0) {
      showToast(`Failed to update ${failCount} tracks`, 'error')
    }

    // Clear selection after batch edit
    clearSelection()
  } catch (error) {
    console.error('Batch edit failed:', error)
    showToast('Batch edit failed', 'error')
  } finally {
    isBatchSaving.value = false
  }
}

// ==============================================
// TOAST NOTIFICATIONS
// ==============================================

function showToast(message: string, type: 'success' | 'error' | 'warning' | 'info' = 'info') {
  if (!isMounted) return
  toast[type](message)
}

// ==============================================
// MET-03 / LY-04 — ANIMATED COVER SWEEP
// ==============================================

const showCoverSweepDialog = ref(false)
const isCoverSweepRunning = ref(false)
const coverSweepForce = ref(false)
const coverSweepResult = ref<AnimatedCoverSweepResult | null>(null)
const coverSweepProgress = ref({ current: 0, total: 0, currentAlbum: '', message: '' })
let coverSweepUnlisten: UnlistenFn | null = null

/**
 * Opens the sweep dialog without checking accounts: the backend extracts the JWT
 * token from the Apple Music web player and falls back to Tidal's public token,
 * so an Apple Music account is not required.
 */
async function openCoverSweepDialog(): Promise<void> {
  coverSweepResult.value = null
  coverSweepForce.value = false
  showCoverSweepDialog.value = true
}

async function runCoverSweep(): Promise<void> {
  if (isCoverSweepRunning.value) return
  isCoverSweepRunning.value = true
  coverSweepResult.value = null
  coverSweepProgress.value = { current: 0, total: 0, currentAlbum: '', message: '' }
  try {
    coverSweepUnlisten = await listenEvent<{ status: string; current: number; total: number; album: string; message: string }>(
      TauriEvents.ANIMATED_COVER_SWEEP_PROGRESS,
      (event) => {
        const p = event.payload
        coverSweepProgress.value.current = p.current
        coverSweepProgress.value.total = p.total
        coverSweepProgress.value.currentAlbum = p.album
        coverSweepProgress.value.message = p.message ?? ''
      }
    )
    const res = await lyricsApi.sweepAnimatedCovers({ force: coverSweepForce.value })
    coverSweepResult.value = res
    showToast(
      res.cancelled
        ? 'Cover sweep cancelled'
        : `Animated covers: ${res.downloaded} downloaded, ${res.already_animated} already valid, ${res.not_found} with no animation, ${res.failed} failures`,
      res.downloaded > 0 ? 'success' : 'info'
    )
  } catch (err) {
    console.error('Animated cover sweep failed:', err)
    showToast(formatActionError(err), 'error')
  } finally {
    if (coverSweepUnlisten) {
      coverSweepUnlisten()
      coverSweepUnlisten = null
    }
    isCoverSweepRunning.value = false
  }
}

async function cancelCoverSweepAction(): Promise<void> {
  try {
    await lyricsApi.cancelAnimatedCoverSweep()
    showToast('Cancelling after the current album…', 'info')
  } catch (err) {
    reportActionError({
      title: 'Could not cancel animated cover sweep',
      error: err,
      context: 'Cover sweep cancel failed:',
      retry: () => cancelCoverSweepAction(),
    })
  }
}

// ==============================================
// HELPERS
// ==============================================

function getScoreBackground(score: number): string {
  if (score >= 90) return 'bg-ok/10 text-ok'
  if (score >= 70) return 'bg-warn/10 text-warn'
  return 'bg-error/10 text-error'
}

// Format bitrate to kbps
function formatBitrate(bitrate: number | null | undefined): string {
  if (!bitrate) return '—'
  return `${bitrate.toLocaleString()} kbps`
}

// Format sample rate to Hz
function formatSampleRate(sampleRate: number | null | undefined): string {
  if (!sampleRate) return '—'
  return `${sampleRate.toLocaleString()} Hz`
}

// Background enrichment status helpers
function getEnrichmentIcon(status: BackgroundEnrichmentStatus): string {
  switch (status.type) {
    case 'musicbrainz': return 'database'
    case 'spotify': return 'equalizer'
    case 'lastfm': return 'music_note'
    case 'idle': return 'schedule'
    default: return 'sync'
  }
}

function getEnrichmentTitle(status: BackgroundEnrichmentStatus): string {
  switch (status.type) {
    case 'musicbrainz': return 'MusicBrainz Enrichment'
    case 'spotify': return 'Spotify Audio Features'
    case 'lastfm': return 'Last.fm Genre Tags'
    case 'idle': return 'Background Enrichment'
    default: return 'Enrichment'
  }
}

function getEnrichmentStatusColor(status: BackgroundEnrichmentStatus): string {
  switch (status.status) {
    case 'running': return 'text-info animate-pulse'
    case 'completed': return 'text-ok'
    case 'error': return 'text-error'
    default: return 'text-ink-3'
  }
}

function getEnrichmentStatusBg(status: BackgroundEnrichmentStatus): string {
  switch (status.status) {
    case 'running': return 'bg-info/5'
    case 'completed': return 'bg-ok/5'
    case 'error': return 'bg-error/5'
    default: return 'bg-elevated'
  }
}

// Quality report computed values
const qualityReportData = computed(() => {
  const complete = tracks.value.filter(t => t.score >= 90).length
  const partial = tracks.value.filter(t => t.score >= 60 && t.score < 90).length
  const poor = tracks.value.filter(t => t.score < 60).length
  const averageScore = tracks.value.length > 0
    ? Math.round(tracks.value.reduce((sum, t) => sum + t.score, 0) / tracks.value.length)
    : 0

  return {
    complete,
    partial,
    poor,
    averageScore,
    missingArt: tracks.value.filter(t => !t.coverUrl).length,
    missingIsrc: tracks.value.filter(t => !t.isrc).length,
    missingAlbum: tracks.value.filter(t => !t.album).length,
    missingGenre: tracks.value.filter(t => !t.genre || t.genre.trim() === '').length,
    missingYear: tracks.value.filter(t => !t.year).length,
    missingMbId: tracks.value.filter(t => !t.musicbrainzId).length,
  }
})

/** Jumps from a quality-report issue row to the affected subset in the list. */
function setQualityFilter(kind: 'no-isrc' | 'no-mb' | 'no-genre' | 'no-year' | 'no-art') {
  filterType.value = kind
  searchQuery.value = ''
  showQualityReport.value = false
}

// ==============================================
// COMPARISON: FILE TAGS vs DATABASE
// ==============================================

interface ComparisonRow {
  field: string
  dbValue: string
  fileValue: string
  dbDisplay: string
  fileDisplay: string
  differs: boolean
  adoptedFromFile: boolean
}

const isComparingSources = ref(false)
const comparisonError = ref<string | null>(null)
const comparisonFileTags = ref<TrackTagsSnapshot | null>(null)
const adoptedFromFileFields = ref<Set<string>>(new Set())

const COMPARISON_FIELDS: Array<{ field: string; fileKey: string; dbKey: keyof typeof editForm }> = [
  { field: 'Title', fileKey: 'TITLE', dbKey: 'title' },
  { field: 'Artist', fileKey: 'ARTIST', dbKey: 'artist' },
  { field: 'Album', fileKey: 'ALBUM', dbKey: 'album' },
  { field: 'Album Artist', fileKey: 'ALBUMARTIST', dbKey: 'albumArtist' },
  { field: 'Genre', fileKey: 'GENRE', dbKey: 'genre' },
  { field: 'Composer', fileKey: 'COMPOSER', dbKey: 'composer' },
  { field: 'Label', fileKey: 'LABEL', dbKey: 'label' },
  { field: 'Year', fileKey: 'YEAR', dbKey: 'year' },
  { field: 'Track #', fileKey: 'TRACKNUMBER', dbKey: 'trackNumber' },
  { field: 'ISRC', fileKey: 'ISRC', dbKey: 'isrc' },
  { field: 'BPM', fileKey: 'BPM', dbKey: 'bpm' },
]

/** Other containers name some facets differently (ffprobe keys). */
const TAG_KEY_ALIASES: Record<string, string[]> = {
  ALBUMARTIST: ['ALBUM_ARTIST'],
  YEAR: ['DATE'],
  TRACKNUMBER: ['TRACK'],
  ISRC: ['TSRC'],
  BPM: ['TBPM', 'TMPO'],
  LABEL: ['PUBLISHER'],
}

function firstTag(key: string): string {
  for (const candidate of [key, ...(TAG_KEY_ALIASES[key] ?? [])]) {
    const value = comparisonFileTags.value?.all_tags[candidate]?.[0]
    if (value) return String(value).trim()
  }
  return ''
}

const comparisonColumns = computed<DataTableColumn<ComparisonRow>[]>(() => [
  { key: 'field', label: 'Field', align: 'left', cellClass: 'px-4 py-3 font-medium text-ink' },
  {
    key: 'db',
    label: 'Database (editable)',
    align: 'left',
    cellClass: (row) => (row.differs ? 'px-4 py-3 text-ink font-medium' : 'px-4 py-3 text-ink-2'),
  },
  {
    key: 'file',
    label: `File Tags (${comparisonFileTags.value?.file_format?.toUpperCase() || 'file'})`,
    align: 'left',
    cellClass: (row) => (row.differs ? 'px-4 py-3 text-warn font-medium' : 'px-4 py-3 text-ink-2'),
  },
  {
    key: 'differs',
    label: 'Differs',
    align: 'left',
    cellClass: 'px-4 py-3 whitespace-nowrap',
    cellTestid: 'comparison-diff-cell',
  },
])

const comparisonRows = computed<ComparisonRow[]>(() => {
  if (!comparisonFileTags.value || !currentTrack.value) return []
  return COMPARISON_FIELDS.map(({ field, fileKey, dbKey }) => {
    const rawDb = editForm[dbKey]
    const dbValue = rawDb === null || rawDb === undefined ? '' : String(rawDb).trim()
    let fileValue = firstTag(fileKey)
    // Containers without YEAR/TRACKNUMBER store a full date and «n/total».
    if (dbKey === 'year') fileValue = fileValue.slice(0, 4)
    if (dbKey === 'trackNumber') fileValue = fileValue.split('/')[0]
    // Numeric fields compare by numeric value so "07" vs "7" is not a diff.
    const dbNum = Number(dbValue)
    const fileNum = Number(fileValue)
    const sameNumber = dbValue !== '' && fileValue !== '' && Number.isFinite(dbNum) && Number.isFinite(fileNum)
      && dbNum === fileNum
    const differs = !sameNumber && dbValue.toLowerCase() !== fileValue.toLowerCase()
    return {
      field,
      dbValue,
      fileValue,
      dbDisplay: dbValue,
      fileDisplay: fileValue,
      differs,
      adoptedFromFile: differs && adoptedFromFileFields.value.has(field),
    }
  })
})

async function openComparison() {
  if (!currentTrack.value) return
  showComparison.value = true
  comparisonFileTags.value = null
  comparisonError.value = null
  adoptedFromFileFields.value = new Set()
  isComparingSources.value = true
  try {
    comparisonFileTags.value = await metadataApi.readTrackTags(currentTrack.value.id)
  } catch (err) {
    console.error('Failed to read file tags for comparison:', err)
    comparisonError.value = formatActionError(err)
  } finally {
    isComparingSources.value = false
  }
}

/** Adopts the file-side value into the editable form for this field. */
function adoptComparisonValue(row: ComparisonRow) {
  if (!row.differs || row.fileValue === '') return
  const target = COMPARISON_FIELDS.find(f => f.field === row.field)
  if (!target) return
  switch (target.dbKey) {
    case 'year': {
      const n = parseInt(row.fileValue, 10)
      editForm.year = Number.isFinite(n) && n > 0 ? n : editForm.year
      break
    }
    case 'trackNumber': {
      const n = parseInt(row.fileValue.split('/')[0], 10)
      editForm.trackNumber = Number.isFinite(n) && n > 0 ? String(n) : editForm.trackNumber
      break
    }
    case 'bpm': {
      const n = parseFloat(row.fileValue)
      editForm.bpm = Number.isFinite(n) && n > 0 ? n : editForm.bpm
      break
    }
    default:
      (editForm as unknown as Record<string, unknown>)[target.dbKey] = row.fileValue
  }
  const next = new Set(adoptedFromFileFields.value)
  next.add(row.field)
  adoptedFromFileFields.value = next
}

function notifyComparisonHint() {
  if (adoptedFromFileFields.value.size > 0) {
    showToast(`${adoptedFromFileFields.value.size} field(s) adopted from the file — press "Save Changes" to persist`, 'info')
  }
}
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
  background: rgba(128, 128, 128, 0.3);
  border-radius: 4px;
}

.custom-scrollbar::-webkit-scrollbar-thumb:hover {
  background: rgba(128, 128, 128, 0.5);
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

/* Track row hover */
.track-row:hover .metadata-score {
  transform: scale(1.1);
}

/* X-46: stack on tablet widths and switch to two-step list/editor on narrow panes. */
.mobile-pane-bar,
.mobile-batch-edit {
  display: none;
}

@container page-content (min-width: 641px) and (max-width: 840px) {
  .metadata-split {
    flex-direction: column;
  }

  .track-selector {
    width: 100%;
    flex: 0 0 42%;
    min-height: 180px;
    border-right: 0;
    border-bottom: 1px solid var(--border);
  }

  .metadata-editor {
    width: 100%;
    flex: 1 1 0%;
    min-height: 0;
  }
}

@container page-content (max-width: 640px) {
  .metadata-split {
    flex-direction: column;
  }

  .metadata-split[data-detail-open="false"] .track-selector {
    width: 100%;
    flex: 1 1 0%;
    min-height: 0;
    border-right: 0;
  }

  .metadata-split[data-detail-open="false"] .metadata-editor {
    display: none;
  }

  .metadata-split[data-detail-open="true"] .track-selector {
    display: none;
  }

  .metadata-split[data-detail-open="true"] .metadata-editor {
    width: 100%;
    flex: 1 1 0%;
    min-height: 0;
  }

  .mobile-pane-bar {
    display: flex;
    align-items: center;
  }

  .mobile-batch-edit {
    display: inline-flex;
  }

  .metadata-hero {
    flex-direction: column;
    gap: var(--space-4);
  }

  .metadata-hero__cover {
    width: 7rem;
    height: 7rem;
  }

  .autofix-panel {
    max-height: 55%;
    overflow-y: auto;
  }

  .autofix-grid,
  .editor-form .grid {
    grid-template-columns: minmax(0, 1fr);
  }

  .autofix-span-full {
    grid-column: auto;
  }
}
</style>
