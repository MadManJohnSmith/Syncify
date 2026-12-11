<template>
  <div class="stats-dashboard h-full min-h-0 flex flex-col overflow-hidden bg-background-dark">
    <!-- Header -->
    <div class="shrink-0 px-4 py-2.5 border-b border-border-dark flex items-center justify-between gap-4">
      <div class="flex items-baseline gap-3 min-w-0">
        <h1 class="text-lg font-bold text-ink">Dashboard</h1>
        <p class="text-xs text-gray-500 truncate">Library statistics and analytics</p>
      </div>
      <div class="flex items-center gap-2 shrink-0">
        <span class="text-[11px] text-gray-400">Updated {{ lastUpdated }}</span>
        <button @click="refresh" class="px-3 py-1.5 bg-surface-dark border border-border-dark text-gray-300 rounded-lg text-xs flex items-center gap-1.5 hover:bg-surface-highlight">
          <span class="material-symbols-outlined text-base" :class="{ 'animate-spin': isRefreshing }">refresh</span>
          Refresh
        </button>
        <button @click="exportReport" class="px-3 py-1.5 bg-primary hover:bg-primary-hover text-on-accent rounded-lg text-xs flex items-center gap-1.5">
          <span class="material-symbols-outlined text-base">download</span>
          Export Report
        </button>
      </div>
    </div>

    <!-- Loading state -->
    <div v-if="loading" class="flex-1 min-h-0 flex flex-col items-center justify-center">
      <div class="w-10 h-10 border-4 border-primary border-t-transparent rounded-full animate-spin mb-3"></div>
      <p class="text-sm text-gray-400">Loading dashboard data...</p>
    </div>

    <!-- Error state -->
    <div v-else-if="error" class="flex-1 min-h-0 flex flex-col items-center justify-center px-6 text-center">
      <span class="material-symbols-outlined text-4xl text-red-500 mb-3">error</span>
      <h3 class="text-base font-semibold text-ink mb-1">Failed to load dashboard</h3>
      <p class="select-text text-sm text-gray-400 max-w-md mb-4">{{ error }}</p>
      <button @click="fetchData" class="px-4 py-1.5 bg-surface-highlight hover:bg-surface-highlight/80 text-ink rounded-lg text-sm">
        Try Again
      </button>
    </div>

    <!-- Dashboard grid: a single screen at xl, the page does not scroll -->
    <div v-else class="flex-1 min-h-0 overflow-y-auto xl:overflow-hidden p-3">
      <div class="xl:h-full grid grid-cols-1 md:grid-cols-2 xl:grid-cols-12 gap-3 xl:grid-rows-3 auto-rows-fr">
        <!-- Row 1: Library Overview (5 cols) -->
        <div class="stat-card library-overview xl:col-span-5 bg-surface-dark rounded-xl border border-border-dark p-3 flex flex-col min-h-0 overflow-hidden">
          <h3 class="text-xs font-semibold text-ink mb-2 shrink-0">Library Overview</h3>
          <div class="flex-1 min-h-0 grid grid-cols-3 gap-1.5 sm:gap-2 content-start overflow-y-auto custom-scrollbar">
            <div class="metric-box bg-surface-highlight rounded-lg px-1.5 py-1 sm:px-2 sm:py-1.5 text-center">
              <p class="text-base sm:text-lg font-bold text-ink leading-tight truncate">{{ stats.totalTracks.toLocaleString() }}</p>
              <p class="text-[10px] sm:text-[11px] text-gray-500 truncate" title="Tracks">Tracks</p>
            </div>
            <div class="metric-box bg-surface-highlight rounded-lg px-1.5 py-1 sm:px-2 sm:py-1.5 text-center">
              <p class="text-base sm:text-lg font-bold text-purple-400 leading-tight truncate">{{ stats.totalAlbums.toLocaleString() }}</p>
              <p class="text-[10px] sm:text-[11px] text-gray-500 truncate" title="Albums">Albums</p>
            </div>
            <div class="metric-box bg-surface-highlight rounded-lg px-1.5 py-1 sm:px-2 sm:py-1.5 text-center">
              <p class="text-base sm:text-lg font-bold text-teal-400 leading-tight truncate">{{ stats.totalArtists.toLocaleString() }}</p>
              <p class="text-[10px] sm:text-[11px] text-gray-500 truncate" title="Artists">Artists</p>
            </div>
            <div class="metric-box bg-surface-highlight rounded-lg px-1.5 py-1 sm:px-2 sm:py-1.5 text-center">
              <p class="text-base sm:text-lg font-bold text-indigo-400 leading-tight truncate">{{ stats.totalPlaylists.toLocaleString() }}</p>
              <p class="text-[10px] sm:text-[11px] text-gray-500 truncate" title="Playlists">Playlists</p>
            </div>
            <div class="metric-box bg-surface-highlight rounded-lg px-1.5 py-1 sm:px-2 sm:py-1.5 text-center">
              <p class="text-base sm:text-lg font-bold text-green-400 leading-tight truncate">{{ stats.downloadedTracks.toLocaleString() }}</p>
              <p class="text-[10px] sm:text-[11px] text-gray-500 truncate" title="Downloaded">Downloaded</p>
            </div>
            <div class="metric-box bg-surface-highlight rounded-lg px-1.5 py-1 sm:px-2 sm:py-1.5 text-center">
              <p class="text-base sm:text-lg font-bold text-amber-400 leading-tight truncate">{{ stats.activeDownloads.toLocaleString() }}</p>
              <p class="text-[10px] sm:text-[11px] text-gray-500 truncate" title="Active downloads">Active downloads</p>
            </div>
          </div>
          <div class="shrink-0 mt-auto pt-2 border-t border-border-dark flex items-center justify-between gap-2 text-[10px] sm:text-[11px] text-gray-500">
            <span class="truncate">{{ stats.streamingTracks.toLocaleString() }} streaming only</span>
            <span class="truncate shrink-0">{{ stats.downloadedPercent }}% of the library on disk</span>
          </div>
        </div>

        <!-- Row 1: Library Growth (5 cols) -->
        <div class="stat-card growth-chart xl:col-span-5 bg-surface-dark rounded-xl border border-border-dark p-3 flex flex-col min-h-0 overflow-hidden">
          <div class="flex items-center justify-between mb-2 shrink-0 gap-2">
            <h3 class="text-xs font-semibold text-ink">Library Growth</h3>
            <select v-model="timeRange" aria-label="Time range" class="px-2 py-1 bg-surface-highlight border border-border-dark rounded text-[11px] text-gray-300 focus:outline-none">
              <option value="7d">Last 7 days</option>
              <option value="30d">Last 30 days</option>
              <option value="1y">Last year</option>
              <option value="all">All time</option>
            </select>
          </div>
          <div v-if="growthData.length > 0" class="flex-1 min-h-0 flex items-stretch gap-3">
            <div class="flex-1 h-full min-h-[64px] flex items-end justify-around gap-2">
              <div v-for="(entry, i) in growthData" :key="i" class="flex-1 h-full flex flex-col items-center justify-end gap-1 min-w-0">
                <div class="w-full flex-1 min-h-[48px] max-h-[140px] flex items-end justify-center gap-1 pb-0.5">
                  <div
                    class="w-2.5 sm:w-3.5 bg-primary/40 rounded-t transition-all duration-300"
                    :style="{ height: entry.total > 0 ? Math.max(entry.total, 6) + '%' : '0%' }"
                    :title="`Total tracks: ${entry.total}%`"
                  ></div>
                  <div
                    class="w-2.5 sm:w-3.5 bg-primary rounded-t transition-all duration-300"
                    :style="{ height: entry.downloaded > 0 ? Math.max(entry.downloaded, 6) + '%' : '0%' }"
                    :title="`Downloaded: ${entry.downloaded}%`"
                  ></div>
                </div>
                <span class="text-[10px] text-gray-500 truncate w-full text-center shrink-0">{{ entry.label }}</span>
              </div>
            </div>
            <div class="shrink-0 space-y-1 text-[10px] text-gray-400 pb-1 self-end">
              <div class="flex items-center gap-1">
                <span class="w-2 h-2 rounded bg-primary/40"></span>Total tracks
              </div>
              <div class="flex items-center gap-1">
                <span class="w-2 h-2 rounded bg-primary"></span>Downloaded
              </div>
            </div>
          </div>
          <div v-else class="flex-1 min-h-0 flex flex-col items-center justify-center text-center">
            <span class="material-symbols-outlined text-3xl text-gray-600 mb-1">show_chart</span>
            <p class="text-sm text-gray-300 font-medium">No library growth data</p>
            <p class="text-[11px] text-gray-500 mt-0.5 mb-2">Track trends and history will appear here once tracks are imported.</p>
            <button @click="router.push('/library')" class="px-3 py-1 text-xs bg-primary/20 text-primary hover:bg-primary/30 rounded-lg transition-colors">
              Go to Library
            </button>
          </div>
        </div>

        <!-- Row 1: Storage Usage (2 cols - D-03: reduced proportionally to its content) -->
        <div class="stat-card storage-usage xl:col-span-2 bg-surface-dark rounded-xl border border-border-dark p-3 flex flex-col min-h-0 overflow-hidden">
          <h3 class="text-xs font-semibold text-ink mb-1.5 shrink-0">Storage Usage</h3>
          <p class="text-xl font-bold text-ink shrink-0">{{ stats.storageUsed }}</p>

          <div class="h-1.5 bg-gray-700 rounded-full overflow-hidden flex mt-2 mb-2 shrink-0">
            <template v-if="storageData && storageData.used_bytes > 0">
              <div
                v-for="(item, i) in storageData.breakdown"
                :key="item.format"
                :class="[i === 0 ? 'bg-blue-500' : i === 1 ? 'bg-green-500' : 'bg-gray-400', 'h-full']"
                :style="{ width: (item.size_bytes / storageData.used_bytes * 100) + '%' }"
              ></div>
            </template>
            <div v-else class="bg-gray-600 h-full w-full"></div>
          </div>

          <div class="flex-1 min-h-0 space-y-1 text-[11px] overflow-y-auto custom-scrollbar">
            <template v-if="storageData && storageData.breakdown.length > 0">
              <div v-for="(item, i) in storageData.breakdown" :key="item.format" class="flex justify-between items-center">
                <span class="flex items-center gap-1.5 text-gray-300 truncate pr-1">
                  <span :class="[i === 0 ? 'bg-blue-500' : i === 1 ? 'bg-green-500' : 'bg-gray-400', 'w-2 h-2 rounded shrink-0']"></span>
                  <span class="truncate">{{ item.format }}</span>
                </span>
                <span class="text-gray-500 shrink-0 font-mono text-[10px]">{{ formatBytes(item.size_bytes) }}</span>
              </div>
            </template>
            <p v-else class="text-gray-500 py-1 italic text-xs">No storage data</p>
          </div>

          <p class="shrink-0 text-[10px] sm:text-[11px] text-gray-500 mt-1 truncate" :title="`${freeSpaceLabel} · ~${stats.perTrackSize} per track`">
            {{ freeSpaceLabel }} · ~{{ stats.perTrackSize }} per track
          </p>
        </div>

        <!-- Row 2: Audio Quality (3 cols) -->
        <div class="stat-card quality-distribution xl:col-span-3 bg-surface-dark rounded-xl border border-border-dark p-3 flex flex-col min-h-0 overflow-hidden">
          <h3 class="text-xs font-semibold text-ink mb-2 shrink-0">Audio Quality</h3>
          <div v-if="qualityData.length > 0" class="flex-1 min-h-0 space-y-2 overflow-y-auto custom-scrollbar">
            <div v-for="(item, i) in qualityData" :key="item.label" @click="handleQualityClick(item.label)" class="cursor-pointer hover:bg-white/5 rounded-lg px-1 -mx-1 py-0.5 transition-colors">
              <div class="flex justify-between text-[11px] mb-0.5">
                <span class="text-gray-300 truncate">{{ item.label }}</span>
                <span class="text-gray-500 shrink-0">{{ item.count.toLocaleString() }} tracks</span>
              </div>
              <div class="h-1.5 bg-gray-700 rounded-full overflow-hidden">
                <div
                  :class="[i === 0 ? 'bg-indigo-500' : i === 1 ? 'bg-blue-400' : 'bg-gray-500', 'h-full rounded-full']"
                  :style="{ width: (stats.totalTracks > 0 ? (item.count / stats.totalTracks * 100) : 0) + '%' }"
                ></div>
              </div>
            </div>
          </div>
          <div v-else class="flex-1 min-h-0 flex flex-col items-center justify-center text-gray-500 italic text-xs text-center">
            <span class="material-symbols-outlined text-3xl mb-1">graphic_eq</span>
            No downloads yet
          </div>
        </div>

        <!-- Row 2: Sources / Services (3 cols - D-05: name formatted centrally) -->
        <div class="stat-card service-distribution xl:col-span-3 bg-surface-dark rounded-xl border border-border-dark p-3 flex flex-col min-h-0 overflow-hidden">
          <h3 class="text-xs font-semibold text-ink mb-1 shrink-0">Sources</h3>
          <p class="text-[11px] text-gray-500 mb-2 shrink-0">Active account tracks / unique library tracks per service. Coverage overlaps; bars do not sum to 100%.</p>
          <div v-if="stats.services.length > 0" class="flex-1 min-h-0 space-y-2 overflow-y-auto custom-scrollbar">
            <div v-for="service in stats.services" :key="service.name">
              <div class="flex justify-between text-[11px] mb-0.5">
                <span class="text-ink truncate pr-2">{{ service.name }}</span>
                <span class="text-gray-500 shrink-0">{{ service.libraryCount.toLocaleString() }} / {{ service.percent }}%</span>
              </div>
              <div class="h-1.5 bg-gray-700 rounded-full overflow-hidden">
                <div :class="service.color" class="h-full rounded-full" :style="{ width: service.percent + '%' }"></div>
              </div>
            </div>
          </div>
          <div v-else class="flex-1 min-h-0 flex flex-col items-center justify-center text-gray-500 italic text-xs text-center">
            <span class="material-symbols-outlined text-3xl mb-1">hub</span>
            No sources connected
          </div>
        </div>

        <!-- Row 2: Download Queue (2 cols) -->
        <div class="stat-card queue-stats xl:col-span-2 bg-surface-dark rounded-xl border border-border-dark p-3 flex flex-col min-h-0 overflow-hidden">
          <h3 class="text-xs font-semibold text-ink mb-2 shrink-0">Download Queue</h3>
          <div v-if="queueStats" class="flex-1 min-h-0 space-y-1.5 text-[11px] overflow-y-auto custom-scrollbar">
            <div class="flex justify-between">
              <span class="text-gray-400">Queued</span>
              <span class="text-gray-200 font-mono">{{ queueStats.queued.toLocaleString() }}</span>
            </div>
            <div class="flex justify-between">
              <span class="text-blue-400">Downloading</span>
              <span class="text-blue-300 font-mono">{{ queueStats.downloading.toLocaleString() }}</span>
            </div>
            <div class="flex justify-between">
              <span class="text-gray-400">Completed</span>
              <span class="text-green-500 font-mono">+{{ queueStats.completed.toLocaleString() }} tracks</span>
            </div>
            <div class="flex justify-between">
              <span class="text-gray-400">Failed</span>
              <button v-if="queueStats.failed > 0" @click="goToFailed" class="text-red-400 hover:underline font-mono">{{ queueStats.failed.toLocaleString() }}</button>
              <span v-else class="text-gray-600 font-mono">0</span>
            </div>
            <div class="flex justify-between">
              <span class="text-gray-600">In the queue overall</span>
              <span class="text-gray-400 font-mono">{{ queueStats.total.toLocaleString() }}</span>
            </div>
          </div>
          <div v-else class="flex-1 min-h-0 flex items-center justify-center text-gray-500 italic text-xs">No queue data</div>
        </div>

        <!-- Row 2: Recent Activity (4 cols - expanded for title legibility after removing System Diagnostics) -->
        <div class="stat-card recent-activity xl:col-span-4 bg-surface-dark rounded-xl border border-border-dark p-3 flex flex-col min-h-0 overflow-hidden">
          <h3 class="text-xs font-semibold text-ink mb-2 shrink-0">Recent Activity</h3>
          <div v-if="recentActivity.length > 0" class="flex-1 min-h-0 space-y-1.5 overflow-y-auto custom-scrollbar">
            <div v-for="activity in recentActivity" :key="activity.id" class="flex items-center gap-2">
              <div :class="['w-6 h-6 rounded-full flex items-center justify-center shrink-0', activity.color]">
                <span class="material-symbols-outlined text-xs">{{ activity.icon }}</span>
              </div>
              <div class="min-w-0 flex-1">
                <p class="text-[11px] text-ink truncate">{{ activity.text }}</p>
                <p class="text-[10px] text-gray-500">{{ activity.time }}</p>
              </div>
            </div>
          </div>
          <div v-else class="flex-1 min-h-0 flex flex-col items-center justify-center text-center">
            <span class="material-symbols-outlined text-3xl text-gray-600 mb-1">history</span>
            <p class="text-sm text-gray-300 font-medium">No recent activity</p>
            <p class="text-[11px] text-gray-500 mt-0.5 mb-2">Activity from downloads and queue tasks will appear here.</p>
            <button @click="router.push('/queue')" class="px-3 py-1 text-xs bg-primary/20 text-primary hover:bg-primary/30 rounded-lg transition-colors">
              Go to Queue
            </button>
          </div>
        </div>

        <!-- Row 3: Metadata Quality (3 cols) -->
        <div class="stat-card metadata-quality xl:col-span-3 bg-surface-dark rounded-xl border border-border-dark p-3 flex flex-col min-h-0 overflow-hidden">
          <h3 class="text-xs font-semibold text-ink mb-2 shrink-0">Metadata Quality</h3>
          <div v-if="metadataStats" class="flex-1 min-h-0 flex gap-3 overflow-hidden">
            <div class="w-16 h-16 relative shrink-0 self-start">
              <svg viewBox="0 0 100 100" class="transform -rotate-90 w-full h-full">
                <circle cx="50" cy="50" r="40" fill="none" style="stroke: var(--surface-2)" stroke-width="10" />
                <circle cx="50" cy="50" r="40" fill="none" style="stroke: var(--accent)" stroke-width="10" stroke-linecap="round"
                  :stroke-dasharray="`${(metadataStats?.average_completeness || 0) * 2.51} 251`" />
              </svg>
              <div class="absolute inset-0 flex items-center justify-center">
                <p class="text-xs font-bold text-accent">{{ Math.round(metadataStats?.average_completeness || 0) }}%</p>
              </div>
            </div>
            <div class="flex-1 min-w-0 space-y-1 text-[11px]">
              <div class="flex justify-between">
                <span class="text-blue-500">With Art</span>
                <span>{{ metadataStats.total_tracks > 0 ? Math.round((metadataStats.with_art / metadataStats.total_tracks) * 100) : 0 }}%</span>
              </div>
              <div class="flex justify-between">
                <span class="text-teal-500">With Year</span>
                <span>{{ metadataStats.total_tracks > 0 ? Math.round((metadataStats.with_year / metadataStats.total_tracks) * 100) : 0 }}%</span>
              </div>
              <div class="flex justify-between">
                <span class="text-purple-500">With Genre</span>
                <span>{{ metadataStats.total_tracks > 0 ? Math.round((metadataStats.with_genre / metadataStats.total_tracks) * 100) : 0 }}%</span>
              </div>
              <div class="flex justify-between">
                <span class="text-amber-500">With ISRC</span>
                <span>{{ metadataStats.total_tracks > 0 ? Math.round((metadataStats.with_isrc / metadataStats.total_tracks) * 100) : 0 }}%</span>
              </div>
            </div>
          </div>
          <div v-else class="flex-1 min-h-0 flex items-center justify-center text-gray-500 italic text-xs">No metadata data</div>
        </div>

        <!-- Row 3: Lyrics Coverage (2 cols - D-04: reduced proportionally to its content) -->
        <div class="stat-card lyrics-coverage xl:col-span-2 bg-surface-dark rounded-xl border border-border-dark p-3 flex flex-col min-h-0 overflow-hidden">
          <h3 class="text-xs font-semibold text-ink mb-2 shrink-0">Lyrics Coverage</h3>
          <div v-if="lyricsStats" class="flex-1 min-h-0 flex flex-col justify-between overflow-hidden">
            <div>
              <div class="shrink-0 flex items-baseline gap-2 mb-1.5">
                <span class="text-xl font-bold text-ink">{{ lyricsStats.total_tracks > 0 ? Math.round((lyricsStats.with_lyrics / lyricsStats.total_tracks) * 100) : 0 }}%</span>
                <span class="text-[11px] text-gray-500 truncate">{{ lyricsStats.with_lyrics.toLocaleString() }} / {{ lyricsStats.total_tracks.toLocaleString() }} tracks</span>
              </div>
              <div class="shrink-0 h-1.5 bg-gray-700 rounded-full overflow-hidden mb-2">
                <div class="h-full bg-primary rounded-full transition-all duration-300" :style="{ width: (lyricsStats.total_tracks > 0 ? (lyricsStats.with_lyrics / lyricsStats.total_tracks) * 100 : 0) + '%' }"></div>
              </div>
              <div class="flex items-center justify-between gap-1 text-[10px] text-gray-500 flex-wrap">
                <span class="flex items-center gap-1"><span class="w-2 h-2 rounded bg-green-500 shrink-0"></span>{{ lyricsStats.synced_lyrics.toLocaleString() }} synced</span>
                <span class="flex items-center gap-1"><span class="w-2 h-2 rounded bg-yellow-500 shrink-0"></span>Missing {{ lyricsStats.total_tracks > 0 ? (lyricsStats.total_tracks - lyricsStats.with_lyrics).toLocaleString() : 0 }}</span>
              </div>
            </div>
            <button
              class="shrink-0 mt-2 py-1 text-[11px] text-primary hover:bg-primary/5 rounded-lg border border-primary/20 disabled:opacity-50 disabled:cursor-not-allowed"
              @click="fetchMissingLyrics"
              :disabled="isFetchingLyrics"
            >
              <span v-if="isFetchingLyrics" class="flex items-center justify-center gap-1">
                <span class="material-symbols-outlined text-sm animate-spin">sync</span>
                Fetching...
              </span>
              <span v-else>Fetch Missing Lyrics</span>
            </button>
          </div>
          <div v-else class="flex-1 min-h-0 flex items-center justify-center text-gray-500 italic text-xs">No lyrics data</div>
        </div>

        <!-- Row 3: Top Artists (2 cols) -->
        <div class="stat-card top-artists xl:col-span-2 bg-surface-dark rounded-xl border border-border-dark p-3 flex flex-col min-h-0 overflow-hidden">
          <h3 class="text-xs font-semibold text-ink mb-2 shrink-0">Top Artists</h3>
          <div v-if="stats.topArtists.length > 0" class="flex-1 min-h-0 space-y-1.5 overflow-y-auto custom-scrollbar">
            <div v-for="artist in stats.topArtists" :key="artist.name">
              <div class="flex justify-between text-[11px] mb-0.5">
                <span class="text-ink truncate pr-2">{{ artist.name }}</span>
                <span class="text-gray-500 shrink-0">{{ artist.tracks.toLocaleString() }} tracks</span>
              </div>
              <div class="h-1.5 bg-gray-700 rounded-full overflow-hidden">
                <div class="bg-primary h-full rounded-full" :style="{ width: artist.percent + '%' }"></div>
              </div>
            </div>
          </div>
          <div v-else class="flex-1 min-h-0 flex flex-col items-center justify-center text-gray-500 italic text-xs text-center">
            <span class="material-symbols-outlined text-3xl mb-1">person_search</span>
            No artists in library
          </div>
        </div>

        <!-- Row 3: Top Genres (2 cols) -->
        <div class="stat-card top-genres xl:col-span-2 bg-surface-dark rounded-xl border border-border-dark p-3 flex flex-col min-h-0 overflow-hidden">
          <h3 class="text-xs font-semibold text-ink mb-2 shrink-0">Top Genres</h3>
          <div v-if="stats.topGenres.length > 0" class="flex-1 min-h-0 space-y-1.5 overflow-y-auto custom-scrollbar">
            <div v-for="genre in stats.topGenres" :key="genre.name">
              <div class="flex justify-between text-[11px] mb-0.5">
                <span class="text-ink truncate pr-2">{{ genre.name }}</span>
                <span class="text-gray-500 shrink-0">{{ genre.tracks.toLocaleString() }} tracks</span>
              </div>
              <div class="h-1.5 bg-gray-700 rounded-full overflow-hidden">
                <div class="bg-primary h-full rounded-full" :style="{ width: genre.percent + '%' }"></div>
              </div>
            </div>
          </div>
          <div v-else class="flex-1 min-h-0 flex flex-col items-center justify-center text-gray-500 italic text-xs text-center">
            <span class="material-symbols-outlined text-3xl mb-1">category</span>
            No genres in library
          </div>
        </div>

        <!-- Row 3: Duplicates (3 cols) -->
        <div class="stat-card duplicates xl:col-span-3 bg-surface-dark rounded-xl border border-border-dark p-3 flex flex-col min-h-0 overflow-hidden" :class="{ 'opacity-60': duplicateStats === null }">
          <div class="flex items-center justify-between mb-1 shrink-0">
            <h3 class="text-xs font-semibold text-ink">Duplicates</h3>
            <span v-if="duplicateStats !== null && duplicateStats > 0" class="text-[10px] px-1.5 py-0.5 bg-amber-500/10 text-amber-400 rounded-full font-medium">Action needed</span>
          </div>
          <div class="flex-1 min-h-0 flex flex-col items-center justify-center">
            <p class="text-2xl font-bold text-gray-600 mb-0.5" :class="{ 'text-warning': duplicateStats && duplicateStats > 0 }">{{ duplicateStats !== null ? duplicateStats.toLocaleString() : '—' }}</p>
            <p class="text-[11px] text-gray-500 text-center">{{ duplicateStats === null ? 'Scanning...' : 'Extra tracks detected' }}</p>
          </div>
          <div class="shrink-0 flex gap-1.5 mt-2">
            <button :disabled="!duplicateStats" @click="goToDuplicates" :class="[duplicateStats ? 'bg-primary/20 text-primary hover:bg-primary/30 cursor-pointer' : 'bg-primary/5 text-primary/40 cursor-not-allowed']" class="flex-1 py-1 text-[11px] rounded-lg transition-colors">Review</button>
            <button @click="handleAutoResolveDuplicates" :disabled="isAutoResolving || !duplicateStats" title="Auto-resolve duplicates by keeping highest quality" class="flex-1 py-1 text-[11px] border border-border-dark text-gray-400 hover:text-ink rounded-lg transition-colors disabled:opacity-50 disabled:cursor-not-allowed">
              <span v-if="isAutoResolving" class="material-symbols-outlined text-xs animate-spin mr-1">sync</span>
              Auto-resolve
            </button>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
// FE-PERF-01: nombre explícito — el `include` de <KeepAlive> (App.vue /
// keepAliveViews.ts) filtra por `name`, y debe coincidir exactamente.
defineOptions({ name: 'DashboardView' })
import { ref, computed, onMounted, onUnmounted, onActivated, onDeactivated, watch } from 'vue'
import { useRouter } from 'vue-router'
import { useToast } from '@/composables/useToast'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import { getVersion } from '@tauri-apps/api/app'
import { downloadDir } from '@tauri-apps/api/path'
import { save as saveDialog } from '@tauri-apps/plugin-dialog'
// R13: unified confirm (previously the native plugin-dialog, outside the window).
import { confirm } from '@/composables/useToast'
import { toolsApi } from '@/api/tools'
import { libraryApi } from '@/api/library'
import { queueApi } from '@/api/queue'
import { accountsApi } from '@/api/accounts'
import { lyricsApi } from '@/api/lyrics'
import { dashboardApi } from '@/api/dashboard'
import { getStorageStats, type StorageStats } from '@/api/storage'
import { formatServiceName } from '@/composables/useGlobalTasks'
import type {
  LibraryStats, QueueStats, ServiceStatus, MetadataStats,
  LyricsStats, LibrarySnapshot,
  TopArtist, TopGenre, QualityBucket
} from '@/api/types'

const router = useRouter()
const toast = useToast()

// State
const appVersion = ref('')
const isRefreshing = ref(false)
const lastUpdated = ref('loading...')
const timeRange = ref('30d')
const loading = ref(true)
const error = ref<string | null>(null)

// Backend data
const libraryStats = ref<LibraryStats | null>(null)
const queueStats = ref<QueueStats | null>(null)
const serviceStatuses = ref<ServiceStatus[]>([])
const metadataStats = ref<MetadataStats | null>(null)
const lyricsStats = ref<LyricsStats | null>(null)
const snapshots = ref<LibrarySnapshot[]>([])
const storageData = ref<StorageStats | null>(null)
const topArtistsData = ref<TopArtist[]>([])
const topGenresData = ref<TopGenre[]>([])
const qualityData = ref<QualityBucket[]>([])
const duplicateStats = ref<number | null>(null)
const isFetchingLyrics = ref(false)
const isAutoResolving = ref(false)
const recentActivity = ref<{id: number, icon: string, color: string, text: string, time: string}[]>([])

/**
 * Bar color assigned by normalized service NAME, never by position: if the
 * backend reorders services (ORDER BY s.id), colors must not permute.
 * `formatServiceName` already normalizes the name to its canonical form,
 * so both paths land on the same key.
 */
function serviceColorFor(serviceName: string): string {
  const normalized = formatServiceName((serviceName || '').trim()).toLowerCase()
  const colors: Record<string, string> = {
    'spotify': 'bg-green-500',
    'qobuz': 'bg-blue-600',
    'tidal': 'bg-black',
    'deezer': 'bg-purple-500',
    'soundcloud': 'bg-orange-500',
    'apple music': 'bg-pink-500',
    'musicbrainz': 'bg-amber-500',
    'last.fm': 'bg-red-500',
  }
  return colors[normalized] ?? 'bg-gray-500'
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

function getDaysForTimeRange(range: string): number {
  switch (range) {
    case '7d': return 7
    case '30d': return 30
    case '1y': return 365
    case 'all': return 3650
    default: return 30
  }
}

function formatTimeAgo(dateStr: string): string {
  try {
    const d = new Date(dateStr)
    const now = new Date()
    const diffSec = Math.floor((now.getTime() - d.getTime()) / 1000)
    if (isNaN(diffSec) || diffSec < 0) return 'Just now'
    if (diffSec < 60) return 'Just now'
    if (diffSec < 3600) return `${Math.floor(diffSec / 60)}m ago`
    if (diffSec < 86400) return `${Math.floor(diffSec / 3600)}h ago`
    return `${Math.floor(diffSec / 86400)}d ago`
  } catch {
    return 'Recently'
  }
}

// Computed stats (combining backend data with defaults)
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
    activeDownloads: lib?.active_downloads ?? 0,
    streamingTracks: (lib?.total_tracks ?? 0) - (lib?.total_downloads ?? 0),
    downloadedPercent,
    storageUsed: storageData.value ? formatBytes(storageData.value.used_bytes) : '-- GB',
    storageAvailable: storageData.value ? formatBytes(storageData.value.available_bytes) : '-- GB',
    perTrackSize: (lib?.total_tracks ?? 0) > 0 && storageData.value
      ? formatBytes(storageData.value.used_bytes / lib!.total_tracks)
      : '—',
    services: serviceStatuses.value.map(s => {
      // Single denominator: unique library tracks (`COUNT(*) FROM tracks`,
      // see the library_stats VIEW in migrations/0085_alignment_audit.sql:213-218).
      // `COUNT(*) FROM library_entries` is NOT used because the same track can
      // be in several accounts (UNIQUE(account_id, track_id)) and would add up
      // to more than the unique tracks.
      const uniqueTracks = lib && lib.total_tracks > 0 ? lib.total_tracks : 0
      // library_count is the library entries of THE active account for that
      // service (service.rs:1230-1251), so a track present in two
      // services counts 1 in each. This measures coverage, not exclusive
      // allocation: percentages can overlap and do not add up to 100%.
      const libraryEntries = s.library_count > 0 ? s.library_count : 0
      const percent = uniqueTracks > 0 ? Math.round((libraryEntries / uniqueTracks) * 100) : 0
      return {
        name: formatServiceName(s.name),
        color: serviceColorFor(s.name),
        libraryCount: libraryEntries,
        uniqueTracks,
        percent
      }
    }),
    topArtists: topArtistsData.value.map((a, i, arr) => ({
      name: a.name,
      tracks: a.track_count,
      percent: arr[0]?.track_count > 0 ? Math.round((a.track_count / arr[0].track_count) * 100) : 0
    })),
    topGenres: topGenresData.value.map((g, i, arr) => ({
      name: g.name,
      tracks: g.count,
      percent: arr[0]?.count > 0 ? Math.round((g.count / arr[0].count) * 100) : 0
    }))
  }
})

// Growth chart data (initialized empty to avoid fictitious mock data)
const growthData = ref<{ label: string, total: number, downloaded: number }[]>([])

// `get_storage_stats` returns total_bytes = 0 when it cannot locate the disk
// holding the library (see storage.rs:36-59). Painting that 0 as free space
// claimed a full disk that was never measured.
const freeSpaceLabel = computed(() => {
  const storage = storageData.value
  if (!storage || storage.total_bytes <= 0) return 'Free space unavailable'
  return `${formatBytes(storage.available_bytes)} free on disk`
})

async function fetchRecentActivity() {
  try {
    const items = await queueApi.getQueue(undefined, 8)
    if (items && items.length > 0) {
      recentActivity.value = items.slice(0, 5).map(item => {
        let icon = 'download'
        let color = 'bg-blue-500/20 text-blue-400'
        let statusText = 'Downloaded'
        const status = (item.status || '').toLowerCase()
        if (status === 'downloading') {
          icon = 'sync'
          color = 'bg-blue-500/20 text-blue-400'
          statusText = 'Downloading'
        } else if (status === 'failed') {
          icon = 'error'
          color = 'bg-red-500/20 text-red-400'
          statusText = 'Failed'
        } else if (status === 'queued') {
          icon = 'schedule'
          color = 'bg-yellow-500/20 text-yellow-400'
          statusText = 'Queued'
        } else if (status === 'complete' || status === 'completed') {
          icon = 'check_circle'
          color = 'bg-green-500/20 text-green-400'
          statusText = 'Downloaded'
        }
        const title = item.title || item.target_title || 'Unknown track'
        const artist = item.artist || item.target_artist ? ` • ${item.artist || item.target_artist}` : ''
        const timeStr = item.completed_at || item.started_at || item.created_at
        const time = timeStr ? formatTimeAgo(timeStr) : 'Recently'
        return {
          id: item.id,
          icon,
          color,
          text: `${statusText}: ${title}${artist}`,
          time
        }
      })
    } else {
      recentActivity.value = []
    }
  } catch (e) {
    console.error('Failed to fetch recent activity:', e)
    recentActivity.value = []
  }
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

async function fetchData() {
  loading.value = true
  error.value = null

  try {
    // FE-PERF-04 (#51): los recuentos equivalentes del Dashboard van en UNA
    // lectura unificada (`get_dashboard_snapshot`): la vista `library_stats`
    // + los seis recuentos del snapshot + el historial + metadatos + letras.
    // Lo que queda fuera son agregados que el snapshot no cubre (cola,
    // servicios, disco, top artistas/géneros, calidad, duplicados).
    const [
      snapRead, qStats, services, storage,
      topArtists, topGenres, qualityList, dupeStats
    ] = await Promise.all([
      dashboardApi.getDashboardSnapshot(getDaysForTimeRange(timeRange.value)),
      queueApi.getQueueStats(),
      accountsApi.getServiceStatuses(),
      getStorageStats(),
      libraryApi.getTopArtists(5),
      libraryApi.getTopGenres(5).catch(() => []),
      libraryApi.getAudioQualityDistribution(),
      dashboardApi.getDuplicateStats().catch(() => 0) // Fallback inline for partial failures
    ])

    libraryStats.value = snapRead.stats
    queueStats.value = qStats
    serviceStatuses.value = services
    metadataStats.value = snapRead.metadata
    lyricsStats.value = snapRead.lyrics
    const snaps: LibrarySnapshot[] = snapRead.snapshots
    snapshots.value = snaps
    storageData.value = storage
    topArtistsData.value = topArtists
    topGenresData.value = topGenres
    qualityData.value = qualityList
    duplicateStats.value = dupeStats

    // Map snapshots to growthData or derive from real library statistics
    if (snaps && snaps.length > 0 && snaps.some((s: LibrarySnapshot) => s.total_tracks > 0)) {
      const maxTracks = Math.max(...snaps.map((s: LibrarySnapshot) => s.total_tracks), 1)
      growthData.value = snaps.map((s: LibrarySnapshot) => ({
        label: s.snapshot_date.split('-').slice(1).join('/'),
        total: Math.round((s.total_tracks / maxTracks) * 100),
        downloaded: Math.round((s.downloaded_tracks / maxTracks) * 100)
      }))
    } else if (snapRead.stats.total_tracks > 0) {
      const dlPct = Math.round((snapRead.stats.total_downloads / snapRead.stats.total_tracks) * 100)
      growthData.value = [
        { label: 'Current', total: 100, downloaded: dlPct }
      ]
    } else {
      growthData.value = []
    }

    await fetchRecentActivity()

    lastUpdated.value = 'just now'
  } catch (e) {
    console.error('Failed to fetch dashboard data:', e)
    error.value = e instanceof Error ? e.message : 'Failed to load data'
    lastUpdated.value = 'error'
  } finally {
    loading.value = false
  }
}

watch(timeRange, async (newRange) => {
  try {
    const snaps = await dashboardApi.getLibrarySnapshots(getDaysForTimeRange(newRange)).catch(() => [])
    if (snaps && snaps.length > 0 && snaps.some((s: LibrarySnapshot) => s.total_tracks > 0)) {
      const maxTracks = Math.max(...snaps.map((s: LibrarySnapshot) => s.total_tracks), 1)
      growthData.value = snaps.map((s: LibrarySnapshot) => ({
        label: s.snapshot_date.split('-').slice(1).join('/'),
        total: Math.round((s.total_tracks / maxTracks) * 100),
        downloaded: Math.round((s.downloaded_tracks / maxTracks) * 100)
      }))
    } else if (libraryStats.value && libraryStats.value.total_tracks > 0) {
      const dlPct = Math.round((libraryStats.value.total_downloads / libraryStats.value.total_tracks) * 100)
      growthData.value = [
        { label: 'Current', total: 100, downloaded: dlPct }
      ]
    } else {
      growthData.value = []
    }
  } catch (e) {
    console.error('Failed to update snapshots for timeRange:', e)
  }
})

async function refresh() {
  isRefreshing.value = true
  await fetchData()
  isRefreshing.value = false
}

function goToDuplicates() {
  router.push('/library?filter=duplicates')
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
    },
    services: stats.value.services.map(s => ({
      name: s.name,
      libraryEntries: s.libraryCount,
      uniqueTracks: s.uniqueTracks,
      libraryCoveragePercent: s.percent
    })),
    queueStatus: {
      queued: queueStats.value?.queued ?? 0,
      downloading: queueStats.value?.downloading ?? 0,
      completed: queueStats.value?.completed ?? 0,
      failed: queueStats.value?.failed ?? 0,
    },
    connectedServices: serviceStatuses.value.map(s => ({
      name: formatServiceName(s.name),
      connected: s.connected,
      email: s.account_email,
      libraryCount: s.library_count
    })),
    rawData: {
      libraryStats: libraryStats.value,
      queueStats: queueStats.value,
      serviceStatuses: serviceStatuses.value
    }
  }

  let target: string | null = null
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
    return
  }

  // Also copy to clipboard for easy sharing
  const textReport = `
=== Syncify Dashboard Report ===
Generated: ${new Date().toLocaleString()}

LIBRARY STATS
Total Tracks: ${stats.value.totalTracks.toLocaleString()}
Albums: ${stats.value.totalAlbums.toLocaleString()}
Artists: ${stats.value.totalArtists.toLocaleString()}
Playlists: ${stats.value.totalPlaylists.toLocaleString()}
Downloaded: ${stats.value.downloadedTracks.toLocaleString()} (${stats.value.downloadedPercent}%)
Streaming Only: ${stats.value.streamingTracks.toLocaleString()}

DOWNLOAD QUEUE
Queued: ${(queueStats.value?.queued ?? 0).toLocaleString()}
Downloading: ${(queueStats.value?.downloading ?? 0).toLocaleString()}
Completed: ${(queueStats.value?.completed ?? 0).toLocaleString()}
Failed: ${(queueStats.value?.failed ?? 0).toLocaleString()}

CONNECTED SERVICES
${serviceStatuses.value.map(s => `- ${formatServiceName(s.name)}: ${s.connected ? 'Connected' : 'Disconnected'} (${s.library_count.toLocaleString()} tracks)`).join('\n')}
`.trim()

  if (navigator.clipboard?.writeText) {
    navigator.clipboard.writeText(textReport).then(() => {
      console.log('Report copied to clipboard!')
    }).catch(() => {
      console.log('Clipboard copy failed, but file was downloaded')
    })
  }

  console.log('Dashboard report exported:', report)
}

function handleQualityClick(label: string) {
  router.push({ path: '/library', query: { filter: 'quality', quality: label } })
}

function goToFailed() {
  router.push({ path: '/downloads', query: { filter: 'failed' } })
}

async function fetchMissingLyrics() {
  if (isFetchingLyrics.value) return
  isFetchingLyrics.value = true
  try {
    const result = await lyricsApi.fetchMissingLyrics()
    toast.success(`Fetched ${result.fetched} lyrics`, `${result.skipped} skipped, ${result.failed} failed`)
    await fetchData()
  } catch (e) {
    console.error('Failed to fetch missing lyrics:', e)
    toast.error('Failed to fetch lyrics', String(e))
  } finally {
    isFetchingLyrics.value = false
  }
}

// FE-PERF-01: con Dashboard cacheado por <KeepAlive> ya no se relee en cada
// visita, y sin esto las cifras quedarian congeladas. Un cambio de biblioteca
// o de cola marca la vista como "stale" y las cifras se releen UNA vez por
// rafaga de cambios: al vuelo si la vista esta activa, o al volver a ella si
// estaba oculta. Navegar sin que nada cambie NO repite llamadas (criterio de
// #49). No altera QUE se lee (los agregados son carril de #51): solo cuando.
const eventBus = useEventBus()
const isDashboardActive = ref(true)
const dashboardStale = ref(false)
let staleRefreshTimer: ReturnType<typeof setTimeout> | null = null
let dashboardRefreshing = false

async function refreshDashboardData() {
  if (!isDashboardActive.value || dashboardRefreshing || !dashboardStale.value) return
  dashboardRefreshing = true
  dashboardStale.value = false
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
    staleRefreshTimer = setTimeout(() => {
      staleRefreshTimer = null
      void refreshDashboardData()
    }, 1500)
  }
}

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

  // FE-PERF-04 (#51): ya no hay `create_library_snapshot` previo — la lectura
  // unificada `get_dashboard_snapshot` escribe el snapshot del día dentro de
  // la misma llamada que trae los agregados.
  await fetchData()

  // Get app version
  try {
    appVersion.value = await getVersion()
  } catch (e) {
    console.error('Failed to get app version:', e)
    appVersion.value = 'unknown'
  }
})
</script>

<style scoped>
@keyframes spin {
  to { transform: rotate(360deg); }
}

.animate-spin {
  animation: spin 1s linear infinite;
}

.custom-scrollbar::-webkit-scrollbar {
  width: 6px;
}

.custom-scrollbar::-webkit-scrollbar-track {
  background: transparent;
}

.custom-scrollbar::-webkit-scrollbar-thumb {
  background-color: rgba(155, 155, 155, 0.3);
  border-radius: 3px;
}
</style>
