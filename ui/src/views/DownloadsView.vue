<template>
  <div class="downloads-page h-full flex flex-col bg-background-light dark:bg-background-dark overflow-hidden">
    
    <!-- Compact Page Header -->
    <div class="px-8 pt-6 pb-3 flex items-center justify-between shrink-0 flex-wrap gap-3">
      <div class="flex items-center gap-3">
        <div>
          <h1 class="text-2xl font-bold tracking-tight text-gray-900 dark:text-white">Downloads</h1>
          <p class="text-xs text-text-secondary">Track progress, control concurrency, and manage queue.</p>
        </div>
      </div>

      <!-- Status Pills, Concurrency & Queue Details Toggle -->
      <div class="flex items-center gap-2 flex-wrap">
        <!-- Active Pill -->
        <button 
          @click="viewFilter = 'active'"
          :class="['flex items-center gap-1.5 px-3 py-1.5 rounded-lg border text-xs font-semibold transition-all cursor-pointer shadow-xs', viewFilter === 'active' ? 'bg-primary/15 border-primary text-primary' : 'bg-white dark:bg-surface-dark border-gray-200 dark:border-border-dark text-gray-700 dark:text-gray-300 hover:bg-gray-50 dark:hover:bg-surface-highlight']"
          title="Filter active downloads"
        >
          <span class="material-symbols-outlined text-[15px] text-primary animate-spin-slow">sync</span>
          <span>Active:</span>
          <strong class="font-bold text-gray-900 dark:text-white">{{ queueStats?.active ?? queueStats?.downloading ?? activeDownloads.length }}</strong>
        </button>

        <!-- Queued Pill -->
        <button 
          @click="viewFilter = 'queued'"
          :class="['flex items-center gap-1.5 px-3 py-1.5 rounded-lg border text-xs font-semibold transition-all cursor-pointer shadow-xs', viewFilter === 'queued' ? 'bg-amber-500/15 border-amber-500 text-amber-500' : 'bg-white dark:bg-surface-dark border-gray-200 dark:border-border-dark text-gray-700 dark:text-gray-300 hover:bg-gray-50 dark:hover:bg-surface-highlight']"
          title="Filter queued tracks"
        >
          <span class="material-symbols-outlined text-[15px] text-amber-500">schedule</span>
          <span>Queued:</span>
          <strong class="font-bold text-gray-900 dark:text-white">{{ queueStats?.queued ?? queuedCount }}</strong>
        </button>

        <!-- Completed Pill -->
        <button 
          @click="viewFilter = 'completed'"
          :class="['flex items-center gap-1.5 px-3 py-1.5 rounded-lg border text-xs font-semibold transition-all cursor-pointer shadow-xs', viewFilter === 'completed' ? 'bg-success/15 border-success text-success' : 'bg-white dark:bg-surface-dark border-gray-200 dark:border-border-dark text-gray-700 dark:text-gray-300 hover:bg-gray-50 dark:hover:bg-surface-highlight']"
          title="Filter completed downloads"
        >
          <span class="material-symbols-outlined text-[15px] text-success">check_circle</span>
          <span>Completed:</span>
          <strong class="font-bold text-gray-900 dark:text-white">{{ totalCompletedCount }}</strong>
        </button>

        <!-- Failed Pill -->
        <button 
          @click="viewFilter = 'failed'"
          :class="['flex items-center gap-1.5 px-3 py-1.5 rounded-lg border text-xs font-semibold transition-all cursor-pointer shadow-xs', viewFilter === 'failed' ? 'bg-error/15 border-error text-error' : 'bg-white dark:bg-surface-dark border-gray-200 dark:border-border-dark text-gray-700 dark:text-gray-300 hover:bg-gray-50 dark:hover:bg-surface-highlight']"
          title="Filter failed downloads"
        >
          <span class="material-symbols-outlined text-[15px] text-error">cancel</span>
          <span>Failed:</span>
          <strong class="font-bold text-gray-900 dark:text-white">{{ totalFailedCount }}</strong>
        </button>

        <div class="h-5 w-px bg-gray-200 dark:bg-border-dark mx-1 hidden sm:block"></div>

        <!-- Concurrency Selector -->
        <div class="flex items-center gap-1 bg-white dark:bg-surface-dark px-2.5 py-1 rounded-lg border border-gray-200 dark:border-border-dark shadow-xs" title="Concurrent download threads">
          <span class="material-symbols-outlined text-[16px] text-primary mr-1">bolt</span>
          <span class="text-[11px] font-bold text-text-secondary mr-1">{{ currentConcurrency }} Threads</span>
          <button 
            v-for="t in [1, 2, 3, 4, 5, 6, 8, 10]" 
            :key="t"
            @click="setConcurrency(t)"
            :title="`Set ${t} concurrent download thread${t > 1 ? 's' : ''}`"
            :class="[
              'w-5 h-5 rounded text-[10px] font-bold transition-all flex items-center justify-center',
              currentConcurrency === t 
                ? 'bg-primary text-on-accent shadow-xs' 
                : 'text-gray-600 dark:text-gray-400 hover:bg-gray-100 dark:hover:bg-surface-highlight'
            ]"
          >
            {{ t }}
          </button>
        </div>

        <!-- Queue Details Toggle -->
        <button 
          @click="showQueueDetails = !showQueueDetails"
          :class="[
            'flex items-center gap-1 px-3 py-1.5 rounded-lg border text-xs font-semibold transition-all shadow-xs',
            showQueueDetails 
              ? 'bg-primary/10 border-primary/40 text-primary' 
              : 'bg-white dark:bg-surface-dark border-gray-200 dark:border-border-dark text-text-secondary hover:text-gray-900 dark:hover:text-white'
          ]"
          title="Toggle extended metrics and reconciliation audit panel"
        >
          <span class="material-symbols-outlined text-[16px]">tune</span>
          <span>Queue details</span>
          <span :class="['material-symbols-outlined text-[16px] transition-transform', showQueueDetails ? 'rotate-180' : '']">expand_more</span>
        </button>
      </div>
    </div>

    <!-- Downloads Control Bar: Progress, Fast Action Buttons, Tabs & Search -->
    <div class="downloads-toolbar mx-8 mb-3 p-3 rounded-2xl bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark shadow-xs flex flex-col gap-3 shrink-0">
      <!-- Top Row: Compact Global Progress & Frequent Operational Actions -->
      <div class="flex items-center justify-between gap-3 flex-wrap">
        <!-- Progress Summary & Micro Bar (Total Queue Progress) -->
        <div class="flex items-center gap-3 flex-1 min-w-[260px]">
          <div class="flex items-center gap-2 text-xs font-semibold text-gray-700 dark:text-gray-300 shrink-0">
            <span class="material-symbols-outlined text-[18px] text-primary">download</span>
            <span>Queue: <strong class="text-gray-900 dark:text-white">{{ totalCompletedCount }}</strong>/<strong class="text-gray-900 dark:text-white">{{ statsTotalCount }}</strong> completed</span>
            <span v-if="searchQuery.trim()" class="text-[11px] text-primary font-medium">
              ({{ matchingCount }} match)
            </span>
          </div>
          
          <div class="flex-1 max-w-xs relative h-2 bg-gray-200 dark:bg-gray-700 rounded-full overflow-hidden shrink-0" title="Overall Queue Progress">
            <div 
              class="h-full bg-gradient-to-r from-primary to-blue-400 rounded-full transition-all duration-300"
              :style="{ width: overallProgress + '%' }"
            ></div>
          </div>
          <span class="text-[11px] font-bold text-primary font-mono shrink-0">{{ Math.round(overallProgress) }}%</span>

          <!-- Preflight Exclusions Badge -->
          <div v-if="(queueStats?.skipped ?? 0) > 0 || (queueStats?.deduplicated ?? 0) > 0" class="hidden md:flex items-center gap-1 px-2 py-0.5 rounded-md bg-amber-500/10 text-amber-600 dark:text-amber-400 border border-amber-500/20 text-[11px] font-semibold" title="Excluded by preflight filter">
            <span class="material-symbols-outlined text-[13px]">filter_alt</span>
            <span>{{ (queueStats?.skipped ?? 0) + (queueStats?.deduplicated ?? 0) }} excluded</span>
          </div>
        </div>

        <!-- Frequent Primary Actions -->
        <div class="flex items-center gap-2 flex-wrap">
          <!-- Pause / Resume -->
          <button 
            @click="togglePause" 
            :disabled="isProcessing" 
            class="flex items-center gap-1.5 px-3 py-1.5 bg-gray-100 dark:bg-surface-highlight border border-gray-200 dark:border-border-dark hover:bg-gray-200 dark:hover:bg-gray-700 text-gray-700 dark:text-gray-200 rounded-lg text-xs font-semibold transition-colors disabled:opacity-50 disabled:cursor-not-allowed shadow-xs"
            :title="isPaused ? 'Resume all downloads' : 'Pause all downloads'"
          >
            <span class="material-symbols-outlined text-[16px]">{{ isPaused ? 'play_arrow' : 'pause' }}</span>
            <span>{{ isPaused ? 'Resume All' : 'Pause All' }}</span>
          </button>

          <!-- Cancel / Clear Queue -->
          <button 
            @click="clearPendingQueue" 
            :disabled="isProcessing || queuedCount === 0" 
            class="flex items-center gap-1.5 px-3 py-1.5 bg-gray-100 dark:bg-surface-highlight border border-gray-200 dark:border-border-dark hover:bg-gray-200 dark:hover:bg-gray-700 text-gray-700 dark:text-gray-200 rounded-lg text-xs font-semibold transition-colors disabled:opacity-50 disabled:cursor-not-allowed shadow-xs"
            title="Cancel queued downloads"
          >
            <span class="material-symbols-outlined text-[16px]">close</span>
            <span>Cancel</span>
          </button>

          <!-- Retry Failed -->
          <button
            @click="retryFailed"
            :disabled="isProcessing || totalFailedCount === 0"
            class="flex items-center gap-1.5 px-3 py-1.5 bg-amber-500/10 border border-amber-500/30 hover:bg-amber-500/20 text-amber-600 dark:text-amber-400 rounded-lg text-xs font-semibold transition-colors disabled:opacity-50 disabled:cursor-not-allowed shadow-xs"
            title="Retry failed downloads"
          >
            <span class="material-symbols-outlined text-[16px]">refresh</span>
            <span>Retry Failed</span>
          </button>

          <!-- #617: limpieza explícita de filas completadas cuyo fichero ya no existe -->
          <button
            @click="cleanMissingDownloadRows"
            :disabled="isProcessing"
            data-testid="clean-missing-rows"
            class="flex items-center gap-1.5 px-3 py-1.5 bg-error/10 border border-error/30 hover:bg-error/20 text-error rounded-lg text-xs font-semibold transition-colors disabled:opacity-50 disabled:cursor-not-allowed shadow-xs"
            title="Remove completed queue rows whose file no longer exists (files on disk and the downloads ledger are untouched)"
          >
            <span class="material-symbols-outlined text-[16px]">delete_sweep</span>
            <span>Clean rows without file</span>
          </button>
          <span
            v-if="missingRowsNotice"
            data-testid="missing-rows-notice"
            class="text-[11px] text-text-secondary"
          >{{ missingRowsNotice }}</span>

          <!-- Refresh Button -->
          <button 
            @click="fetchData" 
            :disabled="loading" 
            class="p-1.5 bg-gray-100 dark:bg-surface-highlight border border-gray-200 dark:border-border-dark hover:bg-gray-200 dark:hover:bg-gray-700 text-gray-700 dark:text-gray-300 rounded-lg transition-colors disabled:opacity-50 shadow-xs" 
            title="Refresh Queue"
          >
            <span :class="['material-symbols-outlined text-[16px]', loading ? 'animate-spin' : '']">refresh</span>
          </button>

          <!-- Secondary Menu Dropdown -->
          <div class="relative">
            <button 
              @click="showSecondaryMenu = !showSecondaryMenu" 
              class="flex items-center gap-1 px-2.5 py-1.5 bg-gray-100 dark:bg-surface-highlight border border-gray-200 dark:border-border-dark hover:bg-gray-200 dark:hover:bg-gray-700 text-gray-700 dark:text-gray-300 rounded-lg text-xs font-semibold transition-colors shadow-xs"
              title="More actions"
            >
              <span>More</span>
              <span class="material-symbols-outlined text-[16px]">more_vert</span>
            </button>

            <!-- Dropdown Menu (DSC-06: duplicate clear actions removed) -->
            <div
              v-if="showSecondaryMenu"
              class="absolute right-0 top-full mt-1 w-52 bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark rounded-xl shadow-xl z-30 py-1 overflow-hidden"
              @click="showSecondaryMenu = false"
            >
              <button
                @click="showDownloadFavoritesModal = true"
                :disabled="isProcessing"
                class="w-full flex items-center gap-2 px-3 py-2 text-xs font-semibold text-gray-700 dark:text-gray-200 hover:bg-gray-100 dark:hover:bg-surface-highlight transition-colors"
              >
                <span class="material-symbols-outlined text-[16px] text-red-500">favorite</span>
                Download Favorites
              </button>
              <div class="h-px bg-gray-200 dark:bg-border-dark my-1"></div>
              <button
                @click="showSettingsPanel = true"
                class="w-full flex items-center gap-2 px-3 py-2 text-xs font-semibold text-gray-700 dark:text-gray-200 hover:bg-gray-100 dark:hover:bg-surface-highlight transition-colors"
              >
                <span class="material-symbols-outlined text-[16px] text-primary">settings</span>
                Download Settings
              </button>
            </div>
          </div>
        </div>
      </div>

      <!-- Bottom Row: Filter Tabs & Search Bar -->
      <div class="flex items-center justify-between gap-3 flex-wrap">
        <!-- Filter Tabs -->
        <div class="flex items-center gap-1 bg-gray-100 dark:bg-surface-highlight p-1 rounded-xl border border-gray-200 dark:border-border-dark/60">
          <button 
            v-for="tab in filterTabs" 
            :key="tab.value"
            @click="viewFilter = tab.value"
            :class="[
              'flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-semibold transition-all',
              viewFilter === tab.value 
                ? 'bg-primary text-on-accent shadow-xs' 
                : 'text-gray-600 dark:text-gray-400 hover:text-gray-900 dark:hover:text-white hover:bg-white dark:hover:bg-surface-dark'
            ]"
          >
            <span class="material-symbols-outlined text-[15px]">{{ tab.icon }}</span>
            <span>{{ tab.label }}</span>
            <span :class="['px-1.5 py-0.2 rounded-full text-[10px] font-bold', viewFilter === tab.value ? 'bg-white/20 text-on-accent' : 'bg-gray-200 dark:bg-gray-700 text-gray-600 dark:text-gray-300']">
              {{ tab.count }}
            </span>
          </button>
        </div>
        
        <!-- Search Input -->
        <div class="relative flex-1 max-w-md min-w-[220px]">
          <span class="absolute left-3 top-1/2 -translate-y-1/2 text-gray-400 material-symbols-outlined text-[16px]">search</span>
          <input 
            v-model="searchQuery"
            type="text" 
            placeholder="Filter queue by title, artist, album or service..." 
            class="w-full pl-8 pr-8 py-1.5 bg-gray-50 dark:bg-surface-highlight border border-gray-200 dark:border-border-dark/70 rounded-xl text-xs text-gray-900 dark:text-white placeholder:text-gray-400 focus:outline-none focus:ring-2 focus:ring-primary focus:border-transparent transition-all"
          >
          <button 
            v-if="searchQuery" 
            @click="searchQuery = ''" 
            class="absolute right-2.5 top-1/2 -translate-y-1/2 text-gray-400 hover:text-gray-600 dark:hover:text-gray-200 p-0.5"
            title="Clear search"
          >
            <span class="material-symbols-outlined text-[14px]">close</span>
          </button>
        </div>
      </div>
    </div>

    <!-- Scrollable Content Area (DSC-01: unifies scroll so details panel does not push downloads offscreen) -->
    <div class="flex-1 overflow-y-auto custom-scrollbar px-8 pb-8 space-y-6">

      <!-- Collapsible Queue Details Panel (Reconciliation, Telemetry, Sidecars/Artifacts) -->
      <div v-show="showQueueDetails" class="space-y-2 transition-all">
        <!-- Reconciled Queue Audit Strip -->
        <div class="reconciliation-strip px-4 py-2 rounded-xl bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark shadow-xs flex items-center justify-between gap-3 text-xs flex-wrap">
          <div class="flex items-center gap-1.5 font-semibold text-text-secondary shrink-0">
            <span class="material-symbols-outlined text-[16px] text-primary">analytics</span>
            <span class="uppercase tracking-wider text-[10px]">Queue Reconciliation:</span>
          </div>
          <div class="flex items-center gap-3 flex-wrap text-text-secondary text-[11px]">
            <span title="Total tracks requested by user / selection">Selected: <strong class="text-gray-900 dark:text-white">{{ queueStats?.submitted ?? totalItemCount }}</strong></span>
            <span class="w-px h-3 bg-gray-200 dark:bg-border-dark"></span>
            <span title="Initial eligible tracks in queue">Eligible: <strong class="text-indigo-400">{{ queueStats?.initial_eligible_total ?? (queueStats?.submitted ?? totalItemCount) }}</strong></span>
            <span v-if="(queueStats?.skipped ?? 0) > 0" class="w-px h-3 bg-gray-200 dark:bg-border-dark"></span>
            <span v-if="(queueStats?.skipped ?? 0) > 0" title="Tracks with unresolvable or missing source">Missing sources: <strong class="text-amber-500">{{ queueStats?.skipped }}</strong></span>
            <span class="w-px h-3 bg-gray-200 dark:bg-border-dark"></span>
            <span title="Tracks currently in queued state">Queued: <strong class="text-amber-500">{{ queueStats?.queued ?? queuedCount }}</strong></span>
            <span class="w-px h-3 bg-gray-200 dark:bg-border-dark"></span>
            <span title="Tracks currently downloading concurrently">Active: <strong class="text-primary">{{ queueStats?.active ?? queueStats?.downloading ?? activeDownloads.length }}</strong></span>
            <span class="w-px h-3 bg-gray-200 dark:bg-border-dark"></span>
            <span title="Finished downloads in queue">Completed: <strong class="text-success">{{ queueStats?.completed ?? completedItemsCount }}</strong></span>
            <span class="w-px h-3 bg-gray-200 dark:bg-border-dark"></span>
            <span title="Failed downloads in queue">Failed: <strong class="text-error">{{ queueStats?.failed ?? failedItemsCount }}</strong></span>
            <span class="w-px h-3 bg-gray-200 dark:bg-border-dark"></span>
            <span title="Cancelled downloads in queue">Cancelled: <strong class="text-orange-400">{{ queueStats?.cancelled ?? 0 }}</strong></span>
            <span class="w-px h-3 bg-gray-200 dark:bg-border-dark"></span>
            <span title="Physical audio files saved on disk in downloads library">Physical Files: <strong class="text-emerald-400">{{ queueStats?.physical_files ?? queueStats?.downloads_count ?? completedItemsCount }}</strong></span>
          </div>
        </div>

        <!-- Live Telemetry & Generated Artifacts Bar -->
        <div class="telemetry-bar px-4 py-2.5 rounded-xl bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark shadow-xs flex items-center justify-between gap-4 flex-wrap">
          <!-- Speed & ETA & Health -->
          <div class="flex items-center gap-5 flex-wrap">
            <!-- Live Speed / Throughput -->
            <div class="flex items-center gap-2">
              <span class="material-symbols-outlined text-[18px] text-blue-500">speed</span>
              <div>
                <div class="flex items-center gap-1">
                  <span class="text-[9px] font-bold text-text-secondary uppercase tracking-wider block leading-none">Throughput</span>
                  <span v-if="activeDownloads.length > 0 && !isPaused" class="px-1 py-0.2 rounded text-[8px] font-bold bg-blue-500/15 text-blue-400">LIVE</span>
                </div>
                <span class="text-xs font-extrabold text-gray-900 dark:text-white font-mono leading-tight">{{ formattedThroughput }}</span>
              </div>
            </div>

            <div class="w-px h-6 bg-gray-200 dark:bg-border-dark"></div>

            <!-- Estimated Time Remaining (ETA) -->
            <div class="flex items-center gap-2">
              <span class="material-symbols-outlined text-[18px] text-purple-400">timer</span>
              <div>
                <span class="text-[9px] font-bold text-text-secondary uppercase tracking-wider block leading-none">Est. Time Remaining</span>
                <span class="text-xs font-extrabold text-gray-900 dark:text-white font-mono leading-tight">{{ formattedEta }}</span>
              </div>
            </div>

            <div class="w-px h-6 bg-gray-200 dark:bg-border-dark"></div>

            <!-- Success Rate -->
            <div class="flex items-center gap-2">
              <span class="material-symbols-outlined text-[18px] text-emerald-400">verified</span>
              <div>
                <span class="text-[9px] font-bold text-text-secondary uppercase tracking-wider block leading-none">Success Rate</span>
                <span class="text-xs font-extrabold leading-tight" :class="successRate >= 90 ? 'text-emerald-500 dark:text-emerald-400' : (successRate >= 75 ? 'text-amber-500' : 'text-error')">
                  {{ successRate }}%
                </span>
              </div>
            </div>
          </div>

          <!-- Right: Generated Artifacts / Sidecars Counters -->
          <div class="flex items-center gap-2 flex-wrap">
            <span class="text-[10px] font-bold text-text-secondary uppercase tracking-wider mr-1">Generated Artifacts:</span>

            <div class="flex items-center gap-1 px-2.5 py-1 rounded bg-gray-50 dark:bg-elevated border border-gray-200 dark:border-border-dark/70 text-xs" title="Audio Tracks Generated (FLAC/MP3)">
              <span class="material-symbols-outlined text-[14px] text-primary">audiotrack</span>
              <span class="text-text-secondary text-[11px]">Audio</span>
              <span class="font-bold font-mono text-primary text-[11px]">{{ artifactCounters.audio }}</span>
            </div>

            <div class="flex items-center gap-1 px-2.5 py-1 rounded bg-gray-50 dark:bg-elevated border border-gray-200 dark:border-border-dark/70 text-xs" title="Synced Lyrics Sidecars (.lrc)">
              <span class="material-symbols-outlined text-[14px] text-amber-500">lyrics</span>
              <span class="text-text-secondary text-[11px]">LRC</span>
              <span class="font-bold font-mono text-amber-500 text-[11px]">{{ artifactCounters.lrc }}</span>
            </div>

            <div class="flex items-center gap-1 px-2.5 py-1 rounded bg-gray-50 dark:bg-elevated border border-gray-200 dark:border-border-dark/70 text-xs" title="Album Artwork Covers">
              <span class="material-symbols-outlined text-[14px] text-pink-500">image</span>
              <span class="text-text-secondary text-[11px]">Covers</span>
              <span class="font-bold font-mono text-pink-500 text-[11px]">{{ artifactCounters.covers }}</span>
            </div>

            <div class="flex items-center gap-1 px-2.5 py-1 rounded bg-gray-50 dark:bg-elevated border border-gray-200 dark:border-border-dark/70 text-xs" title="Digital Booklets Sidecars (.pdf)">
              <span class="material-symbols-outlined text-[14px] text-cyan-500">menu_book</span>
              <span class="text-text-secondary text-[11px]">Booklets</span>
              <span class="font-bold font-mono text-cyan-500 text-[11px]">{{ artifactCounters.booklets }}</span>
            </div>
          </div>
        </div>
      </div>

      <!-- Download Jobs Panel (D08, spec #111 / issue #120) -->
      <DownloadJobPanel
        :jobs="downloadJobs"
        :progress="jobProgress"
        :account-labels="jobAccountLabels"
        :busy="jobActionBusy || jobsClearing"
        :clearing="jobsClearing"
        @cancel="handleCancelJob"
        @retry="handleRetryJob"
        @clear="handleClearFinishedJobs"
      />

      <!-- Active Downloads Section -->
      <div v-if="(viewFilter === 'all' || viewFilter === 'active') && (filteredActiveDownloads.length > 0 || !searchQuery)" class="active-downloads">
        <div class="flex items-center justify-between mb-3 flex-wrap gap-2">
          <div class="flex items-center gap-2.5">
            <h2 class="text-base font-bold text-gray-900 dark:text-white">Active Downloads</h2>
            <span class="px-2 py-0.5 rounded-full bg-primary/10 text-primary text-xs font-bold">{{ filteredActiveDownloads.length }}</span>
            <span v-if="activeDownloads.length > 0" class="text-xs text-text-secondary font-mono">
              (Batch: {{ activeBatchProgress }}%)
            </span>
          </div>
          <div v-if="activeDownloads.length > 0" class="flex items-center gap-2 text-xs text-text-secondary">
            <span class="text-[11px] font-mono text-primary font-bold">{{ formattedThroughput }}</span>
            <span>•</span>
            <span class="text-[11px] font-mono text-purple-400 font-bold">ETA: {{ formattedEta }}</span>
          </div>
        </div>
        
        <div class="flex flex-col gap-3">
          <!-- Error: without data we cannot claim the queue is empty -->
          <div
            v-if="loadError"
            class="rounded-xl bg-red-50 dark:bg-surface-dark border border-red-200 dark:border-red-500/40 p-6 text-center flex flex-col items-center"
            data-testid="downloads-load-error"
          >
            <span class="material-symbols-outlined text-3xl text-error mb-2">cloud_off</span>
            <p class="text-sm font-semibold text-gray-900 dark:text-white mb-1">Could not load the download queue</p>
            <p class="text-xs text-text-secondary mb-4">{{ loadError }}</p>
            <button
              @click="fetchData"
              class="px-3 py-1.5 bg-error text-white rounded-lg text-xs font-semibold flex items-center gap-1.5"
            >
              <span class="material-symbols-outlined text-sm">refresh</span>
              Retry
            </button>
          </div>

          <!-- Empty state when no active downloads -->
          <div
            v-else-if="filteredActiveDownloads.length === 0"
            class="rounded-xl bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark p-6 text-center"
          >
            <span class="material-symbols-outlined text-3xl text-gray-300 dark:text-gray-600 mb-1">cloud_done</span>
            <p class="text-xs text-text-secondary">No active downloads running</p>
          </div>
          
          <!-- Active Download Items -->
          <div 
            v-for="item in filteredActiveDownloads" 
            :key="item.id"
            :data-testid="`active-download-${item.id}`"
            class="download-item relative overflow-hidden rounded-xl bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark p-4 shadow-sm"
          >
            <div class="flex items-center gap-4">
              <!-- Album Art -->
              <TrackCover
                :src="item.coverUrl"
                :item-id="item.id"
                :alt="item.album || item.title"
                size-class="w-14 h-14"
                rounded="rounded-lg"
                icon="album"
              />
              
              <!-- Track Info -->
              <div class="flex-1 min-w-0">
                <div class="flex items-center gap-2.5 mb-1">
                  <h3 class="text-sm font-semibold text-gray-900 dark:text-white truncate">{{ item.title }}</h3>
                  <span :class="['px-2 py-0.5 rounded text-[10px] font-bold uppercase', item.serviceBadgeClass]">{{ item.service }}</span>
                  <span :class="['px-2 py-0.5 rounded text-[10px] font-bold', item.qualityBadgeClass]">{{ item.quality }}</span>
                </div>
                <p class="text-xs text-text-secondary truncate mb-2">{{ item.artist }} • {{ item.album }}</p>

                <!-- D08: resolved account and requested/delivered quality per row -->
                <p class="text-[11px] text-text-secondary truncate mb-2" data-testid="queue-row-account-quality">
                  <span class="material-symbols-outlined text-[12px] align-middle">manage_accounts</span>
                  {{ item.accountLabel }}
                  <span class="mx-1 text-gray-300 dark:text-gray-600">·</span>
                  Requested: <strong class="text-gray-700 dark:text-gray-300">{{ item.requestedQualityLabel }}</strong>
                  <span class="mx-1 text-gray-300 dark:text-gray-600">·</span>
                  Delivered: <strong class="text-gray-700 dark:text-gray-300">{{ item.deliveredQualityLabel || 'pending' }}</strong>
                </p>
                
                <!-- Individual Progress Bar -->
                <div class="item-progress">
                  <div class="flex items-center gap-3 mb-1">
                    <div class="flex-1 h-2 bg-gray-200 dark:bg-gray-700 rounded-full overflow-hidden relative">
                      <!-- Determinate progress bar if percentage is calculable -->
                      <div 
                        v-if="item.percent !== null && item.percent !== undefined" 
                        class="h-full bg-primary rounded-full transition-all duration-200" 
                        :style="{ width: Math.min(100, Math.max(0, item.percent)) + '%' }"
                      ></div>
                      <!-- Indeterminate shimmer animation if Content-Length missing -->
                      <div 
                        v-else 
                        class="h-full w-full bg-gradient-to-r from-primary/30 via-primary to-primary/30 rounded-full animate-pulse"
                      ></div>
                    </div>
                    <span v-if="item.percent !== null && item.percent !== undefined" class="text-xs font-bold text-primary w-12 text-right font-mono">
                      {{ Math.round(item.percent) }}%
                    </span>
                    <span v-else class="text-xs font-bold text-primary/70 w-12 text-right font-mono">
                      -- %
                    </span>
                  </div>
                  <div class="flex items-center justify-between text-[10px] text-text-secondary">
                    <span v-if="item.totalBytes">
                      {{ formatBytes(item.bytesDownloaded) }} / {{ formatBytes(item.totalBytes) }} • {{ formatSpeed(item.instantKbps || throughputKbps) }}
                    </span>
                    <span v-else-if="item.bytesDownloaded > 0">
                      {{ formatBytes(item.bytesDownloaded) }} downloaded • {{ formatSpeed(item.instantKbps || throughputKbps) }}
                    </span>
                    <span v-else>
                      {{ getActivePhaseLabel(item) }}
                    </span>
                    <span class="flex items-center gap-1 text-primary font-medium">
                      <span class="material-symbols-outlined text-[13px] animate-spin">sync</span>
                      <span class="truncate max-w-[220px]">{{ getActivePhaseLabel(item) }}</span>
                    </span>
                  </div>
                </div>
              </div>
              
              <!-- Action Buttons -->
              <div class="flex flex-col items-center gap-1 shrink-0">
                <button
                  disabled
                  class="p-2 text-gray-300 dark:text-gray-600 rounded-lg cursor-not-allowed"
                  data-testid="active-cancel-disabled"
                  title="Terminará la actual: the active download will finish; only queued rows can be cancelled"
                >
                  <span class="material-symbols-outlined text-[20px]">close</span>
                </button>
                <span class="text-[9px] text-text-secondary leading-tight text-center max-w-[64px]">Active will finish</span>
              </div>
            </div>
          </div>
        </div>
      </div>

      <!-- Up Next (Queue) Section with High-Performance Virtual Scrolling -->
      <div v-if="(viewFilter === 'all' || viewFilter === 'queued')" class="queue-section">
        <div class="flex items-center justify-between mb-3 flex-wrap gap-2">
          <div class="flex items-center gap-2.5">
            <h2 class="text-base font-bold text-gray-900 dark:text-white">Up Next</h2>
            <span class="px-2 py-0.5 rounded-full bg-gray-100 dark:bg-surface-highlight text-text-secondary text-xs font-bold">
              {{ filteredQueueItems.length.toLocaleString() }}
            </span>
            <span v-if="filteredQueueItems.length > 0" class="text-xs text-text-secondary font-mono">
              (Virtual Window: {{ virtualStartIndex + 1 }} - {{ Math.min(virtualEndIndex, filteredQueueItems.length) }})
            </span>
          </div>

          <div class="flex items-center gap-3">
            <!-- Jump to Position Widget for Mass Queues -->
            <div v-if="filteredQueueItems.length > 50" class="flex items-center gap-1 text-xs text-text-secondary">
              <span>Jump to #</span>
              <input 
                v-model.number="jumpPositionInput" 
                @keyup.enter="jumpToPosition"
                type="number" 
                min="1" 
                :max="filteredQueueItems.length" 
                placeholder="Track #" 
                class="w-16 px-2 py-1 bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark rounded-md text-xs text-gray-900 dark:text-white focus:outline-none focus:ring-1 focus:ring-primary"
              >
              <button @click="jumpToPosition" class="px-2 py-1 bg-gray-100 dark:bg-surface-highlight hover:bg-gray-200 dark:hover:bg-gray-700 rounded-md font-medium text-xs transition-colors">Go</button>
            </div>

            <button @click="clearPendingQueue" :disabled="isProcessing || filteredQueueItems.length === 0" class="text-xs font-semibold text-primary hover:text-primary-hover transition-colors disabled:opacity-50 disabled:cursor-not-allowed">Clear All</button>
            <button @click="pauseAll" :disabled="isProcessing" class="text-xs font-semibold text-text-secondary hover:text-gray-900 dark:text-white transition-colors disabled:opacity-50 disabled:cursor-not-allowed">Pause All</button>
          </div>
        </div>
        
        <!-- Virtual Scroller Container for 10,000+ Items -->
        <div class="border border-gray-200 dark:border-border-dark rounded-xl bg-white dark:bg-surface-dark overflow-hidden shadow-sm">
          <div v-if="filteredQueueItems.length === 0" class="p-8 text-center text-text-secondary text-xs">
            <span class="material-symbols-outlined text-3xl text-gray-300 dark:text-gray-600 mb-1">queue_music</span>
            <p>No tracks queued in Up Next</p>
          </div>

          <div 
            v-else
            ref="queueContainerRef" 
            @scroll="onQueueScroll"
            class="max-h-[520px] overflow-y-auto custom-scrollbar relative"
            style="contain: strict;"
          >
            <!-- Virtual scroll spacer -->
            <div :style="{ height: totalVirtualHeight + 'px', position: 'relative', width: '100%' }">
              <!-- Rendered visible items window -->
              <div :style="{ transform: `translateY(${virtualOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }">
                <div 
                  v-for="item in visibleQueueItems" 
                  :key="item.id"
                  :style="{ height: ROW_HEIGHT + 'px' }"
                  draggable="true"
                  @dragstart="onDragStart(item.absoluteIndex)"
                  @dragover="onDragOver"
                  @drop="onDrop(item.absoluteIndex)"
                  class="queue-item flex items-center gap-3.5 px-4 border-b border-gray-100 dark:border-border-dark/50 last:border-0 hover:bg-gray-50 dark:hover:bg-surface-highlight/30 transition-colors group cursor-grab active:cursor-grabbing select-none"
                >
                  <!-- Drag Handle -->
                  <span class="material-symbols-outlined text-[16px] text-gray-300 dark:text-gray-600 group-hover:text-gray-400 cursor-grab shrink-0">drag_indicator</span>
                  
                  <!-- Queue Position -->
                  <span class="text-xs text-gray-400 w-10 text-right font-mono font-medium shrink-0">{{ item.absoluteIndex + 1 }}</span>
                  
                  <!-- Album Art (compact) -->
                  <TrackCover
                    :src="item.coverUrl"
                    :item-id="item.id"
                    :alt="item.album || item.title"
                    size-class="w-9 h-9"
                  />
                  
                  <!-- Track Info -->
                  <div class="flex-1 min-w-0">
                    <p class="text-xs font-semibold text-gray-900 dark:text-white truncate">{{ item.title }}</p>
                    <p class="text-[11px] text-text-secondary truncate" data-testid="queue-row-account-quality">
                      {{ item.artist }} • {{ item.album }}
                      <span class="mx-1 text-gray-300 dark:text-gray-600">·</span>
                      {{ item.accountLabel }}
                      <span class="mx-1 text-gray-300 dark:text-gray-600">·</span>
                      Requested {{ item.requestedQualityLabel }}
                    </p>
                  </div>
                  
                  <!-- Service Badge (small) -->
                  <span :class="['px-2 py-0.5 rounded text-[9px] font-bold uppercase shrink-0', item.serviceBadgeClass]">{{ item.service }}</span>
                  
                  <!-- Status Badge -->
                  <span class="px-2 py-0.5 rounded-full text-[9px] font-bold bg-gray-100 dark:bg-surface-highlight text-text-secondary uppercase tracking-wide shrink-0">Queued</span>
                  
                  <!-- Remove Button -->
                  <button @click.stop="removeQueueItem(item.id)" class="opacity-0 group-hover:opacity-100 p-1.5 text-gray-400 hover:text-error hover:bg-error/10 rounded-md transition-all shrink-0" title="Remove from queue">
                    <span class="material-symbols-outlined text-[16px]">close</span>
                  </button>
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>

      <!-- Completed Downloads Section (Collapsible + Windowed) -->
      <div v-if="(viewFilter === 'all' || viewFilter === 'completed')" class="completed-section">
        <div class="flex items-center justify-between mb-3">
          <button @click="showCompleted = !showCompleted" class="flex items-center gap-2.5 group">
            <span :class="['material-symbols-outlined text-[18px] text-gray-400 transition-transform', showCompleted ? 'rotate-0' : '-rotate-90']">expand_more</span>
            <h2 class="text-base font-bold text-gray-900 dark:text-white group-hover:text-primary transition-colors">Completed</h2>
            <span class="px-2 py-0.5 rounded-full bg-success/10 text-success text-xs font-bold">{{ searchQuery.trim() ? filteredCompletedItems.length : totalCompletedCount }}</span>
          </button>
          <button @click="clearCompleted" :disabled="totalCompletedCount === 0 || isProcessing" class="text-xs font-semibold text-text-secondary hover:text-error transition-colors disabled:opacity-50">Clear All</button>
        </div>

        <Transition name="collapse">
          <div v-if="showCompleted" class="border border-gray-200 dark:border-border-dark rounded-xl bg-white dark:bg-surface-dark overflow-hidden shadow-sm">
            <div v-if="filteredCompletedItems.length === 0" class="p-6 text-center text-text-secondary text-xs">
              <p>No completed downloads yet</p>
            </div>

            <!-- Completed Items (compact windowed list) -->
            <div v-else class="divide-y divide-gray-100 dark:divide-border-dark/50 max-h-[380px] overflow-y-auto custom-scrollbar">
              <div
                v-for="item in visibleCompletedSlice"
                :key="item.id"
                class="flex flex-col"
              >
                <div class="completed-item flex items-center gap-3.5 px-4 py-2.5 hover:bg-gray-50 dark:hover:bg-surface-highlight/30 transition-colors group">
                  <!-- Album Art (36x36) -->
                  <TrackCover
                    :src="item.coverUrl"
                    :item-id="item.id"
                    :alt="item.album || item.title"
                    size-class="w-9 h-9"
                  />

                  <!-- Track Info -->
                  <div class="flex-1 min-w-0">
                    <p class="text-xs font-semibold text-gray-900 dark:text-white truncate">{{ item.title }}</p>
                    <p class="text-[11px] text-text-secondary truncate" data-testid="queue-row-account-quality">
                      {{ item.artist }}
                      <span class="mx-1 text-gray-300 dark:text-gray-600">·</span>
                      {{ item.accountLabel }}
                      <span class="mx-1 text-gray-300 dark:text-gray-600">·</span>
                      Requested {{ item.requestedQualityLabel }}
                      <span class="mx-1 text-gray-300 dark:text-gray-600">·</span>
                      Delivered {{ item.effectiveQualityLabel }}
                    </p>
                  </div>

                  <!-- Badges -->
                  <span :class="['px-1.5 py-0.5 rounded text-[9px] font-bold uppercase shrink-0', item.serviceBadgeClass]">{{ item.service }}</span>
                  <span :class="['px-1.5 py-0.5 rounded text-[9px] font-bold shrink-0', item.qualityBadgeClass]">{{ item.quality }}</span>

                  <!-- Completion Time -->
                  <span class="text-xs text-text-secondary w-20 text-right shrink-0">{{ item.completedAt }}</span>

                  <!-- Success Icon -->
                  <span class="material-symbols-outlined text-[18px] text-success shrink-0">check_circle</span>
                  
                  <!-- Actions -->
                  <div class="flex items-center gap-1 shrink-0">
                    <button 
                      @click="toggleItemDetails(item.id)" 
                      :class="['p-1 rounded transition-colors', expandedItemDetails.has(item.id) ? 'text-primary bg-primary/10' : 'text-gray-400 hover:text-primary opacity-0 group-hover:opacity-100']" 
                      title="Phase Timings & Timeline"
                    >
                      <span class="material-symbols-outlined text-[16px]">info</span>
                    </button>
                    <button 
                      @click="showInFolder(item.trackId)" 
                      :disabled="!item.trackId"
                      :class="['p-1 rounded transition-colors opacity-0 group-hover:opacity-100', item.trackId ? 'text-gray-400 hover:text-primary' : 'text-gray-600 opacity-50 cursor-not-allowed']" 
                      title="Show in Folder"
                    >
                      <span class="material-symbols-outlined text-[16px]">folder_open</span>
                    </button>
                    <button @click="removeQueueItem(item.id)" class="opacity-0 group-hover:opacity-100 p-1 text-gray-400 hover:text-error rounded transition-colors" title="Remove from List">
                      <span class="material-symbols-outlined text-[16px]">close</span>
                    </button>
                  </div>
                </div>

                <!-- Expandable Phase Timings & Timeline Panel -->
                <div v-if="expandedItemDetails.has(item.id)" class="px-4 py-3 bg-gray-50/70 dark:bg-surface-highlight/20 border-t border-gray-100 dark:border-border-dark text-xs space-y-2.5">
                  <!-- Quality & Provider Decision Details -->
                  <div class="quality-decision-box p-2.5 rounded-lg bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark space-y-1.5" :aria-label="`Quality decision for ${item.title}`">
                    <div class="text-[11px] font-semibold text-gray-800 dark:text-gray-200 flex items-center gap-1.5">
                      <span class="material-symbols-outlined text-[15px] text-primary">verified</span>
                      <span>Quality & Provider Decision:</span>
                    </div>
                    <div class="grid grid-cols-1 sm:grid-cols-2 gap-x-4 gap-y-1 text-[11px]">
                      <div>
                        <span class="text-text-secondary">Requested:</span> 
                        <strong class="text-gray-900 dark:text-white ml-1">{{ item.requestedQualityLabel }}</strong>
                      </div>
                      <div>
                        <span class="text-text-secondary">Account:</span>
                        <strong class="text-gray-900 dark:text-white ml-1">{{ item.accountLabel }}</strong>
                      </div>
                      <div v-if="item.originalService && item.originalService.toLowerCase() !== item.service.toLowerCase()">
                        <span class="text-text-secondary">Original source:</span> 
                        <strong class="text-gray-900 dark:text-white capitalize ml-1">{{ formatServiceName(item.originalService) }}</strong>
                      </div>
                      <div v-if="item.providerFallbackUsed">
                        <span class="text-text-secondary">Provider selected:</span> 
                        <strong class="text-primary capitalize ml-1">{{ formatServiceName(item.service) }}</strong>
                      </div>
                      <div v-else>
                        <span class="text-text-secondary">Provider:</span> 
                        <strong class="text-gray-900 dark:text-white capitalize ml-1">{{ formatServiceName(item.service) }}</strong>
                      </div>
                      <div>
                        <span class="text-text-secondary">{{ item.qualityFallbackUsed ? 'Received:' : 'Quality:' }}</span> 
                        <strong class="text-gray-900 dark:text-white ml-1">{{ item.effectiveQualityLabel }}</strong>
                      </div>
                      <div>
                        <span class="text-text-secondary">Result:</span> 
                        <strong :class="item.resultClass" class="ml-1">{{ item.resultLabel }}</strong>
                      </div>
                      <div v-if="item.decisionReason" class="col-span-full">
                        <span class="text-text-secondary">Reason:</span> 
                        <span class="text-gray-700 dark:text-gray-300 font-mono ml-1">{{ item.decisionReason }}</span>
                      </div>
                    </div>
                  </div>

                  <div class="flex items-center justify-between font-semibold text-gray-700 dark:text-gray-300">
                    <span>Phase Execution & Timings</span>
                    <span v-if="item.phaseTimings?.total_duration_ms" class="text-text-secondary font-mono">
                      Total: {{ formatDurationMs(item.phaseTimings.total_duration_ms) }}
                    </span>
                  </div>
                  <div v-if="item.phaseTimings" class="grid grid-cols-2 sm:grid-cols-3 gap-2 text-[11px]">
                    <div class="p-1.5 rounded bg-white dark:bg-surface-dark border border-gray-100 dark:border-border-dark">
                      <span class="text-text-secondary block">Transfer</span>
                      <span class="font-mono font-medium">{{ formatDurationMs(item.phaseTimings.transfer_ms) }} {{ item.phaseTimings.throughput_mibps ? '(' + item.phaseTimings.throughput_mibps.toFixed(1) + ' MiB/s)' : '' }}</span>
                    </div>
                    <div class="p-1.5 rounded bg-white dark:bg-surface-dark border border-gray-100 dark:border-border-dark">
                      <span class="text-text-secondary block">Validation</span>
                      <span class="font-mono font-medium">{{ formatDurationMs(item.phaseTimings.validate_audio_ms) }}</span>
                    </div>
                    <div class="p-1.5 rounded bg-white dark:bg-surface-dark border border-gray-100 dark:border-border-dark">
                      <span class="text-text-secondary block">Metadata</span>
                      <span class="font-mono font-medium">{{ formatDurationMs(item.phaseTimings.metadata_duration_ms) }}</span>
                    </div>
                    <div class="p-1.5 rounded bg-white dark:bg-surface-dark border border-gray-100 dark:border-border-dark">
                      <span class="text-text-secondary block">Lyrics</span>
                      <span class="font-mono font-medium">{{ formatDurationMs(item.phaseTimings.lyrics_duration_ms) }}</span>
                    </div>
                    <div class="p-1.5 rounded bg-white dark:bg-surface-dark border border-gray-100 dark:border-border-dark">
                      <span class="text-text-secondary block">Cover</span>
                      <span class="font-mono font-medium">{{ formatDurationMs(item.phaseTimings.cover_duration_ms) }}</span>
                    </div>
                    <div class="p-1.5 rounded bg-white dark:bg-surface-dark border border-gray-100 dark:border-border-dark">
                      <span class="text-text-secondary block">Tagging</span>
                      <span class="font-mono font-medium">{{ formatDurationMs(item.phaseTimings.tagging_duration_ms) }}</span>
                    </div>
                  </div>
                  <div v-if="item.timeline && item.timeline.length > 0" class="pt-1">
                    <span class="text-[11px] text-text-secondary block mb-1">Timeline:</span>
                    <div class="flex flex-wrap gap-1.5">
                      <span 
                        v-for="(step, sIdx) in item.timeline" 
                        :key="sIdx"
                        class="px-2 py-0.5 rounded bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark text-[10px] text-gray-700 dark:text-gray-300"
                      >
                        {{ formatDownloadPhase(step.phase, { message: step.message }) }}
                      </span>
                    </div>
                  </div>
                </div>
              </div>

              <!-- Load more completed: revela 50 más de la ventana y trae la
                   página siguiente del historial si la ventana se agotó (#601). -->
              <button
                v-if="completedLimit < filteredCompletedItems.length || (!searchQuery.trim() && totalCompletedCount > filteredCompletedItems.length && !completedExhausted)"
                @click="showMoreHistory('complete')"
                class="w-full py-2.5 text-xs font-semibold text-primary hover:text-primary-hover hover:bg-primary/5 transition-colors border-t border-gray-100 dark:border-border-dark flex items-center justify-center gap-1"
              >
                <span>Show More ({{ Math.max(0, totalCompletedCount - completedLimit).toLocaleString() }} remaining)</span>
                <span class="material-symbols-outlined text-[16px]">expand_more</span>
              </button>
            </div>
          </div>
        </Transition>
      </div>

      <!-- Failed Downloads Section -->
      <div v-if="(viewFilter === 'all' || viewFilter === 'failed')" class="failed-section">
        <div class="flex items-center justify-between mb-3">
          <div class="flex items-center gap-2.5">
            <h2 class="text-base font-bold text-gray-900 dark:text-white">Failed</h2>
            <span class="px-2 py-0.5 rounded-full bg-error/10 text-error text-xs font-bold">{{ searchQuery.trim() ? filteredFailedItems.length : totalFailedCount }}</span>
          </div>
          <div class="flex items-center gap-3">
            <button
              @click="clearFailed"
              :disabled="isProcessing || totalFailedCount === 0"
              class="text-xs font-semibold text-text-secondary hover:text-error transition-colors disabled:opacity-50 disabled:cursor-not-allowed"
            >Clear All</button>
            <button
              v-if="totalFailedCount > 0"
              @click="retryFailed"
              :disabled="isProcessing"
              class="flex items-center gap-1.5 px-3 py-1 bg-amber-500/10 border border-amber-500/30 hover:bg-amber-500/20 text-amber-600 dark:text-amber-400 rounded-lg text-xs font-semibold transition-colors disabled:opacity-50 disabled:cursor-not-allowed"
            >
              <span class="material-symbols-outlined text-[14px]">refresh</span>
              Retry All
            </button>
          </div>
        </div>
        
        <div class="flex flex-col gap-2">
          <div v-if="filteredFailedItems.length === 0" class="p-6 text-center text-text-secondary text-xs rounded-xl bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark">
            <p>No failed downloads</p>
          </div>

          <!-- Failed Item Cards (windowed to prevent DOM overload) -->
          <div 
            v-for="item in visibleFailedSlice" 
            :key="item.id"
            class="failed-item relative overflow-hidden rounded-xl bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark shadow-sm"
          >
            <!-- Left accent border based on failure reason -->
            <div 
              :class="[
                'absolute left-0 top-0 bottom-0 w-1.5',
                item.failure.reason === 'network' ? 'bg-blue-500' :
                item.failure.reason === 'stale_source' ? 'bg-orange-500' :
                item.failure.reason === 'requires_auth' ? 'bg-rose-500' :
                item.failure.reason === 'rejected_quality' ? 'bg-purple-500' :
                item.failure.reason === 'cancelled' ? 'bg-gray-400' :
                item.failure.reason === 'ambiguous_source' ? 'bg-yellow-500' : 'bg-error'
              ]"
            ></div>
            
            <div class="flex items-start gap-3 p-2.5 pl-4">
              <!-- Album Art -->
              <TrackCover
                :src="item.coverUrl"
                :item-id="item.id"
                :alt="item.album || item.title"
                size-class="w-10 h-10"
                rounded="rounded-lg"
                icon="album"
              />
              
              <!-- Track Info + Error Classification -->
              <div class="flex-1 min-w-0">
                <div class="flex items-center gap-2 mb-1 flex-wrap">
                  <h3 class="text-sm font-semibold text-gray-900 dark:text-white truncate">{{ item.title }}</h3>
                  
                  <!-- Failure Classification Badge -->
                  <span :class="['px-2 py-0.5 rounded text-[10px] font-bold uppercase flex items-center gap-1 shrink-0', item.failure.badgeClass]">
                    <span class="material-symbols-outlined text-[13px]">{{ item.failure.icon }}</span>
                    {{ item.failure.label }}
                  </span>

                  <span :class="['px-2 py-0.5 rounded text-[10px] font-bold uppercase shrink-0', item.serviceBadgeClass]">
                    {{ item.service }}
                  </span>
                </div>

                <p class="text-xs text-text-secondary truncate mb-1">
                  {{ item.artist }} • {{ item.album }}
                  <span class="mx-1 text-gray-300 dark:text-gray-600">·</span>
                  {{ item.accountLabel }}
                  <span class="mx-1 text-gray-300 dark:text-gray-600">·</span>
                  Requested {{ item.requestedQualityLabel }}
                  <span class="mx-1 text-gray-300 dark:text-gray-600">·</span>
                  Delivered {{ item.deliveredQualityLabel || '—' }}
                </p>
                
                <div class="error-message text-error text-xs truncate mb-1" :title="item.errorMessage">
                  {{ item.errorMessage }}
                </div>

                <!-- Expandable Error Details -->
                <button 
                  @click="toggleFailedDetails(item.id)"
                  class="flex items-center gap-1 text-[11px] text-text-secondary hover:text-gray-700 dark:hover:text-gray-300 transition-colors"
                >
                  <span class="material-symbols-outlined text-[14px]">{{ expandedFailedDetails.has(item.id) ? 'expand_less' : 'expand_more' }}</span>
                  {{ expandedFailedDetails.has(item.id) ? 'Hide details' : 'Show details' }}
                </button>
                
                <Transition name="expand">
                  <div v-if="expandedFailedDetails.has(item.id)" class="mt-2 p-2.5 rounded-lg bg-gray-100 dark:bg-gray-800/50 border border-gray-200 dark:border-border-dark space-y-2 text-[11px] text-text-secondary">
                    <p>{{ item.failure.description }}</p>
                    <div class="flex flex-wrap gap-x-3 gap-y-1">
                      <span v-if="item.retryCount < 99"><strong>Attempts:</strong> {{ item.retryCount }}</span>
                      <span v-else>Stopped after a terminal failure (attempt count unavailable)</span>
                      <span>Origin: <strong>{{ formatServiceName(item.originalService) }}</strong></span>
                      <span v-if="item.effectiveService && item.effectiveService.toLowerCase() !== item.originalService.toLowerCase()">Effective: <strong>{{ formatServiceName(item.effectiveService) }}</strong></span>
                      <span>Account: <strong>{{ item.accountLabel }}</strong></span>
                      <span v-if="item.failure.reason === 'stale_source'">Fallback {{ item.allowFallback ? 'Allowed' : 'Disabled' }}</span>
                      <span>Last attempt: {{ item.failedAt }}</span>
                    </div>
                    <div class="grid grid-cols-2 gap-1">
                      <span>Requested: {{ item.requestedQualityLabel }}</span>
                      <span>Provider: {{ formatServiceName(item.service) }}</span>
                      <span v-if="item.receivedQualityLabel">Received: {{ item.receivedQualityLabel }}</span>
                      <span>Result: {{ item.resultLabel }}</span>
                    </div>
                    <p v-if="item.isRejectedQuality">No file was saved</p>
                    <p v-if="item.decisionReason">Decision: <span class="font-mono break-all">{{ item.decisionReason }}</span></p>
                    <p v-if="item.errorDetails && item.errorDetails !== item.errorMessage">Last error: <span class="font-mono break-all">{{ item.errorDetails }}</span></p>
                  </div>
                </Transition>
              </div>
              
              <!-- Action Buttons (Differentiated by Error Cause) -->
              <div class="flex flex-col gap-1.5 shrink-0 items-end">
                <!-- 1. Network retry exhausted -> "Retry original source" -->
                <button 
                  v-if="item.failure.reason === 'network'"
                  @click="retryItem(item.id)" 
                  class="flex items-center justify-center gap-1 px-3 py-1.5 bg-blue-600 hover:bg-blue-700 text-white rounded-lg text-xs font-semibold transition-colors shadow-xs"
                  title="Retry download from original source"
                >
                  <span class="material-symbols-outlined text-[14px]">refresh</span>
                  <span>Retry original source</span>
                </button>

                <!-- 2. Requires authentication -> "Check Account" (NO fallback button) -->
                <button 
                  v-else-if="item.failure.reason === 'requires_auth'"
                  @click="router.push('/accounts')" 
                  class="flex items-center justify-center gap-1 px-3 py-1.5 bg-rose-600 hover:bg-rose-700 text-white rounded-lg text-xs font-semibold transition-colors shadow-xs"
                  title="Re-authenticate or update account credentials"
                >
                  <span class="material-symbols-outlined text-[14px]">manage_accounts</span>
                  <span>Check Account</span>
                </button>

                <!-- 3. Stale source -> Retry with Fallback (if allowed) or Retry Original -->
                <template v-else-if="item.failure.reason === 'stale_source'">
                  <button 
                    v-if="item.allowFallback"
                    @click="retryItem(item.id)" 
                    class="flex items-center justify-center gap-1 px-3 py-1.5 bg-orange-600 hover:bg-orange-700 text-white rounded-lg text-xs font-semibold transition-colors shadow-xs"
                    title="Retry search across alternative streaming services"
                  >
                    <span class="material-symbols-outlined text-[14px]">alt_route</span>
                    <span>Retry with Fallback</span>
                  </button>
                  <button 
                    v-else
                    @click="retryItem(item.id)" 
                    class="flex items-center justify-center gap-1 px-3 py-1.5 bg-gray-600 hover:bg-gray-700 text-white rounded-lg text-xs font-semibold transition-colors shadow-xs"
                    title="Retry original provider source"
                  >
                    <span class="material-symbols-outlined text-[14px]">refresh</span>
                    <span>Retry Original</span>
                  </button>
                </template>

                <!-- 4. Rejected quality -> Retry Quality -->
                <button 
                  v-else-if="item.failure.reason === 'rejected_quality'"
                  @click="retryItem(item.id)" 
                  class="flex items-center justify-center gap-1 px-3 py-1.5 bg-purple-600 hover:bg-purple-700 text-white rounded-lg text-xs font-semibold transition-colors shadow-xs"
                  title="Retry with quality tolerance"
                >
                  <span class="material-symbols-outlined text-[14px]">high_quality</span>
                  <span>Retry Quality</span>
                </button>

                <!-- Identity errors need review before retrying -->
                <button
                  v-else-if="item.failure.reason === 'ambiguous_source'"
                  @click="toggleFailedDetails(item.id)"
                  class="flex items-center justify-center gap-1 px-3 py-1.5 bg-yellow-600 hover:bg-yellow-700 text-white rounded-lg text-xs font-semibold transition-colors shadow-xs"
                  title="Review source identity before retrying"
                >
                  <span class="material-symbols-outlined text-[14px]">info</span>
                  <span>Review source</span>
                </button>

                <!-- Default Retry -->
                <button 
                  v-else
                  @click="retryItem(item.id)" 
                  class="flex items-center justify-center gap-1 px-3 py-1.5 bg-primary hover:bg-primary-hover text-on-accent rounded-lg text-xs font-semibold transition-colors shadow-xs"
                  title="Retry download"
                >
                  <span class="material-symbols-outlined text-[14px]">refresh</span>
                  <span>Retry</span>
                </button>

                <button @click="removeQueueItem(item.id)" class="p-1 text-gray-400 hover:text-error self-center rounded-lg transition-colors" title="Remove">
                  <span class="material-symbols-outlined text-[16px]">close</span>
                </button>
              </div>
            </div>
          </div>

          <!-- Show more failed: misma ventana y página siguiente que las
               completadas (#601). -->
          <button
            v-if="failedLimit < filteredFailedItems.length || (!searchQuery.trim() && totalFailedCount > filteredFailedItems.length && !failedExhausted)"
            @click="showMoreHistory('failed')"
            class="w-full py-2.5 text-xs font-semibold text-primary hover:text-primary-hover hover:bg-primary/5 transition-colors border border-gray-200 dark:border-border-dark rounded-xl flex items-center justify-center gap-1"
          >
            <span>Show More Failed ({{ Math.max(0, totalFailedCount - failedLimit).toLocaleString() }} remaining)</span>
            <span class="material-symbols-outlined text-[16px]">expand_more</span>
          </button>
        </div>
      </div>

      <!-- Statistics Card (collapsible summary inside scroll area) -->
      <div v-if="showStats" class="stats-card pt-2">
        <div class="flex items-center justify-between p-3.5 rounded-xl bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark shadow-sm">
          <div class="flex items-center gap-6">
            <div class="text-center">
              <p class="text-lg font-bold text-gray-900 dark:text-white">{{ queueStats?.total || rawQueueItems.length }}</p>
              <p class="text-[10px] text-text-secondary">Total Queue</p>
            </div>
            <div class="w-px h-8 bg-gray-200 dark:bg-border-dark"></div>
            <div class="text-center">
              <p class="text-lg font-bold text-primary">{{ auditReport?.source_locked_count || queueStats?.queued || 0 }}</p>
              <p class="text-[10px] text-text-secondary">Source Locked</p>
            </div>
            <div class="w-px h-8 bg-gray-200 dark:bg-border-dark"></div>
            <div class="text-center">
              <p class="text-lg font-bold text-amber-500">{{ auditReport?.stale_source_count || 0 }}</p>
              <p class="text-[10px] text-text-secondary">Stale / 404</p>
            </div>
            <div class="w-px h-8 bg-gray-200 dark:bg-border-dark"></div>
            <div class="text-center">
              <p class="text-lg font-bold text-success">{{ queueStats?.total ? ((queueStats.completed / queueStats.total) * 100).toFixed(1) : '100.0' }}%</p>
              <p class="text-[10px] text-text-secondary">Success Rate</p>
            </div>
          </div>

          <button @click="showStats = false" class="p-1 text-gray-400 hover:text-gray-600 dark:hover:text-gray-300 transition-colors">
            <span class="material-symbols-outlined text-[18px]">close</span>
          </button>
        </div>
      </div>

    </div>

    <!-- Download Settings Panel (Teleport) -->
    <Teleport to="body">
    <Transition name="fade">
      <div v-if="showSettingsPanel" class="panel-overlay fixed inset-0 bg-black/50 z-50" @click="showSettingsPanel = false"></div>
    </Transition>
    <Transition name="slide-right">
      <div v-if="showSettingsPanel" class="download-settings-panel fixed top-0 right-0 h-full w-[420px] bg-white dark:bg-surface-dark border-l border-gray-200 dark:border-border-dark shadow-2xl z-50 flex flex-col">
        <!-- Panel Header -->
        <div class="flex items-center justify-between px-6 py-5 border-b border-gray-200 dark:border-border-dark shrink-0">
          <h2 class="text-xl font-bold text-gray-900 dark:text-white">Download Settings</h2>
          <button @click="showSettingsPanel = false" class="p-2 text-gray-400 hover:text-gray-600 dark:hover:text-gray-300 rounded-lg hover:bg-gray-100 dark:hover:bg-surface-highlight transition-colors">
            <span class="material-symbols-outlined">close</span>
          </button>
        </div>
        
        <!-- Panel Content (Scrollable) -->
        <div class="flex-1 overflow-y-auto custom-scrollbar p-6">
          <!-- Download Behavior Section -->
          <div class="panel-section mb-8">
            <h3 class="text-sm font-semibold text-text-secondary uppercase tracking-wider mb-4">Download Behavior</h3>
            
            <div class="space-y-4">
              <!-- Concurrent Downloads -->
              <div class="flex items-center justify-between">
                <label class="text-sm text-gray-700 dark:text-gray-300">Concurrent downloads</label>
                <select 
                  :value="currentConcurrency" 
                  @change="setConcurrency(parseInt(($event.target as HTMLSelectElement).value))"
                  class="px-3 py-2 bg-gray-50 dark:bg-surface-highlight border border-gray-200 dark:border-border-dark rounded-lg text-sm text-gray-900 dark:text-white focus:outline-none focus:ring-2 focus:ring-primary"
                >
                  <option value="1">1 Thread</option>
                  <option value="2">2 Threads</option>
                  <option value="3">3 Threads</option>
                  <option value="4">4 Threads</option>
                  <option value="5">5 Threads</option>
                </select>
              </div>
              <!-- #197 (SB02): «Auto-download new favorites» oculto — el
                   disparador no existe (PLAN A-04); reapertura al cablearlo. -->
            </div>
          </div>
          
          <!-- Storage Section -->
          <div class="panel-section mb-8">
            <div class="flex items-center justify-between mb-4">
              <h3 class="text-sm font-semibold text-text-secondary uppercase tracking-wider">Storage</h3>
              <span :class="['text-xs flex items-center gap-1 font-medium', pathStatusBadgeClass]">
                <span class="material-symbols-outlined text-[14px]">{{ pathStatusIcon }}</span>
                {{ pathStatusLabel }}
              </span>
            </div>
            
            <div class="space-y-4">
              <!-- Download Location -->
              <div>
                <label class="text-sm text-gray-700 dark:text-gray-300 mb-2 block">Download location</label>
                <div class="flex items-center gap-2">
                  <input 
                    type="text"
                    :value="downloadSettings.downloadDto.library_root"
                    @input="handleInputDownloadPath(($event.target as HTMLInputElement).value)"
                    placeholder="Select download directory..."
                    class="flex-1 px-3 py-2.5 bg-gray-50 dark:bg-surface-highlight border border-gray-200 dark:border-border-dark rounded-lg text-sm text-gray-900 dark:text-white font-mono placeholder-gray-400 focus:ring-2 focus:ring-primary focus:border-primary outline-none transition-all"
                  />
                  <button 
                    type="button"
                    @click="browseDownloadFolder"
                    class="px-4 py-2.5 bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark hover:bg-gray-50 dark:hover:bg-surface-highlight text-gray-700 dark:text-gray-300 rounded-lg text-sm font-medium transition-colors flex items-center gap-1.5 shrink-0"
                  >
                    <span class="material-symbols-outlined text-[18px]">folder_open</span>
                    <span>Browse...</span>
                  </button>
                </div>
                <div class="mt-2 text-xs text-text-secondary font-mono flex items-center justify-between">
                  <span>Staging: {{ downloadSettings.downloadDto.staging_root || '.staging' }}</span>
                  <span v-if="downloadSettings.downloadDto.free_space_bytes">Free: {{ formattedFreeSpace }}</span>
                </div>
              </div>
            </div>
          </div>
        </div>
        
        <!-- Panel Footer -->
        <div class="flex items-center justify-end gap-3 px-6 py-4 border-t border-gray-200 dark:border-border-dark shrink-0">
          <button @click="showSettingsPanel = false" :disabled="isProcessing" class="px-5 py-2.5 bg-white dark:bg-surface-dark border border-gray-200 dark:border-border-dark hover:bg-gray-50 dark:hover:bg-surface-highlight text-gray-700 dark:text-gray-300 rounded-lg text-sm font-medium transition-colors disabled:opacity-50">
            Close
          </button>
          <button @click="saveSettings" :disabled="isProcessing" class="px-5 py-2.5 bg-primary hover:bg-primary-hover text-on-accent rounded-lg text-sm font-medium transition-colors disabled:opacity-50 disabled:cursor-not-allowed">
            <span v-if="isProcessing">Saving...</span>
            <span v-else>Save Preferences</span>
          </button>
        </div>
      </div>
    </Transition>
    </Teleport>

    <!-- Download Favorites Modal -->
    <DownloadFavoritesModal 
      v-model="showDownloadFavoritesModal" 
      @enqueued="handleFavoritesEnqueued" 
    />
  </div>
</template>

<script setup lang="ts">
// FE-PERF-01: nombre explícito — el `include` de <KeepAlive> (App.vue /
// keepAliveViews.ts) filtra por `name`, y debe coincidir exactamente.
defineOptions({ name: 'DownloadsView' })
import { ref, shallowRef, computed, watch, onMounted, onUnmounted, onActivated, onDeactivated } from 'vue'
import { useRouter, useRoute } from 'vue-router'
import { useToast } from '@/composables/useToast'
// R13: unified confirm (previously the native plugin-dialog, outside the window).
import { confirm } from '@/composables/useToast'
import { queueApi, classifyFailureReason, type FailureInfo, type FailureReason } from '@/api/queue'
import { formatDownloadPhase, formatDurationMs } from '@/utils/downloadPhase'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import { settingsApi } from '@/api/settings'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { useVirtualWindow } from '@/composables/useVirtualWindow'
import type { Account, QueueItem, QueueStats, WorkerStatus, ProgressEvent } from '@/api/types'
import DownloadFavoritesModal from '@/components/DownloadFavoritesModal.vue'
import DownloadJobPanel from '@/components/DownloadJobPanel.vue'
import TrackCover from '@/components/TrackCover.vue'
import { auditDownloadQueue, libraryApi, reorderQueue, type QueueAuditReport } from '@/api/library'
import { formatServiceName } from '@/composables/useGlobalTasks'
import {
  cancelDownloadJob,
  clearDownloadJobs,
  getDownloadJobs,
  onDownloadJobProgress,
  retryDownloadJobFailed,
  type DownloadJob,
  type DownloadJobProgress,
} from '@/api/downloadJobs'
import { accountsApi } from '@/api/accounts'

export interface DownloadTimelineEntry {
  phase: string
  timestamp: number
  message?: string | null
}

export interface PhaseTimings {
  transfer_ms?: number
  validate_audio_ms?: number
  metadata_duration_ms?: number
  lyrics_duration_ms?: number
  cover_duration_ms?: number
  tagging_duration_ms?: number
  total_duration_ms?: number
  throughput_mibps?: number
  [key: string]: number | undefined
}

export interface EnrichedQueueItem extends QueueItem {
  percent?: number | null
  bytes_downloaded?: number | null
  total_bytes?: number | null
  instant_kbps?: number | null
  average_kbps?: number | null
  phase?: string | null
  message?: string | null
  timeline?: DownloadTimelineEntry[]
  phase_timings?: PhaseTimings | null
  bit_depth?: number | null
  bitDepth?: number | null
  sample_rate?: number | null
  sampleRate?: number | null
  /** Filled by `get_queue` when the backend resolves the cover art from disk. */
  cover_art_url?: string | null
}

export interface ExtendedQueueStats extends QueueStats {
  initial_eligible_total?: number
}

export interface DownloadItemForPhase {
  phase?: string | null
  status?: string | null
  percent?: number | null
  progress?: number | null
  bytesDownloaded?: number | null
  totalBytes?: number | null
  instantKbps?: number | null
  averageKbps?: number | null
  message?: string | null
  errorMessage?: string | null
}

export interface QualityDecisionItem {
  quality_decision?: string | null
  qualityDecision?: string | null
  failure?: FailureInfo | null
  quality_fallback_used?: boolean | number | null
  qualityFallbackUsed?: boolean | number | null
  provider_fallback_used?: boolean | number | null
  providerFallbackUsed?: boolean | number | null
  status?: string | null
}

export interface PhysicalQualityItem {
  effective_quality?: string | null
  effectiveQuality?: string | null
  effective_format?: string | null
  effectiveFormat?: string | null
  quality_fallback_used?: boolean | number | null
  qualityFallbackUsed?: boolean | number | null
  bit_depth?: number | null
  bitDepth?: number | null
  sample_rate?: number | null
  sampleRate?: number | null
  file_format?: string | null
}

export interface SearchableItem {
  title?: string | null
  target_title?: string | null
  artist?: string | null
  target_artist?: string | null
  album?: string | null
  target_album?: string | null
  service?: string | null
  service_name?: string | null
  errorMessage?: string | null
  error_message?: string | null
}

export interface DownloadProgressPayload {
  queue_id?: number | string
  id?: number | string
  item_id?: number | string
  track_id?: number | string
  title?: string
  total_bytes?: number | null
  bytes_downloaded?: number | null
  prev_bytes?: number | null
  percent?: number | null
  progress_percent?: number | null
  percentage?: number | null
  instant_kbps?: number | null
  average_kbps?: number | null
  phase?: string | null
  status?: string | null
  message?: string | null
  error?: string | null
  terminal?: boolean
  phase_timings?: PhaseTimings | null
}

export type DownloadProgressEventPayload = DownloadProgressPayload & Partial<ProgressEvent>

const router = useRouter()
const route = useRoute()

// Phase timings & details expansion state
const expandedItemDetails = ref<Set<number>>(new Set())
const expandedFailedDetails = ref<Set<number>>(new Set())

function toggleFailedDetails(id: number) {
  if (expandedFailedDetails.value.has(id)) {
    expandedFailedDetails.value.delete(id)
  } else {
    expandedFailedDetails.value.add(id)
  }
}


function toggleItemDetails(id: number) {
  if (expandedItemDetails.value.has(id)) {
    expandedItemDetails.value.delete(id)
  } else {
    expandedItemDetails.value.add(id)
  }
}

function getActivePhaseLabel(item: DownloadItemForPhase): string {
  return formatDownloadPhase(item.phase, {
    status: item.status,
    percent: item.percent ?? item.progress,
    bytesDownloaded: item.bytesDownloaded,
    totalBytes: item.totalBytes,
    instantKbps: item.instantKbps || throughputKbps.value,
    averageKbps: item.averageKbps,
    message: item.message,
    errorMessage: item.errorMessage,
  })
}

// Constants for high performance rendering & IPC throttling
const ROW_HEIGHT = 60 // px per virtual queue item
const OVERSCAN = 10   // extra rows above and below visible area
const PROGRESS_THROTTLE_MS = 250 // Max 4 IPC updates/sec per track
// #601: ventana del historial por estado. Leer la cola entera (hasta 50.000
// filas) costaba ~3 s de IPC por apertura y cada reactivación de KeepAlive
// repetía la lectura; la vista pinta 50+50 filas de historial y los contadores
// reales ya vienen de get_queue_stats.
const HISTORY_PAGE = 250

function formatBytes(bytes: number | undefined | null): string {
  if (!bytes || bytes <= 0) return '0 B'
  const kb = bytes / 1024
  if (kb < 1024) return `${kb.toFixed(1)} KB`
  const mb = kb / 1024
  if (mb < 1024) return `${mb.toFixed(1)} MB`
  const gb = mb / 1024
  return `${gb.toFixed(2)} GB`
}

function formatSpeed(kbps: number | undefined | null): string {
  if (!kbps || kbps <= 0) return '0 KB/s'
  if (kbps >= 1024) {
    return `${(kbps / 1024).toFixed(1)} MB/s`
  }
  return `${Math.round(kbps)} KB/s`
}

function formatQualityDecisionResult(item: QualityDecisionItem): string {
  const dec = item.quality_decision || item.qualityDecision
  if (dec === 'CompletedWithQualityFallback') return 'Completed with quality fallback'
  if (dec === 'CompletedWithProviderFallback') return 'Completed with provider fallback'
  if (dec === 'CompletedExactQuality') return 'Completed exact quality'
  if (dec === 'CompletedWithQualityShortfall') return 'Completed below requested quality'
  if (dec === 'RejectedQuality' || item.failure?.reason === 'rejected_quality') return 'Rejected quality'
  if (item.quality_fallback_used || item.qualityFallbackUsed) return 'Completed with quality fallback'
  if (item.provider_fallback_used || item.providerFallbackUsed) return 'Completed with provider fallback'
  if (item.status === 'failed') return 'Failed'
  return 'Completed exact quality'
}

function formatQualityLabel(q: string | null | undefined): string {
  if (!q) return 'Lossless'
  const upper = q.toUpperCase()
  if (upper.includes('24-192') || upper.includes('24/192') || upper.includes('24-96') || upper.includes('HI_RES') || upper.includes('HIRES')) {
    return 'Hi-Res Lossless'
  }
  if (upper.includes('16-44') || upper.includes('16/44') || upper === 'LOSSLESS' || upper === 'FLAC') {
    return 'Lossless'
  }
  if (upper.includes('320') || upper === 'HIGH' || upper === 'LOSSY' || upper.includes('AAC')) {
    return 'AAC 320 kbps'
  }
  return q
}

const LOSSY_FORMATS = ['AAC', 'MP3', 'OGG', 'OPUS']

/**
 * #736: lo que hay en el fichero entregado, o `null` si no consta. La fila
 * puede traer aún la etiqueta despachada (la petición recortada) en
 * `effective_quality`: solo se acepta si describe un fichero; si no, manda el
 * libro de entregas (`file_format`, `bit_depth`, `sample_rate`).
 */
function deliveredSpec(item: PhysicalQualityItem): string | null {
  const effQ = item.effective_quality || item.effectiveQuality || ''
  const effFmt = (item.effective_format || item.effectiveFormat || '').toUpperCase()
  if (/\d+-bit/i.test(effQ)) return effQ
  const kbps = effQ.match(/(\d+)\s*kbps/i)
  if (kbps || LOSSY_FORMATS.includes(effFmt)) {
    const format = effFmt || 'AAC'
    return kbps ? `${format} ${kbps[1]} kbps` : format
  }
  const bitDepth = item.bit_depth || item.bitDepth
  const sampleRate = item.sample_rate || item.sampleRate
  if (!bitDepth || !sampleRate) return null
  const khz = sampleRate > 1000 ? (sampleRate / 1000).toFixed(1) : sampleRate
  return `${item.file_format || effFmt || 'FLAC'} ${bitDepth}-bit / ${khz}kHz`
}

// Event bus for real-time updates
const { on } = useEventBus()
const toast = useToast()

const showDownloadFavoritesModal = ref(false)
const auditReport = ref<QueueAuditReport | null>(null)

// D08 (#120): jobs panel state. The job list is the persisted view; the event
// keeps counters and progress live between refetches.
const downloadJobs = ref<DownloadJob[]>([])
const jobProgress = ref<Record<number, DownloadJobProgress>>({})
const jobActionBusy = ref(false)
const jobsClearing = ref(false)
const accountsById = ref<Record<number, Account>>({})

const jobAccountLabels = computed<Record<number, string>>(() => {
  const labels: Record<number, string> = {}
  for (const account of Object.values(accountsById.value)) {
    labels[account.id] = accountDisplayName(account)
  }
  return labels
})

function accountDisplayName(account: Account): string {
  const identity = account.display_name || account.email || `Account #${account.id}`
  return `${identity} (${formatServiceName(account.service_name)})`
}

function accountLabelForItem(item: EnrichedQueueItem): string {
  if (item.resolved_account_name) return item.resolved_account_name
  const accountId = item.resolved_account_id
  if (accountId != null) {
    const account = accountsById.value[accountId]
    if (account) return accountDisplayName(account)
    return `Account #${accountId}`
  }
  return 'Automatic'
}

async function loadJobs() {
  try {
    const jobs = await getDownloadJobs(50)
    downloadJobs.value = Array.isArray(jobs) ? jobs : []
  } catch (e) {
    console.error('Failed to load download jobs:', e)
  }
}

async function loadJobAccounts() {
  try {
    const accounts = await accountsApi.getAccounts()
    const byId: Record<number, Account> = {}
    for (const account of accounts) {
      byId[account.id] = account
    }
    accountsById.value = byId
  } catch (e) {
    // The account label is informative; the job still works with the account
    // resolved by the backend.
    console.warn('Failed to load accounts for download jobs:', e)
  }
}

function isTerminalJob(job: DownloadJob): boolean {
  return job.status !== 'running'
}

function replaceJob(updated: DownloadJob) {
  const index = downloadJobs.value.findIndex((job) => job.id === updated.id)
  if (index === -1) {
    downloadJobs.value = [updated, ...downloadJobs.value]
    return
  }
  const next = [...downloadJobs.value]
  next[index] = updated
  downloadJobs.value = next
}

/** Drop the live projection so the persisted command result drives the row. */
function resetJobProgress(jobId: number) {
  if (jobProgress.value[jobId] === undefined) return
  const next = { ...jobProgress.value }
  delete next[jobId]
  jobProgress.value = next
}

function handleDownloadJobProgress(payload: DownloadJobProgress | null | undefined) {
  if (!payload || typeof payload.job_id !== 'number') return
  if (!viewActive) {
    hiddenJobProgress.set(payload.job_id, payload)
    return
  }

  jobProgress.value = { ...jobProgress.value, [payload.job_id]: payload }

  const index = downloadJobs.value.findIndex((job) => job.id === payload.job_id)
  if (index === -1) {
    // A job created by another view may have started after the last fetch:
    // its rows are missing too, not only the job.
    requestRefresh('new')
    return
  }

  const current = downloadJobs.value[index]
  const next = [...downloadJobs.value]
  next[index] = {
    ...current,
    label: payload.label ?? current.label,
    status: payload.status,
    requestedCount: payload.total || current.requestedCount,
    completedCount: payload.completed,
    failedCount: payload.failed,
    skippedCount: payload.skipped,
  }
  downloadJobs.value = next

  // The terminal event carries the final counters and timestamp; refetch once
  // so the persisted job replaces the live projection.
  // Las filas del job ya llegaron por sus eventos de pista; faltan las nuevas
  // (si las hubo), los contadores persistidos y el propio job.
  if (payload.terminal) requestRefresh('new')
}

async function handleCancelJob(jobId: number) {
  if (jobActionBusy.value) return
  jobActionBusy.value = true
  try {
    const job = await cancelDownloadJob(jobId)
    resetJobProgress(jobId)
    replaceJob(job)
    toast.info('Job cancellation requested', 'Queued tracks were cancelled; the active download will finish.')
  } catch (e) {
    toast.error('Could not cancel the job', String(e))
  } finally {
    jobActionBusy.value = false
  }
}

async function handleRetryJob(jobId: number) {
  if (jobActionBusy.value) return
  jobActionBusy.value = true
  try {
    const job = await retryDownloadJobFailed(jobId)
    resetJobProgress(jobId)
    replaceJob(job)
    toast.success('Retrying failed tracks', `Only the failed tracks of job #${jobId} were requeued.`)
    // #609-A4: el reintento reencola filas conservando su id; si quedaron por
    // debajo del watermark de la última lectura, hay que releer el conjunto de
    // trabajo (activos + en cola) y no solo ids mayores.
    void fetchNewRows(true)
  } catch (e) {
    toast.error('Could not retry the job', String(e))
  } finally {
    jobActionBusy.value = false
  }
}

async function handleClearFinishedJobs() {
  if (jobsClearing.value) return
  const finished = downloadJobs.value.filter(isTerminalJob)
  if (finished.length === 0) return

  const confirmed = await confirm(
    `Clear ${finished.length.toLocaleString()} finished job${finished.length === 1 ? '' : 's'}? The downloads ledger is kept.`,
    { title: 'Clear Finished Jobs', variant: 'warning' },
  )
  if (confirmed !== true) return

  jobsClearing.value = true
  try {
    const removed = await clearDownloadJobs()
    const finishedIds = new Set(finished.map((job) => job.id))
    downloadJobs.value = downloadJobs.value.filter((job) => !finishedIds.has(job.id))
    const remainingProgress = { ...jobProgress.value }
    for (const id of finishedIds) delete remainingProgress[id]
    jobProgress.value = remainingProgress
    toast.success('Finished jobs cleared', `${removed} job${removed === 1 ? '' : 's'} removed; the downloads ledger is untouched.`)
  } catch (e) {
    toast.error('Could not clear finished jobs', String(e))
  } finally {
    jobsClearing.value = false
  }
}

async function handleFavoritesEnqueued(res: { message: string }) {
  toast.success('Download job created', res.message)
  await Promise.all([fetchData(), loadJobs()])
}

// Toolbar state
const viewFilter = ref<'all' | 'active' | 'queued' | 'completed' | 'failed'>('all')
const searchQuery = ref('')
const loading = ref(true)
/** Last queue load failure; distinguishes "empty" from "could not be read". */
const loadError = ref<string | null>(null)
const isProcessing = ref(false)
/** #617: feedback for the explicit missing-file cleanup. */
const missingRowsNotice = ref('')

// Section visibility
const showCompleted = ref(true)
const showStats = ref(true)
const showQueueDetails = ref(false)
const showSecondaryMenu = ref(false)
const completedLimit = ref(50)
const failedLimit = ref(50)
/** El historial cargado agotó lo que el backend tiene de ese estado. */
const completedExhausted = ref(false)
const failedExhausted = ref(false)
/**
 * #609-A2: cursor del historial por estado — el id máximo de la ÚLTIMA PÁGINA
 * REALMENTE CARGADA, no el máximo id de lo que la vista tiene. Una descarga
 * activa con id alto que termina en vivo entraría en completadas y adelantaría
 * el cursor, saltándose las filas intermedias; y una respuesta vacía derivada
 * de ese cursor falso marcaría el historial agotado por error.
 */
let completedHistoryCursor = 0
let failedHistoryCursor = 0
/**
 * #609-A3: generación del historial. Se incrementa cuando el historial se
 * limpia o se reemplaza; una respuesta de «Show More» en vuelo que capturó una
 * generación anterior se descarta al volver.
 */
let historyGeneration = 0
function bumpHistoryGeneration() {
  historyGeneration += 1
}

// Settings panel state
const showSettingsPanel = ref(false)

// Backend data
const queueStats = ref<ExtendedQueueStats>({ total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 })
const workerStatus = ref<WorkerStatus>({ running: true, paused: false, active_downloads: 0, max_concurrent: 3 })
// R11: the queue can arrive with up to 50,000 rows. Storing them in a plain `ref`
// turned them into 50,000 reactive proxies that Vue walked on every progress
// event: measured at 194 ms of main thread per event (ui/scripts/
// measure-downloads-reactivity.mts), versus 2.7 ms with plain data. Here the
// items are plain objects and change notification arrives via `progressTick`,
// which only increments when an event beats the throttle and actually mutates.
const rawQueueItems = shallowRef<EnrichedQueueItem[]>([])
const progressTick = ref(0)

/** The current queue; reading it registers the `progressTick` dependency. */
function currentQueueItems(): EnrichedQueueItem[] {
  void progressTick.value
  return rawQueueItems.value
}

// Concurrency state (1 to 10 threads — S203, reactive & persisted in AppState)
const currentConcurrency = computed(() => {
  return workerStatus.value?.max_concurrent ?? 3
})

async function setConcurrency(threads: number) {
  const clamped = Math.max(1, Math.min(10, threads))
  try {
    await queueApi.setMaxConcurrent(clamped)
    if (workerStatus.value) {
      workerStatus.value.max_concurrent = clamped
    }
    settings.concurrentDownloads = String(clamped)
    toast.success('Concurrency Updated', `Worker set to ${clamped} concurrent thread${clamped > 1 ? 's' : ''}`)
  } catch (err) {
    console.error('Failed to set concurrency:', err)
    toast.error('Error', 'Failed to update concurrent worker threads')
  }
}

// Worker paused state
const isPaused = computed(() => workerStatus.value?.paused ?? workerStatus.value?.is_paused ?? false)

// Timestamp map for progress event throttling
const lastProgressTimestamps = new Map<number | string, number>()

// #753: los avisos llegan hasta 4 veces por segundo y por descarga, y cada
// cambio reactivo repinta la vista entera (también oculta en KeepAlive, mientras
// se mira otra pantalla). Los datos se aplican según llegan; el aviso a Vue es
// uno por ventana, y ninguno con la vista oculta.
const UI_FLUSH_MS = 250
let lastFlushAt = 0
let flushTimer: ReturnType<typeof setTimeout> | null = null
let throughputSample = 0
const hiddenJobProgress = new Map<number, DownloadJobProgress>()

function flushProgress() {
  cancelProgressFlush()
  lastFlushAt = Date.now()
  if (!rawQueueItems.value.some(item => item.status === 'downloading')) throughputSample = 0
  throughputKbps.value = throughputSample
  progressTick.value += 1
}

function scheduleProgressFlush(immediate: boolean) {
  if (!viewActive) return
  const wait = Math.min(UI_FLUSH_MS, lastFlushAt + UI_FLUSH_MS - Date.now())
  if (immediate || wait <= 0) flushProgress()
  else flushTimer ??= setTimeout(flushProgress, wait)
}

function cancelProgressFlush() {
  if (flushTimer) {
    clearTimeout(flushTimer)
    flushTimer = null
  }
}

// Helper for search matching
function matchesSearch(item: SearchableItem): boolean {
  if (!searchQuery.value || !searchQuery.value.trim()) return true
  const query = searchQuery.value.toLowerCase().trim()
  const title = (item.title || item.target_title || '').toLowerCase()
  const artist = (item.artist || item.target_artist || '').toLowerCase()
  const album = (item.album || item.target_album || '').toLowerCase()
  const service = (item.service || item.service_name || '').toLowerCase()
  const errorMsg = (item.errorMessage || item.error_message || '').toLowerCase()
  return title.includes(query) || artist.includes(query) || album.includes(query) || service.includes(query) || errorMsg.includes(query)
}

// Computed: Active downloads
const activeDownloads = computed(() => {
  return currentQueueItems()
    .filter(item => item.status === 'downloading')
    .map(item => {
      const sName = item.service_name || item.service || 'Unknown'
      const rawQuality = item.quality_preference || item.quality || 'FLAC'
      const hasTotal = typeof item.total_bytes === 'number' && item.total_bytes > 0
      const percentVal = item.percent !== undefined ? item.percent : (hasTotal ? item.progress_percent : null)
      return {
        id: item.id,
        trackId: item.track_id,
        title: item.target_title || item.title || 'Unknown Track',
        artist: item.target_artist || item.artist || 'Unknown Artist',
        album: item.target_album || 'Album',
        coverUrl: item.cover_art_url ?? null,
        service: sName,
        serviceBadgeClass: getServiceBadgeClass(sName),
        accountLabel: accountLabelForItem(item),
        requestedQualityLabel: formatQualityLabel(rawQuality),
        deliveredQualityLabel: deliveredSpec(item),
        quality: rawQuality.startsWith('Declared') ? rawQuality : `Declared ${rawQuality}`,
        qualityBadgeClass: 'bg-primary/10 text-primary border border-primary/20',
        progress: item.progress_percent || 0,
        bytesDownloaded: item.bytes_downloaded ?? 0,
        totalBytes: item.total_bytes ?? null,
        percent: percentVal,
        instantKbps: item.instant_kbps || 0,
        averageKbps: item.average_kbps || 0,
        phase: item.phase || 'downloading',
        message: item.message || null,
        errorMessage: item.error_message || null,
        timeline: item.timeline || [],
        phaseTimings: item.phase_timings || null,
        status: item.status,
      }
    })
})

const filteredActiveDownloads = computed(() => {
  return activeDownloads.value.filter(matchesSearch)
})

// Computed: Queue items (Up Next)
// R11: mapping is applied only to the visible window. Mapping all 50,000 queue
// rows on every progress event cost ~57 ms of main thread per event
// (measured in ui/scripts/measure-downloads-reactivity.mts).
function mapQueueItem(item: EnrichedQueueItem) {
  const sName = item.service_name || item.service || 'Unknown'
  const rawQuality = item.quality_preference || item.quality || 'FLAC'
  return {
    id: item.id,
    trackId: item.track_id,
    title: item.target_title || item.title || 'Unknown Track',
    artist: item.target_artist || item.artist || 'Unknown Artist',
    album: item.target_album || 'Album',
    coverUrl: item.cover_art_url ?? null,
    service: sName,
    serviceBadgeClass: getServiceBadgeClass(sName),
    accountLabel: accountLabelForItem(item),
    requestedQualityLabel: formatQualityLabel(rawQuality),
    deliveredQualityLabel: deliveredSpec(item),
    quality: rawQuality.startsWith('Declared') ? rawQuality : `Declared ${rawQuality}`,
    qualityBadgeClass: 'bg-gray-100 dark:bg-surface-highlight text-text-secondary border border-gray-200 dark:border-border-dark',
    progress: item.progress_percent || 0,
    status: item.status,
  }
}

const queuedItemsRaw = computed(() => currentQueueItems().filter(item => item.status === 'queued'))
const queuedCount = computed(() => queuedItemsRaw.value.length)

const filteredQueueItems = computed(() => queuedItemsRaw.value.filter(matchesSearch))

// Computed: Completed items
// R11: the mapped object is built only for the rows that are painted;
// `completedItemsCount` feeds the counters without materializing 50,000 objects.
function mapCompletedItem(item: EnrichedQueueItem) {
    const effectiveService = item.effective_service || item.service_name || item.service || 'Unknown'
    const originalService = item.original_service || item.service_name || item.service || effectiveService
    const providerFallbackUsed = Boolean(item.provider_fallback_used || (originalService.toLowerCase() !== effectiveService.toLowerCase()))
    // `quality_fallback_used` también marca un FLAC por debajo de lo pedido:
    // «con pérdida» lo dice el formato entregado, no esa bandera.
    const qualityFallbackUsed = item.effective_format === 'AAC' || item.quality_decision === 'CompletedWithQualityFallback'
    const belowRequest = qualityFallbackUsed || item.quality_decision === 'CompletedWithQualityShortfall'
    const requestedQualityLabel = formatQualityLabel(item.requested_quality || item.quality_preference || item.quality)
    const spec = deliveredSpec(item)
    const effectiveQualityLabel = spec ?? '—'
    const resultLabel = formatQualityDecisionResult({ ...item, provider_fallback_used: providerFallbackUsed, quality_fallback_used: qualityFallbackUsed })
    const resultClass = belowRequest ? 'text-amber-500 font-semibold' : (providerFallbackUsed ? 'text-blue-400 font-semibold' : 'text-emerald-400 font-semibold')
    const decisionReason = item.decision_reason || (qualityFallbackUsed ? 'Provider returned AAC; lossy fallback is enabled' : null)

    return {
      id: item.id,
      trackId: item.track_id,
      title: item.target_title || item.title || 'Unknown Track',
      artist: item.target_artist || item.artist || 'Unknown Artist',
      album: item.target_album || 'Album',
      coverUrl: item.cover_art_url ?? null,
      service: effectiveService,
      originalService,
      effectiveService,
      serviceBadgeClass: getServiceBadgeClass(effectiveService),
      accountLabel: accountLabelForItem(item),
      // #493/#736: la insignia dice lo ENTREGADO, no lo pedido.
      quality: spec ? `Downloaded ${spec}` : 'Downloaded',
      qualityBadgeClass: belowRequest
        ? 'bg-amber-500/10 text-amber-500 border border-amber-500/30'
        : 'bg-emerald-500/10 text-emerald-500 border border-emerald-500/20',
      completedAt: formatTime(item.completed_at ?? undefined),
      timeline: item.timeline || [],
      phaseTimings: item.phase_timings || null,
      providerFallbackUsed,
      qualityFallbackUsed,
      requestedQualityLabel,
      effectiveQualityLabel,
      resultLabel,
      resultClass,
      decisionReason,
    }
}

const completedItemsRaw = computed(() =>
  currentQueueItems().filter(item => item.status === 'complete' || item.status === 'completed')
)
const completedItemsCount = computed(() => completedItemsRaw.value.length)

const filteredCompletedItems = computed(() => completedItemsRaw.value.filter(matchesSearch))

const visibleCompletedSlice = computed(() =>
  filteredCompletedItems.value.slice(0, completedLimit.value).map(mapCompletedItem)
)

// Computed: Failed items
// R11: same approach as completed items: mapping is lazy.
function mapFailedItem(item: EnrichedQueueItem) {
    const originalService = item.original_service || item.service_name || item.service || 'Unknown'
    const effectiveService = item.effective_service || item.service_name || item.service || null
    const rawQuality = item.quality_preference || item.quality || 'FLAC'
    const retryCount = item.retry_count ?? 0
    const failure = classifyFailureReason(item.error_message, item.last_error)
    const isRejectedQuality = failure.reason === 'rejected_quality' || item.quality_decision === 'RejectedQuality'
    const requestedQualityLabel = formatQualityLabel(item.requested_quality || item.quality_preference || item.quality)
    const receivedQualityLabel = isRejectedQuality && item.effective_quality ? formatQualityLabel(item.effective_quality) : null
    const resultLabel = isRejectedQuality ? 'Rejected quality' : (failure.label || 'Failed')
    const decisionReason = item.decision_reason && item.decision_reason !== item.error_message ? item.decision_reason : null

    return {
      id: item.id,
      trackId: item.track_id,
      title: item.target_title || item.title || 'Unknown Track',
      artist: item.target_artist || item.artist || 'Unknown Artist',
      album: item.target_album || 'Album',
      coverUrl: item.cover_art_url ?? null,
      service: effectiveService || originalService,
      originalService,
      effectiveService,
      serviceBadgeClass: getServiceBadgeClass(effectiveService || originalService),
      accountLabel: accountLabelForItem(item),
      quality: rawQuality.startsWith('Declared') ? rawQuality : `Declared ${rawQuality}`,
      qualityBadgeClass: 'bg-red-500/10 text-red-500 border border-red-500/20',
      errorMessage: item.error_message || 'Download failed',
      errorDetails: item.last_error || item.error_message || 'Unknown error',
      failure,
      retryCount,
      allowFallback: item.allow_fallback ?? true,
      failedAt: formatTime(item.completed_at ?? item.started_at ?? item.created_at ?? undefined),
      timeline: item.timeline || [],
      phaseTimings: item.phase_timings || null,
      isRejectedQuality,
      requestedQualityLabel,
      receivedQualityLabel,
      deliveredQualityLabel: deliveredSpec(item),
      resultLabel,
      decisionReason,
    }
}

const failedItemsRaw = computed(() =>
  currentQueueItems().filter(item => item.status === 'failed')
)
const failedItemsCount = computed(() => failedItemsRaw.value.length)

const filteredFailedItems = computed(() => failedItemsRaw.value.filter(matchesSearch))

// #601: con el historial en ventana, los contadores visibles son los reales
// (get_queue_stats); lo cargado solo puede superarlos durante los ~400 ms que
// tarda el refresco de tarjetas tras un evento de progreso, y max() cubre ese
// hueco sin retroceder el contador delante del usuario.
const totalCompletedCount = computed(() =>
  Math.max(queueStats.value?.completed ?? 0, completedItemsRaw.value.length)
)
const totalFailedCount = computed(() =>
  Math.max(queueStats.value?.failed ?? 0, failedItemsRaw.value.length)
)
const statsTotalCount = computed(() => queueStats.value?.total ?? totalItemCount.value)

const visibleFailedSlice = computed(() =>
  filteredFailedItems.value.slice(0, failedLimit.value).map(mapFailedItem)
)


// Summary counts
const totalItemCount = computed(() => currentQueueItems().length)
const matchingCount = computed(() => {
  // La búsqueda recorre lo cargado (#601): activos y en cola completos, el
  // historial en su ventana. El resto del historial no está en memoria.
  return filteredActiveDownloads.value.length + filteredQueueItems.value.length + filteredCompletedItems.value.length + filteredFailedItems.value.length
})

const filterTabs = computed(() => [
  // All cuenta la cola real (stats); Completed y Failed cuentan lo cargado:
  // la pestaña dice lo que vas a ver, la píldora de arriba dice el total.
  { value: 'all' as const, label: 'All', icon: 'list', count: statsTotalCount.value },
  { value: 'active' as const, label: 'Active', icon: 'sync', count: activeDownloads.value.length },
  { value: 'queued' as const, label: 'Queued', icon: 'schedule', count: queuedCount.value },
  { value: 'completed' as const, label: 'Completed', icon: 'check_circle', count: completedItemsCount.value },
  { value: 'failed' as const, label: 'Failed', icon: 'error', count: failedItemsCount.value },
])

// ==============================================
// LIVE TELEMETRY & ARTIFACT METRICS
// ==============================================
const throughputKbps = ref<number>(0)
const artifactCounters = ref<{ audio: number; lrc: number; covers: number; booklets: number }>({
  audio: 0,
  lrc: 0,
  covers: 0,
  booklets: 0,
})
const progressSamples: { time: number; bytes: number }[] = []
const prevItemProgress = new Map<number | string, number>()

const successRate = computed<number>(() => {
  if (queueStats.value && typeof queueStats.value.success_rate === 'number') {
    return Math.round(queueStats.value.success_rate * 10) / 10
  }
  const finished = totalCompletedCount.value + totalFailedCount.value
  if (finished === 0) return 100.0
  return Math.round((totalCompletedCount.value / finished) * 1000) / 10
})

const formattedThroughput = computed<string>(() => {
  const kbps = throughputKbps.value
  if (kbps <= 0 || activeDownloads.value.length === 0) return '0 KB/s'
  if (kbps >= 1024) {
    return `${(kbps / 1024).toFixed(1)} MB/s`
  }
  return `${Math.round(kbps)} KB/s`
})

const etaSeconds = computed<number | null>(() => {
  const activeCount = activeDownloads.value.length
  const pendingCount = queuedCount.value
  if (activeCount === 0 && pendingCount === 0) return 0
  if (isPaused.value) return null

  const avgTrackBytes = 25 * 1024 * 1024 // ~25MB FLAC
  const remainingActivePercent = activeDownloads.value.reduce((acc, item) => acc + (100 - (item.progress || 0)), 0)
  const totalRemainingBytes = (pendingCount * avgTrackBytes) + ((remainingActivePercent / 100) * avgTrackBytes)

  const currentSpeedBytesPerSec = throughputKbps.value > 0 
    ? throughputKbps.value * 1024 
    : (activeCount > 0 ? 1.5 * 1024 * 1024 : 0)

  if (currentSpeedBytesPerSec <= 0) return null

  const est = Math.ceil(totalRemainingBytes / currentSpeedBytesPerSec)
  return Math.max(1, est)
})

const formattedEta = computed<string>(() => {
  const s = etaSeconds.value
  if (s === 0) return 'Completed'
  if (s === null) return activeDownloads.value.length > 0 ? 'Calculating...' : '--'
  if (s < 60) return `${s}s`
  const mins = Math.floor(s / 60)
  const secs = s % 60
  if (mins < 60) {
    return secs > 0 ? `${mins}m ${secs}s` : `${mins}m`
  }
  const hours = Math.floor(mins / 60)
  const remMins = mins % 60
  return `${hours}h ${remMins}m`
})

const eligibleQueueTotal = computed(() => {
  const stats = queueStats.value
  if (stats && typeof stats.initial_eligible_total === 'number' && stats.initial_eligible_total > 0) {
    return stats.initial_eligible_total
  }
  const submitted = stats?.submitted ?? totalItemCount.value
  const preflightExcluded = (stats?.skipped ?? 0) + (stats?.deduplicated ?? 0)
  const eligible = Math.max(0, submitted - preflightExcluded)
  return eligible > 0 ? eligible : totalItemCount.value
})

const overallProgress = computed(() => {
  // #601: denominador y completadas reales (stats), no la ventana cargada.
  const denominator = statsTotalCount.value || totalItemCount.value || queueStats.value?.total || 0
  if (denominator === 0) return 0
  const completedPart = totalCompletedCount.value * 100
  const activePart = activeDownloads.value.reduce((acc, item) => {
    const p = item.percent !== null && item.percent !== undefined ? item.percent : (item.progress || 0)
    return acc + Math.min(100, Math.max(0, p))
  }, 0)
  return Math.min(100, Math.max(0, (completedPart + activePart) / denominator))
})

const activeBatchProgress = computed(() => {
  if (activeDownloads.value.length === 0) return 0
  const total = activeDownloads.value.reduce((acc, item) => {
    const p = item.percent !== null && item.percent !== undefined ? item.percent : (item.progress || 0)
    return acc + Math.min(100, Math.max(0, p))
  }, 0)
  return Math.min(100, Math.max(0, total / activeDownloads.value.length))
})

// ==============================================
// VIRTUAL SCROLLING LOGIC FOR UP NEXT (10,000+ ROWS)
// Kernel compartido useVirtualWindow (ADR-0025). Paridad congelada: filas de
// 60 px, overscan 10, viewport 520, sin footer, sin throttle de scroll y sin
// reset. PROGRESS_THROTTLE_MS es de los eventos de progreso, no de scroll.
// ==============================================
const jumpPositionInput = ref<number | undefined>(undefined)

const {
  containerRef: queueContainerRef,
  scrollTop: queueScrollTop,
  viewportHeight: queueViewportHeight,
  totalHeight: totalVirtualHeight,
  startIndex: virtualStartIndex,
  endIndex: virtualEndIndex,
  offsetY: virtualOffsetY,
  visibleItems,
  handleScroll: onQueueScroll,
  scrollToOffset,
} = useVirtualWindow(filteredQueueItems, {
  rowHeight: ROW_HEIGHT,
  overscan: OVERSCAN,
  initialViewportHeight: 520,
  emptyViewportHeight: 520,
})

const visibleQueueItems = computed(() => {
  return visibleItems.value
    .map((item, idx) => ({
      ...mapQueueItem(item),
      absoluteIndex: virtualStartIndex.value + idx,
    }))
})

function jumpToPosition() {
  if (!jumpPositionInput.value || !queueContainerRef.value) return
  const targetIdx = Math.max(1, Math.min(filteredQueueItems.value.length, jumpPositionInput.value))
  scrollToOffset((targetIdx - 1) * ROW_HEIGHT)
}

// Helper functions
function getServiceBadgeClass(service: string | undefined): string {
  const classes: Record<string, string> = {
    'spotify': 'bg-[#1ed760]/10 text-[#1ed760] border border-[#1ed760]/20',
    'qobuz': 'bg-[#1a8fe3]/10 text-[#1a8fe3] border border-[#1a8fe3]/20',
    'tidal': 'bg-[#00d4aa]/10 text-[#00d4aa] border border-[#00d4aa]/20',
    'deezer': 'bg-[#ff0092]/10 text-[#ff0092] border border-[#ff0092]/20',
  }
  return classes[(service || '').toLowerCase()] || 'bg-gray-500/10 text-gray-400'
}

function formatTime(dateStr: string | undefined): string {
  if (!dateStr) return 'Recently'
  const date = new Date(dateStr)
  const now = new Date()
  const diff = now.getTime() - date.getTime()
  const hours = Math.floor(diff / (1000 * 60 * 60))
  if (hours < 1) return 'Just now'
  if (hours < 24) return `${hours}h ago`
  return 'Yesterday'
}

// Drag-and-Drop Reorder
const draggedIndex = ref<number | null>(null)

function onDragStart(absoluteIndex: number) {
  draggedIndex.value = absoluteIndex
}

function onDragOver(e: DragEvent) {
  e.preventDefault()
}

async function onDrop(targetAbsoluteIndex: number) {
  if (draggedIndex.value === null || draggedIndex.value === targetAbsoluteIndex) return

  const currentQueued = [...queuedItemsRaw.value]
  const [dragged] = currentQueued.splice(draggedIndex.value, 1)
  currentQueued.splice(targetAbsoluteIndex, 0, dragged)

  const orderedIds = currentQueued.map(item => item.id)
  draggedIndex.value = null

  try {
    await reorderQueue(orderedIds)
    await fetchData()
    toast.success('Queue order updated')
  } catch (e) {
    console.error('Failed to reorder queue:', e)
  }
}

function applyQueueStats(stats: ExtendedQueueStats | null | undefined) {
  if (!stats) return
  queueStats.value = stats
  if (typeof stats.audio_count === 'number') artifactCounters.value.audio = stats.audio_count
  else if (typeof stats.completed === 'number') artifactCounters.value.audio = stats.completed
  if (typeof stats.lrc_count === 'number') artifactCounters.value.lrc = stats.lrc_count
  else if (typeof stats.completed === 'number') artifactCounters.value.lrc = stats.completed
  if (typeof stats.cover_count === 'number') artifactCounters.value.covers = stats.cover_count
  else if (typeof stats.completed === 'number') artifactCounters.value.covers = stats.completed
  if (typeof stats.booklet_count === 'number') artifactCounters.value.booklets = stats.booklet_count
}

/** Tarjetas y estado del worker sin releer la cola entera. */
async function refreshStats() {
  try {
    const [stats, worker] = await Promise.all([queueApi.getQueueStats(), queueApi.getWorkerStatus()])
    applyQueueStats(stats)
    workerStatus.value = worker
  } catch (e) {
    console.error('Failed to refresh queue stats:', e)
  }
}

// Frescura. La vista vive en KeepAlive (keepAliveViews.ts): onMounted corre una
// vez y los eventos solo traen filas ya conocidas. Sin estas reglas la cola, las
// tarjetas y los jobs se quedaban con la primera lectura (prueba 2026-11-30).
// Oculta no trabaja: anota la recarga pendiente y la hace una vez al volver.
const REFRESH_DEBOUNCE_MS = 400
let viewActive = false
// 'stats': tarjetas y worker. 'new': además, las filas posteriores a la última
// conocida y los jobs (sin releer la cola entera). 'new-work': además de esas,
// el conjunto de trabajo completo (#609-A4: un reintento reencola filas con id
// menor que el watermark y `id > ?` no las trae). 'full': todo, con auditoría.
type RefreshKind = 'stats' | 'new' | 'new-work' | 'full'
const REFRESH_RANK: Record<RefreshKind, number> = { stats: 1, new: 2, 'new-work': 3, full: 4 }
let pendingRefresh: RefreshKind | null = null
let refreshTimer: ReturnType<typeof setTimeout> | null = null

function requestRefresh(kind: RefreshKind) {
  if (!pendingRefresh || REFRESH_RANK[kind] > REFRESH_RANK[pendingRefresh]) pendingRefresh = kind
  if (!viewActive || refreshTimer) return
  refreshTimer = setTimeout(() => {
    refreshTimer = null
    void runPendingRefresh()
  }, REFRESH_DEBOUNCE_MS)
}

/**
 * Final que llegó por evento (completada, cancelada o fallida), por fila. Una
 * recarga que salió antes del final trae la foto vieja («downloading»); sin
 * esto la fila se quedaba como activa para siempre (video del 2026-12-01: 16
 * «activas» con 3 hilos). Un evento de inicio posterior (reintento) lo borra.
 */
const terminalSeen = new Map<number, { status: string; message: string | null }>()

function applyTerminalSeen<T extends { id: number; status: string; error_message?: string | null }>(rows: T[]): T[] {
  if (terminalSeen.size === 0) return rows
  for (const row of rows) {
    const seen = terminalSeen.get(row.id)
    if (seen && (row.status === 'downloading' || row.status === 'queued' || row.status === 'pending')) {
      row.status = seen.status
      if (seen.message && !row.error_message) row.error_message = seen.message
    }
  }
  return rows
}

/** Filas completadas en vivo cuya calidad y fuente aún no se han releído. */
const completedToReload = new Set<number>()

/** Relee esas filas con lo que el backend verificó en disco. */
async function reloadCompletedRows() {
  if (completedToReload.size === 0) return
  const ids = [...completedToReload]
  completedToReload.clear()
  try {
    const fresh = new Map((await queueApi.getQueueRows(ids)).map(row => [row.id, row]))
    for (const item of rawQueueItems.value) {
      const row = fresh.get(item.id)
      if (row) Object.assign(item, row)
    }
    progressTick.value += 1
  } catch (e) {
    console.error('Failed to reload completed rows:', e)
  }
}

async function runPendingRefresh() {
  const kind = pendingRefresh
  pendingRefresh = null
  // Una lectura completa ya trae esas filas; las demás no releen el historial.
  if (kind === 'full') completedToReload.clear()
  else await reloadCompletedRows()
  if (kind === 'full') await fetchData()
  else if (kind === 'new' || kind === 'new-work') await fetchNewRows(kind === 'new-work')
  else if (kind === 'stats') await refreshStats()
}

/**
 * Filas que la vista aún no tiene, más tarjetas y jobs.
 *
 * #609-A4: con `includeWorkingSet`, además releer activos y en cola sin
 * filtro de id. Un reintento reencola filas conservando su id; si quedó por
 * debajo del watermark de la última lectura, `id > ?` no las trae nunca y la
 * fila desaparecería de la vista.
 */
async function fetchNewRows(includeWorkingSet = false) {
  const known = rawQueueItems.value
  const lastKnownId = known.reduce((max, item) => (item.id > max ? item.id : max), 0)
  try {
    const workingRead: Promise<EnrichedQueueItem[][]> = includeWorkingSet
      ? Promise.all([queueApi.getQueue('downloading'), queueApi.getQueue('queued')])
      : Promise.resolve([])
    const [rows, working] = await Promise.all([
      queueApi.getQueue(undefined, 50000, lastKnownId),
      workingRead,
      refreshStats(),
      loadJobs(),
    ])
    const knownIds = new Set(known.map(item => item.id))
    const fresh = applyTerminalSeen(rows.filter(item => !knownIds.has(item.id)))
    if (includeWorkingSet) {
      // La copia recién leída manda (mergeQueueRows: el último grupo gana);
      // terminalSeen se aplica después, sobre las copias ganadoras.
      rawQueueItems.value = applyTerminalSeen(mergeQueueRows(known, ...working, fresh))
      progressTick.value += 1
    } else if (fresh.length > 0) {
      rawQueueItems.value = [...known, ...fresh]
      progressTick.value += 1
    }
  } catch (e) {
    console.error('Failed to fetch new queue rows:', e)
  }
}

function cancelScheduledRefresh() {
  if (refreshTimer) {
    clearTimeout(refreshTimer)
    refreshTimer = null
  }
}

/**
 * #601: une las lecturas por estado en una cola sin duplicados. Dos consultas
 * concurrentes pueden ver la misma fila en dos estados (cambió de estado
 * entre ambas): manda la última copia, la instantánea más reciente.
 */
function mergeQueueRows(...groups: EnrichedQueueItem[][]): EnrichedQueueItem[] {
  const byId = new Map<number, EnrichedQueueItem>()
  for (const group of groups) {
    for (const row of group) byId.set(row.id, row)
  }
  return [...byId.values()]
}

// Fetch data
// #601: activos y en cola se leen completos (el conjunto de trabajo real);
// el historial completado/fallido llega en ventana de HISTORY_PAGE filas por
// estado: la vista pinta 50 por sección y los contadores reales están en
// get_queue_stats. Leer la cola entera costaba ~3 s de IPC con una cola de
// 38.000 filas y se repetía en cada reactivación de KeepAlive.
async function fetchData() {
  loading.value = true
  loadError.value = null
  // #609-A3: la lectura reemplaza el historial cargado; una página de «Show
  // More» en vuelo que llegue después ya no pertenece.
  bumpHistoryGeneration()
  try {
    const [active, queued, failed, completed, stats, worker, audit] = await Promise.all([
      queueApi.getQueue('downloading'),
      queueApi.getQueue('queued'),
      queueApi.getQueue('failed', HISTORY_PAGE, undefined, true),
      queueApi.getQueue('complete', HISTORY_PAGE, undefined, true),
      queueApi.getQueueStats(),
      queueApi.getWorkerStatus(),
      auditDownloadQueue().catch(() => null),
    ])

    rawQueueItems.value = applyTerminalSeen(mergeQueueRows(active, queued, failed, completed))
    completedExhausted.value = completed.length < HISTORY_PAGE
    failedExhausted.value = failed.length < HISTORY_PAGE
    // #609-A2: el cursor nace de la página cargada, no de la vista completa.
    completedHistoryCursor = completed.reduce((max, item) => (item.id > max ? item.id : max), 0)
    failedHistoryCursor = failed.reduce((max, item) => (item.id > max ? item.id : max), 0)
    applyQueueStats(stats)
    workerStatus.value = worker
    if (audit) {
      auditReport.value = audit
    }
    await loadJobs()
  } catch (e) {
    // Without flagging it, zero counters read as "no downloads".
    loadError.value = String(e)
    console.error('Failed to fetch queue data:', e)
  } finally {
    loading.value = false
  }
}

/**
 * #601: «Show More» de una sección del historial. Revela 50 filas más de la
 * ventana cargada y, cuando la ventana se agota y el backend tiene más,
 * pide la página siguiente.
 */
async function showMoreHistory(status: 'complete' | 'failed') {
  const isCompleted = status === 'complete'
  if (isCompleted) completedLimit.value += 50
  else failedLimit.value += 50

  const loaded = isCompleted ? completedItemsRaw.value : failedItemsRaw.value
  const exhausted = isCompleted ? completedExhausted : failedExhausted
  const total = isCompleted ? totalCompletedCount.value : totalFailedCount.value
  if (exhausted.value || loaded.length === 0 || loaded.length >= total) return
  await fetchNextHistoryPage(status)
}

/** Una petición de página del historial por estado en vuelo: dos «Show More»
 * concurrentes (o un «Show More» y el relleno de búsqueda) comparten la misma
 * promesa y el cursor avanza una sola vez, sin saltarse páginas. */
const historyPageInFlight: Partial<Record<'complete' | 'failed', Promise<boolean>>> = {}

function fetchNextHistoryPage(status: 'complete' | 'failed'): Promise<boolean> {
  const inFlight = historyPageInFlight[status]
  if (inFlight) return inFlight
  const job = doFetchHistoryPage(status).finally(() => {
    delete historyPageInFlight[status]
  })
  historyPageInFlight[status] = job
  return job
}

/**
 * Trae la página siguiente de un estado del historial con el cursor guardado
 * de la última página cargada (#609-A2). Devuelve true si trajo filas; una
 * página corta marca el historial agotado para ese estado.
 */
async function doFetchHistoryPage(status: 'complete' | 'failed'): Promise<boolean> {
  const isCompleted = status === 'complete'
  const exhausted = isCompleted ? completedExhausted : failedExhausted
  const cursor = () => (isCompleted ? completedHistoryCursor : failedHistoryCursor)
  // #609-A3: si el historial se limpia o se reemplaza mientras la página vuela,
  // la respuesta ya no pertenece y se descarta entera.
  const generation = historyGeneration
  try {
    const fresh = applyTerminalSeen(await queueApi.getQueue(status, HISTORY_PAGE, cursor(), true))
    if (generation !== historyGeneration) return false
    if (fresh.length < HISTORY_PAGE) exhausted.value = true
    if (fresh.length > 0) {
      const maxId = fresh.reduce((max, item) => (item.id > max ? item.id : max), 0)
      if (isCompleted) completedHistoryCursor = Math.max(completedHistoryCursor, maxId)
      else failedHistoryCursor = Math.max(failedHistoryCursor, maxId)
      const known = new Set(currentQueueItems().map(item => item.id))
      const add = fresh.filter(item => !known.has(item.id))
      if (add.length > 0) {
        rawQueueItems.value = [...rawQueueItems.value, ...add]
        progressTick.value += 1
      }
    }
    return fresh.length > 0
  } catch (e) {
    console.error('Failed to load more queue history:', e)
    return false
  }
}

/**
 * #609-A5: con búsqueda activa, el historial en ventana haría que la búsqueda
 * dijera «No completed downloads yet» sobre filas que simplemente no están
 * cargadas. Al activar la búsqueda se cargan las páginas restantes de ambos
 * estados, una sola vez y con el mismo cursor; la porción pintada sigue
 * limitada por completedLimit/failedLimit.
 */
let historySearchBackfill: Promise<void> | null = null

function backfillHistoryForSearch() {
  if (!searchQuery.value.trim() || historySearchBackfill) return
  const generation = historyGeneration
  historySearchBackfill = (async () => {
    for (const status of ['complete', 'failed'] as const) {
      const exhausted = status === 'complete' ? completedExhausted : failedExhausted
      while (!exhausted.value) {
        if (generation !== historyGeneration) return
        const got = await fetchNextHistoryPage(status)
        if (!got) break
      }
    }
  })().finally(() => {
    historySearchBackfill = null
  })
}

watch(searchQuery, (query) => {
  if (query.trim()) backfillHistoryForSearch()
})

/**
 * Handle progress event with max 4 updates/sec per track throttling and live telemetry calculation
 */
function handleProgressEvent(event: DownloadProgressEventPayload | null | undefined) {
  if (!event) return
  
  const queueId = event.queue_id ? parseInt(String(event.queue_id), 10) : (event.id ? parseInt(String(event.id), 10) : (event.item_id ? parseInt(String(event.item_id), 10) : undefined))
  if (queueId === undefined || isNaN(queueId)) return

  const hasTotalBytes = typeof event.total_bytes === 'number' && event.total_bytes > 0
  const totalBytes = hasTotalBytes ? event.total_bytes : (event.total_bytes === null ? null : undefined)
  const rawPercent = typeof event.percent === 'number' ? event.percent : (typeof event.progress_percent === 'number' ? event.progress_percent : (typeof event.percentage === 'number' ? event.percentage : undefined))
  const percent = event.total_bytes === null && (event.percent === null || event.percent === undefined) ? null : (typeof rawPercent === 'number' ? rawPercent : null)

  const status = event.status || (event.phase && ['complete', 'failed', 'cancelled', 'downloading', 'started'].includes(event.phase) ? event.phase : 'downloading')
  const isTerminal = event.terminal === true || status === 'completed' || status === 'complete' || status === 'failed' || status === 'cancelled' || status === 'stale_source' || status === 'error' || status === 'rejected_quality' || (percent !== null && percent >= 100)
  const isInitial = status === 'started' || (percent !== null && percent === 0)

  const now = Date.now()
  const lastTime = lastProgressTimestamps.get(queueId) || 0

  // Calculate delta progress for throughput calculation
  const prevPerc = prevItemProgress.get(queueId) ?? 0
  const currentPerc = percent ?? 0
  const deltaPerc = Math.max(0, currentPerc - prevPerc)
  prevItemProgress.set(queueId, currentPerc)

  const estTrackBytes = 25 * 1024 * 1024
  const deltaBytes = typeof event.bytes_downloaded === 'number'
    ? Math.max(0, event.bytes_downloaded - (event.prev_bytes || 0))
    : (deltaPerc / 100) * estTrackBytes

  if (deltaBytes > 0) {
    progressSamples.push({ time: now, bytes: deltaBytes })
  }

  // Prune samples older than 3.5 seconds
  const cutoff = now - 3500
  while (progressSamples.length > 0 && progressSamples[0].time < cutoff) {
    progressSamples.shift()
  }

  // Calculate instant throughput in KB/s
  if (typeof event.instant_kbps === 'number' && event.instant_kbps > 0) {
    throughputSample = Math.round(event.instant_kbps)
  } else if (progressSamples.length > 1) {
    const durationSec = Math.max(0.5, (now - progressSamples[0].time) / 1000)
    const totalBytesInWindow = progressSamples.reduce((sum, s) => sum + s.bytes, 0)
    const instantKbps = (totalBytesInWindow / durationSec) / 1024
    throughputSample = Math.round(
      throughputSample === 0 ? instantKbps : (throughputSample * 0.65 + instantKbps * 0.35)
    )
  }

  if (isTerminal) {
    const final = status === 'completed' || status === 'complete' || (percent !== null && percent >= 100 && status !== 'failed')
      ? 'complete'
      : status === 'cancelled' ? 'cancelled' : 'failed'
    terminalSeen.set(queueId, {
      status: final,
      message: event.message || (typeof event.error === 'string' ? event.error : null),
    })
  } else if (status === 'started' || isInitial) {
    terminalSeen.delete(queueId)
  }

  const item = rawQueueItems.value.find(q => q.id === queueId)
  // Una fila que la vista no tiene (job lanzado desde otra vista, o encolado
  // después de la última lectura) solo aparece releyendo la cola. Si su id no
  // supera el watermark de lo conocido, `id > ?` no la trae nunca (#609-A4:
  // filas reencoladas por un reintento): hace falta releer el conjunto de
  // trabajo, activos y en cola completos.
  if (!item) {
    const lastKnownId = rawQueueItems.value.reduce((max, q) => (q.id > max ? q.id : max), 0)
    requestRefresh(lastKnownId > 0 && queueId <= lastKnownId ? 'new-work' : 'new')
  } else if (isTerminal) {
    requestRefresh('stats')
  }
  const prevPhase = item?.phase
  const isPhaseChange = Boolean(event.phase && event.phase !== prevPhase)

  // Apply throttle for intermediate progress events (max 4 per sec = 250ms), but NEVER drop phase transitions
  if (!isTerminal && !isInitial && !isPhaseChange && now - lastTime < PROGRESS_THROTTLE_MS) {
    return
  }

  lastProgressTimestamps.set(queueId, now)
  if (isTerminal) {
    lastProgressTimestamps.delete(queueId)
    prevItemProgress.delete(queueId)
  }

  if (item) {
    if (percent !== null) {
      item.progress_percent = percent
      item.percent = percent
    } else {
      item.percent = null
    }

    if (typeof event.bytes_downloaded === 'number') {
      item.bytes_downloaded = event.bytes_downloaded
    }
    if (totalBytes !== undefined) {
      item.total_bytes = totalBytes
    }
    if (typeof event.instant_kbps === 'number') {
      item.instant_kbps = event.instant_kbps
    }
    if (typeof event.average_kbps === 'number') {
      item.average_kbps = event.average_kbps
    }
    if (event.phase) {
      item.phase = event.phase
    }
    if (event.message) {
      item.message = event.message
    }
    if (event.phase_timings) {
      item.phase_timings = event.phase_timings
    }

    // Maintain timeline without losing fast events
    if (!item.timeline) {
      item.timeline = []
    }
    const timelinePhase = event.phase || status
    const timeline = item.timeline
    const lastEntry = timeline.length > 0 ? timeline[timeline.length - 1] : null
    if (!lastEntry || lastEntry.phase !== timelinePhase) {
      timeline.push({
        phase: timelinePhase,
        timestamp: now,
        message: event.message,
      })
    }

    if (status === 'completed' || status === 'complete') {
      item.status = 'complete'
      item.progress_percent = 100
      item.percent = 100
      item.completed_at = new Date().toISOString()
      // #736/#737: el evento no trae calidad ni fuente; salen de la fila.
      completedToReload.add(queueId)
      artifactCounters.value.audio += 1
      artifactCounters.value.lrc += 1
      artifactCounters.value.covers += 1
      if (item.target_album && item.target_album.includes('Edition')) {
        artifactCounters.value.booklets += 1
      }
    } else if (status === 'cancelled') {
      // ADR-0022: cancelar no es fallar; el estado llega tal cual desde el backend.
      item.status = 'cancelled'
      item.error_message = event.message || (typeof event.error === 'string' ? event.error : null) || 'Download cancelled by user'
    } else if (status === 'failed' || status === 'stale_source' || status === 'error' || status === 'rejected_quality') {
      item.status = 'failed'
      item.error_message = event.message || (typeof event.error === 'string' ? event.error : null) || 'Download failed'
    } else if (status === 'started' || status === 'downloading') {
      item.status = 'downloading'
    }

    // Items are plain: a single notification invalidates the derived values that
    // read `currentQueueItems()`, instead of depending on each reactive field.
    scheduleProgressFlush(isTerminal || isPhaseChange)
  }
}

// Actions
async function pauseAll() {
  isProcessing.value = true
  try {
    await queueApi.pauseWorker()
    if (workerStatus.value) {
      workerStatus.value.paused = true
    }
    toast.info('Paused', 'Download queue paused')
  } catch (e) {
    toast.error('Failed to pause', String(e))
  } finally {
    isProcessing.value = false
  }
}

async function resumeAll() {
  isProcessing.value = true
  try {
    await queueApi.resumeWorker()
    if (workerStatus.value) {
      workerStatus.value.paused = false
    }
    toast.success('Resumed', 'Download queue resumed')
  } catch (e) {
    toast.error('Failed to resume', String(e))
  } finally {
    isProcessing.value = false
  }
}

async function togglePause() {
  if (isPaused.value) {
    await resumeAll()
  } else {
    await pauseAll()
  }
}

async function clearCompleted() {
  if (isProcessing.value) return
  const count = totalCompletedCount.value
  if (count === 0) return
  const confirmed = await confirm(`Clear ${count.toLocaleString()} completed downloads from the queue? Downloaded files will remain on disk.`, {
    title: 'Clear Completed Downloads',
    variant: 'warning'
  })
  if (confirmed !== true) return

  isProcessing.value = true
  try {
    // #609-A3: el historial cambia ya; una página de «Show More» en vuelo que
    // llegue después de la limpieza se descarta.
    bumpHistoryGeneration()
    await queueApi.clearQueue('complete')
    await fetchData()
    toast.success('Completed downloads cleared')
  } finally {
    isProcessing.value = false
  }
}

async function clearPendingQueue() {
  const count = queuedCount.value
  if (count === 0) return
  const confirmed = await confirm(`Are you sure you want to clear all ${count.toLocaleString()} pending downloads?`, {
    title: 'Clear Pending Downloads',
    variant: 'warning'
  })
  if (confirmed !== true) return
  
  isProcessing.value = true
  try {
    await queueApi.clearQueue('queued')
    await fetchData()
    toast.success(`Cleared ${count.toLocaleString()} queued items`)
  } finally {
    isProcessing.value = false
  }
}

async function removeQueueItem(id: number) {
  const confirmed = await confirm('Remove this track from the queue?', {
    title: 'Remove Track',
    variant: 'warning'
  })
  if (confirmed !== true) return
  
  isProcessing.value = true
  try {
    await queueApi.removeFromQueue(id)
    rawQueueItems.value = currentQueueItems().filter(q => q.id !== id)
    lastProgressTimestamps.delete(id)
  } finally {
    isProcessing.value = false
  }
}

async function showInFolder(trackId: number) {
  if (!trackId) return
  try {
    await libraryApi.showInFolder(trackId)
  } catch (e) {
    toast.error('Could not open folder', String(e))
  }
}

async function retryFailed() {
  isProcessing.value = true
  try {
    // #609-A3: el historial de fallidos cambia ya; ver clearCompleted.
    bumpHistoryGeneration()
    await queueApi.retryAllFailed()
    lastProgressTimestamps.clear()
    // Las filas reencoladas no deben volver a pintarse con su fallo anterior.
    for (const [id, seen] of terminalSeen) if (seen.status === 'failed') terminalSeen.delete(id)
    await fetchData()
    toast.success('Retrying failed downloads')
  } finally {
    isProcessing.value = false
  }
}

/**
 * #617: acción explícita (nunca automática) para limpiar las filas completadas
 * cuyo fichero ya no existe. Primero cuenta en el backend y muestra el número;
 * solo borra filas de `download_queue` después de la confirmación del usuario.
 */
async function cleanMissingDownloadRows() {
  if (isProcessing.value) return
  isProcessing.value = true
  missingRowsNotice.value = ''
  try {
    const count = await queueApi.countMissingDownloadFiles()
    if (count === 0) {
      missingRowsNotice.value = 'No missing files'
      toast.info('No missing files', 'Every completed row still has its file on disk.')
      return
    }

    missingRowsNotice.value = `${count.toLocaleString()} row${count === 1 ? '' : 's'} without file`
    const confirmed = await confirm(
      `Remove ${count.toLocaleString()} completed row${count === 1 ? '' : 's'} whose file no longer exists? Files on disk and the downloads ledger are not touched.`,
      { title: 'Clean rows without file', variant: 'warning' }
    )
    if (confirmed !== true) return

    // #609-A3: el historial cambia y una página de «Show More» en vuelo que
    // llegue después ya no pertenece.
    bumpHistoryGeneration()
    const removed = await queueApi.removeMissingDownloadRows()
    lastProgressTimestamps.clear()
    await fetchData()
    missingRowsNotice.value = removed === 0
      ? 'No missing files'
      : `${removed.toLocaleString()} row${removed === 1 ? '' : 's'} removed`
    toast.success(
      'Rows cleaned',
      `${removed.toLocaleString()} completed row${removed === 1 ? '' : 's'} without a file removed; files on disk were not touched.`
    )
  } catch (e) {
    toast.error('Could not clean rows without file', String(e))
  } finally {
    isProcessing.value = false
  }
}

// WF-DL-01: the backend only deletes `status = 'failed'`; completed and
// in-progress items are not part of that DELETE. The count shown and the one in
// the dialog are the total failed downloads, not the subset that passes the search filter.
async function clearFailed() {
  if (isProcessing.value) return
  const count = totalFailedCount.value
  if (count === 0) return
  const confirmed = await confirm(`Are you sure you want to clear all ${count.toLocaleString()} failed downloads?`, {
    title: 'Clear Failed Downloads',
    variant: 'warning'
  })
  if (confirmed !== true) return

  isProcessing.value = true
  try {
    // #609-A3: el historial de fallidos cambia ya; ver clearCompleted.
    bumpHistoryGeneration()
    await queueApi.clearAllFailed()
    lastProgressTimestamps.clear()
    await fetchData()
    toast.success(`Cleared ${count.toLocaleString()} failed items`)
  } catch (e) {
    toast.error('Failed to clear failed downloads', String(e))
  } finally {
    isProcessing.value = false
  }
}

async function clearHistory() {
  const confirmed = await confirm('Clear all finished downloads (completed, failed and cancelled)?', {
    title: 'Clear Download History',
    variant: 'warning'
  })
  if (confirmed !== true) return

  isProcessing.value = true
  try {
    // #609-A3: el historial entero cambia ya; ver clearCompleted.
    bumpHistoryGeneration()
    const cleared = await queueApi.clearDownloadHistory()
    lastProgressTimestamps.clear()
    await fetchData()
    toast.success(`Cleared ${cleared} history entries`)
  } finally {
    isProcessing.value = false
  }
}

async function retryItem(id: number) {
  await queueApi.retryItem(id)
  lastProgressTimestamps.delete(id)
  terminalSeen.delete(id)
  await fetchData()
}

// Settings
const downloadSettings = useDownloadSettings()
const folderSettings = downloadSettings.folderSettings
const settings = downloadSettings.generalSettings
const saveFolderSettings = downloadSettings.saveFolderSettings
const saveGeneralSettings = downloadSettings.saveGeneralSettings

const pathStatusIcon = computed(() => {
  switch (downloadSettings.downloadDto.path_status) {
    case 'valid': return 'check_circle'
    case 'missing': return 'folder_off'
    case 'not_writable': return 'lock'
    case 'unavailable': return 'disc_full'
    default: return 'help'
  }
})

const pathStatusLabel = computed(() => {
  switch (downloadSettings.downloadDto.path_status) {
    case 'valid': return 'Valid'
    case 'missing': return 'Missing'
    case 'not_writable': return 'Read-Only'
    case 'unavailable': return 'Unavailable'
    default: return 'Unknown'
  }
})

const pathStatusBadgeClass = computed(() => {
  switch (downloadSettings.downloadDto.path_status) {
    case 'valid': return 'text-emerald-500 dark:text-emerald-400'
    case 'missing': return 'text-amber-500 dark:text-amber-400'
    case 'not_writable': return 'text-red-500 dark:text-red-400'
    case 'unavailable': return 'text-red-500 dark:text-red-400'
    default: return 'text-text-secondary'
  }
})

const formattedFreeSpace = computed(() => {
  const bytes = downloadSettings.downloadDto.free_space_bytes
  if (!bytes || bytes <= 0) return null
  const gb = bytes / (1024 * 1024 * 1024)
  if (gb >= 1000) {
    return `${(gb / 1024).toFixed(1)} TB`
  }
  return `${gb.toFixed(1)} GB`
})

function handleInputDownloadPath(val: string) {
  downloadSettings.downloadDto.library_root = val
}

const loadDownloadSettings = async () => {
  try {
    await downloadSettings.loadSettings()
  } catch (e) {
    console.warn('Failed to load download settings:', e)
  }
}

async function browseDownloadFolder() {
  const chosen = await downloadSettings.browseDownloadDirectory()
  if (chosen) {
    downloadSettings.downloadDto.library_root = chosen
  }
}

async function saveSettings() {
  isProcessing.value = true
  try {
    folderSettings.base_folder = downloadSettings.downloadDto.library_root
    await saveFolderSettings()
    await saveGeneralSettings()
    showSettingsPanel.value = false
    toast.success('Settings saved', 'Download preferences updated')
  } catch (e) {
    toast.error('Failed to save settings', String(e))
  } finally {
    isProcessing.value = false
  }
}

let unlistenProgress: (() => void) | null = null
let unlistenJobProgress: (() => void) | null = null

// Initialize
onMounted(async () => {
  // Sin KeepAlive (tests, o si sale del include) onActivated no llega nunca.
  viewActive = true
  // FE-10: consume the /downloads?filter=failed deep-link (DashboardView
  // "Go to failed downloads") by selecting the matching view filter.
  // Optional chaining: the view can render without a router context (tests).
  if (route?.query?.filter === 'failed') {
    viewFilter.value = 'failed'
  }

  await loadDownloadSettings()
  await fetchData()
  await loadJobAccounts()
  unlistenProgress = await on<DownloadProgressEventPayload>(TauriEvents.DOWNLOAD_PROGRESS, handleProgressEvent)
  unlistenJobProgress = await onDownloadJobProgress(handleDownloadJobProgress)
})

// onActivated también corre tras el primer montaje: esa lectura ya la hizo
// onMounted, así que la primera activación solo marca la vista como visible.
let activatedOnce = false
onActivated(() => {
  viewActive = true
  if (!activatedOnce) {
    activatedOnce = true
    if (pendingRefresh) requestRefresh(pendingRefresh)
    return
  }
  // Pintar lo aplicado mientras estaba oculta, antes de releer.
  flushProgress()
  for (const payload of hiddenJobProgress.values()) handleDownloadJobProgress(payload)
  hiddenJobProgress.clear()
  pendingRefresh = null
  void fetchData()
})

onDeactivated(() => {
  viewActive = false
  cancelScheduledRefresh()
  cancelProgressFlush()
  // La siguiente activación relee todo; nada pendiente que conservar.
})

onUnmounted(() => {
  viewActive = false
  cancelScheduledRefresh()
  cancelProgressFlush()
  if (unlistenProgress) {
    unlistenProgress()
    unlistenProgress = null
  }
  if (unlistenJobProgress) {
    unlistenJobProgress()
    unlistenJobProgress = null
  }
})
</script>

<style scoped>
.custom-scrollbar::-webkit-scrollbar {
  width: 6px;
  height: 6px;
}

.custom-scrollbar::-webkit-scrollbar-track {
  background: transparent;
}

.custom-scrollbar::-webkit-scrollbar-thumb {
  background: rgba(128, 128, 128, 0.25);
  border-radius: 4px;
}

.custom-scrollbar::-webkit-scrollbar-thumb:hover {
  background: rgba(128, 128, 128, 0.45);
}

/* Slow spin animation for active icon */
@keyframes spin-slow {
  from {
    transform: rotate(0deg);
  }
  to {
    transform: rotate(360deg);
  }
}

.animate-spin-slow {
  animation: spin-slow 2s linear infinite;
}

/* Progress bar shine effect */
@keyframes shine {
  0% {
    transform: translateX(-100%);
  }
  100% {
    transform: translateX(200%);
  }
}

.progress-shine {
  animation: shine 2s ease-in-out infinite;
  background: linear-gradient(
    90deg,
    transparent,
    rgba(255, 255, 255, 0.3),
    transparent
  );
}

/* Progress bar animation */
.progress-bar-animated {
  position: relative;
  overflow: hidden;
}

/* Drag cursor */
.cursor-grab {
  cursor: grab;
}

.cursor-grab:active {
  cursor: grabbing;
}

/* Collapse transition */
.collapse-enter-active,
.collapse-leave-active {
  transition: all 0.3s ease;
  overflow: hidden;
}
.collapse-enter-from,
.collapse-leave-to {
  opacity: 0;
  max-height: 0;
  transform: translateY(-10px);
}
.collapse-enter-to,
.collapse-leave-from {
  opacity: 1;
  max-height: 1000px;
}

/* Expand transition for error details */
.expand-enter-active,
.expand-leave-active {
  transition: all 0.2s ease;
  overflow: hidden;
}
.expand-enter-from,
.expand-leave-to {
  opacity: 0;
  max-height: 0;
  transform: scaleY(0.95);
}
.expand-enter-to,
.expand-leave-from {
  opacity: 1;
  max-height: 200px;
  transform: scaleY(1);
}

/* Slide-right transition for settings panel */
.slide-right-enter-active,
.slide-right-leave-active {
  transition: transform 0.3s ease;
}
.slide-right-enter-from,
.slide-right-leave-to {
  transform: translateX(100%);
}
.slide-right-enter-to,
.slide-right-leave-from {
  transform: translateX(0);
}

/* Fade transition for overlay and modals */
.fade-enter-active,
.fade-leave-active {
  transition: opacity 0.2s ease;
}
.fade-enter-from,
.fade-leave-to {
  opacity: 0;
}
</style>
