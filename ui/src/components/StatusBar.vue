<template>
  <!-- PL-06: the bottom bar no longer collapses. It used to be `v-if="!isCollapsed"`
       with a floating button to bring it back; the user asked that there be no
       way to collapse it, so the persistence of `syncify_statusbar_collapsed`
       goes away too: keeping it would have left anyone who already had it
       collapsed with no bar and no button to recover it.

       UI-CORR-1 (10-oct-2026): REAL and flexible height. It used to be a fixed
       `h-8`, and the central mini player (PL-08) needed more than 32px: its
       progress bar and controls were clipped by the bar itself. Now the
       minimum height is `min-h-12` (48px) and it grows with the content
       (`h-auto`), with no ceiling to clip it. `App.vue` reserves exactly that
       real height through `--status-bar-h` (see STATUS_BAR_MIN_HEIGHT_PX) in
       `#page-content`, so the layout padding does not depend on a hardcoded
       constant. -->
  <div
    ref="statusBarEl"
    :class="[
      'status-bar fixed bottom-0 left-0 right-0 h-auto min-h-12 bg-shell border-t border-line',
      'flex items-center gap-x-2 gap-y-1 flex-wrap px-3 md:px-6 py-2 text-xs',
      overlayActive ? 'z-0' : (showSyncPopover || showNetworkPopover || showStoragePopover || showOutputDevicePopover) ? 'z-[160]' : 'z-[50]'
    ]"
  >
    <!-- Left Section: Background Processes (BP-02/BP-04).
         It does not announce active downloads: those are checked in DownloadsView. -->
    <button
      type="button"
      class="status-section sync-status inline-flex items-center gap-2 h-8 px-3 rounded-full border border-transparent hover:border-line-control hover:bg-surface cursor-pointer transition-colors shrink-0"
      aria-haspopup="dialog"
      :aria-expanded="showSyncPopover"
      @click="toggleSyncPopover"
      :title="syncTooltip"
      aria-label="Background Processes"
    >
      <template v-if="syncState === 'syncing'">
        <AppIcon name="sync" size="xs" class="text-info animate-spin" />
        <span class="sync-status__label text-info">
          <template v-if="backgroundTasks.length > 1">{{ backgroundTasks.length }} background processes</template>
          <template v-else>{{ syncService }}...</template>
        </span>
        <span v-if="backgroundHasDeterminateProgress" class="text-info">{{ syncProgress }}%</span>
      </template>

      <template v-else-if="syncState === 'idle'">
        <AppIcon name="check_circle" size="xs" class="text-ok" />
        <span class="sync-status__label text-ink-2">Background Processes</span>
      </template>

      <template v-else-if="syncState === 'error'">
        <AppIcon name="warning" size="xs" class="text-error" />
        <span class="sync-status__label text-error">Background process failed</span>
      </template>

      <template v-else-if="syncState === 'paused'">
        <AppIcon name="pause_circle" size="xs" class="text-warn" />
        <span class="sync-status__label text-warn">Background process paused</span>
      </template>
    </button>

    
    <!-- Background Processes Popover (BP-02/BP-04)
         Renamed from "Sync Details": this panel no longer describes ONE
         sync, it describes the set of BACKGROUND processes
         (sync, metadata enrichment, lyrics). That is why it filters out
         `download` (foreground in DownloadsView) and `scan` / `import`
         started synchronously from the UI (AccountsView.vue:1359-1396). -->
    <Transition name="slide-up">
      <div v-if="showSyncPopover" :class="['status-popover absolute z-[160] left-3 w-64 bg-surface border border-line rounded-xl shadow-xl p-4', 'bottom-full mb-2']">
        <div class="flex items-center justify-between mb-3">
          <span class="font-medium text-ink">Background Processes</span>
          <IconButton
            label="Close background processes"
            icon="close"
            icon-size="xs"
            icon-class="text-ink-2"
            class="icon-btn-target p-1 hover:bg-elevated rounded"
            @click="showSyncPopover = false"
          />
        </div>

        <div v-if="syncState === 'syncing' && taskProgressRows.length > 0" class="space-y-2">
          <div class="flex items-center gap-2">
            <AppIcon name="sync" size="md" class="text-info animate-spin" />
            <span class="text-ink-2">{{ syncService }}</span>
          </div>
          <div v-if="taskProgressRows.length > 1" class="text-xs text-ink-3">
            {{ taskProgressRows.length }} tasks in progress
          </div>
          <div v-for="row in taskProgressRows" :key="row.id" class="space-y-1">
            <div class="flex items-center justify-between gap-2">
              <span class="text-ink-2 text-xs truncate">{{ row.name }}</span>
              <div class="flex items-center gap-2 shrink-0">
                <span class="text-ink-2 text-xs font-mono shrink-0">
                  <template v-if="row.determinate">{{ row.detail }} · {{ Math.round(row.progress) }}%</template>
                  <template v-else>{{ row.detail }}</template>
                </span>
                <button
                  v-if="row.cancellable"
                  type="button"
                  :disabled="row.cancelling"
                  :aria-label="`Cancel ${row.name}`"
                  :data-testid="`cancel-task-${row.id}`"
                  class="btn btn--ghost btn--compact target-min text-xs text-error"
                  @click="cancelTask(row.id)"
                >
                  {{ row.cancelling ? 'Cancelling…' : 'Cancel' }}
                </button>
              </div>
            </div>
            <ProgressBar :value="row.progress" :indeterminate="!row.determinate" tone="info" size="sm" :label="row.name" />
          </div>
          <div v-if="syncETA" class="text-xs text-ink-3">ETA: ~{{ syncETA }}</div>
          <button v-if="runningSyncTask" @click="goToAccounts" class="w-full mt-2 py-2 bg-accent-soft text-accent hover:bg-accent/30 rounded-lg text-sm">
            Manage Sync in Accounts
          </button>
        </div>

        <div v-else-if="syncState === 'error'" class="text-sm space-y-2">
          <p class="text-error select-text">{{ syncErrorMessage }}</p>
          <div class="flex items-center gap-2">
            <button
              v-if="hasAuthFailedTask"
              type="button"
              data-testid="status-bar-reconnect"
              class="flex-1 py-2 px-3 bg-accent-soft text-accent hover:bg-accent/30 rounded-lg text-xs font-medium target-min cursor-pointer"
              @click="openAccountsForAuth"
            >
              Reconnect in Accounts
            </button>
            <button
              v-else-if="retryableFailedTasks.length > 0"
              type="button"
              data-testid="status-bar-retry-sync"
              :disabled="isRetryingSync"
              class="flex-1 py-2 px-3 bg-accent-soft text-accent hover:bg-accent/30 rounded-lg text-xs font-medium target-min cursor-pointer disabled:opacity-50"
              @click="retrySync"
            >
              {{ isRetryingSync ? 'Retrying…' : 'Retry Sync' }}
            </button>
            <button
              type="button"
              data-testid="status-bar-dismiss-failed"
              class="py-2 px-3 bg-elevated text-ink-2 hover:text-ink rounded-lg text-xs font-medium target-min cursor-pointer"
              :class="hasAuthFailedTask || retryableFailedTasks.length > 0 ? '' : 'flex-1'"
              @click="dismissFailedTasks"
            >
              Dismiss
            </button>
          </div>
        </div>

        <div v-else-if="syncState === 'paused'" class="text-sm">
          <p class="text-warn mb-2 flex items-center gap-2">
            <AppIcon name="pause_circle" />
            Background process paused
          </p>
          <button @click="goToAccounts" class="w-full py-2 bg-accent-soft text-accent hover:bg-accent/30 rounded-lg text-sm">
            Open Accounts
          </button>
        </div>

        <!-- No background processes: we say so, rather than opening an empty
             panel or showing the status of an unrelated download. -->
        <div v-else class="text-sm text-ink-2">
          <p>No background processes running.</p>
          <p class="text-xs text-ink-3 mt-1">Last synced: {{ lastSyncTime }}</p>
          <button @click="syncAll" class="w-full mt-3 py-2 bg-accent-soft text-accent hover:bg-accent/30 rounded-lg text-sm">
Open Accounts to Sync
          </button>
        </div>
      </div>
    </Transition>


    <!-- Center Section: Network & Operations
         BP-03: a THIRD progress bar ("Global Progress: covers every active
         task at once") with the name of the active task used to live here.
         It is removed. The global bar is the 2 px one in the header (App.vue)
         and the per-process detail lives in "Background Processes", above. -->
    <span class="h-3.5 w-px bg-line hidden sm:block shrink-0" aria-hidden="true"></span>
    <div class="flex items-center">
      <!-- UI-CORR-2 (10-oct-2026): the "Online" button is on the left, but
           its popover used to center on the bar (`left-1/2 -translate-x-1/2`),
           so it flew up to 300px away from the text the user had
           clicked. Now the button is the anchor itself: it lives in a
           `relative` container and the popover is positioned relative to it
           (`left-1/2 -translate-x-1/2` + `bottom-full`), so it stays centered
           OVER the button. On narrow screens the panel overflows to the
           left/right, so it is clamped to the viewport with `left-0
           right-auto` + `max-w` (see networkPopoverStyle). The `relative` creates
           the positioning context without touching the Z axis: the bar keeps
           raising its stacking (z-[160] when a popover opens), and the panel
           inherits that level instead of creating a new one. -->
      <div class="relative">
        <button
          type="button"
          class="status-section network-status inline-flex items-center gap-2 h-8 px-3 rounded-full border border-transparent hover:border-line-control hover:bg-surface cursor-pointer transition-colors appearance-none bg-transparent text-left"
          @click="toggleNetworkPopover"
          data-testid="status-bar-network"
          title="Network status"
          :aria-label="`Network status: ${networkLabel}`"
          aria-haspopup="dialog"
          :aria-expanded="showNetworkPopover"
        >
          <span :class="['w-2 h-2 rounded-full', isOnline ? 'bg-ok' : 'bg-error']" aria-hidden="true"></span>
          <span :class="['network-status__label', isOnline ? 'text-ink-2' : 'text-error']" data-testid="status-bar-network-label">{{ networkLabel }}</span>
        </button>

        <!-- Network Popover: anchored to the Online button (see comment above). -->
        <Transition name="slide-up">
          <div v-if="showNetworkPopover" :style="networkPopoverStyle()" class="status-popover absolute z-[160] w-72 max-w-[calc(100vw-1.5rem)] bg-surface border border-line rounded-xl shadow-xl p-4">
            <div class="flex items-center justify-between mb-3">
              <span class="font-medium text-ink">Network Status</span>
              <IconButton
                label="Close network status"
                icon="close"
                icon-size="xs"
                icon-class="text-ink-2"
                class="icon-btn-target p-1 hover:bg-elevated rounded"
                @click="showNetworkPopover = false"
              />
            </div>

            <div class="space-y-3 text-sm">
              <div class="flex items-center justify-between">
                <span class="text-ink-2">Download Speed</span>
                <StatusBarDownloadSpeed :speed-source="downloadSpeedSource" />
              </div>

              <div class="border-t border-line pt-3 mt-3">
                <p class="text-ink-2 mb-2">Services</p>
                <div class="space-y-2">
                  <div
                    v-for="service in services"
                    :key="service.name"
                    class="flex items-center justify-between"
                    :data-testid="`status-bar-service-${service.name}`"
                    :data-connection-state="service.state"
                  >
                    <span class="text-ink-2">{{ formatServiceName(service.name) }}</span>
                    <span
                      :class="[serviceToneClass(SERVICE_CONNECTION_DESCRIPTORS[service.state].tone), 'flex items-center gap-1']"
                      :data-tone="SERVICE_CONNECTION_DESCRIPTORS[service.state].tone"
                    >
                      <AppIcon :name="SERVICE_CONNECTION_DESCRIPTORS[service.state].icon" size="xs" />
                      {{ SERVICE_CONNECTION_DESCRIPTORS[service.state].label }}
                    </span>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </Transition>
      </div>
    </div>
    
    <!-- PL-08: Status bar center — Current track, error recovery, and mini player -->
    <div
      v-if="current || showPlaybackError"
      class="status-center-player flex-1 flex items-center justify-center gap-2 min-w-0 mx-2 text-xs"
      data-testid="status-bar-player"
      @contextmenu.prevent="openMiniTrackMenu"
    >
      <div
        v-if="showPlaybackError"
        class="status-bar-playback-error basis-full sm:basis-auto flex items-center gap-2 px-2 py-1 rounded-lg border border-error/40 bg-error/10 min-w-0"
        role="alert"
        data-testid="status-bar-playback-error"
      >
        <AppIcon
          :name="statusView.icon || 'warning'"
          size="xs"
          class="text-error shrink-0"
        />
        <span
          class="text-xs text-ink truncate min-w-0 flex-1 sm:flex-initial sm:max-w-[240px] xl:max-w-[320px]"
          :title="statusDetail || statusView.label"
          data-testid="status-bar-playback-error-detail"
        >{{ statusDetail || statusView.label }}</span>
        <button
          type="button"
          class="btn btn--danger-solid btn--compact target-min text-xs shrink-0"
          data-testid="status-bar-playback-retry"
          @click="retryCurrent"
        >Retry</button>
        <button
          type="button"
          class="btn btn--secondary btn--compact target-min text-xs shrink-0"
          data-testid="status-bar-playback-skip"
          @click="next"
        >Skip</button>
      </div>
      <!-- Desde lg el reproductor vive en el dock de la barra lateral; aquí
           queda la calidad de lo que suena (Stitch «Estructura Base»), el
           volumen y el botón de pantalla completa. En ventanas estrechas, sin
           barra lateral, siguen aquí la carátula, el título y los controles. -->
      <button
        v-if="current && qualityBadge"
        type="button"
        @click="openFullscreen"
        class="hidden lg:inline-flex items-center gap-2 h-8 px-3 rounded-full bg-surface border border-line-control text-xs font-medium text-ink-2 hover:border-line-strong hover:text-ink tabular-nums whitespace-nowrap transition-colors shrink-0"
        :title="`Playback quality · ${qualityBadge.service} · ${qualityBadge.label}`"
        data-testid="status-bar-quality"
      >
        <span class="font-semibold text-ink">{{ qualityBadge.service }}</span>
        <span class="h-3 w-px bg-line shrink-0" aria-hidden="true"></span>
        <span>{{ qualityBadge.label }}</span>
      </button>
      <!-- PL-09: Cover with hover affordance and click to expand -->
      <button
        v-if="current"
        @click="openFullscreen"
        data-testid="status-bar-track-cover"
        class="group relative w-8 h-8 rounded overflow-hidden shrink-0 cursor-pointer focus-visible:focus-ring lg:hidden"
        title="Expand player (Fullscreen)"
        aria-label="Expand player (Fullscreen)"
      >
        <TrackCover
          :src="current.coverUrl"
          :item-id="current.id"
          :alt="current.album ?? current.title"
          size-class="w-6 h-6 text-[10px]"
          rounded="rounded"
        />
        <!-- Hover affordance: overlay with expand icon -->
        <div
          class="absolute inset-0 bg-shell/80 opacity-0 group-hover:opacity-100 transition-opacity flex items-center justify-center text-ink"
          data-testid="cover-expand-hint"
        >
          <AppIcon name="open_in_full" size="xs" />
        </div>
      </button>

      <!-- Title and artist (clickable to expand) -->
      <button
        v-if="current"
        type="button"
        @click="openFullscreen"
        class="flex items-center gap-2 min-w-0 max-w-[200px] sm:max-w-[280px] truncate text-left cursor-pointer hover:text-accent transition-colors rounded focus-visible:outline-2 focus-visible:outline-transparent focus-visible:ring-2 focus-visible:ring-accent lg:hidden"
        title="Expand player (Fullscreen)"
        data-testid="status-bar-track-info"
      >
        <span class="font-medium text-ink truncate">{{ current.title }}</span>
        <span class="status-bar-track-artist text-ink-3 shrink-0">·</span>
        <span class="status-bar-track-artist text-ink-2 truncate text-[11px]">{{ current.artist }}</span>
      </button>

      <FavoriteButton v-if="current" class="shrink-0 lg:hidden" size="sm" :id="current.id" :name="current.title" :initial="current.isFavorite" />

      <!-- Mini transport: prev, play/pause, next -->
      <div v-if="current" class="flex items-center gap-0.5 shrink-0 lg:hidden">
        <IconButton
          @click="previous"
          class="icon-btn-target status-bar-btn target-min inline-flex items-center justify-center rounded hover:bg-elevated text-ink-2 hover:text-ink transition-colors"
          label="Previous track"
          icon="skip_previous"
          icon-size="md"
          data-testid="status-bar-prev"
        />
        <button
          type="button"
          @click="toggle"
          class="icon-btn-target status-bar-btn target-min inline-flex items-center justify-center rounded hover:bg-elevated text-ink hover:text-accent transition-colors"
          :title="statusView.label"
          :aria-label="statusView.label"
          :data-status="playbackStatus"
          data-testid="status-bar-toggle"
        >
          <span
            v-if="statusView.spinner"
            class="block h-3.5 w-3.5 border-2 border-current border-t-transparent rounded-full animate-spin"
            :data-testid="playbackStatus === 'loading' ? 'status-bar-loading' : 'status-bar-buffering'"
            aria-hidden="true"
          ></span>
          <AppIcon
            v-else-if="statusView.icon"
            :name="statusView.icon"
            size="lg"
            :class="{ 'text-warn': playbackStatus === 'error' || playbackStatus === 'unavailable' }"
            data-testid="status-bar-status-icon"
          />
        </button>
        <IconButton
          @click="next"
          class="icon-btn-target status-bar-btn target-min inline-flex items-center justify-center rounded hover:bg-elevated text-ink-2 hover:text-ink transition-colors"
          label="Next track"
          icon="skip_next"
          icon-size="md"
          data-testid="status-bar-next"
        />
      </div>

      <!-- Elapsed / total time -->
      <StatusBarClock v-if="current && durationSec > 0" :clock-source="playbackClockSource" />

      <AudioOutputDeviceSwitcher
        v-if="current"
        variant="statusbar"
        test-id-prefix="status-bar-output-device"
        @open-change="showOutputDevicePopover = $event"
      />

      <!-- #735: with the volume at 0 the track "plays" and nothing sounds. The
           state is always visible here and one click gets the sound back. -->
      <button
        v-if="current"
        type="button"
        @click="toggleSilence"
        class="icon-btn-target status-bar-btn target-min inline-flex items-center justify-center gap-1 rounded hover:bg-elevated transition-colors shrink-0"
        :class="isSilent ? 'text-warn' : 'text-ink-2 hover:text-ink'"
        :title="isSilent ? 'No sound: click to restore it' : 'Mute'"
        aria-label="Mute"
        :aria-pressed="isSilent"
        data-testid="status-bar-volume"
      >
        <AppIcon :name="isSilent ? 'volume_off' : volumePercent < 50 ? 'volume_down' : 'volume_up'" size="md" />
        <span class="status-bar-volume__label font-mono text-[10px] tabular-nums">{{ isSilent ? 'Muted' : `${volumePercent}%` }}</span>
      </button>

      <!-- Explicit button to expand to fullscreen -->
      <IconButton
        v-if="current"
        @click="openFullscreen"
        class="icon-btn-target status-bar-btn status-bar-expand target-min inline-flex items-center justify-center rounded hover:bg-elevated text-ink-2 hover:text-ink transition-colors shrink-0"
        label="Fullscreen"
        icon="open_in_full"
        icon-size="md"
        data-testid="status-bar-expand-btn"
      />
    </div>
    <!-- Keep the center free when nothing is playing -->
    <div v-else class="flex-1"></div>


    <!-- BP-03: Settings does NOT live here. With the mini player taking the
         center, the bottom bar only has room for Background Processes,
         Online/Network and Storage; Settings goes back to the sidebar
         (App.vue), where there is plenty of room for text + icon. The button and
         `goToSettings()` are removed instead of being left orphaned. -->

    <!-- Logs y Settings salen de la barra lateral y viven aquí (Stitch
         «Estructura Base»). Son enlaces reales dentro de un <nav>: los
         escenarios e2e navegan con `nav a[href]`. -->
    <nav class="flex items-center gap-2 shrink-0" aria-label="Utilities" data-testid="status-bar-utilities">
      <a
        v-for="item in UTILITY_ITEMS"
        :key="item.to"
        :href="item.to"
        :data-testid="item.testid"
        :aria-current="isUtilityActive(item) ? 'page' : undefined"
        :class="[
          'inline-flex items-center justify-center gap-2 h-8 px-3 rounded-full border text-xs font-semibold tracking-wide whitespace-nowrap transition-colors',
          isUtilityActive(item)
            ? 'bg-accent-soft border-line-strong text-ink'
            : 'bg-surface border-line-control text-ink-2 hover:border-line-strong hover:text-ink',
        ]"
        @click.prevent="goTo(item.to)"
      >
        <AppIcon :name="item.icon" size="xs" class="md:hidden" />
        <span class="hidden md:inline">{{ item.label }}</span>
        <span class="md:hidden sr-only">{{ item.label }}</span>
      </a>
    </nav>

    <!-- Storage keeps the bottom-right corner and its popover anchored to
         right-3. -->
    <button
      type="button"
      class="status-section storage-info hidden sm:inline-flex items-center gap-2 h-8 px-3 rounded-full border border-line-control bg-surface hover:border-line-strong cursor-pointer transition-colors shrink-0 appearance-none text-left"
      @click="toggleStoragePopover"
      title="Storage usage"
      aria-haspopup="dialog"
      :aria-expanded="showStoragePopover"
      data-testid="status-bar-storage"
    >
      <AppIcon name="hard_drive_2" size="xs" class="text-ink-2" />
      <span class="text-ink-2">{{ storageUsed }} / {{ storageTotal }}</span>
      
      <!-- Mini Progress Bar -->
      <span class="mini-progress-bar w-10">
        <ProgressBar
          :value="storagePercent"
          :tone="storageProgressTone"
          size="xs"
          label="Storage usage"
        />
      </span>
    </button>
    
    <!-- Storage Popover -->
    <Transition name="slide-up">
      <div v-if="showStoragePopover" :class="['status-popover absolute z-[160] right-3 w-72 bg-surface border border-line rounded-xl shadow-xl p-4', 'bottom-full mb-2']">
        <div class="flex items-center justify-between mb-3">
          <span class="font-medium text-ink">Storage Details</span>
          <IconButton
            label="Close storage details"
            icon="close"
            icon-size="xs"
            icon-class="text-ink-2"
            class="icon-btn-target p-1 hover:bg-elevated rounded"
            @click="showStoragePopover = false"
          />
        </div>
        
        <div class="space-y-3 text-sm">
          <div class="flex items-center justify-between">
            <span class="text-ink-2">Library Size</span>
            <span class="text-ink">{{ storageUsed }}</span>
          </div>
          <div class="flex items-center justify-between">
            <span class="text-ink-2">Available Space</span>
            <span class="text-ink">{{ storageAvailable }}</span>
          </div>
          
          <ProgressBar
            :value="storagePercent"
            :tone="storageProgressTone"
            size="md"
            label="Storage usage"
          />
          
          <div class="border-t border-line pt-3 space-y-2">
            <p class="text-ink-2 mb-2">Breakdown</p>
            <div v-for="format in storageBreakdown" :key="format.name" class="flex items-center justify-between">
              <span class="text-ink-2">{{ format.name }}</span>
              <span class="text-ink-2">{{ format.size }} ({{ format.percent }}%)</span>
            </div>
          </div>
          
          <div class="pt-2">
            <p class="text-ink-3 text-xs truncate mb-2">{{ storagePath }}</p>
            <button @click="changeLocation" class="w-full py-2 bg-accent-soft text-accent hover:bg-accent/30 rounded-lg text-sm">
              Change Location
            </button>
          </div>
        </div>
      </div>
    </Transition>

    <!-- Ventana estrecha (< lg): barra inferior con Dashboard, Library,
         Playlists, Downloads y More (decisión de diseño). Va dentro de la barra
         de estado para que `--status-bar-h` mida las dos juntas. -->
    <nav
      class="lg:hidden basis-full grid grid-cols-5 gap-1 pt-1 border-t border-line"
      aria-label="Sections"
      data-testid="mobile-tab-bar"
    >
      <a
        v-for="tab in MOBILE_TABS"
        :key="tab.to"
        :href="tab.to"
        :aria-current="isTabActive(tab) ? 'page' : undefined"
        :class="[
          'target-min flex flex-col items-center justify-center gap-0.5 py-1 rounded-lg text-xs font-medium transition-colors',
          isTabActive(tab) ? 'text-ink bg-accent-soft' : 'text-ink-2 hover:text-ink',
        ]"
        @click.prevent="goTo(tab.to)"
      >
        <AppIcon :name="tab.icon" :active="isTabActive(tab)" size="lg" />
        <span>{{ tab.label }}</span>
      </a>
      <button
        type="button"
        class="target-min flex flex-col items-center justify-center gap-0.5 py-1 rounded-lg text-xs font-medium text-ink-2 hover:text-ink transition-colors"
        aria-controls="app-nav-drawer"
        data-testid="mobile-tab-more"
        @click="emit('open-nav')"
      >
        <AppIcon name="menu" size="lg" />
        <span>More</span>
      </button>
    </nav>
  </div>

  <!-- PL-04, PL-05, PL-09, PL-10: Large player / fullscreen -->
  <FullscreenPlayer />
  <ContextMenu
    :open="!!miniTrackMenuAt"
    :x="miniTrackMenuAt?.x ?? 0"
    :y="miniTrackMenuAt?.y ?? 0"
    :items="miniTrackMenuItems"
    testid-prefix="status-player-context"
    @close="miniTrackMenuAt = null"
  />
</template>


<script setup lang="ts">
import { useEscapeLayer } from '@/composables/useEscapeLayer'
import AppIcon from '@/components/ui/AppIcon.vue'
import IconButton from '@/components/IconButton.vue'
import ProgressBar from '@/components/ui/ProgressBar.vue'
import ContextMenu from '@/components/ui/ContextMenu.vue'
import { trackMenu, type MenuItem } from '@/actions/contextMenu'
import { useEntityActions } from '@/composables/useEntityActions'
import {
  serviceConnectionState,
  SERVICE_CONNECTION_DESCRIPTORS,
  type ServiceConnectionState,
  type ServiceConnectionTone,
} from '@/utils/serviceConnection'
import { BACKGROUND_TASK_TYPES, useGlobalTasks } from '@/composables/useGlobalTasks'
import { formatServiceName } from '@/utils/serviceMetadata'
import { ref, computed, watch, onMounted, onUnmounted } from 'vue'
import { useRouter } from 'vue-router'
import { useEventBus, TauriEvents } from '../composables/useEventBus'
import { useToast } from '../composables/useToast'
import { useLiveAnnouncer } from '@/composables/useLiveAnnouncer'
import { usePlayer } from '../composables/usePlayer'
import { useNowPlayingPreload } from '../composables/useNowPlayingExtras'
import {
  derivePlaybackStatus,
  describePlaybackStatus,
  type PlaybackStatus,
} from '../composables/playerPlaybackStatus'
import { registerPlaybackShortcuts } from '../composables/useKeyboardShortcuts'
import { getStorageStats, invalidateStorageStatsCache, type StorageStats } from '../api/storage'
import { getServiceStatuses } from '../api/accounts'
import { saveSetting } from '../api/settings'
import { open } from '@tauri-apps/plugin-dialog'
import TrackCover from './TrackCover.vue'
import FavoriteButton from './FavoriteButton.vue'
import AudioOutputDeviceSwitcher from './player/AudioOutputDeviceSwitcher.vue'
import FullscreenPlayer from './player/FullscreenPlayer.vue'
import StatusBarDownloadSpeed from './StatusBarDownloadSpeed.vue'
import StatusBarClock from './StatusBarClock.vue'
import { MOBILE_TABS, OPEN_BACKGROUND_PROCESSES_EVENT, UTILITY_ITEMS, isItemActive, type NavItem } from './shell/navigation'
import {
  deriveSyncErrorMessage,
  estimateRemainingMs,
  formatRelativeTime,
  formatRemainingDuration,
  isTerminalDownloadStatus,
  parseSqliteUtc,
} from '../utils/statusTelemetry'
import { formatBytes } from '@/utils/downloadRow'

function serviceToneClass(tone: ServiceConnectionTone): string {
  if (tone === 'ok') return 'text-ok'
  if (tone === 'warn') return 'text-warn'
  if (tone === 'error') return 'text-error'
  return 'text-ink-2'
}

// The footer must not cover shell-level modals when one is open.
withDefaults(defineProps<{ overlayActive?: boolean }>(), { overlayActive: false })
const emit = defineEmits<{ (e: 'open-nav'): void }>()

// State
const showSyncPopover = ref(false)
const showNetworkPopover = ref(false)
const showStoragePopover = ref(false)
const showOutputDevicePopover = ref(false)

/**
 * UI-CORR-2 (10-oct-2026): the Network popover is anchored to the "Online" button,
 * not to the center of the bar. The panel is placed above the button
 * (`bottom-full` relative to the `relative` container that wraps it) and
 * centered on it with `left: 50%; transform: translateX(-50%)`.
 *
 * That centering would overflow on the left in narrow windows (the button
 * lives in the center of the bar and the panel is 288px wide). It is clamped
 * to the viewport width: if the panel does not fit, its width is limited to the
 * space available on each side and `left: 0` is left so it lines up with the
 * button instead of running off screen. The calculation is done in px over the
 * real width of the container, measured on the client (essential: in jsdom
 * `getBoundingClientRect` returns zeros and there is no real CSS, so without
 * this guard the computed style would come out as `left: 0` with no clamp and
 * lose the anchoring).
 */
const statusBarEl = ref<HTMLElement | null>(null)

/**
 * UI-CORR-2: position of the Network popover, recalculated on every render
 * (a function, not a `computed`). Window geometry is not reactive: if it
 * were a `computed`, it would be cached the first time and the panel would
 * stay anchored where it first appeared, not where the button is after a
 * resize. Since it is a function invoked from the template, it is re-evaluated
 * on every repaint of the component, and `showNetworkPopover` does force a new
 * one on open and close.
 */
function networkPopoverStyle(): Record<string, string> {
  // Appears above the button; the `mb-2` is the visual separation.
  const base: Record<string, string> = {
    position: 'absolute',
    bottom: '100%',
    left: '50%',
    transform: 'translateX(-50%)',
    'margin-bottom': '0.5rem',
  }
  const host = statusBarEl.value
  if (!host) return base
  const barRect = host.getBoundingClientRect()
  const anchorRect = host.querySelector('.network-status')?.getBoundingClientRect() ?? barRect
  // The panel is 288px wide (w-72); half is reserved so it does not overflow.
  const halfPanel = 288 / 2
  const roomLeft = anchorRect.left - barRect.left + (anchorRect.width / 2) - halfPanel
  const roomRight = barRect.right - (anchorRect.left + anchorRect.width / 2) - halfPanel
  if (roomLeft < 0) {
    // Does not fit on the left: align to the left edge of the bar.
    return { ...base, left: '0px', transform: 'none' }
  }
  if (roomRight < 0) {
    // Does not fit on the right: align to the right edge of the bar.
    return { ...base, left: 'auto', right: '0px', transform: 'none' }
  }
  return base
}

// Global Tasks Integration
const { activeTasks, allTasks, cancelTask, retryTask, clearFailed } = useGlobalTasks()
const entityActions = useEntityActions()
const isRetryingSync = ref(false)
const miniTrackMenuAt = ref<{ x: number; y: number } | null>(null)
function openMiniTrackMenu(event: MouseEvent) {
  if (current.value) miniTrackMenuAt.value = { x: event.clientX, y: event.clientY }
}
const miniTrackMenuItems = computed<MenuItem[]>(() => {
  const track = current.value
  if (!track || !miniTrackMenuAt.value) return []
  return trackMenu(track, {
    ...entityActions.trackHandlers(track),
    playNow: undefined,
    playNext: undefined,
    addToPlayQueue: undefined,
    leading: [{ id: 'open-player', label: 'Open full player', icon: 'open_in_full', run: () => openFullscreen() }],
  })
})
const eventBus = useEventBus()
const router = useRouter()

// Ruta actual sin `useRoute`: los specs de la barra simulan solo `useRouter`.
const currentPath = computed(() => router?.currentRoute?.value?.path ?? '')
const isUtilityActive = (item: NavItem) => isItemActive(item, currentPath.value)
const isTabActive = (item: NavItem) => isItemActive(item, currentPath.value)
function goTo(path: string) {
  void router?.push(path)
}

// Calidad de lo que suena (insignia central de Stitch); sin stream (archivo
// local o nada sonando) no hay insignia.
const qualityBadge = computed(() => {
  const quality = player.streamQuality?.value
  if (!quality?.qualityLabel) return null
  return { service: quality.serviceName || 'Stream', label: quality.qualityLabel }
})
const toast = useToast()
const { announcePolite, announceAssertive, announceProgress, clearProgressKey } = useLiveAnnouncer()

const player = usePlayer()
useNowPlayingPreload()
const current = player.current ?? ref(null)
const isPlaying = player.isPlaying ?? ref(false)
const isBuffering = player.isBuffering ?? ref(false)
const playerError = player.error ?? ref<string | null>(null)
// #799: estado visible del mini reproductor. Un mock parcial del reproductor
// (specs de otras vistas) cae al cálculo local con lo que sí expone.
const basePlaybackStatus = computed<PlaybackStatus>(() =>
  player.playbackStatus?.value ?? derivePlaybackStatus({
    hasTrack: !!current.value,
    isLoadingSource: false,
    awaitingNext: false,
    isBuffering: isBuffering.value,
    isPlaying: isPlaying.value,
    ended: false,
    error: playerError.value,
    streamError: null,
  }),
)
// Un fallo con la red caída es «sin conexión», no un error del motor. Se mira
// la red del sistema, no `isOnline` (que sin cuentas conectadas es `false`).
const networkOffline = ref(typeof navigator !== 'undefined' && navigator.onLine === false)
const playbackStatus = computed<PlaybackStatus>(() =>
  basePlaybackStatus.value === 'error' && networkOffline.value ? 'unavailable' : basePlaybackStatus.value,
)
const statusDetail = computed(() => player.playbackStatusDetail?.value ?? playerError.value ?? null)
const statusView = computed(() => describePlaybackStatus(playbackStatus.value, statusDetail.value))
const fullscreenOpen = computed(() => player.isFullscreenOpen?.value === true)
const hasPlaybackError = computed(() =>
  playbackStatus.value === 'error' || playbackStatus.value === 'unavailable',
)
const showPlaybackError = computed(() => hasPlaybackError.value && !fullscreenOpen.value)
const durationSec = player.durationSec ?? ref(0)
const playbackClockSource = {
  positionSec: player.positionSec ?? ref(0),
  durationSec,
}
const toggle = player.toggle ?? (() => {})
const retryCurrent = () => (player.retryCurrent ? player.retryCurrent() : toggle())
const next = player.next ?? (() => {})
const previous = player.previous ?? (() => {})
const openFullscreen = player.openFullscreen ?? (() => {
  if (typeof window !== 'undefined') {
    window.dispatchEvent(new CustomEvent('syncify:open-fullscreen-player'))
  }
})

const volume = player.volume ?? ref(1)
const muted = player.muted ?? ref(false)
const volumePercent = computed(() => Math.round(volume.value * 100))
const isSilent = computed(() => muted.value || volumePercent.value === 0)

function toggleSilence() {
  if (!isSilent.value) {
    player.setMuted(true)
    return
  }
  // At volume 0 unmuting alone would stay silent.
  if (volumePercent.value === 0) player.setVolume(1)
  player.setMuted(false)
}

let storageInterval: ReturnType<typeof setInterval> | undefined
let etaInterval: ReturnType<typeof setInterval> | undefined
let unlistenDownloadProgress: (() => void) | undefined
/** P04 (#135): removes the window playback shortcuts registered on mount. */
let unregisterPlaybackShortcuts: (() => void) | undefined

// BP-02: this panel is for BACKGROUND processes. An in-progress download is a
// foreground task — the user follows it in DownloadsView — and is left out.
// Same for `scan` (AccountsView.vue:1359-1396 starts it and waits for it to
// finish) and synchronous `import`. The types are those of `GlobalTask.type`
// (`useGlobalTasks.ts:15`); `sync`, `metadata`, `lyrics` are indeed tasks that
// continue through backend events.
// #753: cada aviso de descarga rehace la lista global de tareas. Si las de fondo
// son las mismas, se devuelve la lista anterior y la barra no se repinta.
function backgroundOnly(source: typeof allTasks) {
  return computed<(typeof allTasks.value)[number][]>(previous => {
    const next = source.value.filter(t => BACKGROUND_TASK_TYPES.has(t.type))
    const same = previous?.length === next.length && next.every((t, i) => t === previous[i])
    return same ? previous! : next
  })
}
const backgroundTasks = backgroundOnly(activeTasks)
const backgroundAllTasks = backgroundOnly(allTasks)

// `deriveSyncState` from statusTelemetry.ts:118 has the old policy and
// counts any running task (including download). That function stays
// intact —it is outside this lane and has its own tests—, but the indicator here
// applies the BP-02 policy only to `backgroundAllTasks`.
type SyncState = 'syncing' | 'idle' | 'error' | 'paused'
const syncState = computed((): SyncState => {
  const tasks = backgroundAllTasks.value
  if (tasks.some(t => t.status === 'running')) return 'syncing'
  if (tasks.some(t => t.status === 'failed' || t.status === 'requires_auth')) return 'error'
  if (tasks.some(t => t.status === 'paused')) return 'paused'
  return 'idle'
})

const syncService = computed(() => {
  const task = backgroundTasks.value.find(t => t.type === 'sync') || backgroundTasks.value[0]
  if (!task) return 'Background Processes'
  return task.service || task.name.replace(/^Syncing\s+/, '') || 'Background Process'
})

// Weighting by item count; without a total, weight equals the average of the
// declared totals (or 1 if there are none). The same rule as the App.vue global
// bar is kept, without adding download bytes.
const backgroundHasDeterminateProgress = computed(() => backgroundTasks.value.some(t => (t.total ?? 0) > 0))
const syncProgress = computed(() => {
  const tasks = backgroundTasks.value
  const totals = tasks.map(t => t.total ?? 0).filter(total => total > 0)
  const fallback = totals.length ? totals.reduce((sum, n) => sum + n, 0) / totals.length : 1
  let weighted = 0
  let weightSum = 0
  for (const task of tasks) {
    const weight = (task.total ?? 0) > 0 ? task.total! : fallback
    weighted += Math.min(100, Math.max(0, task.progress ?? 0)) * weight
    weightSum += weight
  }
  return weightSum ? Math.round(weighted / weightSum) : 0
})

// One row per task: summing `current`/`total` across tasks mixed a
// thousand-file scan with a three-track sync and produced meaningless counts.
interface TaskProgressRow {
  id: string
  name: string
  detail: string
  progress: number
  determinate: boolean
  cancellable: boolean
  cancelling: boolean
}

const taskProgressRows = computed<TaskProgressRow[]>(() =>
  backgroundTasks.value.map(task => ({
    id: task.id,
    name: task.name,
    detail: (task.total ?? 0) > 0
      ? `${task.current ?? 0} / ${task.total}`
      : task.description || task.phase || 'In progress',
    progress: Math.min(100, Math.max(0, task.progress ?? 0)),
    determinate: (task.total ?? 0) > 0,
    cancellable: task.cancellable === true,
    cancelling: task.cancelling === true,
  }))
)

// Real ETA estimate: extrapolate the elapsed time of the primary running sync
// task. Hidden (null) while there is no basis to estimate from.
const runningSyncTask = computed(() => backgroundTasks.value.find(t => t.type === 'sync' && t.status === 'running'))
const nowMs = ref(Date.now())
const syncETA = computed<string | null>(() => {
  const task = runningSyncTask.value
  if (!task) return null
  const remaining = estimateRemainingMs(task.startedAt, task.progress ?? 0, nowMs.value)
  return remaining === null ? null : formatRemainingDuration(remaining)
})
watch(() => syncState.value === 'syncing', (syncing) => {
  if (syncing && etaInterval === undefined) {
    etaInterval = setInterval(() => { nowMs.value = Date.now() }, 1000)
  } else if (!syncing && etaInterval !== undefined) {
    clearInterval(etaInterval)
    etaInterval = undefined
  }
}, { immediate: true })

const failedBackgroundTasks = computed(() =>
  backgroundAllTasks.value.filter(t => t.status === 'failed' || t.status === 'requires_auth')
)
const retryableFailedTasks = computed(() =>
  backgroundAllTasks.value
    .filter(t => t.status === 'failed' && t.type === 'sync')
    .sort((a, b) => (b.startedAt ?? 0) - (a.startedAt ?? 0))
)
const hasAuthFailedTask = computed(() =>
  backgroundAllTasks.value.some(t => t.status === 'requires_auth')
)

// Real error message from the most recent failed background task (no invented text)
const syncErrorMessage = computed(() =>
  deriveSyncErrorMessage(backgroundAllTasks.value)
  ?? failedBackgroundTasks.value.find(t => t.error && t.error.trim())?.error?.trim()
  ?? 'Background process failed'
)

const syncTooltip = computed(() => {
  switch (syncState.value) {
    // BP-02: counts background processes, not in-progress downloads.
    case 'syncing': return `Processing ${backgroundTasks.value.length} background processes: ${Math.round(syncProgress.value)}%`
    case 'idle': return 'No background processes running'
    case 'error': return 'Click to view background process error'
    case 'paused': return 'Background process paused'
    default: return ''
  }
})

// Network
const isOnline = ref(true)
// Real download speed from `syncify:download_progress` events (KB/s); null
// while no download is running so the popover shows an em dash instead of a
// made-up number. Kept out of StatusBar's reactive render tree: ticks write
// to a plain variable when closed and to an isolated ref read only by
// StatusBarDownloadSpeed when the popover is open.
let latestDownloadSpeedKBps: number | null = null
const downloadSpeedSource = { kbps: ref<number | null>(null) }
const services = ref<Array<{ name: string; online: boolean; state: ServiceConnectionState; lastSynced: string | null }>>([])

// Píldora de proveedores (Stitch): cuántos servicios conectados responden.
// Sin cuentas se queda en Online/Offline, como antes.
const networkLabel = computed(() => {
  if (services.value.length === 0) return isOnline.value ? 'Online' : 'Offline'
  const online = services.value.filter((service) => service.online).length
  if (online === 0) return 'Offline'
  return `${online} ${online === 1 ? 'provider' : 'providers'}`
})

// Last sync time from the real `last_synced` of the connected accounts
// (refreshed with the service statuses).
const lastSyncTime = computed(() => {
  const dates = services.value
    .map(s => (s.lastSynced ? parseSqliteUtc(s.lastSynced) : null))
    .filter((d): d is Date => d !== null)
  if (dates.length === 0) return 'Never'
  const latest = Math.max(...dates.map(d => d.getTime()))
  return formatRelativeTime(new Date(latest))
})

// Storage
const storageUsed = ref('0 B')
const storageTotal = ref('0 B')
const storageAvailable = ref('0 B')
const storagePercent = ref(0)
const storagePath = ref('Not set')
const storageBreakdown = ref<{ name: string; size: string; percent: number }[]>([])

const STORAGE_BYTE_OPTIONS = {
  empty: '0 B',
  byteLabel: 'B',
  minUnit: 'B',
  maxUnit: 'YB',
  decimals: 2,
  trimTrailingZeros: true,
} as const

const storageProgressTone = computed<'ok' | 'warn' | 'error'>(() => {
  if (storagePercent.value > 90) return 'error'
  if (storagePercent.value > 70) return 'warn'
  return 'ok'
})

// Methods
function toggleSyncPopover() {
  showSyncPopover.value = !showSyncPopover.value
  showNetworkPopover.value = false
  showStoragePopover.value = false
  if (showSyncPopover.value) {
    // Refresh so "Last synced" reflects the real accounts state
    fetchServices()
  }
}

function toggleNetworkPopover() {
  showNetworkPopover.value = !showNetworkPopover.value
  showSyncPopover.value = false
  showStoragePopover.value = false
  if (showNetworkPopover.value) {
    downloadSpeedSource.kbps.value = latestDownloadSpeedKBps
    fetchServices()
  }
}

function toggleStoragePopover() {
  showStoragePopover.value = !showStoragePopover.value
  showSyncPopover.value = false
  showNetworkPopover.value = false
  if (showStoragePopover.value) {
    fetchStorage()
  }
}

const STORAGE_POLL_INTERVAL_MS = 60_000
let storageFetchInFlight = false
let lastStorageFetchAt = 0
let storagePollSkippedWhileHidden = false

async function fetchStorage() {
  if (storageFetchInFlight) return
  storageFetchInFlight = true
  try {
    const stats = await getStorageStats()
    updateStorageUI(stats)
    lastStorageFetchAt = Date.now()
    storagePollSkippedWhileHidden = false
  } catch (e) {
    console.error('Failed to fetch storage stats:', e)
  } finally {
    storageFetchInFlight = false
  }
}

function pollStorage() {
  if (typeof document !== 'undefined' && document.hidden) {
    storagePollSkippedWhileHidden = true
    return
  }
  void fetchStorage()
}

function handleVisibilityChange() {
  if (typeof document !== 'undefined' && !document.hidden) {
    const isStale = storagePollSkippedWhileHidden
      || (Date.now() - lastStorageFetchAt >= STORAGE_POLL_INTERVAL_MS)
    if (isStale) {
      void fetchStorage()
    }
  }
}

function updateStorageUI(stats: StorageStats) {
  storageUsed.value = formatBytes(stats.used_bytes, STORAGE_BYTE_OPTIONS)
  storageTotal.value = formatBytes(stats.total_bytes, STORAGE_BYTE_OPTIONS)
  storageAvailable.value = formatBytes(stats.available_bytes, STORAGE_BYTE_OPTIONS)
  storagePath.value = stats.path
  
  if (stats.total_bytes > 0) {
    storagePercent.value = Math.round((stats.used_bytes / stats.total_bytes) * 100)
  } else {
    storagePercent.value = 0
  }

  storageBreakdown.value = stats.breakdown.map(b => ({
    name: b.format,
    size: formatBytes(b.size_bytes, STORAGE_BYTE_OPTIONS),
    percent: stats.used_bytes > 0 ? Math.round((b.size_bytes / stats.used_bytes) * 100) : 0
  }))
}

async function fetchServices() {
  try {
    const statuses = await getServiceStatuses()
    services.value = statuses.map(s => ({
      name: s.name,
      // C-28: credenciales vencidas no cuentan como en línea.
      online: serviceConnectionState(s) === 'connected',
      state: serviceConnectionState(s),
      lastSynced: s.last_synced ?? null,
    }))

    // Simple global online check: if at least one service is configured/online
    isOnline.value = services.value.some(s => s.online)
  } catch (e) {
    console.error('Failed to fetch service statuses:', e)
  }
}

// Refresh the services (and therefore "Last synced") once a whole run
// finishes, not per item: batches (downloads, syncs, enrichment) complete one
// task at a time, and a flip-per-item watch fired get_service_statuses every
// few seconds for as long as a batch ran.
let servicesRefreshTimer: ReturnType<typeof setTimeout> | undefined
function scheduleFetchServices(delay = 1500) {
  if (servicesRefreshTimer) clearTimeout(servicesRefreshTimer)
  servicesRefreshTimer = setTimeout(() => {
    servicesRefreshTimer = undefined
    fetchServices()
  }, delay)
}

watch(() => backgroundTasks.value.length, (count, prev) => {
  if (prev > 0 && count === 0) {
    scheduleFetchServices(1000)
  }
})

function syncAll() {
  showSyncPopover.value = false
  toast.info('Open Accounts to start a service sync')
  router.push('/accounts')
}

function openAccountsForAuth() {
  goToAccounts()
}

async function retrySync() {
  if (isRetryingSync.value) return
  if (hasAuthFailedTask.value) {
    openAccountsForAuth()
    return
  }
  const tasks = retryableFailedTasks.value
  if (tasks.length === 0) return
  isRetryingSync.value = true
  try {
    let allSucceeded = true
    for (const task of tasks) {
      const ok = await retryTask(task.id)
      if (!ok) allSucceeded = false
    }
    showSyncPopover.value = false
    if (!allSucceeded) {
      router.push('/accounts')
    }
  } finally {
    isRetryingSync.value = false
  }
}

function dismissFailedTasks() {
  clearFailed()
  showSyncPopover.value = false
}

function goToAccounts() {
  showSyncPopover.value = false
  router.push('/accounts')
}

// UI-CORR-1 (10-oct-2026): REAL minimum height of the bottom bar, in px.
// It is the single source that `App.vue` consumes to reserve the slot for
// `#page-content` (`padding-bottom: calc(var(--status-bar-h, 48px) + 8px)`),
// so the layout stops guessing the height with a fixed `pb-8`. The bar
// itself uses `min-h-12`; this number must match it (12 * 4px).
const STATUS_BAR_MIN_HEIGHT_PX = 48

/**
 * UI-CORR-1: publishes the real height of the bar in the CSS variable
 * `--status-bar-h` of `documentElement`. `App.vue` consumes it with
 * `calc(var(--status-bar-h, 48px) + 8px)`, so the reserved space is
 * ALWAYS the measured height and not a constant that has to be kept by hand.
 * A height of 0 is accepted (jsdom, hidden bar) by falling back to the minimum.
 */
function publishStatusBarHeight() {
  if (typeof document === 'undefined') return
  const measured = statusBarEl.value?.offsetHeight ?? 0
  const height = measured > 0 ? measured : STATUS_BAR_MIN_HEIGHT_PX
  document.documentElement.style.setProperty('--status-bar-h', `${height}px`)
}

let statusBarHeightObserver: ResizeObserver | null = null

// Track the real download throughput reported by the backend
function handleDownloadProgress(payload: any) {
  if (!payload) return
  const status = typeof payload.status === 'string' ? payload.status : ''
  let nextSpeed: number | null
  if (payload.terminal === true || isTerminalDownloadStatus(status)) {
    nextSpeed = null
  } else {
    const instant = Number(payload.instant_kbps)
    const average = Number(payload.average_kbps)
    nextSpeed = instant > 0 ? instant : (average > 0 ? average : null)
  }
  latestDownloadSpeedKBps = nextSpeed
  if (showNetworkPopover.value && downloadSpeedSource.kbps.value !== nextSpeed) {
    downloadSpeedSource.kbps.value = nextSpeed
  }
}

async function changeLocation() {
  try {
    const selected = await open({
      directory: true,
      multiple: false,
      title: 'Select Download Folder'
    })
    
    if (selected && typeof selected === 'string') {
      await saveSetting('download_path', selected)
      invalidateStorageStatsCache?.()
      storagePath.value = selected
      toast.success('Download location updated')
      await fetchStorage()
    }
  } catch (e) {
    console.error('Failed to change location:', e)
    toast.error('Failed to update download location')
  }
  showStoragePopover.value = false
}

// PL-06: `collapse`/`expand` removed. With no button calling them, and no
// `isCollapsed` state to hold them up, they were left as dead code writing to
// `localStorage`.

// Close popovers on outside click
// La barra de progreso global de la cabecera abre este mismo panel (Stitch).
function openBackgroundProcesses() {
  if (!showSyncPopover.value) toggleSyncPopover()
}

function handleOutsideClick(e: MouseEvent) {
  const target = e.target as HTMLElement
  if (!target.closest('.status-popover') && !target.closest('.status-section')) {
    showSyncPopover.value = false
    showNetworkPopover.value = false
    showStoragePopover.value = false
  }
}

// X-68: Escape closes the open panel (and only that).
useEscapeLayer(
  () => showSyncPopover.value || showNetworkPopover.value || showStoragePopover.value,
  () => {
    // Focus inside the panel would be lost with it: hand it back to the trigger.
    if (document.activeElement?.closest('.status-popover')) {
      const trigger = showSyncPopover.value ? '.sync-status'
        : showNetworkPopover.value ? '.network-status' : '.storage-info'
      statusBarEl.value?.querySelector<HTMLElement>(trigger)?.focus()
    }
    showSyncPopover.value = false
    showNetworkPopover.value = false
    showStoragePopover.value = false
  },
)

watch(syncState, (nextState, prevState) => {
  if (nextState === prevState) return
  if (nextState === 'syncing') {
    const label = backgroundTasks.value.length > 1
      ? `${backgroundTasks.value.length} background processes started`
      : `${syncService.value} started`
    announcePolite(label)
  } else if (nextState === 'idle' && prevState === 'syncing') {
    clearProgressKey('status-bar:sync')
    announcePolite('Background processes complete')
  } else if (nextState === 'paused') {
    announcePolite('Background process paused')
  } else if (nextState === 'error') {
    clearProgressKey('status-bar:sync')
    announceAssertive(syncErrorMessage.value)
  }
})

watch(syncProgress, (progress) => {
  if (syncState.value !== 'syncing' || !backgroundHasDeterminateProgress.value) return
  announceProgress('status-bar:sync', progress, `${syncService.value} ${progress}%`)
})

let hasInitializedNetwork = false
watch(isOnline, (online, prev) => {
  if (!hasInitializedNetwork || online === prev) return
  if (online) {
    announcePolite(`Network status: ${networkLabel.value}`)
  } else {
    announceAssertive('Network status: Offline')
  }
})

// Check online status
function checkOnline() {
  hasInitializedNetwork = true
  networkOffline.value = !navigator.onLine
  const nextOnline = navigator.onLine
  if (isOnline.value === nextOnline) {
    if (nextOnline) {
      announcePolite(`Network status: ${networkLabel.value}`)
    } else {
      announceAssertive('Network status: Offline')
    }
  } else {
    isOnline.value = nextOnline
  }
}

onMounted(async () => {
  // UI-CORR-1: publishes the REAL height of the bar in `--status-bar-h`, so that
  // `#page-content` (App.vue) reserves exactly that space and the central
  // player is never covered by the bar itself. The known minimum is published
  // on mount (jsdom and the first frame have no useful height) and is
  // re-measured with ResizeObserver when the content grows.
  publishStatusBarHeight()
  if (typeof ResizeObserver !== 'undefined' && statusBarEl.value) {
    statusBarHeightObserver = new ResizeObserver(() => publishStatusBarHeight())
    statusBarHeightObserver.observe(statusBarEl.value)
  }

  document.addEventListener('click', handleOutsideClick)
  document.addEventListener('visibilitychange', handleVisibilityChange)
  window.addEventListener(OPEN_BACKGROUND_PROCESSES_EVENT, openBackgroundProcesses)
  window.addEventListener('online', checkOnline)
  window.addEventListener('offline', checkOnline)

  // P04 (#135): playback shortcuts for the whole window. The actions are the
  // ones of the mini player and of the queue: each mutation persists through
  // the backend commands (position, volume, modes) and advancing is decided
  // by the backend aggregate (#131/#132). This bar is the shell's player mount
  // point, so the shortcuts live exactly as long as it does.
  unregisterPlaybackShortcuts = registerPlaybackShortcuts({
    toggle: () => player.toggle(),
    seekBy: seconds => {
      // No loaded track: do not persist an orphan position.
      if (!player.current.value) return
      player.seek(player.positionSec.value + seconds)
    },
    next: () => player.next(),
    previous: () => { void player.previous() },
    changeVolume: delta => {
      // Raising or lowering the volume unmutes, like the system players.
      if (player.muted.value) player.setMuted(false)
      player.setVolume(player.volume.value + delta)
    },
    toggleMute: () => player.setMuted(!player.muted.value),
    toggleShuffle: () => player.toggleShuffle(),
    cycleRepeat: () => player.cycleRepeat(),
  })

  // PL-08: deleting NowPlayingBar lost its caller. Restoring
  // queue/volume/position lived in its onMounted; without it the saved state
  // was never recovered. Now the player of this bar does it, since it
  // is the only mount point of the shell.
  await player.restoreFromPersistence()

  eventBus.on(TauriEvents.DOWNLOAD_PROGRESS, handleDownloadProgress).then(unlisten => {
    if (unlisten) unlistenDownloadProgress = unlisten
  })

  // PL-06: `syncify_statusbar_collapsed` is no longer restored. If the
  // read were kept, anyone who already had it collapsed would see an empty
  // bottom bar (the one that restored it was the button this very change removes)
  // and with no way to bring it back.

  // Initial fetch
  await Promise.all([
    fetchStorage(),
    fetchServices()
  ])
  hasInitializedNetwork = true

  // Periodic refresh (paused while window is hidden)
  storageInterval = setInterval(pollStorage, STORAGE_POLL_INTERVAL_MS)
})

onUnmounted(() => {
  statusBarHeightObserver?.disconnect()
  statusBarHeightObserver = null
  document.removeEventListener('click', handleOutsideClick)
  document.removeEventListener('visibilitychange', handleVisibilityChange)
  window.removeEventListener(OPEN_BACKGROUND_PROCESSES_EVENT, openBackgroundProcesses)
  window.removeEventListener('online', checkOnline)
  window.removeEventListener('offline', checkOnline)
  unregisterPlaybackShortcuts?.()
  unregisterPlaybackShortcuts = undefined

  if (unlistenDownloadProgress) {
    unlistenDownloadProgress()
    unlistenDownloadProgress = undefined
  }
  if (etaInterval) {
    clearInterval(etaInterval)
    etaInterval = undefined
  }

  if (storageInterval) {
    clearInterval(storageInterval)
  }

  if (servicesRefreshTimer) {
    clearTimeout(servicesRefreshTimer)
    servicesRefreshTimer = undefined
  }
  clearProgressKey('status-bar:sync')
})

// PL-06: `isCollapsed` is removed from the exposure; the state no longer exists.
defineExpose({ syncState })
</script>

<style scoped>
/* Slide up animation */
.slide-up-enter-active,
.slide-up-leave-active {
  transition: all 0.2s ease;
}

.slide-up-enter-from,
.slide-up-leave-to {
  opacity: 0;
  transform: translateY(10px);
}

/* Spin animation */
@keyframes spin {
  to { transform: rotate(360deg); }
}

.animate-spin {
  animation: spin 1s linear infinite;
}

/* Pulse animation */
@keyframes pulse {
  0%, 100% { opacity: 1; }
  50% { opacity: 0.5; }
}

.animate-pulse {
  animation: pulse 2s ease-in-out infinite;
}

.bottom-26 {
  bottom: 6.5rem;
}

/* UI-CORR-1: with `h-auto` + `min-h-12`, the centered panel is no longer
   clipped by the bar; the sections share the grown height without
   overlapping. `flex-wrap` prevents the mini player and the edge sections
   from stepping on each other horizontally in narrow windows. */

/* X-51: compact mobile bottom bar with usable hit targets. */
@media (max-width: 639px) {
  .status-bar {
    padding: 6px 10px;
    gap: 4px 6px;
  }

  .sync-status {
    padding-inline: var(--space-2);
  }

  .sync-status__label {
    display: none;
  }

  .network-status {
    padding-inline: var(--space-2);
  }

  .status-center-player {
    order: -1;
    flex: 1 0 100%;
    margin-inline: 0;
    justify-content: space-between;
    gap: var(--space-1);
    flex-wrap: wrap;
  }

  .status-center-player [data-testid="status-bar-track-info"] {
    flex: 1 1 0%;
    max-width: none;
  }

  .status-bar-btn {
    min-width: 40px;
    min-height: 40px;
  }

  [data-testid="status-bar-utilities"] {
    margin-left: auto;
  }
}

@media (max-width: 479px) {
  .status-bar-track-artist,
  .status-bar-volume__label,
  .status-bar-expand {
    display: none;
  }
}
</style>

<script lang="ts">
/**
 * UI-CORR-1 (10-oct-2026): minimum height of the bottom bar, in px.
 *
 * It lives in a regular `<script>` (not `setup`) because `<script setup>` does
 * not allow `export`. It is the single source that `App.vue` consumes to reserve
 * the slot for `#page-content`, and must match the bar's `min-h-12`.
 */
export const STATUS_BAR_MIN_HEIGHT_PX = 48
</script>
