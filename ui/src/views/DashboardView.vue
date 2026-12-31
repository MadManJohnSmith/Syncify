<template>
  <div class="tinta-page stats-dashboard h-full flex flex-col bg-base overflow-hidden">
    <div class="page-top">
      <PageHeader :icon="ICONS.nav.dashboard" eyebrow="Overview" title="Dashboard">
        <template #subtitle>
          Your library, storage, providers and listening at a glance.
          <span v-if="!loading && !error" class="text-ink-3" aria-live="polite">{{ isRefreshing ? 'Updating…' : `Updated ${lastUpdated}.` }}</span>
        </template>
        <template #actions>
          <button
            type="button"
            class="btn btn--icon btn--secondary"
            :disabled="isRefreshing"
            aria-label="Refresh dashboard"
            title="Refresh dashboard"
            @click="refresh"
          >
            <span class="material-symbols-outlined" :class="{ 'animate-spin': isRefreshing }">refresh</span>
          </button>
          <button
            v-if="(duplicateStats ?? 0) > 0"
            type="button"
            class="btn btn--compact btn--secondary"
            data-testid="auto-resolve"
            :disabled="isAutoResolving"
            @click="handleAutoResolveDuplicates"
          >
            <span class="material-symbols-outlined" :class="{ 'animate-spin': isAutoResolving }">{{ isAutoResolving ? 'progress_activity' : 'auto_fix_high' }}</span>
            Auto-resolve duplicates
          </button>
          <button
            v-if="pendingReviews.total > 0"
            type="button"
            class="btn btn--compact btn--secondary"
            data-testid="review-conflicts"
            @click="goToReviews"
          >
            <span class="material-symbols-outlined text-accent">fact_check</span>
            Review {{ pendingReviews.total.toLocaleString() }}
          </button>
          <button type="button" class="btn btn--compact btn--primary" data-testid="sync-accounts" @click="goToAccounts">
            <span class="material-symbols-outlined">{{ ICONS.nav.accounts }}</span>
            Open Accounts
          </button>
        </template>
      </PageHeader>
    </div>

    <ScrollRegion label="Dashboard content" class="flex-1 min-h-0 overflow-y-auto">
    <div class="page-body">
    <div class="w-full max-w-[1440px] flex flex-col gap-(--tp-gutter)">
      <!-- Persistent live regions for loading and error transitions (WCAG 4.1.3) -->
      <div class="sr-only" role="status" aria-live="polite" aria-atomic="true" data-testid="dashboard-status-live">
        {{ loading ? 'Loading dashboard data...' : '' }}
      </div>
      <div class="sr-only" role="alert" aria-live="assertive" aria-atomic="true" data-testid="dashboard-error-live">
        {{ liveErrorAnnouncement }}
      </div>

      <!-- Loading -->
      <div v-if="loading" class="flex flex-col gap-(--tp-gutter)" :class="{ invisible: !showSkeleton }" role="status" aria-busy="true" data-testid="dashboard-loading">
        <div class="tp-kpi-grid gap-(--tp-gutter)">
          <div v-for="n in 6" :key="n" class="h-[104px] rounded-[12px] bg-elevated animate-pulse"></div>
        </div>
        <div class="tp-workspace-grid gap-(--tp-gutter)">
          <div class="tp-workspace-main h-56 rounded-[12px] bg-elevated animate-pulse"></div>
          <div class="tp-workspace-aside h-56 rounded-[12px] bg-elevated animate-pulse"></div>
        </div>
        <p class="sr-only">Loading dashboard data...</p>
      </div>

      <!-- Error -->
      <!-- L-07: el error usa ErrorMessage (texto seleccionable y Copy). -->
      <div v-else-if="error" class="py-16 flex justify-center" data-testid="dashboard-error">
        <ErrorMessage
          class="max-w-xl w-full"
          title="Failed to load dashboard"
          :message="error"
          retry-label="Try Again"
          @retry="fetchData()"
        />
      </div>

      <template v-else>
        <!-- L-19: primer arranque, sin cuentas ni pistas. -->
        <section v-if="showSetupChecklist" class="tp-card" aria-labelledby="setup-checklist-title" data-testid="setup-checklist">
          <div class="flex items-start justify-between gap-3">
            <div>
              <div class="flex items-center gap-2">
                <h2 id="setup-checklist-title" class="text-sm font-semibold text-ink">Set up your library</h2>
                <span class="text-xs text-ink-2 tabular-nums" data-testid="setup-checklist-progress">{{ setupCompletedCount }} of {{ setupSteps.length }} completed</span>
              </div>
              <p class="text-xs text-ink-2 mt-0.5">Connect an account or add local tracks to get started.</p>
            </div>
            <button
              type="button"
              class="btn btn--compact btn--ghost shrink-0 text-ink-2 hover:text-ink"
              aria-label="Dismiss setup checklist"
              data-testid="setup-checklist-dismiss"
              @click="dismissSetupChecklist"
            >
              <span class="material-symbols-outlined text-[16px]" aria-hidden="true">close</span>
              Dismiss
            </button>
          </div>
          <ol class="mt-3 tp-setup-grid gap-(--tp-gutter)">
            <li v-for="(step, index) in setupSteps" :key="step.id">
              <button
                type="button"
                class="w-full h-full text-left p-3 rounded-lg border transition-colors flex flex-col justify-between gap-2"
                :class="step.done ? 'border-ok/40 bg-ok/5 hover:border-ok/60' : 'border-line-control hover:border-line-strong'"
                :data-testid="`setup-${step.id}`"
                :data-completed="String(step.done)"
                @click="router.push(step.to)"
              >
                <div class="flex items-start justify-between gap-2">
                  <span class="flex items-center gap-2 text-sm font-medium text-ink">
                    <span
                      class="material-symbols-outlined text-[18px] shrink-0"
                      :class="step.done ? 'text-ok' : 'text-ink-3'"
                      aria-hidden="true"
                    >{{ step.done ? 'check_circle' : 'radio_button_unchecked' }}</span>
                    <span>{{ index + 1 }}. {{ step.title }}</span>
                  </span>
                  <span
                    class="text-[11px] font-medium px-2 py-0.5 rounded shrink-0"
                    :class="step.done ? 'bg-ok/15 text-ok' : 'bg-surface text-ink-2'"
                    :data-testid="`setup-${step.id}-status`"
                  >{{ step.done ? 'Done' : 'Pending' }}</span>
                </div>
                <span class="block text-xs text-ink-2">{{ step.hint }}</span>
              </button>
            </li>
          </ol>
        </section>

        <!-- KPI strip -->
        <section aria-label="Library statistics" class="tp-kpi-grid gap-(--tp-gutter)">
          <!-- Tracks -->
          <div v-if="snapshotError" class="stat-card tp-card" data-testid="kpi-tracks">
            <div class="tp-kpi-head">
              <span class="tp-label">Tracks</span>
              <span class="material-symbols-outlined text-[16px] text-ink-3" aria-hidden="true">library_music</span>
            </div>
            <div class="flex items-center justify-between gap-1 min-w-0">
              <p class="tp-kpi-unavailable" data-testid="kpi-tracks-unavailable">Unavailable</p>
              <button
                type="button"
                class="tp-kpi-retry shrink-0"
                :disabled="retryingSnapshot"
                data-testid="kpi-tracks-retry"
                @click="retrySnapshot"
              >{{ retryingSnapshot ? 'Retrying…' : 'Retry' }}</button>
            </div>
            <p class="tp-kpi-foot" :title="snapshotError">Could not load library stats</p>
          </div>
          <button
            v-else
            type="button"
            class="stat-card tp-card tp-kpi-btn"
            data-testid="kpi-tracks"
            @click="goToLibrary"
          >
            <div class="tp-kpi-head">
              <span class="tp-label">Tracks</span>
              <span class="material-symbols-outlined text-[16px] text-accent" aria-hidden="true">library_music</span>
            </div>
            <div class="flex items-baseline justify-between gap-2 min-w-0">
              <p class="tp-kpi-value" data-testid="kpi-tracks-value">{{ stats.totalTracks.toLocaleString() }}</p>
              <span
                v-if="trackDelta !== null && trackDelta !== 0"
                class="text-xs font-medium tabular-nums truncate"
                :class="trackDelta > 0 ? 'text-ok' : 'text-ink-2'"
                :title="`Change over the last ${SNAPSHOT_DAYS} days`"
                data-testid="kpi-tracks-delta"
              >{{ trackDelta > 0 ? '+' : '' }}{{ trackDelta.toLocaleString() }}</span>
            </div>
            <p class="tp-kpi-foot" data-testid="kpi-tracks-foot">{{ stats.downloadedTracks.toLocaleString() }} downloaded · {{ stats.downloadedPercent }}%</p>
          </button>

          <!-- Identified -->
          <div v-if="snapshotError" class="stat-card tp-card" data-testid="kpi-identified">
            <div class="tp-kpi-head">
              <span class="tp-label">Identified</span>
              <span class="material-symbols-outlined text-[16px] text-ink-3" aria-hidden="true">verified</span>
            </div>
            <div class="flex items-center justify-between gap-1 min-w-0">
              <p class="tp-kpi-unavailable" data-testid="kpi-identified-unavailable">Unavailable</p>
              <button
                type="button"
                class="tp-kpi-retry shrink-0"
                :disabled="retryingSnapshot"
                data-testid="kpi-identified-retry"
                @click="retrySnapshot"
              >{{ retryingSnapshot ? 'Retrying…' : 'Retry' }}</button>
            </div>
            <p class="tp-kpi-foot" :title="snapshotError">Could not load library stats</p>
          </div>
          <button
            v-else
            type="button"
            class="stat-card tp-card tp-kpi-btn"
            data-testid="kpi-identified"
            @click="goToMetadata"
          >
            <div class="tp-kpi-head">
              <span class="tp-label">Identified</span>
              <span class="material-symbols-outlined text-[16px] text-accent" aria-hidden="true">verified</span>
            </div>
            <div class="flex items-baseline justify-between gap-2 min-w-0">
              <p class="tp-kpi-value" data-testid="kpi-identified-value">{{ identifiedCount.toLocaleString() }}</p>
              <span class="text-xs font-medium tabular-nums text-accent-ink truncate" data-testid="kpi-identified-percent">{{ identifiedPercent }}%</span>
            </div>
            <p class="tp-kpi-foot">MusicBrainz IDs · {{ stats.totalAlbums.toLocaleString() }} albums</p>
          </button>

          <!-- Pending reviews -->
          <button
            type="button"
            class="stat-card tp-card tp-kpi-btn"
            data-testid="kpi-reviews"
            @click="goToReviews"
          >
            <div class="tp-kpi-head">
              <span class="tp-label">Pending reviews</span>
              <span
                class="material-symbols-outlined text-[16px]"
                :class="pendingReviews.total > 0 ? 'text-warn' : 'text-ink-3'"
                aria-hidden="true"
              >{{ pendingReviews.total > 0 ? 'warning' : 'task_alt' }}</span>
            </div>
            <div class="flex items-baseline justify-between gap-2 min-w-0">
              <p class="tp-kpi-value" data-testid="kpi-reviews-value">{{ pendingReviews.total.toLocaleString() }}</p>
              <span v-if="pendingReviews.total > 0" class="text-xs font-medium text-warn truncate">Action</span>
            </div>
            <p class="tp-kpi-foot" data-testid="kpi-reviews-breakdown">{{ pendingReviews.duplicates }} duplicate {{ pendingReviews.duplicates === 1 ? 'group' : 'groups' }} · {{ pendingReviews.identity }} identity · {{ pendingReviews.metadata }} tags<template v-if="pendingReviews.conflicts > 0"> · {{ pendingReviews.conflicts }} playlist</template></p>
          </button>

          <!-- Storage -->
          <div v-if="storageError" class="stat-card storage-usage tp-card" data-testid="kpi-storage">
            <div class="tp-kpi-head">
              <span class="tp-label">Storage</span>
              <span class="material-symbols-outlined text-[16px] text-ink-3" aria-hidden="true">hard_drive</span>
            </div>
            <div class="flex items-center justify-between gap-1 min-w-0">
              <p class="tp-kpi-unavailable" data-testid="kpi-storage-unavailable">Unavailable</p>
              <button
                type="button"
                class="tp-kpi-retry shrink-0"
                :disabled="retryingStorage"
                data-testid="kpi-storage-retry"
                @click="retryStorage"
              >{{ retryingStorage ? 'Retrying…' : 'Retry' }}</button>
            </div>
            <p class="tp-kpi-foot" :title="storageError">Could not read disk stats</p>
          </div>
          <button
            v-else
            type="button"
            class="stat-card storage-usage tp-card tp-kpi-btn"
            data-testid="kpi-storage"
            @click="goToSettings"
          >
            <div class="tp-kpi-head">
              <span class="tp-label">Storage</span>
              <span class="material-symbols-outlined text-[16px] text-accent" aria-hidden="true">hard_drive</span>
            </div>
            <div class="flex items-baseline justify-between gap-2 min-w-0">
              <p class="tp-kpi-value">{{ stats.storageUsed }}</p>
              <span v-if="diskUsedPercent !== null" class="text-xs tabular-nums text-ink-2 truncate">{{ diskUsedPercent }}%</span>
            </div>
            <div class="space-y-1">
              <div
                v-if="diskUsedPercent !== null"
                class="h-1 rounded-full bg-elevated overflow-hidden"
                role="progressbar"
                aria-label="Disk used by the library"
                :aria-valuenow="diskUsedPercent"
                aria-valuemin="0"
                aria-valuemax="100"
              >
                <div class="h-full rounded-full bg-accent" :style="{ width: `${diskUsedPercent}%` }"></div>
              </div>
              <p class="tp-kpi-foot">{{ freeSpaceLabel }}</p>
            </div>
          </button>

          <!-- Providers -->
          <div v-if="serviceStatusError" class="stat-card tp-card" data-testid="kpi-providers">
            <div class="tp-kpi-head">
              <span class="tp-label">Providers</span>
              <span class="material-symbols-outlined text-[16px] text-ink-3" aria-hidden="true">sync</span>
            </div>
            <div class="flex items-center justify-between gap-1 min-w-0">
              <p class="tp-kpi-unavailable" data-testid="kpi-providers-unavailable">Unavailable</p>
              <button
                type="button"
                class="tp-kpi-retry shrink-0"
                :disabled="retryingServiceStatus"
                data-testid="kpi-providers-retry"
                @click="retryServiceStatuses"
              >{{ retryingServiceStatus ? 'Retrying…' : 'Retry' }}</button>
            </div>
            <p class="tp-kpi-foot" :title="serviceStatusError">Could not load provider status</p>
          </div>
          <button
            v-else
            type="button"
            class="stat-card tp-card tp-kpi-btn"
            data-testid="kpi-providers"
            @click="goToAccounts"
          >
            <div class="tp-kpi-head">
              <span class="tp-label">Providers</span>
              <span
                class="material-symbols-outlined text-[16px]"
                :class="providerHealth.tone === 'error' ? 'text-error' : providerHealth.tone === 'warn' ? 'text-warn' : 'text-accent'"
                aria-hidden="true"
              >sync</span>
            </div>
            <div class="flex items-baseline justify-between gap-2 min-w-0">
              <p class="tp-kpi-value" data-testid="kpi-providers-value">{{ providerHealth.connected }} / {{ providerHealth.total }}</p>
              <span
                v-if="providerHealth.summary"
                class="text-xs font-medium truncate"
                :class="providerHealth.tone === 'error' ? 'text-error' : 'text-warn'"
                data-testid="kpi-providers-summary"
              >{{ providerHealth.summary }}</span>
            </div>
            <p class="tp-kpi-foot" data-testid="kpi-providers-foot">{{ lastSyncLabel }}</p>
          </button>

          <!-- Queue -->
          <div v-if="queueError" class="stat-card tp-card" data-testid="kpi-queue">
            <div class="tp-kpi-head">
              <span class="tp-label">Download queue</span>
              <span class="material-symbols-outlined text-[16px] text-ink-3" aria-hidden="true">cloud_download</span>
            </div>
            <div class="flex items-center justify-between gap-1 min-w-0">
              <p class="tp-kpi-unavailable" data-testid="kpi-queue-unavailable">Unavailable</p>
              <button
                type="button"
                class="tp-kpi-retry shrink-0"
                :disabled="retryingQueue"
                data-testid="kpi-queue-retry"
                @click="retryQueue"
              >{{ retryingQueue ? 'Retrying…' : 'Retry' }}</button>
            </div>
            <p class="tp-kpi-foot" :title="queueError">Could not load queue stats</p>
          </div>
          <button
            v-else
            type="button"
            class="stat-card tp-card tp-kpi-btn"
            data-testid="kpi-queue"
            @click="goToDownloads"
          >
            <div class="tp-kpi-head">
              <span class="tp-label">Download queue</span>
              <span class="material-symbols-outlined text-[16px] text-accent" aria-hidden="true">cloud_download</span>
            </div>
            <div class="flex items-baseline justify-between gap-2 min-w-0">
              <p class="tp-kpi-value" data-testid="kpi-queue-value">{{ queueActive.toLocaleString() }}</p>
              <span v-if="(queueStats?.failed ?? 0) > 0" class="text-xs font-medium text-error truncate" data-testid="kpi-queue-failed">{{ queueStats?.failed }} failed</span>
            </div>
            <div class="space-y-1">
              <div
                class="h-1 rounded-full bg-elevated overflow-hidden"
                role="progressbar"
                aria-label="Queue completed"
                :aria-valuenow="queueDonePercent"
                aria-valuemin="0"
                aria-valuemax="100"
              >
                <div class="h-full rounded-full bg-accent" :style="{ width: `${queueDonePercent}%` }"></div>
              </div>
              <p class="tp-kpi-foot">{{ (queueStats?.downloading ?? 0).toLocaleString() }} downloading · {{ (queueStats?.queued ?? 0).toLocaleString() }} queued</p>
            </div>
          </button>
        </section>

        <!-- Workspace grid -->
        <div class="tp-workspace-grid gap-(--tp-gutter) items-start">
          <div class="tp-workspace-main flex flex-col gap-(--tp-gutter) min-w-0">
            <!-- Listening tabs -->
            <section aria-label="Listening" class="tp-panel flex flex-col gap-3" data-testid="listening-panel">
              <div class="flex items-center justify-between gap-2 pb-2 border-b border-line">
                <div role="tablist" aria-label="Listening views" class="view-tabs min-w-0 shrink" @keydown="onTabKeydown">
                  <button
                    v-for="tab in listeningTabs"
                    :id="`listening-tab-${tab.id}`"
                    :key="tab.id"
                    :ref="el => setTabRef(tab.id, el)"
                    type="button"
                    role="tab"
                    :aria-selected="activeTab === tab.id"
                    :aria-controls="`listening-panel-${tab.id}`"
                    :tabindex="activeTab === tab.id ? 0 : -1"
                    class="view-tab"
                    :data-testid="`listening-tab-${tab.id}`"
                    @click="activeTab = tab.id"
                  >{{ tab.label }}</button>
                </div>
                <div class="flex items-center gap-1 shrink-0">
                  <button type="button" class="tp-icon-btn" aria-label="Previous items" title="Previous items" data-testid="listening-prev" :disabled="atStart" @click="scrollActivePanel(-1)">
                    <span class="material-symbols-outlined text-[16px]">chevron_left</span>
                  </button>
                  <button type="button" class="tp-icon-btn" aria-label="Next items" title="Next items" data-testid="listening-next" :disabled="atEnd" @click="scrollActivePanel(1)">
                    <span class="material-symbols-outlined text-[16px]">chevron_right</span>
                  </button>
                </div>
              </div>

              <!-- Continue listening -->
              <ScrollRegion
                v-show="activeTab === 'continue'"
                id="listening-panel-continue"
                :ref="(inst) => setCarouselPanelRef('continue', inst)"
                @scroll.passive="updateChevrons"
                role="tabpanel"
                labelled-by="listening-tab-continue"
                class="tp-carousel"
                data-testid="continue-listening"
              >
                <template v-if="continueItems.length > 0">
                  <button
                    v-for="item in continueItems"
                    :key="item.key"
                    type="button"
                    class="tp-media-row"
                    data-testid="continue-item"
                    @click="playContinue(item)"
                    @contextmenu.prevent="openDashboardTrackMenu($event, item.track)"
                  >
                    <div class="tp-media-art relative shrink-0 rounded-[8px] overflow-hidden bg-elevated flex items-center justify-center">
                      <img v-if="item.track.coverUrl" :src="item.track.coverUrl" alt="" class="w-full h-full object-cover" loading="lazy" />
                      <span v-else class="material-symbols-outlined text-[18px] text-ink-3" aria-hidden="true">music_note</span>
                    </div>
                    <div class="min-w-0 flex-1 text-left">
                      <div class="flex items-center justify-between gap-2">
                        <p class="text-sm font-medium text-ink truncate">{{ item.track.title }}</p>
                        <span class="material-symbols-outlined text-[16px] text-accent" aria-hidden="true">{{ item.isCurrent && isPlaying ? 'pause' : 'play_arrow' }}</span>
                      </div>
                      <ContinueListeningProgress
                        v-if="item.isCurrent"
                        :artist="item.track.artist || 'Unknown artist'"
                        :clock-source="playbackClockSource"
                      />
                      <p v-else class="text-xs text-ink-2 truncate">{{ item.track.artist || 'Unknown artist' }} · {{ item.detail }}</p>
                    </div>
                  </button>
                </template>
                <div v-else class="tp-empty">
                  <span class="material-symbols-outlined text-[28px] text-ink-3" aria-hidden="true">headphones</span>
                  <p class="text-sm font-medium text-ink">Nothing to continue yet</p>
                  <p class="text-xs text-ink-2">Tracks you play show up here so you can pick up where you left off.</p>
                  <button type="button" class="tp-btn-secondary mt-1" @click="router.push('/library')">Go to Library</button>
                </div>
              </ScrollRegion>

              <!-- Most played tracks -->
              <ScrollRegion
                v-show="activeTab === 'tracks'"
                id="listening-panel-tracks"
                :ref="(inst) => setCarouselPanelRef('tracks', inst)"
                @scroll.passive="updateChevrons"
                role="tabpanel"
                labelled-by="listening-tab-tracks"
                class="tp-carousel"
                data-testid="top-tracks"
              >
                <template v-if="listening && listening.top_tracks.length > 0">
                  <button
                    v-for="(track, index) in listening.top_tracks"
                    :key="track.track_id"
                    type="button"
                    class="tp-media-row"
                    data-testid="top-track"
                    @click="playListeningTrack(track)"
                    @contextmenu.prevent="openDashboardListeningMenu($event, track)"
                  >
                    <span class="w-6 shrink-0 text-xs font-semibold tabular-nums text-ink-3">{{ String(index + 1).padStart(2, '0') }}</span>
                    <div class="tp-media-art shrink-0 rounded-[8px] overflow-hidden bg-elevated">
                      <img v-if="track.cover_art_url" :src="track.cover_art_url" alt="" class="w-full h-full object-cover" loading="lazy" />
                    </div>
                    <div class="min-w-0 flex-1 text-left">
                      <p class="text-sm font-medium text-ink truncate">{{ track.title }}</p>
                      <p class="text-xs text-ink-2 truncate">{{ track.artist_name || 'Unknown artist' }} · {{ playsLabel(track.play_count) }}</p>
                    </div>
                  </button>
                </template>
                <ErrorMessage
                  v-else-if="listeningError"
                  variant="inline"
                  :title="listeningError"
                  retry-label="Retry"
                  @retry="loadListening"
                />
                <div v-else class="tp-empty">
                  <span class="material-symbols-outlined text-[28px] text-ink-3" aria-hidden="true">equalizer</span>
                  <p class="text-sm font-medium text-ink">No plays counted yet</p>
                  <p class="text-xs text-ink-2">Plays of downloaded tracks are counted here; streaming plays are not.</p>
                </div>
              </ScrollRegion>

              <!-- Most played artists -->
              <ScrollRegion
                v-show="activeTab === 'artists'"
                id="listening-panel-artists"
                :ref="(inst) => setCarouselPanelRef('artists', inst)"
                @scroll.passive="updateChevrons"
                role="tabpanel"
                labelled-by="listening-tab-artists"
                class="tp-carousel"
                data-testid="top-artists"
              >
                <template v-if="listening && listening.top_artists.length > 0">
                  <button
                    v-for="artist in listening.top_artists"
                    :key="artist.artist_id"
                    type="button"
                    class="tp-media-row"
                    data-testid="top-artist"
                    @click="openArtist(artist.artist_id, $event)"
                    @contextmenu.prevent="openDashboardArtistMenu($event, artist.artist_id, artist.name)"
                  >
                    <div class="tp-media-art shrink-0 rounded-full overflow-hidden bg-elevated flex items-center justify-center" data-shared-cover>
                      <img v-if="artist.image_url" :src="artist.image_url" alt="" class="w-full h-full object-cover" loading="lazy" />
                      <span v-else class="material-symbols-outlined text-[18px] text-ink-3" aria-hidden="true">person</span>
                    </div>
                    <div class="min-w-0 flex-1 text-left">
                      <p class="text-sm font-medium text-ink truncate">{{ artist.name }}</p>
                      <p class="text-xs text-ink-2 truncate">{{ playsLabel(artist.play_count) }} · {{ artist.track_count }} {{ artist.track_count === 1 ? 'track' : 'tracks' }} played</p>
                    </div>
                  </button>
                </template>
                <ErrorMessage
                  v-else-if="listeningError"
                  variant="inline"
                  :title="listeningError"
                  retry-label="Retry"
                  @retry="loadListening"
                />
                <div v-else class="tp-empty">
                  <span class="material-symbols-outlined text-[28px] text-ink-3" aria-hidden="true">person</span>
                  <p class="text-sm font-medium text-ink">No artists played yet</p>
                  <p class="text-xs text-ink-2">Artists rank here once their downloaded tracks are played.</p>
                </div>
              </ScrollRegion>
            </section>

            <!-- Storage by format -->
            <section aria-label="Storage by format" class="tp-panel flex flex-col gap-3" data-testid="vault-storage">
              <div class="flex items-center justify-between gap-2">
                <h2 class="tp-panel-title">Storage by format</h2>
                <span class="text-xs tabular-nums text-ink-2">{{ vaultTotalLabel }}</span>
              </div>
              <template v-if="storageSegments.length > 0">
                <div class="flex h-2 rounded-full overflow-hidden bg-elevated" aria-hidden="true">
                  <div
                    v-for="segment in storageSegments"
                    :key="segment.format"
                    class="h-full"
                    :class="segment.swatch"
                    :style="{ width: `${segment.percent}%` }"
                  ></div>
                </div>
                <ul class="tp-storage-legend gap-x-4 gap-y-1.5">
                  <li
                    v-for="segment in storageSegments"
                    :key="segment.format"
                    class="flex items-center justify-between gap-2 text-xs"
                    data-testid="storage-format"
                  >
                    <span class="flex items-center gap-2 min-w-0">
                      <span class="w-2 h-2 rounded-full shrink-0" :class="segment.swatch" aria-hidden="true"></span>
                      <span class="text-ink truncate">{{ segment.format }}</span>
                    </span>
                    <span class="tabular-nums text-ink-2">{{ segment.sizeLabel }} · {{ segment.percent }}%</span>
                  </li>
                </ul>
              </template>
              <p v-else class="text-xs text-ink-2">No downloaded files yet. Downloads are grouped by format here.</p>
            </section>
            <div class="tp-discovery-grid gap-(--tp-gutter)" data-testid="discovery">
              <section aria-label="Recently added" class="tp-panel flex flex-col gap-3" data-testid="recently-added">
                <div class="flex items-center justify-between gap-2">
                  <h2 class="tp-panel-title">Recently added</h2>
                  <button type="button" class="text-xs text-accent-ink hover:underline" @click="router.push('/library/albums')">Albums</button>
                </div>
                <div v-if="recentAlbums.length > 0" class="grid grid-cols-3 gap-2">
                  <button
                    v-for="album in recentAlbums"
                    :key="album.albumId"
                    type="button"
                    class="tp-tile"
                    data-testid="recent-album"
                    @click="openAlbum(album.albumId, $event)"
                    @contextmenu.prevent="openDashboardAlbumMenu($event, album.albumId)"
                  >
                    <div class="aspect-square rounded-[12px] overflow-hidden bg-elevated" data-shared-cover>
                      <img v-if="album.coverArtUrl" :src="album.coverArtUrl" alt="" class="w-full h-full object-cover" loading="lazy" />
                    </div>
                    <p class="mt-2 text-xs font-medium text-ink truncate">{{ album.title }}</p>
                    <p class="text-xs text-ink-2 truncate">{{ album.artistName || 'Unknown artist' }}</p>
                  </button>
                </div>
                <p v-else class="text-xs text-ink-2">{{ discoveryError ?? 'Albums you add show up here.' }}</p>
              </section>

              <section aria-label="Rediscover" class="tp-panel flex flex-col gap-3" data-testid="rediscover">
                <div class="flex items-center justify-between gap-2">
                  <h2 class="tp-panel-title">Rediscover</h2>
                  <span class="text-xs text-ink-3">Not played in 30 days</span>
                </div>
                <div v-if="listening && listening.rediscover.length > 0" class="grid grid-cols-3 gap-2">
                  <button
                    v-for="track in listening.rediscover.slice(0, 3)"
                    :key="track.track_id"
                    type="button"
                    class="tp-tile"
                    data-testid="rediscover-track"
                    @click="playListeningTrack(track)"
                    @contextmenu.prevent="openDashboardListeningMenu($event, track)"
                  >
                    <div class="aspect-square rounded-[12px] overflow-hidden bg-elevated">
                      <img v-if="track.cover_art_url" :src="track.cover_art_url" alt="" class="w-full h-full object-cover" loading="lazy" />
                    </div>
                    <p class="mt-2 text-xs font-medium text-ink truncate">{{ track.title }}</p>
                    <p class="text-xs text-ink-2 truncate">{{ track.artist_name || 'Unknown artist' }}</p>
                  </button>
                </div>
                <p v-else class="text-xs text-ink-2">Tracks you played a lot and have not heard in a month come back here.</p>
              </section>

              <section aria-label="Recently played" class="tp-panel flex flex-col gap-3" data-testid="recently-played">
                <div class="flex items-center justify-between gap-2">
                  <h2 class="tp-panel-title">Recently played</h2>
                  <span class="text-xs text-ink-3">Downloaded tracks</span>
                </div>
                <div v-if="listening && listening.recently_played.length > 0" class="grid grid-cols-3 gap-2">
                  <button
                    v-for="track in listening.recently_played.slice(0, 3)"
                    :key="track.track_id"
                    type="button"
                    class="tp-tile"
                    data-testid="recent-track"
                    @click="playListeningTrack(track)"
                    @contextmenu.prevent="openDashboardListeningMenu($event, track)"
                  >
                    <div class="aspect-square rounded-[12px] overflow-hidden bg-elevated">
                      <img v-if="track.cover_art_url" :src="track.cover_art_url" alt="" class="w-full h-full object-cover" loading="lazy" />
                    </div>
                    <p class="mt-2 text-xs font-medium text-ink truncate">{{ track.title }}</p>
                    <p class="text-xs text-ink-2 truncate">{{ track.artist_name || 'Unknown artist' }}</p>
                    <p v-if="track.last_played" class="text-xs text-ink-3 truncate" data-testid="recent-track-time">{{ formatRelativeTime(parseSqliteUtc(track.last_played), Date.now(), { style: 'compact' }) }}</p>
                  </button>
                </div>
                <p v-else class="text-xs text-ink-2">Downloaded tracks you play show up here.</p>
              </section>
            </div>

          </div>

          <!-- Right column: Providers, then the random picks. Each column stacks
               on its own, so a card that grows or shrinks only moves the cards
               under it in its column and never leaves a gap beside the other. -->
          <div class="tp-workspace-aside min-w-0 flex flex-col gap-(--tp-gutter)">
          <aside class="min-w-0" aria-label="Providers">
            <section class="tp-panel flex flex-col gap-2" data-testid="providers-panel">
              <div class="flex items-center justify-between gap-2 pb-2 border-b border-line">
                <div class="flex items-baseline gap-2 min-w-0">
                  <h2 class="tp-panel-title">Providers</h2>
                  <span class="text-xs text-ink-3 tabular-nums">{{ accounts.length }} {{ accounts.length === 1 ? 'account' : 'accounts' }}</span>
                </div>
                <button type="button" class="text-xs text-accent-ink hover:underline" @click="goToAccounts">Manage</button>
              </div>
              <ErrorMessage
                v-if="providersError"
                variant="inline"
                :title="providersError"
                retry-label="Retry"
                @retry="loadProviders"
              />
              <ul v-else-if="providerGroups.length > 0" class="flex flex-col divide-y divide-line">
                <li v-for="group in providerGroups" :key="group.key" data-testid="provider-group">
                  <button
                    type="button"
                    class="w-full min-h-10 flex items-center justify-between gap-2 py-2 text-left"
                    :aria-expanded="expandedProviders.has(group.key)"
                    :aria-controls="`provider-panel-${group.key}`"
                    @click="toggleProvider(group.key)"
                  >
                    <span class="flex items-center gap-2 min-w-0">
                      <span class="text-sm font-medium text-ink truncate" data-testid="provider-name">{{ group.name }}</span>
                      <StatusIndicator
                        :tone="providerStatusTone(group.status)"
                        :label="group.statusLabel"
                        :icon="group.statusIcon"
                        size="xs"
                        class="shrink-0"
                        data-testid="provider-status"
                      />
                      <span class="text-xs text-ink-3 shrink-0">{{ group.accounts.length }} {{ group.accounts.length === 1 ? 'account' : 'accounts' }}</span>
                    </span>
                    <span class="flex items-center gap-1 shrink-0">
                      <span class="text-xs tabular-nums text-ink-2" data-testid="provider-count">{{ group.trackCount === null ? '—' : group.trackCount.toLocaleString() }}</span>
                      <span
                        class="material-symbols-outlined text-[16px] text-ink-3 transition-transform"
                        :class="{ 'rotate-180': expandedProviders.has(group.key) }"
                        aria-hidden="true"
                      >expand_more</span>
                    </span>
                  </button>
                  <div
                    :id="`provider-panel-${group.key}`"
                    class="tp-collapse"
                    :data-open="expandedProviders.has(group.key)"
                    :aria-hidden="!expandedProviders.has(group.key)"
                    :inert="!expandedProviders.has(group.key)"
                  >
                  <div class="tp-collapse__inner pb-2 pl-4">
                    <ul v-if="group.accounts.length > 0" class="flex flex-col gap-1">
                      <li
                        v-for="account in group.accounts"
                        :key="account.id"
                        class="flex items-center justify-between gap-2 text-xs"
                        data-testid="provider-account"
                      >
                        <span class="flex items-center gap-2 min-w-0">
                          <StatusIndicator
                            :tone="providerStatusTone(account.status)"
                            :label="account.statusLabel"
                            :icon="account.statusIcon"
                            size="xs"
                            class="shrink-0"
                            data-testid="provider-account-status"
                          />
                          <span class="text-ink truncate">{{ account.label }}</span>
                          <span
                            v-if="account.note"
                            class="shrink-0"
                            :class="account.status === 'error' ? 'text-error' : account.status === 'warn' ? 'text-warn' : 'text-ink-3'"
                          >· {{ account.note }}</span>
                        </span>
                        <span class="tabular-nums text-ink-2">{{ account.trackCount === null ? '—' : account.trackCount.toLocaleString() }}</span>
                      </li>
                    </ul>
                    <div v-else class="flex items-center justify-between gap-2 text-xs">
                      <span class="text-ink-3">No accounts linked</span>
                      <button type="button" class="text-accent-ink hover:underline font-medium" @click="goToAccounts">Connect</button>
                    </div>
                  </div>
                  </div>
                </li>
              </ul>
              <div v-else class="tp-empty">
                <span class="material-symbols-outlined text-[28px] text-ink-3" aria-hidden="true">manage_accounts</span>
                <p class="text-sm font-medium text-ink">No providers connected</p>
                <p class="text-xs text-ink-2">Connect a streaming account to import your library.</p>
                <button type="button" class="tp-btn-secondary mt-1" @click="goToAccounts">Go to Accounts</button>
              </div>
            </section>
          </aside>
            <div class="tp-random-grid gap-(--tp-gutter)" data-testid="discovery-random">
              <section aria-label="Random artists" class="tp-panel flex flex-col gap-3" data-testid="random-artists">
                <div class="flex items-center justify-between gap-2">
                  <h2 class="tp-panel-title">Random artists</h2>
                  <button
                    type="button"
                    class="tp-icon-btn"
                    aria-label="Shuffle artists"
                    title="Shuffle artists"
                    :disabled="artistTotal <= randomArtists.length"
                    @click="shuffleArtists"
                  >
                    <span class="material-symbols-outlined text-[16px]">shuffle</span>
                  </button>
                </div>
                <div v-if="randomArtists.length > 0" class="tp-tile-quad gap-2">
                  <button
                    v-for="artist in randomArtists"
                    :key="artist.artistId"
                    type="button"
                    class="tp-tile"
                    data-testid="random-artist"
                    @click="openArtist(artist.artistId, $event)"
                    @contextmenu.prevent="openDashboardArtistMenu($event, artist.artistId, artist.name)"
                  >
                    <div class="aspect-square rounded-full overflow-hidden bg-elevated flex items-center justify-center" data-shared-cover>
                      <img v-if="artist.imageUrl" :src="artist.imageUrl" alt="" class="w-full h-full object-cover" loading="lazy" />
                      <span v-else class="material-symbols-outlined text-[28px] text-ink-3" aria-hidden="true">person</span>
                    </div>
                    <p class="mt-2 text-xs font-medium text-ink truncate text-center">{{ artist.name }}</p>
                    <p class="text-xs text-ink-2 truncate text-center">{{ artist.albumCount }} {{ artist.albumCount === 1 ? 'album' : 'albums' }}</p>
                  </button>
                </div>
                <p v-else class="text-xs text-ink-2">{{ discoveryError ?? 'Artists in your library show up here.' }}</p>
              </section>

              <section aria-label="Random albums" class="tp-panel flex flex-col gap-3" data-testid="random-albums">
                <div class="flex items-center justify-between gap-2">
                  <h2 class="tp-panel-title">Random albums</h2>
                  <button
                    type="button"
                    class="tp-icon-btn"
                    aria-label="Shuffle albums"
                    title="Shuffle albums"
                    :disabled="albumTotal <= randomAlbums.length"
                    @click="shuffleAlbums"
                  >
                    <span class="material-symbols-outlined text-[16px]">shuffle</span>
                  </button>
                </div>
                <div v-if="randomAlbums.length > 0" class="tp-tile-quad gap-2">
                  <button
                    v-for="album in randomAlbums"
                    :key="album.albumId"
                    type="button"
                    class="tp-tile"
                    data-testid="random-album"
                    @click="openAlbum(album.albumId, $event)"
                    @contextmenu.prevent="openDashboardAlbumMenu($event, album.albumId)"
                  >
                    <div class="aspect-square rounded-[12px] overflow-hidden bg-elevated" data-shared-cover>
                      <img v-if="album.coverArtUrl" :src="album.coverArtUrl" alt="" class="w-full h-full object-cover" loading="lazy" />
                    </div>
                    <p class="mt-2 text-xs font-medium text-ink truncate">{{ album.title }}</p>
                    <p class="text-xs text-ink-2 truncate">{{ album.artistName || 'Unknown artist' }}</p>
                  </button>
                </div>
                <p v-else class="text-xs text-ink-2">{{ discoveryError ?? 'Albums in your library show up here.' }}</p>
              </section>
            </div>
          </div>
        </div>

      </template>
    </div>
    </div>
    </ScrollRegion>
    <ContextMenu
      :open="!!dashboardMenu"
      :x="dashboardMenu?.x ?? 0"
      :y="dashboardMenu?.y ?? 0"
      :items="dashboardMenuItems"
      testid-prefix="dashboard-context"
      @close="dashboardMenu = null"
    />
  </div>
</template>

<script setup lang="ts">
import { formatActionError } from '@/composables/useActionError'
import { listPlaylistConflictReviews } from '@/api/playlists'
import { formatBytes } from '@/utils/downloadRow'
import { formatRelativeTime, parseSqliteUtc } from '@/utils/statusTelemetry'
import ContinueListeningProgress from '@/components/ContinueListeningProgress.vue'
import PageHeader from '@/components/ui/PageHeader.vue'
import ScrollRegion from '@/components/ui/ScrollRegion.vue'
import { ICONS, type IconName } from '@/design/icons'
import { SERVICE_CONNECTION_DESCRIPTORS, serviceConnectionState } from '@/utils/serviceConnection'
// FE-PERF-01: nombre explícito — el `include` de <KeepAlive> (App.vue /
// keepAliveViews.ts) filtra por `name`, y debe coincidir exactamente.
defineOptions({ name: 'DashboardView' })
import { ref, computed, onMounted, onUnmounted, onActivated, onDeactivated, watch, nextTick, type ComponentPublicInstance } from 'vue'
import { useRouter } from 'vue-router'
import { useToast } from '@/composables/useToast'
import { playFailureToast } from '@/utils/playFailure'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
// R13: unified confirm (previously the native plugin-dialog, outside the window).
import { confirm } from '@/composables/useToast'
import { libraryApi, getTrackMetadata } from '@/api/library'
import { queueApi } from '@/api/queue'
import { isTerminalDownloadEvent } from '@/composables/useLibraryCacheInvalidation'
import { accountsApi } from '@/api/accounts'
import { dashboardApi, type ListeningOverview, type ListeningTrack } from '@/api/dashboard'
import { getPendingTrackIdentityReviews } from '@/api/trackIdentityReviews'
import { listMetadataReviews } from '@/api/metadataReviews'
import { getStorageStats, type StorageStats } from '@/api/storage'
import { getDownloadSettings } from '@/api/settings'
import { getTrackMergeProposals, applyTrackMergeProposals } from '@/api/trackDuplicates'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import StatusIndicator, { type StatusTone } from '@/components/ui/StatusIndicator.vue'
import ContextMenu from '@/components/ui/ContextMenu.vue'
import { albumMenu, artistMenu, trackMenu, type MenuItem } from '@/actions/contextMenu'
import { useEntityActions } from '@/composables/useEntityActions'
import { invalidateDuplicatesSnapshot } from '@/composables/libraryTabCaches'
import { formatServiceName } from '@/utils/serviceMetadata'
import { usePlayer, projectMetadata, type PlayerTrack } from '@/composables/usePlayer'
import { rememberCoverOrigin, sharedCoverName } from '@/design/motion'
import type {
  LibraryStats, QueueStats, ServiceStatus, MetadataStats, LibrarySnapshot,
  Account, Service, LibraryQueryCounts, LibraryAlbumRow, LibraryArtistRow, LibraryQuery,
  LibraryAlbumQuery, LibraryArtistQuery,
} from '@/api/types'

const router = useRouter()
const entityActions = useEntityActions()

const dashboardMenu = ref<
  | { kind: 'track'; x: number; y: number; track: PlayerTrack }
  | { kind: 'album'; x: number; y: number; albumId: number }
  | { kind: 'artist'; x: number; y: number; artistId: number; name: string }
  | null
>(null)

function openDashboardTrackMenu(event: MouseEvent, track: PlayerTrack) {
  dashboardMenu.value = { kind: 'track', x: event.clientX, y: event.clientY, track }
}
function openDashboardListeningMenu(event: MouseEvent, track: ListeningTrack) {
  dashboardMenu.value = {
    kind: 'track',
    x: event.clientX,
    y: event.clientY,
    track: {
      id: track.track_id,
      title: track.title,
      artist: track.artist_name ?? 'Unknown Artist',
      album: track.album_title,
      coverUrl: track.cover_art_url,
    },
  }
}
function openDashboardAlbumMenu(event: MouseEvent, albumId: number) {
  dashboardMenu.value = { kind: 'album', x: event.clientX, y: event.clientY, albumId }
}
function openDashboardArtistMenu(event: MouseEvent, artistId: number, name: string) {
  dashboardMenu.value = { kind: 'artist', x: event.clientX, y: event.clientY, artistId, name }
}

const dashboardMenuItems = computed<MenuItem[]>(() => {
  const menu = dashboardMenu.value
  if (!menu) return []
  if (menu.kind === 'album') return albumMenu(entityActions.albumHandlers({ id: menu.albumId }))
  if (menu.kind === 'artist') return artistMenu(entityActions.artistHandlers({ id: menu.artistId, name: menu.name }))
  const t = menu.track
  return trackMenu(t, {
    ...entityActions.trackHandlers(t),
    playNow: () => playWithFeedback(t),
  })
})

// La portada de la tarjeta viaja hasta la cabecera del detalle.
function openAlbum(albumId: number, event: Event) {
  rememberCoverOrigin(sharedCoverName.album(albumId), event)
  void router.push(`/album/${albumId}`)
}

function openArtist(artistId: number, event: Event) {
  rememberCoverOrigin(sharedCoverName.artist(artistId), event)
  void router.push(`/artist/${artistId}`)
}
const toast = useToast()
const player = usePlayer()
const isPlaying = player.isPlaying

// State
const isRefreshing = ref(false)
const lastUpdated = ref('loading...')
const loading = ref(true)
const error = ref<string | null>(null)
const isAutoResolving = ref(false)

/** Días de historial de snapshots para el delta de pistas. */
const SNAPSHOT_DAYS = 30

// Datos base: cada fuente primaria se aisla con su propio estado de error;
// la pagina entera solo muestra error si fallan las cuatro en la carga inicial.
const libraryStats = ref<LibraryStats | null>(null)
const metadataStats = ref<MetadataStats | null>(null)
const snapshots = ref<LibrarySnapshot[]>([])
const queueStats = ref<QueueStats | null>(null)
const serviceStatuses = ref<ServiceStatus[]>([])
const storageData = ref<StorageStats | null>(null)
const duplicateStats = ref<number | null>(null)

const snapshotError = ref<string | null>(null)
const queueError = ref<string | null>(null)
const serviceStatusError = ref<string | null>(null)
const storageError = ref<string | null>(null)

const liveErrorAnnouncement = computed(() => {
  if (error.value) return `Failed to load dashboard. ${error.value}`
  const partial = [snapshotError.value, queueError.value, serviceStatusError.value, storageError.value]
    .filter((msg): msg is string => Boolean(msg))
  if (partial.length > 0) return `Some dashboard metrics failed to load. ${partial[0]}`
  return ''
})

const retryingSnapshot = ref(false)
const retryingQueue = ref(false)
const retryingServiceStatus = ref(false)
const retryingStorage = ref(false)

// Paneles: cada uno muestra su propio vacío o error.
const identityReviewCount = ref(0)
const metadataReviewCount = ref(0)
const conflictReviewCount = ref(0)
const listening = ref<ListeningOverview | null>(null)
const listeningError = ref<string | null>(null)
const accounts = ref<Account[]>([])
const accountsLoaded = ref(false)
const services = ref<Service[]>([])
const libraryCounts = ref<LibraryQueryCounts | null>(null)
const providersError = ref<string | null>(null)
const recentAlbums = ref<LibraryAlbumRow[]>([])
const randomAlbums = ref<LibraryAlbumRow[]>([])
const randomArtists = ref<LibraryArtistRow[]>([])
const albumTotal = ref(0)
const artistTotal = ref(0)
const discoveryError = ref<string | null>(null)

function messageOf(e: unknown): string {
  return formatActionError(e)
}

const STORAGE_BYTE_OPTIONS = {
  empty: '0 Bytes',
  byteLabel: 'Bytes',
  minUnit: 'B',
  maxUnit: 'YB',
  decimals: 2,
  trimTrailingZeros: true,
} as const

function playsLabel(count: number): string {
  return `${count.toLocaleString()} ${count === 1 ? 'play' : 'plays'}`
}

// ---------------------------------------------------------------------------
// KPIs
// ---------------------------------------------------------------------------

const stats = computed(() => {
  const lib = libraryStats.value
  // C-13/L-05 (#896): pistas, álbumes, artistas y descargadas con la MISMA
  // definición que Library (pertenencia viva, fichero presente). El snapshot
  // contaba tablas crudas; queda solo de respaldo hasta que llegan las cifras.
  const live = libraryCounts.value
  const totalTracks = live?.total ?? lib?.total_tracks ?? 0
  const downloadedTracks = live?.downloaded ?? lib?.total_downloads ?? 0
  const downloadedPercent = totalTracks > 0
    ? Math.round((downloadedTracks / totalTracks) * 100)
    : 0
  return {
    totalTracks,
    totalAlbums: live?.albums ?? lib?.total_albums ?? 0,
    totalArtists: live?.artists ?? lib?.total_artists ?? 0,
    totalPlaylists: lib?.playlists ?? 0,
    downloadedTracks,
    streamingTracks: Math.max(0, totalTracks - downloadedTracks),
    downloadedPercent,
    storageUsed: storageData.value ? formatBytes(storageData.value.used_bytes, STORAGE_BYTE_OPTIONS) : '-- GB',
  }
})

/** Pistas ganadas desde el snapshot más antiguo del periodo, o null sin historial. */
const trackDelta = computed<number | null>(() => {
  const withTracks = snapshots.value.filter(s => s.total_tracks > 0)
  if (withTracks.length === 0 || !libraryStats.value) return null
  const oldest = [...withTracks].sort((a, b) => a.snapshot_date.localeCompare(b.snapshot_date))[0]
  return libraryStats.value.total_tracks - oldest.total_tracks
})

const SETUP_CHECKLIST_DISMISSED_KEY = 'syncify.setupChecklistDismissed.v1'

function readChecklistDismissed(): boolean {
  try {
    return window.localStorage.getItem(SETUP_CHECKLIST_DISMISSED_KEY) === 'true'
  } catch {
    return false
  }
}

const setupChecklistDismissed = ref(readChecklistDismissed())
const downloadPathConfigured = ref(false)

function dismissSetupChecklist() {
  setupChecklistDismissed.value = true
  try {
    window.localStorage.setItem(SETUP_CHECKLIST_DISMISSED_KEY, 'true')
  } catch {
    /* private mode: keep dismissal in memory */
  }
}

const setupSteps = computed(() => [
  {
    id: 'service',
    title: 'Connect a service',
    hint: 'Bring in your favorites and playlists.',
    to: '/accounts?section=services',
    done: accounts.value.length > 0,
  },
  {
    id: 'folder',
    title: 'Add a music folder',
    hint: 'Scan files you already have, under Accounts → Local Library.',
    to: '/accounts?section=local',
    done: stats.value.totalTracks > 0,
  },
  {
    id: 'location',
    title: 'Choose a download location',
    hint: 'Decide where new downloads are saved.',
    to: '/settings?tab=general',
    done: downloadPathConfigured.value,
  },
])

const setupCompletedCount = computed(() => setupSteps.value.filter(step => step.done).length)

// Solo con lecturas buenas: un fallo al leer las cuentas no es «no hay cuentas».
const showSetupChecklist = computed(() =>
  !setupChecklistDismissed.value
  && accountsLoaded.value
  && setupCompletedCount.value < setupSteps.value.length)

const identifiedCount = computed(() => metadataStats.value?.with_musicbrainz_id ?? 0)
const identifiedPercent = computed(() => {
  const total = metadataStats.value?.total_tracks ?? 0
  return total > 0 ? Math.round((identifiedCount.value / total) * 100) : 0
})

const pendingReviews = computed(() => {
  const duplicates = duplicateStats.value ?? 0
  const identity = identityReviewCount.value
  const metadata = metadataReviewCount.value
  const conflicts = conflictReviewCount.value
  return { duplicates, identity, metadata, conflicts, total: duplicates + identity + metadata + conflicts }
})

// `get_storage_stats` returns total_bytes = 0 when it cannot locate the disk
// holding the library (see storage.rs:36-59). Painting that 0 as free space
// claimed a full disk that was never measured.
const freeSpaceLabel = computed(() => {
  const storage = storageData.value
  if (!storage || storage.total_bytes <= 0) return 'Free space unavailable'
  return `${formatBytes(storage.available_bytes, STORAGE_BYTE_OPTIONS)} free on disk`
})

const diskUsedPercent = computed<number | null>(() => {
  const storage = storageData.value
  if (!storage || storage.total_bytes <= 0) return null
  return Math.min(100, Math.round((storage.used_bytes / storage.total_bytes) * 1000) / 10)
})

const providerHealth = computed(() => {
  const list = serviceStatuses.value
  let connected = 0
  let reconnect = 0
  let blocked = 0
  let checking = 0
  for (const s of list) {
    const state = serviceConnectionState(s)
    if (state === 'connected') connected += 1
    else if (state === 'reconnect') reconnect += 1
    else if (state === 'blocked') blocked += 1
    else if (state === 'checking') checking += 1
  }
  const parts: string[] = []
  if (blocked > 0) parts.push(`${blocked} blocked`)
  if (reconnect > 0) parts.push(`${reconnect} need sign-in`)
  if (checking > 0) parts.push(`${checking} checking`)
  return {
    total: list.length,
    connected,
    reconnect,
    blocked,
    checking,
    invalid: reconnect + blocked + checking,
    summary: parts.join(' · '),
    tone: (blocked > 0 ? 'error' : (reconnect > 0 || checking > 0) ? 'warn' : 'ok') as 'ok' | 'warn' | 'error',
  }
})

const lastSyncLabel = computed(() => {
  const times = serviceStatuses.value
    .map(s => s.last_synced)
    .filter((t): t is string => typeof t === 'string' && t !== '')
    .map(t => parseSqliteUtc(t)?.getTime() ?? NaN)
    .filter(t => Number.isFinite(t))
  if (times.length === 0) return 'Never synced'
  return `Last sync ${formatRelativeTime(new Date(Math.max(...times)), Date.now(), { style: 'compact' })}`
})

const queueActive = computed(() => (queueStats.value?.queued ?? 0) + (queueStats.value?.downloading ?? 0))
const queueDonePercent = computed(() => {
  const q = queueStats.value
  if (!q || q.total <= 0) return 0
  return Math.round((q.completed / q.total) * 100)
})

// ---------------------------------------------------------------------------
// Almacenamiento por formato
// ---------------------------------------------------------------------------

const SEGMENT_SWATCHES = ['bg-accent', 'bg-accent/60', 'bg-accent/35', 'bg-ink-3', 'bg-ink-3/60', 'bg-ink-3/35']

const storageSegments = computed(() => {
  const breakdown = (storageData.value?.breakdown ?? []).filter(b => b.size_bytes > 0)
  const total = breakdown.reduce((sum, b) => sum + b.size_bytes, 0)
  if (total <= 0) return []
  return [...breakdown]
    .sort((a, b) => b.size_bytes - a.size_bytes)
    .map((b, i) => ({
      format: b.format || 'Other',
      sizeLabel: formatBytes(b.size_bytes, STORAGE_BYTE_OPTIONS),
      percent: Math.round((b.size_bytes / total) * 1000) / 10,
      swatch: SEGMENT_SWATCHES[Math.min(i, SEGMENT_SWATCHES.length - 1)],
    }))
})

const vaultTotalLabel = computed(() => {
  const storage = storageData.value
  if (!storage) return ''
  if (storage.total_bytes > 0) return `${formatBytes(storage.used_bytes, STORAGE_BYTE_OPTIONS)} / ${formatBytes(storage.total_bytes, STORAGE_BYTE_OPTIONS)}`
  return formatBytes(storage.used_bytes, STORAGE_BYTE_OPTIONS)
})

// ---------------------------------------------------------------------------
// Proveedores
// ---------------------------------------------------------------------------

/** Servicios de streaming que el panel lista aunque no tengan cuentas. */
const STREAMING_SERVICES = new Set(['spotify', 'qobuz', 'tidal', 'deezer', 'soundcloud', 'apple music'])

type ProviderStatus = 'ok' | 'warn' | 'error' | 'off'

function providerStatusTone(status: ProviderStatus): StatusTone {
  if (status === 'ok') return 'ok'
  if (status === 'error') return 'error'
  if (status === 'warn') return 'warn'
  return 'neutral'
}

interface ProviderAccountRow {
  id: number
  label: string
  note: string | null
  status: ProviderStatus
  statusLabel: string
  statusIcon?: IconName
  trackCount: number | null
}

interface ProviderGroup {
  key: string
  name: string
  accounts: ProviderAccountRow[]
  trackCount: number | null
  status: ProviderStatus
  statusLabel: string
  statusIcon?: IconName
}

const expandedProviders = ref(new Set<string>())

function toggleProvider(key: string) {
  const next = new Set(expandedProviders.value)
  if (next.has(key)) next.delete(key)
  else next.add(key)
  expandedProviders.value = next
}

function accountRow(account: Account, counts: LibraryQueryCounts | null): ProviderAccountRow {
  const disabled = account.state === 'disabled' || !account.is_active
  const connState = serviceConnectionState({
    connected: !disabled,
    credentials_invalid: account.credentials_invalid,
    invalid_reason: account.invalid_reason,
  })
  const count = counts?.byAccount.find(a => a.accountId === account.id)
  const base = {
    id: account.id,
    label: account.display_name || account.email || `Account ${account.id}`,
    trackCount: counts ? (count?.count ?? 0) : null,
  }
  if (connState === 'blocked') {
    const d = SERVICE_CONNECTION_DESCRIPTORS.blocked
    return { ...base, note: d.pillLabel, status: 'error', statusLabel: d.label, statusIcon: d.icon }
  }
  if (connState === 'checking') {
    const d = SERVICE_CONNECTION_DESCRIPTORS.checking
    return { ...base, note: d.pillLabel, status: 'warn', statusLabel: d.label, statusIcon: d.icon }
  }
  if (connState === 'reconnect') {
    return { ...base, note: 'Needs sign-in', status: 'warn', statusLabel: 'Needs attention' }
  }
  if (disabled) {
    return { ...base, note: 'Disabled', status: 'off', statusLabel: 'Not connected' }
  }
  return { ...base, note: null, status: 'ok', statusLabel: 'Connected' }
}

const providerGroups = computed<ProviderGroup[]>(() => {
  const counts = libraryCounts.value
  const byKey = new Map<string, Omit<ProviderGroup, 'status' | 'statusLabel' | 'statusIcon'>>()
  const nameKey = (serviceName: string) => formatServiceName((serviceName || '').trim()).toLowerCase()
  const ensure = (serviceName: string) => {
    const key = nameKey(serviceName)
    let group = byKey.get(key)
    if (!group) {
      const serviceCount = counts?.byService.find(s => nameKey(s.serviceName) === key)
      group = {
        key: key.replace(/[^a-z0-9]+/g, '-'),
        name: formatServiceName(serviceName),
        accounts: [],
        trackCount: counts ? (serviceCount?.count ?? 0) : null,
      }
      byKey.set(key, group)
    }
    return group
  }

  for (const account of accounts.value) {
    if (account.state === 'archived') continue
    ensure(account.service_name).accounts.push(accountRow(account, counts))
  }
  for (const service of services.value) {
    if (STREAMING_SERVICES.has(nameKey(service.name))) ensure(service.name)
  }

  return [...byKey.values()]
    .map((group): ProviderGroup => {
      if (group.accounts.some(a => a.status === 'error')) {
        const d = SERVICE_CONNECTION_DESCRIPTORS.blocked
        return { ...group, status: 'error', statusLabel: d.label, statusIcon: d.icon }
      }
      const warnAccounts = group.accounts.filter(a => a.status === 'warn')
      if (warnAccounts.length > 0) {
        const allChecking = warnAccounts.every(a => a.statusLabel === SERVICE_CONNECTION_DESCRIPTORS.checking.label)
        if (allChecking) {
          const d = SERVICE_CONNECTION_DESCRIPTORS.checking
          return { ...group, status: 'warn', statusLabel: d.label, statusIcon: d.icon }
        }
        return { ...group, status: 'warn', statusLabel: 'Needs attention' }
      }
      if (group.accounts.some(a => a.status === 'ok')) {
        return { ...group, status: 'ok', statusLabel: 'Connected' }
      }
      return { ...group, status: 'off', statusLabel: 'Not connected' }
    })
    .sort((a, b) => Number(b.accounts.length > 0) - Number(a.accounts.length > 0)
      || (b.trackCount ?? 0) - (a.trackCount ?? 0)
      || a.name.localeCompare(b.name))
})

// Abre el primer proveedor con cuentas la primera vez que hay datos.
watch(providerGroups, (groups) => {
  if (expandedProviders.value.size === 0 && groups.length > 0 && groups[0].accounts.length > 0) {
    expandedProviders.value = new Set([groups[0].key])
  }
})

// ---------------------------------------------------------------------------
// Pestañas de escucha
// ---------------------------------------------------------------------------

type ListeningTab = 'continue' | 'tracks' | 'artists'
const listeningTabs: { id: ListeningTab, label: string }[] = [
  { id: 'continue', label: 'Continue listening' },
  { id: 'tracks', label: 'Most played tracks' },
  { id: 'artists', label: 'Most played artists' },
]
const activeTab = ref<ListeningTab>('continue')
const tabRefs = new Map<ListeningTab, HTMLElement>()
const continuePanel = ref<HTMLElement | null>(null)
const tracksPanel = ref<HTMLElement | null>(null)
const artistsPanel = ref<HTMLElement | null>(null)

function setCarouselPanelRef(tab: ListeningTab, inst: unknown) {
  const el = inst instanceof HTMLElement
    ? inst
    : (inst as { el?: HTMLElement | null } | null)?.el ?? null
  if (tab === 'continue') continuePanel.value = el
  else if (tab === 'tracks') tracksPanel.value = el
  else artistsPanel.value = el
}

function setTabRef(id: ListeningTab, el: Element | ComponentPublicInstance | null) {
  if (el instanceof HTMLElement) tabRefs.set(id, el)
  else tabRefs.delete(id)
}

function onTabKeydown(event: KeyboardEvent) {
  const ids = listeningTabs.map(t => t.id)
  const index = ids.indexOf(activeTab.value)
  let next: number
  if (event.key === 'ArrowRight') next = (index + 1) % ids.length
  else if (event.key === 'ArrowLeft') next = (index - 1 + ids.length) % ids.length
  else if (event.key === 'Home') next = 0
  else if (event.key === 'End') next = ids.length - 1
  else return
  event.preventDefault()
  activeTab.value = ids[next]
  tabRefs.get(ids[next])?.focus()
}

function activeCarousel(): HTMLElement | null {
  return activeTab.value === 'continue'
    ? continuePanel.value
    : activeTab.value === 'tracks' ? tracksPanel.value : artistsPanel.value
}

// L-18: a chevron with nothing left on its side is disabled.
const atStart = ref(true)
const atEnd = ref(true)

function updateChevrons() {
  const panel = activeCarousel()
  atStart.value = !panel || panel.scrollLeft <= 1
  atEnd.value = !panel || panel.scrollLeft + panel.clientWidth >= panel.scrollWidth - 1
}

let carouselResizeObserver: ResizeObserver | null = null

function syncCarouselResizeObserver() {
  carouselResizeObserver?.disconnect()
  carouselResizeObserver = null
  if (typeof ResizeObserver === 'undefined') return
  const panels = [continuePanel.value, tracksPanel.value, artistsPanel.value].filter(
    (el): el is HTMLElement => el !== null
  )
  if (panels.length === 0) return
  carouselResizeObserver = new ResizeObserver(() => {
    updateChevrons()
  })
  for (const panel of panels) {
    carouselResizeObserver.observe(panel)
  }
}

function scrollActivePanel(direction: 1 | -1) {
  const panel = activeCarousel()
  if (!panel || typeof panel.scrollBy !== 'function') return
  panel.scrollBy({ left: direction * Math.max(panel.clientWidth * 0.8, 200), behavior: 'smooth' })
}

/** Pistas del historial ya resueltas (las restauradas llegan sin metadatos). */
const resolvedHistory = ref(new Map<number, PlayerTrack>())
const CONTINUE_LIMIT = 8

interface ContinueItem {
  key: string
  track: PlayerTrack
  isCurrent: boolean
  detail: string
}

const playbackClockSource = {
  positionSec: player.positionSec ?? ref(0),
  durationSec: player.durationSec ?? ref(0),
}

const continueItems = computed<ContinueItem[]>(() => {
  const items: ContinueItem[] = []
  const seen = new Set<number>()
  const current = player.current.value
  if (current && current.id > 0) {
    items.push({
      key: `current-${current.id}`,
      track: current,
      isCurrent: true,
      detail: 'Now playing',
    })
    seen.add(current.id)
  }
  const history = player.history.value
  for (let i = history.length - 1; i >= 0 && items.length < CONTINUE_LIMIT; i--) {
    const entry = history[i]
    if (entry.trackId <= 0 || seen.has(entry.trackId)) continue
    const track = entry.track ?? resolvedHistory.value.get(entry.trackId)
    if (!track) continue
    seen.add(entry.trackId)
    items.push({ key: `history-${entry.entryId}`, track, isCurrent: false, detail: 'Played recently' })
  }
  return items
})

async function resolveHistoryTracks() {
  const pending: number[] = []
  const seen = new Set<number>()
  const history = player.history.value
  for (let i = history.length - 1; i >= 0 && seen.size < CONTINUE_LIMIT; i--) {
    const entry = history[i]
    if (entry.trackId <= 0 || seen.has(entry.trackId)) continue
    seen.add(entry.trackId)
    if (!entry.track && !resolvedHistory.value.has(entry.trackId)) pending.push(entry.trackId)
  }
  if (pending.length === 0) return
  const results = await Promise.allSettled(pending.map(id => getTrackMetadata(id)))
  const next = new Map(resolvedHistory.value)
  for (const result of results) {
    if (result.status !== 'fulfilled') continue
    const track = projectMetadata(result.value)
    if (track.id > 0) next.set(track.id, track)
  }
  resolvedHistory.value = next
}

function playContinue(item: ContinueItem) {
  if (item.isCurrent) {
    void player.toggle()
    return
  }
  playWithFeedback(item.track)
}

/** C-44: un fallo al reproducir avisa con la causa, como en Library. */
function playWithFeedback(track: NonNullable<Parameters<typeof player.play>[0]>) {
  void (async () => {
    try {
      await player.play(track)
    } catch (error) {
      const { title, detail } = playFailureToast(track.title, error)
      toast.error(title, detail)
    }
  })()
}

function playListeningTrack(track: ListeningTrack) {
  playWithFeedback({
    id: track.track_id,
    title: track.title,
    artist: track.artist_name ?? 'Unknown Artist',
    album: track.album_title,
    coverUrl: track.cover_art_url,
  })
}

// ---------------------------------------------------------------------------
// Carga
// ---------------------------------------------------------------------------

/** Consulta de biblioteca sin filtros: solo se usa para los recuentos por cuenta. */
function unfilteredLibraryQuery(): LibraryQuery {
  return {
    text: null,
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
    sort: 'dateAdded',
    direction: 'desc',
    offset: 0,
    limit: 1,
  }
}

const DISCOVERY_SIZE = 4

const RANDOM_ALBUM_QUERY: LibraryAlbumQuery = {
  text: null, serviceIds: [], accountIds: [], coverage: [],
  sort: 'title', direction: 'asc', offset: 0, limit: DISCOVERY_SIZE,
}

const RANDOM_ARTIST_QUERY: LibraryArtistQuery = {
  text: null, serviceIds: [], accountIds: [],
  sort: 'name', direction: 'asc', offset: 0, limit: DISCOVERY_SIZE,
}

function randomOffset(total: number, size: number): number {
  return total > size ? Math.floor(Math.random() * (total - size + 1)) : 0
}

async function loadReviews() {
  // C-15: las cuatro fuentes de la bandeja de Reviews, también los conflictos de playlist.
  const [identity, metadata, conflicts] = await Promise.allSettled([
    getPendingTrackIdentityReviews(),
    listMetadataReviews('pending'),
    listPlaylistConflictReviews(),
  ])
  identityReviewCount.value = identity.status === 'fulfilled' ? identity.value.length : 0
  metadataReviewCount.value = metadata.status === 'fulfilled' ? metadata.value.length : 0
  conflictReviewCount.value = conflicts.status === 'fulfilled' ? conflicts.value.length : 0
}

async function loadListening() {
  listeningError.value = null
  try {
    listening.value = await dashboardApi.getListeningOverview(10)
  } catch (e) {
    listening.value = null
    listeningError.value = `Could not load listening stats: ${messageOf(e)}`
  }
}

async function loadProviders() {
  providersError.value = null
  try {
    // El recuento por cuenta es la lectura más lenta (#622): las cuentas se
    // pintan en cuanto llegan y las cifras se rellenan después.
    const counts = libraryApi.queryLibraryCounts({
      ...unfilteredLibraryQuery(),
      includeDuplicates: false,
    }).catch(() => null)
    const [accountList, serviceList] = await Promise.all([
      accountsApi.getAccounts(),
      accountsApi.getServices(),
    ])
    accounts.value = accountList
    accountsLoaded.value = true
    services.value = serviceList
    const fresh = await counts
    if (fresh) libraryCounts.value = fresh
  } catch (e) {
    providersError.value = `Could not load providers: ${messageOf(e)}`
  }
}

// Con el total ya conocido, una sola lectura por barajado.
async function loadRandomAlbums() {
  let total = albumTotal.value
  if (total <= 0) {
    const first = await libraryApi.queryLibraryAlbums(RANDOM_ALBUM_QUERY)
    albumTotal.value = first.total
    total = first.total
    if (total <= DISCOVERY_SIZE) {
      randomAlbums.value = first.albums
      return
    }
  }
  const page = await libraryApi.queryLibraryAlbums({ ...RANDOM_ALBUM_QUERY, offset: randomOffset(total, DISCOVERY_SIZE) })
  albumTotal.value = page.total
  randomAlbums.value = page.albums
}

async function loadRandomArtists() {
  let total = artistTotal.value
  if (total <= 0) {
    const first = await libraryApi.queryLibraryArtists(RANDOM_ARTIST_QUERY)
    artistTotal.value = first.total
    total = first.total
    if (total <= DISCOVERY_SIZE) {
      randomArtists.value = first.artists
      return
    }
  }
  const page = await libraryApi.queryLibraryArtists({ ...RANDOM_ARTIST_QUERY, offset: randomOffset(total, DISCOVERY_SIZE) })
  artistTotal.value = page.total
  randomArtists.value = page.artists
}

async function shuffleAlbums() {
  try {
    await loadRandomAlbums()
  } catch (e) {
    toast.error('Could not shuffle albums', messageOf(e))
  }
}

async function shuffleArtists() {
  try {
    await loadRandomArtists()
  } catch (e) {
    toast.error('Could not shuffle artists', messageOf(e))
  }
}

// L-06: a background refresh keeps the random picks under the cursor until Shuffle.
async function loadDiscovery(keepPicks: boolean) {
  discoveryError.value = null
  const keepAlbums = keepPicks && randomAlbums.value.length >= DISCOVERY_SIZE
  const keepArtists = keepPicks && randomArtists.value.length >= DISCOVERY_SIZE
  if (!keepAlbums) albumTotal.value = 0
  if (!keepArtists) artistTotal.value = 0
  const results = await Promise.allSettled([
    libraryApi.queryLibraryAlbums({ ...RANDOM_ALBUM_QUERY, sort: 'dateAdded', direction: 'desc', limit: 3 })
      .then(r => {
        recentAlbums.value = r.albums
        // Los elegidos se quedan; el total cuenta igual, para Shuffle.
        if (keepAlbums) albumTotal.value = r.total
      }),
    keepAlbums ? Promise.resolve() : loadRandomAlbums(),
    keepArtists
      ? libraryApi.queryLibraryArtists({ ...RANDOM_ARTIST_QUERY, limit: 1 })
        .then(r => { artistTotal.value = r.total })
      : loadRandomArtists(),
  ])
  const failed = results.find((r): r is PromiseRejectedResult => r.status === 'rejected')
  if (failed) discoveryError.value = `Could not load: ${messageOf(failed.reason)}`
}

async function handleAutoResolveDuplicates() {
  if (isAutoResolving.value) return
  isAutoResolving.value = true
  try {
    // L-01/S-62: Auto-resolve ya no usa el motor viejo, que borraba filas sin
    // deshacer y se llevaba playlists, reproducciones y descargas. Ahora aplica
    // solo las fusiones seguras por identidad (#779), por el mismo motor que
    // Duplicates: mueve pertenencias, guarda el registro y se puede deshacer.
    // Los casos dudosos («misma canción» con otro ISRC) quedan para revisar.
    const proposals = (await getTrackMergeProposals()).filter(p => p.rule === 'identity')
    const rows = proposals.reduce((n, p) => n + p.merge.length, 0)
    if (proposals.length === 0) {
      toast.info('Nothing to auto-resolve', 'The remaining duplicates need a review. Open Duplicates to compare them.')
      return
    }
    const confirmed = await confirm(
      `Merge ${rows} duplicate ${rows === 1 ? 'row' : 'rows'} into ${proposals.length} ${proposals.length === 1 ? 'track' : 'tracks'}? `
        + 'Playlists, favorites, plays and downloads move to the track that stays, audio files are not touched, and you can undo each merge in Duplicates. '
        + 'Duplicates that may be different versions are left for review.',
      {
        title: 'Auto-resolve Duplicates',
        variant: 'warning',
        confirmLabel: `Resolve ${rows} ${rows === 1 ? 'duplicate' : 'duplicates'}`,
      }
    )
    if (confirmed !== true) return
    const folded = await applyTrackMergeProposals(proposals.map(p => ({
      keepTrackId: p.keep.id,
      mergeTrackIds: p.merge.map(t => t.id),
    })))
    invalidateDuplicatesSnapshot()
    toast.success(`Merged ${folded} duplicate ${folded === 1 ? 'row' : 'rows'}`, 'You can undo each merge in Duplicates.')
    await fetchData()
  } catch (e) {
    console.error('Failed to auto-resolve duplicates:', e)
    toast.error('Failed to resolve duplicates', formatActionError(e))
  } finally {
    isAutoResolving.value = false
  }
}

// Solo la primera carga enseña el esqueleto. Un refresco (botón, evento de
// biblioteca o de cola) deja las cifras de antes en pantalla y las cambia
// cuando llegan las nuevas; si tarda más de REFRESH_SKELETON_DELAY_MS sin
// datos previos, entonces sí aparece el esqueleto.
const REFRESH_SKELETON_DELAY_MS = 4000
const hasLoadedOnce = ref(false)

async function loadDownloadLocation() {
  try {
    const settings = await getDownloadSettings()
    downloadPathConfigured.value = settings?.download_path_configured === true
  } catch {
    downloadPathConfigured.value = false
  }
}

// Los paneles secundarios cargan en paralelo con las cifras principales y
// cada uno lleva su propio error: ninguno retrasa ni tumba el refresco.
function loadSecondaryPanels(keepPicks: boolean): Promise<unknown> {
  return Promise.allSettled([loadReviews(), loadListening(), loadProviders(), loadDiscovery(keepPicks), resolveHistoryTracks(), loadDownloadLocation()])
}

// L-18: a fast load never flashes the skeleton.
const SKELETON_DELAY_MS = 300
const showSkeleton = ref(false)
let skeletonDelayTimer: ReturnType<typeof setTimeout> | null = null
watch(loading, (value) => {
  if (skeletonDelayTimer) clearTimeout(skeletonDelayTimer)
  skeletonDelayTimer = null
  showSkeleton.value = false
  if (value) skeletonDelayTimer = setTimeout(() => { showSkeleton.value = true }, SKELETON_DELAY_MS)
}, { immediate: true })

async function retrySnapshot() {
  if (retryingSnapshot.value) return
  retryingSnapshot.value = true
  try {
    const snapRead = await dashboardApi.getDashboardSnapshot(SNAPSHOT_DAYS)
    libraryStats.value = snapRead.stats
    metadataStats.value = snapRead.metadata
    snapshots.value = snapRead.snapshots
    snapshotError.value = null
    lastUpdated.value = 'just now'
  } catch (e) {
    console.error('Failed to retry dashboard snapshot:', e)
    snapshotError.value = formatActionError(e, 'Could not load library stats')
  } finally {
    retryingSnapshot.value = false
  }
}

async function retryStorage() {
  if (retryingStorage.value) return
  retryingStorage.value = true
  try {
    storageData.value = await getStorageStats()
    storageError.value = null
    lastUpdated.value = 'just now'
  } catch (e) {
    console.error('Failed to retry storage stats:', e)
    storageError.value = formatActionError(e, 'Could not read disk stats')
  } finally {
    retryingStorage.value = false
  }
}

async function retryServiceStatuses() {
  if (retryingServiceStatus.value) return
  retryingServiceStatus.value = true
  try {
    serviceStatuses.value = await accountsApi.getServiceStatuses()
    serviceStatusError.value = null
    lastUpdated.value = 'just now'
  } catch (e) {
    console.error('Failed to retry service statuses:', e)
    serviceStatusError.value = formatActionError(e, 'Could not load provider status')
  } finally {
    retryingServiceStatus.value = false
  }
}

async function retryQueue() {
  if (retryingQueue.value) return
  retryingQueue.value = true
  try {
    queueStats.value = await queueApi.getQueueStats()
    queueError.value = null
    lastUpdated.value = 'just now'
  } catch (e) {
    console.error('Failed to retry queue stats:', e)
    queueError.value = formatActionError(e, 'Could not load queue stats')
  } finally {
    retryingQueue.value = false
  }
}

async function fetchData({ keepPicks = false }: { keepPicks?: boolean } = {}) {
  const background = hasLoadedOnce.value && !error.value
  let skeletonTimer: ReturnType<typeof setTimeout> | null = null
  if (background) {
    skeletonTimer = setTimeout(() => {
      if (!hasLoadedOnce.value) loading.value = true
    }, REFRESH_SKELETON_DELAY_MS)
  } else {
    loading.value = true
  }
  error.value = null
  const secondary = loadSecondaryPanels(keepPicks)

  try {
    // FE-PERF-04 (#51): los recuentos equivalentes del Dashboard van en UNA
    // lectura unificada (`get_dashboard_snapshot`). Lo que queda fuera son
    // agregados que el snapshot no cubre (cola, servicios, disco, duplicados).
    const [snapRes, queueRes, statusRes, storageRes, dupeRes] = await Promise.allSettled([
      dashboardApi.getDashboardSnapshot(SNAPSHOT_DAYS),
      queueApi.getQueueStats(),
      accountsApi.getServiceStatuses(),
      getStorageStats(),
      dashboardApi.getDuplicateStats(),
    ])

    const primaryResults = [snapRes, queueRes, statusRes, storageRes]
    const allPrimaryFailed = primaryResults.every((r): r is PromiseRejectedResult => r.status === 'rejected')

    if (allPrimaryFailed && !background) {
      const firstReason = primaryResults[0].reason
      console.error('Failed to fetch dashboard data:', firstReason)
      error.value = formatActionError(firstReason, 'Failed to load data')
      lastUpdated.value = 'error'
    } else {
      const rejectedReasons: unknown[] = []

      if (snapRes.status === 'fulfilled') {
        libraryStats.value = snapRes.value.stats
        metadataStats.value = snapRes.value.metadata
        snapshots.value = snapRes.value.snapshots
        snapshotError.value = null
      } else {
        console.error('Failed to fetch dashboard snapshot:', snapRes.reason)
        rejectedReasons.push(snapRes.reason)
        if (!background || snapshotError.value !== null) {
          snapshotError.value = formatActionError(snapRes.reason, 'Could not load library stats')
        }
      }

      if (queueRes.status === 'fulfilled') {
        queueStats.value = queueRes.value
        queueError.value = null
      } else {
        console.error('Failed to fetch queue stats:', queueRes.reason)
        rejectedReasons.push(queueRes.reason)
        if (!background || queueError.value !== null) {
          queueError.value = formatActionError(queueRes.reason, 'Could not load queue stats')
        }
      }

      if (statusRes.status === 'fulfilled') {
        serviceStatuses.value = statusRes.value
        serviceStatusError.value = null
      } else {
        console.error('Failed to fetch service statuses:', statusRes.reason)
        rejectedReasons.push(statusRes.reason)
        if (!background || serviceStatusError.value !== null) {
          serviceStatusError.value = formatActionError(statusRes.reason, 'Could not load provider status')
        }
      }

      if (storageRes.status === 'fulfilled') {
        storageData.value = storageRes.value
        storageError.value = null
      } else {
        console.error('Failed to fetch storage stats:', storageRes.reason)
        rejectedReasons.push(storageRes.reason)
        if (!background || storageError.value !== null) {
          storageError.value = formatActionError(storageRes.reason, 'Could not read disk stats')
        }
      }

      if (dupeRes.status === 'fulfilled') {
        duplicateStats.value = dupeRes.value
      } else if (duplicateStats.value === null) {
        duplicateStats.value = 0
      }

      hasLoadedOnce.value = true

      if (background && rejectedReasons.length > 0) {
        // Con cifras ya en pantalla, un refresco fallido no las tapa: avisa y sigue.
        toast.error('Could not refresh the dashboard', messageOf(rejectedReasons[0]))
      }
      if (!allPrimaryFailed) {
        lastUpdated.value = 'just now'
      }
    }
  } finally {
    if (skeletonTimer) clearTimeout(skeletonTimer)
    loading.value = false
  }
  await secondary
}

async function refresh() {
  if (isRefreshing.value) return
  isRefreshing.value = true
  try {
    await fetchData()
  } finally {
    isRefreshing.value = false
  }
}

function goToLibrary() {
  router.push('/library')
}

function goToMetadata() {
  router.push('/metadata')
}

function goToSettings() {
  router.push('/settings')
}

function goToReviews() {
  // C-15: siempre la bandeja única de Reviews, en la pestaña de lo pendiente.
  const reviews = pendingReviews.value
  const kinds = [
    ['identity', reviews.identity],
    ['conflict', reviews.conflicts],
    ['duplicate', reviews.duplicates],
    ['metadata', reviews.metadata],
  ] as const
  const pending = kinds.filter(([, count]) => count > 0)
  if (pending.length === 1) router.push(`/reviews?tab=${pending[0][0]}`)
  else router.push('/reviews')
}

// No hay una sincronización global en el backend: cada cuenta se sincroniza
// desde Accounts, igual que el botón de la barra de estado.
function goToAccounts() {
  router.push('/accounts')
}

function goToDownloads() {
  if ((queueStats.value?.failed ?? 0) > 0) router.push('/downloads?filter=failed')
  else router.push('/downloads')
}

// FE-PERF-01: con Dashboard cacheado por <KeepAlive> ya no se relee en cada
// visita, y sin esto las cifras quedarian congeladas. Un cambio de biblioteca
// o de cola marca la vista como "stale" y las cifras se releen UNA vez por
// rafaga de cambios: al vuelo si la vista esta activa, o al volver a ella si
// estaba oculta. Navegar sin que nada cambie NO repite llamadas (criterio de #49).
const eventBus = useEventBus()
const isDashboardActive = ref(true)
const dashboardStale = ref(false)
let staleRefreshTimer: ReturnType<typeof setTimeout> | null = null
let dashboardRefreshing = false

// Durante una descarga llegan eventos de progreso sin parar: el refresco
// silencioso se espacia al menos este tiempo para no releer en bucle.
const STALE_REFRESH_MIN_GAP_MS = 10_000
let lastBackgroundRefreshAt = 0

async function refreshDashboardData() {
  if (!isDashboardActive.value || dashboardRefreshing || !dashboardStale.value) return
  dashboardRefreshing = true
  dashboardStale.value = false
  lastBackgroundRefreshAt = Date.now()
  try {
    await fetchData({ keepPicks: true })
  } finally {
    dashboardRefreshing = false
  }
}

function markDashboardStale() {
  dashboardStale.value = true
  // Purga de cambios mientras la vista esta oculta: se relee al reactivarla.
  if (isDashboardActive.value && !staleRefreshTimer) {
    const wait = Math.max(1500, lastBackgroundRefreshAt + STALE_REFRESH_MIN_GAP_MS - Date.now())
    staleRefreshTimer = setTimeout(() => {
      staleRefreshTimer = null
      void refreshDashboardData()
    }, wait)
  }
}

// L-06: download progress only moves the queue card. Only a finished download
// changes library figures and disk use, and those are reread far less often.
const QUEUE_REFRESH_GAP_MS = 2_000
const FIGURES_REFRESH_GAP_MS = 30_000

/** At most one run per `gap`; a call during the wait is served by a trailing run. */
function throttled(gap: number, run: () => Promise<void>) {
  let timer: ReturnType<typeof setTimeout> | null = null
  let lastRun = -gap
  return {
    request() {
      if (timer) return
      timer = setTimeout(() => {
        timer = null
        lastRun = Date.now()
        void run()
      }, Math.max(0, lastRun + gap - Date.now()))
    },
    cancel() {
      if (timer) clearTimeout(timer)
      timer = null
    },
  }
}

const queueRefresh = throttled(QUEUE_REFRESH_GAP_MS, async () => {
  try {
    queueStats.value = await queueApi.getQueueStats()
    queueError.value = null
  } catch (e) {
    console.warn('[Dashboard] Could not refresh the queue:', e)
  }
})

const figuresRefresh = throttled(FIGURES_REFRESH_GAP_MS, async () => {
  const [snapRes, storageRes, countsRes] = await Promise.allSettled([
    dashboardApi.getDashboardSnapshot(SNAPSHOT_DAYS),
    getStorageStats(),
    libraryApi.queryLibraryCounts({
      ...unfilteredLibraryQuery(),
      includeDuplicates: false,
    }),
  ])
  if (snapRes.status === 'fulfilled') {
    libraryStats.value = snapRes.value.stats
    metadataStats.value = snapRes.value.metadata
    snapshots.value = snapRes.value.snapshots
    snapshotError.value = null
  } else {
    console.warn('[Dashboard] Could not refresh snapshot figures:', snapRes.reason)
  }
  if (storageRes.status === 'fulfilled') {
    storageData.value = storageRes.value
    storageError.value = null
  } else {
    console.warn('[Dashboard] Could not refresh storage figures:', storageRes.reason)
  }
  if (countsRes.status === 'fulfilled') {
    libraryCounts.value = countsRes.value
  } else {
    console.warn('[Dashboard] Could not refresh library counts:', countsRes.reason)
  }
})

let progressWhileHidden = false
let downloadedWhileHidden = false

function onDownloadProgress(payload: { status?: unknown; terminal?: unknown }) {
  const finished = isTerminalDownloadEvent(payload)
  if (!isDashboardActive.value) {
    progressWhileHidden = true
    downloadedWhileHidden ||= finished
    return
  }
  queueRefresh.request()
  if (finished) figuresRefresh.request()
}

// El historial del reproductor cambia sin evento de biblioteca: resuelve
// solo las pistas nuevas que lleguen sin metadatos.
watch(() => player.history.value.length, () => {
  void resolveHistoryTracks()
})

onActivated(() => {
  isDashboardActive.value = true
  if (staleRefreshTimer) {
    clearTimeout(staleRefreshTimer)
    staleRefreshTimer = null
  }
  void refreshDashboardData()
  // Progress seen while hidden was not tracked: reread what it may have moved.
  if (progressWhileHidden) {
    progressWhileHidden = false
    queueRefresh.request()
  }
  if (downloadedWhileHidden) {
    downloadedWhileHidden = false
    figuresRefresh.request()
  }
  void nextTick(updateChevrons)
})

onDeactivated(() => {
  isDashboardActive.value = false
})

onUnmounted(() => {
  if (staleRefreshTimer) clearTimeout(staleRefreshTimer)
  if (skeletonDelayTimer) clearTimeout(skeletonDelayTimer)
  queueRefresh.cancel()
  figuresRefresh.cancel()
  window.removeEventListener('resize', updateChevrons)
  carouselResizeObserver?.disconnect()
  carouselResizeObserver = null
})

watch([continuePanel, tracksPanel, artistsPanel], () => {
  syncCarouselResizeObserver()
  updateChevrons()
}, { flush: 'post', immediate: true })

watch([activeTab, continueItems, listening, loading], () => {
  void nextTick(updateChevrons)
}, { flush: 'post' })

onMounted(async () => {
  void eventBus.on(TauriEvents.LIBRARY_UPDATED, markDashboardStale)
  void eventBus.on(TauriEvents.SYNC_COMPLETE, markDashboardStale)
  void eventBus.on(TauriEvents.IMPORT_COMPLETE, markDashboardStale)
  // Cuentas añadidas o borradas: el checklist y Providers dependen de ellas.
  void eventBus.on(TauriEvents.AUTH_STATE_UPDATED, markDashboardStale)
  void eventBus.on(TauriEvents.DOWNLOAD_PROGRESS, onDownloadProgress)
  window.addEventListener('resize', updateChevrons)

  // FE-PERF-04 (#51): `get_dashboard_snapshot` escribe el snapshot del día
  // dentro de la misma llamada que trae los agregados.
  await fetchData()
})
</script>

<style scoped>
/* Provider rows open and close by height, so the cards under them in the
   same column slide instead of jumping. 0ms with reduced motion. */
.tp-collapse {
  display: grid;
  grid-template-rows: 0fr;
  transition: grid-template-rows var(--motion-standard) var(--motion-ease);
}
.tp-collapse[data-open='true'] {
  grid-template-rows: 1fr;
}
.tp-collapse__inner {
  min-height: 0;
  overflow: hidden;
}
@media (prefers-reduced-motion: reduce) {
  .tp-collapse { transition: none; }
}

/* Tinta: medidas de esta vista, tomadas de los tokens de densidad. */
.tinta-page {
  --tp-gutter: var(--density-gutter);
  --tp-panel: var(--density-panel-pad);
  --tp-card: var(--density-card-pad);
}

.tp-card {
  display: flex;
  flex-direction: column;
  justify-content: space-between;
  gap: 4px;
  min-width: 0;
  min-height: 104px;
  padding: var(--tp-card);
  border-radius: 12px;
  border: 1px solid var(--border);
  background: var(--surface-1);
}

.tp-kpi-btn {
  width: 100%;
  text-align: left;
  cursor: pointer;
  transition: border-color 150ms, background-color 150ms;
}

.tp-kpi-btn:hover {
  border-color: var(--border-strong);
  background: var(--surface-2);
}

.tp-kpi-unavailable {
  font-size: clamp(13px, 1vw, 15px);
  line-height: 1.25;
  font-weight: 600;
  color: var(--text-2);
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.tp-kpi-retry {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 2px 8px;
  border-radius: 6px;
  border: 1px solid var(--border-strong);
  background: var(--surface-2);
  color: var(--text-1);
  font-size: 11px;
  line-height: 16px;
  font-weight: 500;
  cursor: pointer;
  transition: border-color 150ms, background-color 150ms;
}

.tp-kpi-retry:hover:not(:disabled) {
  border-color: var(--text-3);
}

.tp-kpi-retry:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.tp-kpi-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
}

.tp-label,
.tp-kpi-value,
.tp-kpi-foot {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.tp-label {
  font-size: 10px;
  line-height: 14px;
  font-weight: 500;
  letter-spacing: 0.05em;
  text-transform: uppercase;
  color: var(--text-2);
}

.tp-kpi-value {
  font-size: clamp(22px, 1.65vw, 28px);
  line-height: 1.15;
  font-weight: 700;
  color: var(--text-1);
  font-variant-numeric: tabular-nums;
}

.tp-kpi-foot {
  font-size: 12px;
  line-height: 16px;
  color: var(--text-2);
  font-variant-numeric: tabular-nums;
}

.tp-panel {
  min-width: 0;
  padding: var(--tp-panel);
  border-radius: 12px;
  border: 1px solid var(--border);
  background: var(--surface-1);
}

.tp-panel-title {
  font-size: 14px;
  line-height: 20px;
  font-weight: 600;
  color: var(--text-1);
}

.tp-btn-secondary {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 32px;
  padding: 0 12px;
  border-radius: 8px;
  font-size: 12px;
  font-weight: 500;
  transition: background-color 150ms, border-color 150ms;
}

.tp-btn-secondary {
  background: var(--surface-2);
  border: 1px solid var(--border-strong);
  color: var(--text-1);
}

.tp-btn-secondary:hover {
  border-color: var(--text-3);
}

.tp-icon-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 32px;
  height: 32px;
  border-radius: 8px;
  border: 1px solid var(--border-strong);
  color: var(--text-2);
  transition: color 150ms, border-color 150ms;
}

.tp-icon-btn:hover {
  color: var(--text-1);
  border-color: var(--text-3);
}

.tp-btn-secondary:disabled,
.tp-icon-btn:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}

.tp-btn-secondary:focus-visible,
.tp-icon-btn:focus-visible,
.tp-media-row:focus-visible,
.tp-tile:focus-visible,
.tp-card:focus-visible,
.tp-kpi-retry:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}

/* X-42: layout grids follow #page-content width, not window width. */
.tp-kpi-grid {
  display: grid;
  grid-template-columns: repeat(6, minmax(0, 1fr));
}

.tp-workspace-grid {
  display: grid;
  grid-template-columns: repeat(12, minmax(0, 1fr));
}

.tp-workspace-main {
  grid-column: span 8 / span 8;
}

.tp-workspace-aside {
  grid-column: span 4 / span 4;
}

.tp-setup-grid,
.tp-discovery-grid,
.tp-storage-legend {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
}

.tp-random-grid {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
}

.tp-tile-quad {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
}

@container page-content (max-width: 959px) {
  .tp-storage-legend {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}

@container page-content (max-width: 939px) {
  .tp-kpi-grid {
    grid-template-columns: repeat(3, minmax(0, 1fr));
  }

  .tp-workspace-grid {
    grid-template-columns: minmax(0, 1fr);
  }

  .tp-workspace-main,
  .tp-workspace-aside {
    grid-column: auto;
  }
}

@container page-content (min-width: 640px) and (max-width: 939px) {
  .tp-random-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}

@container page-content (max-width: 699px) {
  .tp-discovery-grid {
    grid-template-columns: minmax(0, 1fr);
  }
}

@container page-content (max-width: 639px) {
  .tp-kpi-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  .tp-setup-grid {
    grid-template-columns: minmax(0, 1fr);
  }
}

@container page-content (max-width: 519px) {
  .tp-storage-legend {
    grid-template-columns: minmax(0, 1fr);
  }

  .tp-tile-quad {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}

/* Filas que se deslizan en horizontal: 3 visibles en escritorio. */
.tp-carousel {
  display: grid;
  grid-auto-flow: column;
  grid-auto-columns: minmax(min(240px, 100%), calc((100% - 16px) / 3));
  gap: 8px;
  overflow-x: auto;
  scroll-snap-type: x mandatory;
  scrollbar-width: thin;
  padding-bottom: 2px;
}

.tp-carousel > * {
  scroll-snap-align: start;
}

.tp-carousel > .tp-empty {
  grid-column: 1 / -1;
}

.tp-media-row {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
  /* L-18: 38px in Compact. */
  min-height: var(--density-row-height);
  padding: 0 8px;
  border-radius: 8px;
  border: 1px solid transparent;
  transition: background-color 150ms, border-color 150ms;
}

.tp-media-art {
  width: calc(var(--density-row-height) - 8px);
  height: calc(var(--density-row-height) - 8px);
}

.tp-media-row:hover {
  background: var(--surface-2);
  border-color: var(--border);
}

.tp-tile {
  display: block;
  min-width: 0;
  text-align: left;
  border-radius: 12px;
}

.tp-tile:hover img {
  opacity: 0.9;
}

.tp-empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 4px;
  padding: 24px 8px;
  text-align: center;
}

@keyframes spin {
  to { transform: rotate(360deg); }
}

.animate-spin {
  animation: spin 1s linear infinite;
}
</style>
