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
          <button type="button" class="btn btn--compact btn--secondary" data-testid="export-report" @click="exportReport">
            <span class="material-symbols-outlined">download</span>
            Export Report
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
            <span class="material-symbols-outlined">sync</span>
            Sync accounts
          </button>
        </template>
      </PageHeader>
    </div>

    <div class="flex-1 min-h-0 overflow-y-auto">
    <div class="page-body">
    <div class="w-full max-w-[1440px] flex flex-col gap-(--tp-gutter)">
      <!-- Loading -->
      <div v-if="loading" class="flex flex-col gap-(--tp-gutter)" aria-busy="true" data-testid="dashboard-loading">
        <div class="grid grid-cols-2 md:grid-cols-3 lg:grid-cols-6 gap-(--tp-gutter)">
          <div v-for="n in 6" :key="n" class="h-[104px] rounded-[12px] bg-elevated animate-pulse"></div>
        </div>
        <div class="grid grid-cols-1 lg:grid-cols-12 gap-(--tp-gutter)">
          <div class="lg:col-span-8 h-56 rounded-[12px] bg-elevated animate-pulse"></div>
          <div class="lg:col-span-4 h-56 rounded-[12px] bg-elevated animate-pulse"></div>
        </div>
        <p class="sr-only">Loading dashboard data...</p>
      </div>

      <!-- Error -->
      <div v-else-if="error" class="py-16 flex flex-col items-center justify-center text-center" role="alert" data-testid="dashboard-error">
        <span class="material-symbols-outlined text-[28px] text-error mb-3" aria-hidden="true">error</span>
        <h2 class="text-base font-semibold text-ink mb-1">Failed to load dashboard</h2>
        <p class="select-text text-xs text-ink-2 max-w-md mb-4">{{ error }}</p>
        <button type="button" class="tp-btn-secondary" @click="fetchData">
          <span class="material-symbols-outlined text-[16px]">refresh</span>
          Try Again
        </button>
      </div>

      <template v-else>
        <!-- KPI strip -->
        <section aria-label="Library statistics" class="grid grid-cols-2 md:grid-cols-3 lg:grid-cols-6 gap-(--tp-gutter)">
          <!-- Tracks -->
          <div class="stat-card tp-card" data-testid="kpi-tracks">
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
          </div>

          <!-- Identified -->
          <div class="stat-card tp-card" data-testid="kpi-identified">
            <div class="tp-kpi-head">
              <span class="tp-label">Identified</span>
              <span class="material-symbols-outlined text-[16px] text-accent" aria-hidden="true">verified</span>
            </div>
            <div class="flex items-baseline justify-between gap-2 min-w-0">
              <p class="tp-kpi-value" data-testid="kpi-identified-value">{{ identifiedCount.toLocaleString() }}</p>
              <span class="text-xs font-medium tabular-nums text-accent truncate" data-testid="kpi-identified-percent">{{ identifiedPercent }}%</span>
            </div>
            <p class="tp-kpi-foot">MusicBrainz IDs · {{ stats.totalAlbums.toLocaleString() }} albums</p>
          </div>

          <!-- Pending reviews -->
          <button
            type="button"
            class="stat-card tp-card text-left hover:border-line-strong transition-colors"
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
            <p class="tp-kpi-foot" data-testid="kpi-reviews-breakdown">{{ pendingReviews.duplicates }} dupes · {{ pendingReviews.identity }} identity · {{ pendingReviews.metadata }} tags</p>
          </button>

          <!-- Storage -->
          <div class="stat-card storage-usage tp-card" data-testid="kpi-storage">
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
          </div>

          <!-- Providers -->
          <div class="stat-card tp-card" data-testid="kpi-providers">
            <div class="tp-kpi-head">
              <span class="tp-label">Providers</span>
              <span
                class="material-symbols-outlined text-[16px]"
                :class="providerHealth.invalid > 0 ? 'text-warn' : 'text-accent'"
                aria-hidden="true"
              >sync</span>
            </div>
            <div class="flex items-baseline justify-between gap-2 min-w-0">
              <p class="tp-kpi-value" data-testid="kpi-providers-value">{{ providerHealth.connected }} / {{ providerHealth.total }}</p>
              <span v-if="providerHealth.invalid > 0" class="text-xs font-medium text-warn truncate">{{ providerHealth.invalid }} need sign-in</span>
            </div>
            <p class="tp-kpi-foot" data-testid="kpi-providers-foot">{{ lastSyncLabel }}</p>
          </div>

          <!-- Queue -->
          <button
            type="button"
            class="stat-card tp-card text-left hover:border-line-strong transition-colors"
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
        <div class="grid grid-cols-1 lg:grid-cols-12 gap-(--tp-gutter) items-start">
          <div class="lg:col-span-8 flex flex-col gap-(--tp-gutter) min-w-0">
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
                  <button type="button" class="tp-icon-btn" aria-label="Previous items" title="Previous items" @click="scrollActivePanel(-1)">
                    <span class="material-symbols-outlined text-[16px]">chevron_left</span>
                  </button>
                  <button type="button" class="tp-icon-btn" aria-label="Next items" title="Next items" @click="scrollActivePanel(1)">
                    <span class="material-symbols-outlined text-[16px]">chevron_right</span>
                  </button>
                </div>
              </div>

              <!-- Continue listening -->
              <div
                v-show="activeTab === 'continue'"
                id="listening-panel-continue"
                ref="continuePanel"
                role="tabpanel"
                aria-labelledby="listening-tab-continue"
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
                  >
                    <div class="relative w-12 h-12 shrink-0 rounded-[8px] overflow-hidden bg-elevated flex items-center justify-center">
                      <img v-if="item.track.coverUrl" :src="item.track.coverUrl" alt="" class="w-full h-full object-cover" loading="lazy" />
                      <span v-else class="material-symbols-outlined text-[18px] text-ink-3" aria-hidden="true">music_note</span>
                    </div>
                    <div class="min-w-0 flex-1 text-left">
                      <div class="flex items-center justify-between gap-2">
                        <p class="text-sm font-medium text-ink truncate">{{ item.track.title }}</p>
                        <span class="material-symbols-outlined text-[16px] text-accent" aria-hidden="true">{{ item.isCurrent && isPlaying ? 'pause' : 'play_arrow' }}</span>
                      </div>
                      <p class="text-xs text-ink-2 truncate">{{ item.track.artist || 'Unknown artist' }} · {{ item.detail }}</p>
                      <div v-if="item.progress !== null" class="mt-1 h-1 rounded-full bg-elevated overflow-hidden">
                        <div class="h-full rounded-full bg-accent" :style="{ width: `${item.progress}%` }"></div>
                      </div>
                    </div>
                  </button>
                </template>
                <div v-else class="tp-empty">
                  <span class="material-symbols-outlined text-[28px] text-ink-3" aria-hidden="true">headphones</span>
                  <p class="text-sm font-medium text-ink">Nothing to continue yet</p>
                  <p class="text-xs text-ink-2">Tracks you play show up here so you can pick up where you left off.</p>
                  <button type="button" class="tp-btn-secondary mt-1" @click="router.push('/library')">Go to Library</button>
                </div>
              </div>

              <!-- Most played tracks -->
              <div
                v-show="activeTab === 'tracks'"
                id="listening-panel-tracks"
                ref="tracksPanel"
                role="tabpanel"
                aria-labelledby="listening-tab-tracks"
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
                  >
                    <span class="w-6 shrink-0 text-xs font-semibold tabular-nums text-ink-3">{{ String(index + 1).padStart(2, '0') }}</span>
                    <div class="w-10 h-10 shrink-0 rounded-[8px] overflow-hidden bg-elevated">
                      <img v-if="track.cover_art_url" :src="track.cover_art_url" alt="" class="w-full h-full object-cover" loading="lazy" />
                    </div>
                    <div class="min-w-0 flex-1 text-left">
                      <p class="text-sm font-medium text-ink truncate">{{ track.title }}</p>
                      <p class="text-xs text-ink-2 truncate">{{ track.artist_name || 'Unknown artist' }} · {{ playsLabel(track.play_count) }}</p>
                    </div>
                  </button>
                </template>
                <div v-else-if="listeningError" class="tp-empty" role="alert">
                  <span class="material-symbols-outlined text-[28px] text-error" aria-hidden="true">error</span>
                  <p class="text-xs text-ink-2">{{ listeningError }}</p>
                  <button type="button" class="tp-btn-secondary mt-1" @click="loadListening">Retry</button>
                </div>
                <div v-else class="tp-empty">
                  <span class="material-symbols-outlined text-[28px] text-ink-3" aria-hidden="true">equalizer</span>
                  <p class="text-sm font-medium text-ink">No plays counted yet</p>
                  <p class="text-xs text-ink-2">Plays of downloaded tracks are counted here; streaming plays are not.</p>
                </div>
              </div>

              <!-- Most played artists -->
              <div
                v-show="activeTab === 'artists'"
                id="listening-panel-artists"
                ref="artistsPanel"
                role="tabpanel"
                aria-labelledby="listening-tab-artists"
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
                  >
                    <div class="w-10 h-10 shrink-0 rounded-full overflow-hidden bg-elevated flex items-center justify-center" data-shared-cover>
                      <img v-if="artist.image_url" :src="artist.image_url" alt="" class="w-full h-full object-cover" loading="lazy" />
                      <span v-else class="material-symbols-outlined text-[18px] text-ink-3" aria-hidden="true">person</span>
                    </div>
                    <div class="min-w-0 flex-1 text-left">
                      <p class="text-sm font-medium text-ink truncate">{{ artist.name }}</p>
                      <p class="text-xs text-ink-2 truncate">{{ playsLabel(artist.play_count) }} · {{ artist.track_count }} {{ artist.track_count === 1 ? 'track' : 'tracks' }}</p>
                    </div>
                  </button>
                </template>
                <div v-else-if="listeningError" class="tp-empty" role="alert">
                  <span class="material-symbols-outlined text-[28px] text-error" aria-hidden="true">error</span>
                  <p class="text-xs text-ink-2">{{ listeningError }}</p>
                  <button type="button" class="tp-btn-secondary mt-1" @click="loadListening">Retry</button>
                </div>
                <div v-else class="tp-empty">
                  <span class="material-symbols-outlined text-[28px] text-ink-3" aria-hidden="true">person</span>
                  <p class="text-sm font-medium text-ink">No artists played yet</p>
                  <p class="text-xs text-ink-2">Artists rank here once their downloaded tracks are played.</p>
                </div>
              </div>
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
                <ul class="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-x-4 gap-y-1.5">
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
            <div class="grid grid-cols-1 md:grid-cols-3 gap-(--tp-gutter)" data-testid="discovery">
              <section aria-label="Recently added" class="tp-panel flex flex-col gap-3" data-testid="recently-added">
                <div class="flex items-center justify-between gap-2">
                  <h2 class="tp-panel-title">Recently added</h2>
                  <button type="button" class="text-xs text-accent hover:underline" @click="router.push('/library/albums')">Albums</button>
                </div>
                <div v-if="recentAlbums.length > 0" class="grid grid-cols-3 gap-2">
                  <button
                    v-for="album in recentAlbums"
                    :key="album.albumId"
                    type="button"
                    class="tp-tile"
                    data-testid="recent-album"
                    @click="openAlbum(album.albumId, $event)"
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
                  >
                    <div class="aspect-square rounded-[12px] overflow-hidden bg-elevated">
                      <img v-if="track.cover_art_url" :src="track.cover_art_url" alt="" class="w-full h-full object-cover" loading="lazy" />
                    </div>
                    <p class="mt-2 text-xs font-medium text-ink truncate">{{ track.title }}</p>
                    <p class="text-xs text-ink-2 truncate">{{ track.last_played ? formatTimeAgo(sqliteUtc(track.last_played)) : (track.artist_name || 'Unknown artist') }}</p>
                  </button>
                </div>
                <p v-else class="text-xs text-ink-2">Downloaded tracks you play show up here.</p>
              </section>
            </div>

          </div>

          <!-- Right column: Providers, then the random picks. Each column stacks
               on its own, so a card that grows or shrinks only moves the cards
               under it in its column and never leaves a gap beside the other. -->
          <div class="lg:col-span-4 min-w-0 flex flex-col gap-(--tp-gutter)">
          <aside class="min-w-0" aria-label="Providers">
            <section class="tp-panel flex flex-col gap-2" data-testid="providers-panel">
              <div class="flex items-center justify-between gap-2 pb-2 border-b border-line">
                <div class="flex items-baseline gap-2 min-w-0">
                  <h2 class="tp-panel-title">Providers</h2>
                  <span class="text-xs text-ink-3 tabular-nums">{{ accounts.length }} {{ accounts.length === 1 ? 'account' : 'accounts' }}</span>
                </div>
                <button type="button" class="text-xs text-accent hover:underline" @click="goToAccounts">Manage</button>
              </div>
              <div v-if="providersError" class="tp-empty" role="alert">
                <span class="material-symbols-outlined text-[28px] text-error" aria-hidden="true">error</span>
                <p class="text-xs text-ink-2">{{ providersError }}</p>
                <button type="button" class="tp-btn-secondary mt-1" @click="loadProviders">Retry</button>
              </div>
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
                      <span
                        class="w-2 h-2 rounded-full shrink-0"
                        :class="group.status === 'ok' ? 'bg-ok' : group.status === 'warn' ? 'bg-warn' : 'bg-ink-3'"
                        role="img"
                        :aria-label="group.statusLabel"
                      ></span>
                      <span class="text-sm font-medium text-ink truncate" data-testid="provider-name">{{ group.name }}</span>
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
                          <span
                            class="w-1.5 h-1.5 rounded-full shrink-0"
                            :class="account.status === 'ok' ? 'bg-ok' : account.status === 'warn' ? 'bg-warn' : 'bg-ink-3'"
                            aria-hidden="true"
                          ></span>
                          <span class="text-ink truncate">{{ account.label }}</span>
                          <span v-if="account.note" class="shrink-0" :class="account.status === 'warn' ? 'text-warn' : 'text-ink-3'">· {{ account.note }}</span>
                        </span>
                        <span class="tabular-nums text-ink-2">{{ account.trackCount === null ? '—' : account.trackCount.toLocaleString() }}</span>
                      </li>
                    </ul>
                    <div v-else class="flex items-center justify-between gap-2 text-xs">
                      <span class="text-ink-3">No accounts linked</span>
                      <button type="button" class="text-accent hover:underline font-medium" @click="goToAccounts">Connect</button>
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
            <div class="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-1 gap-(--tp-gutter)" data-testid="discovery-random">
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
                <div v-if="randomArtists.length > 0" class="grid grid-cols-2 sm:grid-cols-4 gap-2">
                  <button
                    v-for="artist in randomArtists"
                    :key="artist.artistId"
                    type="button"
                    class="tp-tile"
                    data-testid="random-artist"
                    @click="openArtist(artist.artistId, $event)"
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
                <div v-if="randomAlbums.length > 0" class="grid grid-cols-2 sm:grid-cols-4 gap-2">
                  <button
                    v-for="album in randomAlbums"
                    :key="album.albumId"
                    type="button"
                    class="tp-tile"
                    data-testid="random-album"
                    @click="openAlbum(album.albumId, $event)"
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
    </div>
  </div>
</template>

<script setup lang="ts">
import PageHeader from '@/components/ui/PageHeader.vue'
import { ICONS } from '@/design/icons'
// FE-PERF-01: nombre explícito — el `include` de <KeepAlive> (App.vue /
// keepAliveViews.ts) filtra por `name`, y debe coincidir exactamente.
defineOptions({ name: 'DashboardView' })
import { ref, computed, onMounted, onUnmounted, onActivated, onDeactivated, watch, type ComponentPublicInstance } from 'vue'
import { useRouter } from 'vue-router'
import { useToast } from '@/composables/useToast'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import { getVersion } from '@tauri-apps/api/app'
import { downloadDir } from '@tauri-apps/api/path'
import { save as saveDialog } from '@tauri-apps/plugin-dialog'
// R13: unified confirm (previously the native plugin-dialog, outside the window).
import { confirm } from '@/composables/useToast'
import { toolsApi } from '@/api/tools'
import { libraryApi, getTrackMetadata } from '@/api/library'
import { queueApi } from '@/api/queue'
import { accountsApi } from '@/api/accounts'
import { dashboardApi, type ListeningOverview, type ListeningTrack } from '@/api/dashboard'
import { getPendingTrackIdentityReviews } from '@/api/trackIdentityReviews'
import { listMetadataReviews } from '@/api/metadataReviews'
import { getStorageStats, type StorageStats } from '@/api/storage'
import { formatServiceName } from '@/composables/useGlobalTasks'
import { usePlayer, projectMetadata, type PlayerTrack } from '@/composables/usePlayer'
import { rememberCoverOrigin, sharedCoverName } from '@/design/motion'
import type {
  LibraryStats, QueueStats, ServiceStatus, MetadataStats, LibrarySnapshot,
  Account, Service, LibraryQueryCounts, LibraryAlbumRow, LibraryArtistRow, LibraryQuery,
  LibraryAlbumQuery, LibraryArtistQuery,
} from '@/api/types'

const router = useRouter()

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
const appVersion = ref('')
const isRefreshing = ref(false)
const lastUpdated = ref('loading...')
const loading = ref(true)
const error = ref<string | null>(null)
const isAutoResolving = ref(false)

/** Días de historial de snapshots para el delta de pistas. */
const SNAPSHOT_DAYS = 30

// Datos base: si fallan, la página entera muestra el error.
const libraryStats = ref<LibraryStats | null>(null)
const metadataStats = ref<MetadataStats | null>(null)
const snapshots = ref<LibrarySnapshot[]>([])
const queueStats = ref<QueueStats | null>(null)
const serviceStatuses = ref<ServiceStatus[]>([])
const storageData = ref<StorageStats | null>(null)
const duplicateStats = ref<number | null>(null)

// Paneles: cada uno muestra su propio vacío o error.
const identityReviewCount = ref(0)
const metadataReviewCount = ref(0)
const listening = ref<ListeningOverview | null>(null)
const listeningError = ref<string | null>(null)
const accounts = ref<Account[]>([])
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
  return e instanceof Error ? e.message : String(e)
}

// Helper to format bytes
function formatBytes(bytes: number, decimals = 2) {
  if (!bytes) return '0 Bytes'
  const k = 1024
  const dm = decimals < 0 ? 0 : decimals
  const sizes = ['Bytes', 'KB', 'MB', 'GB', 'TB', 'PB', 'EB', 'ZB', 'YB']
  const i = Math.floor(Math.log(bytes) / Math.log(k))
  return parseFloat((bytes / Math.pow(k, i)).toFixed(dm)) + ' ' + sizes[i]
}

function formatTimeAgo(dateStr: string): string {
  const diffSec = Math.floor((Date.now() - new Date(dateStr).getTime()) / 1000)
  if (isNaN(diffSec) || diffSec < 60) return 'Just now'
  if (diffSec < 3600) return `${Math.floor(diffSec / 60)}m ago`
  if (diffSec < 86400) return `${Math.floor(diffSec / 3600)}h ago`
  return `${Math.floor(diffSec / 86400)}d ago`
}

/** `CURRENT_TIMESTAMP` de SQLite es UTC sin zona: se lee como UTC. */
function sqliteUtc(value: string): string {
  return /[zZ]$|[+-]\d\d:?\d\d$/.test(value) ? value : `${value.replace(' ', 'T')}Z`
}

function formatClock(totalSec: number): string {
  const s = Math.max(0, Math.round(totalSec))
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`
}

function playsLabel(count: number): string {
  return `${count.toLocaleString()} ${count === 1 ? 'play' : 'plays'}`
}

// ---------------------------------------------------------------------------
// KPIs
// ---------------------------------------------------------------------------

const stats = computed(() => {
  const lib = libraryStats.value
  const downloadedPercent = lib && lib.total_tracks > 0
    ? Math.round((lib.total_downloads / lib.total_tracks) * 100)
    : 0
  return {
    totalTracks: lib?.total_tracks ?? 0,
    totalAlbums: lib?.total_albums ?? 0,
    totalArtists: lib?.total_artists ?? 0,
    totalPlaylists: lib?.playlists ?? 0,
    downloadedTracks: lib?.total_downloads ?? 0,
    streamingTracks: (lib?.total_tracks ?? 0) - (lib?.total_downloads ?? 0),
    downloadedPercent,
    storageUsed: storageData.value ? formatBytes(storageData.value.used_bytes) : '-- GB',
  }
})

/** Pistas ganadas desde el snapshot más antiguo del periodo, o null sin historial. */
const trackDelta = computed<number | null>(() => {
  const withTracks = snapshots.value.filter(s => s.total_tracks > 0)
  if (withTracks.length === 0 || !libraryStats.value) return null
  const oldest = [...withTracks].sort((a, b) => a.snapshot_date.localeCompare(b.snapshot_date))[0]
  return libraryStats.value.total_tracks - oldest.total_tracks
})

const identifiedCount = computed(() => metadataStats.value?.with_musicbrainz_id ?? 0)
const identifiedPercent = computed(() => {
  const total = metadataStats.value?.total_tracks ?? 0
  return total > 0 ? Math.round((identifiedCount.value / total) * 100) : 0
})

const pendingReviews = computed(() => {
  const duplicates = duplicateStats.value ?? 0
  const identity = identityReviewCount.value
  const metadata = metadataReviewCount.value
  return { duplicates, identity, metadata, total: duplicates + identity + metadata }
})

// `get_storage_stats` returns total_bytes = 0 when it cannot locate the disk
// holding the library (see storage.rs:36-59). Painting that 0 as free space
// claimed a full disk that was never measured.
const freeSpaceLabel = computed(() => {
  const storage = storageData.value
  if (!storage || storage.total_bytes <= 0) return 'Free space unavailable'
  return `${formatBytes(storage.available_bytes)} free on disk`
})

const diskUsedPercent = computed<number | null>(() => {
  const storage = storageData.value
  if (!storage || storage.total_bytes <= 0) return null
  return Math.min(100, Math.round((storage.used_bytes / storage.total_bytes) * 1000) / 10)
})

const providerHealth = computed(() => {
  const list = serviceStatuses.value
  return {
    total: list.length,
    connected: list.filter(s => s.connected && !s.credentials_invalid).length,
    invalid: list.filter(s => s.credentials_invalid).length,
  }
})

const lastSyncLabel = computed(() => {
  const times = serviceStatuses.value
    .map(s => s.last_synced)
    .filter((t): t is string => typeof t === 'string' && t !== '')
    .map(t => new Date(sqliteUtc(t)).getTime())
    .filter(t => Number.isFinite(t))
  if (times.length === 0) return 'Never synced'
  return `Last sync ${formatTimeAgo(new Date(Math.max(...times)).toISOString())}`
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
      sizeLabel: formatBytes(b.size_bytes),
      percent: Math.round((b.size_bytes / total) * 1000) / 10,
      swatch: SEGMENT_SWATCHES[Math.min(i, SEGMENT_SWATCHES.length - 1)],
    }))
})

const vaultTotalLabel = computed(() => {
  const storage = storageData.value
  if (!storage) return ''
  if (storage.total_bytes > 0) return `${formatBytes(storage.used_bytes)} / ${formatBytes(storage.total_bytes)}`
  return formatBytes(storage.used_bytes)
})

// ---------------------------------------------------------------------------
// Proveedores
// ---------------------------------------------------------------------------

/** Servicios de streaming que el panel lista aunque no tengan cuentas. */
const STREAMING_SERVICES = new Set(['spotify', 'qobuz', 'tidal', 'deezer', 'soundcloud', 'apple music'])

type ProviderStatus = 'ok' | 'warn' | 'off'

interface ProviderAccountRow {
  id: number
  label: string
  note: string | null
  status: ProviderStatus
  trackCount: number | null
}

interface ProviderGroup {
  key: string
  name: string
  accounts: ProviderAccountRow[]
  trackCount: number | null
  status: ProviderStatus
  statusLabel: string
}

const expandedProviders = ref(new Set<string>())

function toggleProvider(key: string) {
  const next = new Set(expandedProviders.value)
  if (next.has(key)) next.delete(key)
  else next.add(key)
  expandedProviders.value = next
}

function accountRow(account: Account, counts: LibraryQueryCounts | null): ProviderAccountRow {
  const invalid = account.credentials_invalid === true
  const disabled = account.state === 'disabled' || !account.is_active
  const count = counts?.byAccount.find(a => a.accountId === account.id)
  return {
    id: account.id,
    label: account.display_name || account.email || `Account ${account.id}`,
    note: invalid ? 'Needs sign-in' : disabled ? 'Disabled' : null,
    status: invalid ? 'warn' : disabled ? 'off' : 'ok',
    trackCount: counts ? (count?.count ?? 0) : null,
  }
}

const providerGroups = computed<ProviderGroup[]>(() => {
  const counts = libraryCounts.value
  const byKey = new Map<string, Omit<ProviderGroup, 'status' | 'statusLabel'>>()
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
      const status: ProviderStatus = group.accounts.some(a => a.status === 'warn')
        ? 'warn'
        : group.accounts.some(a => a.status === 'ok') ? 'ok' : 'off'
      const statusLabel = status === 'ok' ? 'Connected' : status === 'warn' ? 'Needs attention' : 'Not connected'
      return { ...group, status, statusLabel }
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

function scrollActivePanel(direction: 1 | -1) {
  const panel = activeTab.value === 'continue'
    ? continuePanel.value
    : activeTab.value === 'tracks' ? tracksPanel.value : artistsPanel.value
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
  progress: number | null
}

const continueItems = computed<ContinueItem[]>(() => {
  const items: ContinueItem[] = []
  const seen = new Set<number>()
  const current = player.current.value
  if (current && current.id > 0) {
    const duration = player.durationSec.value
    const position = player.positionSec.value
    items.push({
      key: `current-${current.id}`,
      track: current,
      isCurrent: true,
      detail: duration > 0 ? `${formatClock(duration - position)} left` : 'Now playing',
      progress: duration > 0 ? Math.min(100, Math.round((position / duration) * 100)) : null,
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
    items.push({ key: `history-${entry.entryId}`, track, isCurrent: false, detail: 'Played recently', progress: null })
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
  void player.play(item.track)
}

function playListeningTrack(track: ListeningTrack) {
  void player.play({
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
  const [identity, metadata] = await Promise.allSettled([
    getPendingTrackIdentityReviews(),
    listMetadataReviews('pending'),
  ])
  identityReviewCount.value = identity.status === 'fulfilled' ? identity.value.length : 0
  metadataReviewCount.value = metadata.status === 'fulfilled' ? metadata.value.length : 0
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
    const counts = libraryApi.queryLibraryCounts(unfilteredLibraryQuery()).catch(() => null)
    const [accountList, serviceList] = await Promise.all([
      accountsApi.getAccounts(),
      accountsApi.getServices(),
    ])
    accounts.value = accountList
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

async function loadDiscovery() {
  discoveryError.value = null
  albumTotal.value = 0
  artistTotal.value = 0
  const results = await Promise.allSettled([
    libraryApi.queryLibraryAlbums({ ...RANDOM_ALBUM_QUERY, sort: 'dateAdded', direction: 'desc', limit: 3 })
      .then(r => { recentAlbums.value = r.albums }),
    loadRandomAlbums(),
    loadRandomArtists(),
  ])
  const failed = results.find((r): r is PromiseRejectedResult => r.status === 'rejected')
  if (failed) discoveryError.value = `Could not load: ${messageOf(failed.reason)}`
}

async function handleAutoResolveDuplicates() {
  if (isAutoResolving.value) return

  const confirmed = await confirm(
    'Auto-resolve will keep the highest quality version of each duplicate group. Downloaded files are always preserved. This cannot be undone.',
    { title: 'Auto-resolve Duplicates', variant: 'warning' }
  )

  if (confirmed !== true) return

  isAutoResolving.value = true
  try {
    const result = await dashboardApi.autoResolveDuplicates()
    toast.success(`Resolved ${result.groups_resolved} groups, removed ${result.tracks_removed} duplicates`)
    await fetchData()
  } catch (e) {
    console.error('Failed to auto-resolve duplicates:', e)
    toast.error('Failed to resolve duplicates', String(e))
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

// Los paneles secundarios cargan en paralelo con las cifras principales y
// cada uno lleva su propio error: ninguno retrasa ni tumba el refresco.
function loadSecondaryPanels(): Promise<unknown> {
  return Promise.allSettled([loadReviews(), loadListening(), loadProviders(), loadDiscovery(), resolveHistoryTracks()])
}

async function fetchData() {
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
  const secondary = loadSecondaryPanels()

  try {
    // FE-PERF-04 (#51): los recuentos equivalentes del Dashboard van en UNA
    // lectura unificada (`get_dashboard_snapshot`). Lo que queda fuera son
    // agregados que el snapshot no cubre (cola, servicios, disco, duplicados).
    const [snapRead, qStats, statuses, storage, dupeStats] = await Promise.all([
      dashboardApi.getDashboardSnapshot(SNAPSHOT_DAYS),
      queueApi.getQueueStats(),
      accountsApi.getServiceStatuses(),
      getStorageStats(),
      dashboardApi.getDuplicateStats().catch(() => 0), // Fallback inline for partial failures
    ])

    libraryStats.value = snapRead.stats
    metadataStats.value = snapRead.metadata
    snapshots.value = snapRead.snapshots
    queueStats.value = qStats
    serviceStatuses.value = statuses
    storageData.value = storage
    duplicateStats.value = dupeStats
    hasLoadedOnce.value = true

    lastUpdated.value = 'just now'
  } catch (e) {
    console.error('Failed to fetch dashboard data:', e)
    // Con cifras ya en pantalla, un refresco fallido no las tapa: avisa y sigue.
    if (background) {
      toast.error('Could not refresh the dashboard', messageOf(e))
    } else {
      error.value = e instanceof Error ? e.message : 'Failed to load data'
      lastUpdated.value = 'error'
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

function goToReviews() {
  const reviews = pendingReviews.value
  if (reviews.identity > 0) router.push('/reviews')
  else if (reviews.duplicates > 0) router.push('/library/duplicates')
  else if (reviews.metadata > 0) router.push('/metadata')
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

// #568: la descarga por `<a download>` la guardaba WebKitGTK sin preguntar en
// el directorio de trabajo del proceso (a menudo `$HOME` o `/`). La ruta la
// elige el usuario en el diálogo nativo y la escribe el backend.
async function exportReport() {
  const report = {
    exportedAt: new Date().toISOString(),
    syncifyVersion: appVersion.value || 'unknown',
    libraryStats: {
      totalTracks: stats.value.totalTracks,
      totalAlbums: stats.value.totalAlbums,
      totalArtists: stats.value.totalArtists,
      totalPlaylists: stats.value.totalPlaylists,
      downloadedTracks: stats.value.downloadedTracks,
      streamingTracks: stats.value.streamingTracks,
      downloadedPercent: stats.value.downloadedPercent,
      storageUsed: stats.value.storageUsed,
      musicbrainzIdentified: identifiedCount.value,
    },
    pendingReviews: pendingReviews.value,
    providers: providerGroups.value.map(g => ({
      name: g.name,
      status: g.statusLabel,
      libraryTracks: g.trackCount,
      accounts: g.accounts.map(a => ({ label: a.label, libraryTracks: a.trackCount, note: a.note })),
    })),
    queueStatus: {
      queued: queueStats.value?.queued ?? 0,
      downloading: queueStats.value?.downloading ?? 0,
      completed: queueStats.value?.completed ?? 0,
      failed: queueStats.value?.failed ?? 0,
    },
    localListening: listening.value
      ? {
          totalPlays: listening.value.total_plays,
          topTracks: listening.value.top_tracks.map(t => ({ title: t.title, artist: t.artist_name, plays: t.play_count })),
        }
      : null,
    rawData: {
      libraryStats: libraryStats.value,
      queueStats: queueStats.value,
      serviceStatuses: serviceStatuses.value,
    },
  }

  // Ancla el diálogo en Downloads: con un nombre suelto se abría en el cwd del
  // proceso (el mismo sitio del que hay que sacar la escritura), que además
  // suele quedar fuera de los directorios donde `write_text_file` acepta escribir.
  const fileName = `syncify-dashboard-report-${new Date().toISOString().slice(0, 10)}.json`
  let defaultPath = fileName
  try {
    const dir = await downloadDir()
    if (dir) defaultPath = `${dir.replace(/\/+$/, '')}/${fileName}`
  } catch {
    // Sin plugin de rutas se queda el nombre suelto; el diálogo manda igual.
  }

  let target: string | null = null
  try {
    target = await saveDialog({
      title: 'Export dashboard report',
      defaultPath,
      filters: [{ name: 'JSON', extensions: ['json'] }],
    })
  } catch (e) {
    console.error('Failed to open the save dialog:', e)
    toast.error('Export failed', 'Could not open the save dialog')
    return
  }
  if (!target) return // User cancelled: nothing is written

  try {
    const bytes = await toolsApi.writeTextFile(target, JSON.stringify(report, null, 2))
    toast.success('Report exported', `${bytes} bytes → ${target}`)
  } catch (e) {
    console.error('Failed to export the dashboard report:', e)
    toast.error('Export failed', e instanceof Error ? e.message : String(e))
  }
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
    await fetchData()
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
})

onDeactivated(() => {
  isDashboardActive.value = false
})

onUnmounted(() => {
  if (staleRefreshTimer) clearTimeout(staleRefreshTimer)
})

onMounted(async () => {
  void eventBus.on(TauriEvents.LIBRARY_UPDATED, markDashboardStale)
  void eventBus.on(TauriEvents.SYNC_COMPLETE, markDashboardStale)
  void eventBus.on(TauriEvents.IMPORT_COMPLETE, markDashboardStale)
  void eventBus.on(TauriEvents.DOWNLOAD_PROGRESS, markDashboardStale)

  // FE-PERF-04 (#51): `get_dashboard_snapshot` escribe el snapshot del día
  // dentro de la misma llamada que trae los agregados.
  await fetchData()

  try {
    appVersion.value = await getVersion()
  } catch (e) {
    console.error('Failed to get app version:', e)
    appVersion.value = 'unknown'
  }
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
  padding: var(--tp-card);
  border-radius: 12px;
  border: 1px solid var(--border);
  background: var(--surface-1);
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
.tp-card:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}

/* Filas que se deslizan en horizontal: 3 visibles en escritorio. */
.tp-carousel {
  display: grid;
  grid-auto-flow: column;
  grid-auto-columns: minmax(240px, calc((100% - 16px) / 3));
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
  min-height: 52px;
  padding: 8px;
  border-radius: 8px;
  border: 1px solid transparent;
  transition: background-color 150ms, border-color 150ms;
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
