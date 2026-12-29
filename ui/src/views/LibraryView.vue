<template>
  <div class="library-page tinta-library h-full flex flex-col bg-base overflow-hidden relative">

    <!-- Cabecera de página compartida (PageHeader): icono, título, total,
         resumen y subnavegación de la biblioteca. Los chips Álbumes y
         Artistas viven en el resumen: cuentan y navegan como antes (L07/L08). -->
    <div class="page-top">
    <PageHeader
      class="library-header"
      :icon="ICONS.nav.library"
      eyebrow="Collection"
      title="Library"
      title-id="library-title"
    >
      <template #badges>
        <AppBadge tone="accent" data-testid="library-total">{{ isLoading && tracks.length === 0 ? '—' : totalTracks.toLocaleString() }} Tracks</AppBadge>
      </template>
      <template #subtitle>
        <span class="inline-flex items-center gap-2">
          <span>Your unified music collection</span>
          <!-- L07/L08: Álbumes y Artistas cuentan con el servidor y navegan a
               su pestaña conservando texto y orden. -->
          <button
            v-for="chip in summaryChips"
            :key="chip.id"
            type="button"
            :disabled="chip.disabled"
            :title="chip.reason"
            :data-testid="`library-chip-${chip.id}`"
            @click="toggleHeaderChip(chip)"
            class="inline-flex items-center gap-1 text-ink-2 hover:text-ink hover:underline transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed disabled:no-underline"
          >
            <span aria-hidden="true">·</span>
            <strong
              class="font-semibold tabular-nums transition-colors"
              :class="libraryCountsLoading && chip.count !== null ? 'text-ink-3' : 'text-ink'"
              data-testid="library-chip-count"
            >{{ chip.count === null ? '—' : chip.count.toLocaleString() }}</strong>
            <span>{{ chip.label }}</span>
          </button>
        </span>
      </template>
      <!-- L03 (#100): pestañas de la biblioteca dentro de la cabecera, a la
           derecha, como en el diseño (02 · Library). -->
      <template #actions>
        <LibraryTabs current="tracks" />
      </template>
    </PageHeader>


    <!-- Una sola línea de búsqueda y filtros, sin scroll horizontal: los
         filtros secundarios (estado, cuarentena, descarga, agrupar) viven en
         el popover «Filters»; en anchos estrechos la barra se parte en filas. -->
    <section
      class="library-toolbar filter-card relative"
      aria-label="Search and filters"
    >
      <!-- Búsqueda -->
      <div class="filter-search flex-1 min-w-[160px] max-w-sm">
        <AppIcon :name="ICONS.library.filter" size="xs" class="filter-search__icon" />
        <input
          v-model="searchQuery"
          type="text"
          aria-label="Filter tracks"
          placeholder="Filter by title, artist, album, genre..."
          class="filter-field"
        >
        <button
          v-if="searchQuery"
          type="button"
          aria-label="Clear search"
          @click="searchQuery = ''"
          class="filter-search__clear cursor-pointer"
        >
          <AppIcon :name="ICONS.nav.close" size="xs" />
        </button>
      </div>

      <!-- Filtros rápidos (Tinta). «Multi-Source» no es dimensión del
           contrato (L01): se omite en lugar de mostrarse deshabilitado. -->
      <div class="filter-pills filter-tray shrink-0" role="group" aria-label="Quick filters">
        <button
          v-for="filter in primaryFilterPills"
          :key="filter.id"
          type="button"
          :aria-pressed="activeFilters.includes(filter.id)"
          :title="filter.reason"
          @click="toggleFilter(filter.id)"
          class="filter-pill"
        >{{ filter.label }}</button>
      </div>

      <!-- Filtros secundarios en un popover para que la barra quepa en una
           fila (#7). El botón cuenta los filtros activos de dentro. -->
      <div ref="filtersMenuRef" class="relative shrink-0" @keydown.esc="showFiltersMenu = false">
        <button
          type="button"
          @click="showFiltersMenu = !showFiltersMenu"
          :aria-expanded="showFiltersMenu"
          aria-controls="library-filters-panel"
          data-testid="library-filters-toggle"
          :class="[
            'h-8 flex items-center gap-2 px-2.5 rounded-[8px] border text-xs font-medium transition-colors cursor-pointer whitespace-nowrap',
            showFiltersMenu || secondaryFilterCount > 0 ? 'bg-accent-soft border-accent/40 text-accent' : 'bg-elevated border-line-control text-ink-2 hover:text-ink'
          ]"
          title="Status, quarantine, download state and grouping"
        >
          <span class="material-symbols-outlined text-[16px]" aria-hidden="true">tune</span>
          <span>Filters</span>
          <span v-if="secondaryFilterCount > 0" class="tabular-nums" data-testid="library-filters-count">{{ secondaryFilterCount }}</span>
        </button>
        <div
          v-show="showFiltersMenu"
          id="library-filters-panel"
          class="library-filters-panel absolute left-0 top-full mt-1 z-30 rounded-[12px] bg-surface border border-line shadow-xl p-3 flex flex-col gap-3"
          role="group"
          aria-label="More filters"
        >
          <div class="flex flex-col gap-2">
            <span class="text-[10px] font-semibold uppercase tracking-[0.12em] text-ink-2">Status</span>
            <div
              class="library-chips flex flex-wrap items-center gap-1"
              data-testid="library-chips"
              :data-counts-loading="libraryCountsLoading ? 'true' : undefined"
            >
              <template v-for="chip in toolbarChips" :key="chip.id">
                <button
                  type="button"
                  :disabled="chip.disabled"
                  :title="chip.reason"
                  :aria-pressed="chip.disabled ? undefined : chip.active"
                  :data-testid="`library-chip-${chip.id}`"
                  @click="toggleHeaderChip(chip)"
                  class="library-chip filter-chip"
                >
                  <span class="material-symbols-outlined" aria-hidden="true">{{ chip.icon }}</span>
                  <span>{{ chip.label }}</span>
                  <strong
                    class="filter-pill__count transition-colors"
                    :class="{ 'text-ink-3': libraryCountsLoading && chip.count !== null }"
                    data-testid="library-chip-count"
                  >{{ chip.count === null ? '—' : chip.count.toLocaleString() }}</strong>
                </button>

                <!-- L09 (#457/#466): el chip aplica `only`; este selector permite el
                     modo `include` (mezclar con badge) y volver al defecto `exclude`. -->
                <label
                  v-if="chip.id === 'quarantine'"
                  class="flex items-center shrink-0"
                  title="How quarantine affects the library list and counters"
                >
                  <span class="sr-only">Quarantine mode</span>
                  <select
                    v-model="quarantineMode"
                    class="filter-field"
                    data-testid="library-quarantine-mode"
                  >
                    <option v-for="mode in quarantineModeOptions" :key="mode.value" :value="mode.value">{{ mode.label }}</option>
                  </select>
                </label>
              </template>
            </div>
          </div>
          <div class="flex flex-col gap-2">
            <span class="text-[10px] font-semibold uppercase tracking-[0.12em] text-ink-2">Download state</span>
            <div class="filter-tray library-state-tray self-start" role="group" aria-label="Download state filters">
              <button
                v-for="filter in stateFilterPills"
                :key="filter.id"
                type="button"
                :aria-pressed="activeFilters.includes(filter.id)"
                @click="toggleFilter(filter.id)"
                class="filter-pill"
              >{{ filter.label }}</button>
            </div>
          </div>
          <div class="flex flex-col gap-2">
            <span class="text-[10px] font-semibold uppercase tracking-[0.12em] text-ink-2">Group by</span>
            <label class="flex items-center">
              <span class="sr-only">Group tracks</span>
              <select
                v-model="groupBy"
                data-testid="library-group-by"
                class="filter-field"
              >
                <option v-for="option in groupOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </label>
          </div>
        </div>
      </div>

      <div class="h-5 w-px bg-line shrink-0" aria-hidden="true"></div>

      <!-- Vista y orden -->
      <div class="flex items-center gap-2 shrink-0">
        <div class="view-toggle inline-flex items-center gap-0.5 p-0.5 rounded-[8px] bg-elevated border border-line" role="group" aria-label="Layout">
          <button
            type="button"
            @click="viewMode = 'list'"
            :aria-pressed="viewMode === 'list'"
            aria-label="List View"
            :class="['w-8 h-8 rounded-[4px] flex items-center justify-center transition-colors cursor-pointer', viewMode === 'list' ? 'bg-accent-soft text-accent' : 'text-ink-3 hover:text-ink']"
            title="List View"
          >
            <span class="material-symbols-outlined text-[16px]" aria-hidden="true">view_list</span>
          </button>
          <button
            type="button"
            @click="viewMode = 'grid'"
            :aria-pressed="viewMode === 'grid'"
            aria-label="Grid View"
            :class="['w-8 h-8 rounded-[4px] flex items-center justify-center transition-colors cursor-pointer', viewMode === 'grid' ? 'bg-accent-soft text-accent' : 'text-ink-3 hover:text-ink']"
            title="Grid View"
          >
            <span class="material-symbols-outlined text-[16px]" aria-hidden="true">grid_view</span>
          </button>
        </div>

        <!-- Orden -->
        <div ref="sortMenuRef" class="sort-dropdown relative">
          <button
            type="button"
            @click="toggleSortMenu"
            :aria-expanded="showSortDropdown"
            aria-haspopup="listbox"
            :aria-label="`Sort by ${sortLabel}, ${sortDirection === 'desc' ? 'descending' : 'ascending'}`"
            class="h-8 flex items-center gap-2 px-2.5 bg-elevated border border-line-control rounded-[8px] text-xs font-medium text-ink hover:border-line-strong transition-colors cursor-pointer whitespace-nowrap"
          >
            <span class="material-symbols-outlined text-[16px] text-ink-3" aria-hidden="true">sort</span>
            <span>{{ sortLabel }}</span>
            <span :class="['material-symbols-outlined text-[14px] text-ink-3 transition-transform', sortDirection === 'desc' ? '' : 'rotate-180']" aria-hidden="true">arrow_downward</span>
          </button>
        </div>
      </div>

      <div class="h-5 w-px bg-line shrink-0" aria-hidden="true"></div>

      <!-- Cola: resumen compacto; el detalle (estado, hilos, conciliación)
           se abre debajo de la barra. -->
      <button
        type="button"
        @click="showQueueDetails = !showQueueDetails"
        :aria-expanded="showQueueDetails"
        aria-controls="library-queue-panel"
        data-testid="library-queue-toggle"
        :class="[
          'h-8 shrink-0 flex items-center gap-2 px-2.5 rounded-[8px] border text-xs font-medium transition-colors cursor-pointer whitespace-nowrap',
          showQueueDetails ? 'bg-accent-soft border-accent/40 text-accent' : 'bg-elevated border-line-control text-ink-2 hover:text-ink'
        ]"
        title="Toggle queue reconciliation and telemetry details"
      >
        <span
          :class="['material-symbols-outlined text-[16px]', queueActiveCount > 0 ? 'text-accent animate-spin-slow' : 'text-ink-3']"
          aria-hidden="true"
        >{{ queueActiveCount > 0 ? 'sync' : 'download' }}</span>
        <span>Queue</span>
        <span class="tabular-nums text-ink">{{ queueActiveCount }}</span>
        <span class="text-ink-3" aria-hidden="true">·</span>
        <span class="tabular-nums text-ink-2">{{ queueStats?.queued ?? 0 }} queued</span>
      </button>

      <!-- Progreso del enriquecimiento visible aunque el menú esté cerrado. -->
      <span
        v-if="isEnriching"
        class="h-8 shrink-0 flex items-center gap-2 px-2.5 rounded-[8px] bg-accent-soft text-accent text-xs font-medium tabular-nums"
        role="status"
        data-testid="library-enrich-progress"
      >
        <span class="material-symbols-outlined text-[14px] animate-spin" aria-hidden="true">progress_activity</span>
        <template v-if="enrichProgress">Enriching {{ enrichProgress.current }}/{{ enrichProgress.total }}</template>
        <template v-else>Enriching…</template>
      </span>

      <!-- Más acciones: las acciones secundarias que antes ocupaban la barra. -->
      <div ref="moreMenuRef" class="relative shrink-0 ml-auto" @keydown.esc="showMoreMenu = false">
        <button
          type="button"
          @click="showMoreMenu = !showMoreMenu"
          :aria-expanded="showMoreMenu"
          aria-controls="library-more-menu"
          aria-label="More actions"
          data-testid="library-more"
          :class="[
            'w-8 h-8 flex items-center justify-center rounded-[8px] border transition-colors cursor-pointer',
            showMoreMenu ? 'bg-accent-soft border-accent/40 text-accent' : 'bg-elevated border-line-control text-ink-2 hover:text-ink'
          ]"
          title="More actions"
        >
          <span class="material-symbols-outlined text-[18px]" aria-hidden="true">more_horiz</span>
        </button>
      </div>
    </section>

    <!-- Menú «Más» fuera de la barra desplazable para que no lo recorte. -->
    <div ref="menuAnchorRef" class="relative z-30 h-0">
      <div
        v-show="showMoreMenu"
        id="library-more-menu"
        ref="moreMenuPanelRef"
        class="absolute right-0 top-1 w-72 rounded-[12px] bg-surface border border-line shadow-xl p-2 flex flex-col gap-0.5"
        @keydown.esc="showMoreMenu = false"
      >
        <!-- Enrich Metadata Button -->
        <button
          type="button"
          @click="enrichMetadata(); showMoreMenu = false"
          :disabled="isEnriching"
          class="w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-left text-sm text-ink hover:bg-elevated disabled:opacity-60 disabled:cursor-default cursor-pointer"
          title="Enrich metadata using MusicBrainz"
        >
          <span :class="['material-symbols-outlined text-[18px] text-accent', isEnriching && 'animate-spin']" aria-hidden="true">{{ isEnriching ? 'progress_activity' : 'auto_fix_high' }}</span>
          <span v-if="!isEnriching">Enrich Metadata</span>
          <span v-else-if="enrichProgress" class="tabular-nums">
            {{ enrichProgress.current }}/{{ enrichProgress.total }}
          </span>
          <span v-else>Starting...</span>
        </button>

        <!-- MB Dump Catalog Button (#264 punto 1): importación local del mbdump -->
        <button
          type="button"
          @click="toggleMbDumpPanel(); showMoreMenu = false"
          :aria-pressed="mbDumpPanelOpen"
          class="w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-left text-sm text-ink hover:bg-elevated cursor-pointer"
          title="Import a local MusicBrainz mbdump catalog"
        >
          <span class="material-symbols-outlined text-[18px] text-ink-3" aria-hidden="true">storage</span>
          <span>MB Catalog</span>
        </button>

        <!-- Download Favorites Button -->
        <button
          type="button"
          @click="bulkDownloadScope = 'favorites'; showMoreMenu = false"
          class="w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-left text-sm text-ink hover:bg-elevated cursor-pointer"
          data-testid="library-download-favorites"
          title="Download your favorite tracks that are not downloaded yet"
        >
          <span class="material-symbols-outlined text-[18px] text-heart material-symbols-filled" aria-hidden="true">favorite</span>
          <span>Download Favorites</span>
        </button>

        <button
          type="button"
          @click="bulkDownloadScope = 'library'; showMoreMenu = false"
          class="w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-left text-sm text-ink hover:bg-elevated cursor-pointer"
          data-testid="library-download-all"
          title="Download every track in your library that is not downloaded yet"
        >
          <span class="material-symbols-outlined text-[18px] text-ink-3" aria-hidden="true">download</span>
          <span>Download whole library</span>
        </button>

        <!-- MF-BULK-15: no complete account/playlist inventory or safe preview API is exposed yet. -->
        <button
          type="button"
          disabled
          aria-label="Download complete library including playlists unavailable"
          title="Unavailable: requires a complete paginated per-account playlist inventory, dry-run preview, confirmation and resumable idempotent batches"
          class="w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-left text-sm text-ink-3 disabled:opacity-60 cursor-not-allowed"
        >
          <span class="material-symbols-outlined text-[18px]" aria-hidden="true">cloud_download</span>
          <span>Download complete library (unavailable)</span>
        </button>

        <div class="my-1 h-px bg-line" aria-hidden="true"></div>

        <!-- Reset Columns Button -->
        <button
          type="button"
          @click="resetColumnsOrder(); showMoreMenu = false"
          class="w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-left text-sm text-ink hover:bg-elevated cursor-pointer"
          title="Reset Columns Order"
        >
          <span class="material-symbols-outlined text-[18px] text-ink-3" aria-hidden="true">view_column</span>
          <span>Reset columns</span>
        </button>

        <!-- Keyboard Shortcuts Help -->
        <button
          type="button"
          @click="showShortcutsModal = true; showMoreMenu = false"
          class="w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-left text-sm text-ink hover:bg-elevated cursor-pointer"
          title="Keyboard Shortcuts"
        >
          <span class="material-symbols-outlined text-[18px] text-ink-3" aria-hidden="true">keyboard</span>
          <span>Keyboard shortcuts</span>
        </button>
      </div>

      <!-- Opciones de orden -->
      <div
        v-if="showSortDropdown"
        ref="sortPanelRef"
        :style="{ left: `${sortPanelLeft}px` }"
        class="absolute top-1 w-52 rounded-[12px] bg-surface border border-line shadow-xl p-2 flex flex-col gap-0.5"
        role="group"
        aria-label="Sort tracks"
        data-testid="library-sort-menu"
      >
        <button
          v-for="option in sortOptions"
          :key="option.value"
          type="button"
          :aria-pressed="sortBy === option.value"
          @click="sortBy = option.value; showSortDropdown = false"
          :class="['w-full px-2.5 py-2 rounded-[8px] text-left text-xs hover:bg-elevated transition-colors flex items-center justify-between cursor-pointer', sortBy === option.value ? 'text-accent font-semibold' : 'text-ink']"
        >
          {{ option.label }}
          <span v-if="sortBy === option.value" class="material-symbols-outlined text-[14px]" aria-hidden="true">check</span>
        </button>
        <div class="my-1 h-px bg-line" aria-hidden="true"></div>
        <button
          type="button"
          data-testid="library-sort-direction"
          @click="sortDirection = sortDirection === 'asc' ? 'desc' : 'asc'"
          class="w-full px-2.5 py-2 rounded-[8px] text-left text-xs text-ink hover:bg-elevated transition-colors flex items-center gap-2 cursor-pointer"
        >
          <span class="material-symbols-outlined text-[16px] text-ink-3" aria-hidden="true">{{ sortDirection === 'asc' ? 'arrow_upward' : 'arrow_downward' }}</span>
          {{ sortDirection === 'asc' ? 'Ascending' : 'Descending' }}
          <span class="ml-auto text-ink-3">Reverse</span>
        </button>
      </div>
    </div>


    <!-- Collapsible Queue Details Panel (estado, hilos y conciliación) -->
    <div
      v-show="showQueueDetails"
      id="library-queue-panel"
      class="rounded-[12px] bg-surface border border-line px-3 py-2.5 flex flex-col gap-2.5"
    >
      <div class="flex items-center gap-2 flex-wrap text-xs">
        <span class="flex items-center gap-2 px-2.5 py-1 rounded-[8px] bg-elevated border border-line text-ink-2" title="Active downloads">
          <span class="material-symbols-outlined text-[14px] text-accent" aria-hidden="true">sync</span>
          Active: <strong class="text-ink tabular-nums">{{ queueActiveCount }}</strong>
        </span>
        <span class="flex items-center gap-2 px-2.5 py-1 rounded-[8px] bg-elevated border border-line text-ink-2" title="Queued tracks">
          <span class="material-symbols-outlined text-[14px] text-warn" aria-hidden="true">schedule</span>
          Queued: <strong class="text-ink tabular-nums">{{ queueStats?.queued ?? 0 }}</strong>
        </span>
        <button
          type="button"
          @click="toggleFilter('downloaded')"
          class="flex items-center gap-2 px-2.5 py-1 rounded-[8px] bg-elevated border border-line-control text-ink-2 hover:text-ink cursor-pointer target-min"
          title="Completed downloads (click to filter)"
        >
          <span class="material-symbols-outlined text-[14px] text-ok" aria-hidden="true">check_circle</span>
          Completed: <strong class="text-ink tabular-nums">{{ queueStats?.completed ?? 0 }}</strong>
        </button>
        <span class="flex items-center gap-2 px-2.5 py-1 rounded-[8px] bg-elevated border border-line text-ink-2" title="Failed downloads">
          <span class="material-symbols-outlined text-[14px] text-error" aria-hidden="true">cancel</span>
          Failed: <strong class="text-ink tabular-nums">{{ queueStats?.failed ?? 0 }}</strong>
        </span>
        <span class="flex items-center gap-2 px-2.5 py-1 rounded-[8px] bg-elevated border border-line text-ink-2" title="Selected tracks">
          <span class="material-symbols-outlined text-[14px] text-ink-3" aria-hidden="true">checklist</span>
          Selected: <strong class="text-ink tabular-nums">{{ selectedCount }}</strong>
        </span>

        <!-- Concurrency Selector -->
        <div class="flex items-center gap-1 px-2 py-0.5 rounded-[8px] bg-elevated border border-line ml-auto" title="Concurrent download threads">
          <span class="material-symbols-outlined text-[14px] text-accent mr-0.5" aria-hidden="true">bolt</span>
          <span class="text-[11px] font-semibold text-ink-2 mr-1">{{ currentConcurrency }} Threads</span>
          <button
            v-for="t in [1, 2, 3, 4, 5, 6, 8, 10]"
            :key="t"
            type="button"
            @click="setConcurrency(t)"
            :aria-pressed="currentConcurrency === t"
            :title="`Set ${t} concurrent download thread${t > 1 ? 's' : ''}`"
            :class="[
              'w-8 h-8 rounded-[4px] text-xs font-bold transition-colors flex items-center justify-center cursor-pointer',
              currentConcurrency === t ? 'bg-accent text-on-accent' : 'text-ink-2 hover:bg-surface'
            ]"
          >
            {{ t }}
          </button>
        </div>
      </div>

      <div class="reconciliation-strip flex items-center gap-3 flex-wrap text-[11px] text-ink-2 border-t border-line pt-2">
        <span class="flex items-center gap-2 font-semibold text-ink-3 uppercase tracking-wider text-[10px]">
          <span class="material-symbols-outlined text-[14px] text-accent" aria-hidden="true">analytics</span>
          Queue Reconciliation:
        </span>
        <span title="Tracks requested across download jobs">Selected: <strong class="text-ink">{{ queueStats?.job_selected ?? selectedCount }}</strong></span>
        <span title="Requested tracks that entered the queue">Eligible: <strong class="text-ink">{{ queueStats?.job_eligible ?? selectedCount }}</strong></span>
        <span title="Excluded before queuing due to preflight filter">Excluded Preflight: <strong class="text-warn">{{ (queueStats?.job_selected ?? 0) - (queueStats?.job_eligible ?? 0) }}</strong></span>
        <span title="Tracks currently in queued state">Pending: <strong class="text-warn">{{ queueStats?.queued ?? 0 }}</strong></span>
        <span title="Tracks currently downloading concurrently">Active: <strong class="text-accent">{{ queueActiveCount }}</strong></span>
        <span title="Finished downloads in queue">Completed: <strong class="text-ok">{{ queueStats?.completed ?? 0 }}</strong></span>
        <span title="Failed downloads in queue">Failed: <strong class="text-error">{{ queueStats?.failed ?? 0 }}</strong></span>
        <span title="Cancelled downloads in queue">Cancelled: <strong class="text-ink">{{ queueStats?.cancelled ?? 0 }}</strong></span>
      </div>
    </div>
    </div>

    <!-- MB dump catalog import (#264 punto 1): panel mínimo colapsable -->
    <div v-if="mbDumpPanelOpen" class="page-gutter pt-(--lp-gap)">
      <div class="p-3 bg-surface border border-line rounded-[12px] space-y-2.5">
        <div class="flex items-center gap-2 flex-wrap">
          <input
            v-model="mbDumpPath"
            type="text"
            aria-label="Path to the MusicBrainz mbdump"
            placeholder="Path to the MusicBrainz mbdump (tar with recording/isrc/artist/artist_credit_name)"
            class="flex-1 min-w-[220px] h-8 px-3 bg-elevated border border-line rounded-[8px] text-sm text-ink placeholder:text-ink-3 focus-visible:focus-ring transition-all"
            :disabled="mbDumpImporting"
          >
          <button
            @click="startMbDumpImport"
            :disabled="mbDumpImporting || !mbDumpPath.trim()"
            class="h-8 flex items-center gap-2 px-3 rounded-[8px] text-xs font-semibold bg-accent text-on-accent hover:bg-accent-hover transition-colors disabled:opacity-50 disabled:cursor-not-allowed"
          >
            <span :class="['material-symbols-outlined text-[16px]', mbDumpImporting && 'animate-spin']" aria-hidden="true">{{ mbDumpImporting ? 'progress_activity' : 'upload_file' }}</span>
            <span>{{ mbDumpImporting ? 'Importing…' : 'Import catalog' }}</span>
          </button>
        </div>
        <p v-if="mbDumpProgressLine" class="text-xs text-ink-2" role="status">{{ mbDumpProgressLine }}</p>
        <p v-if="mbDumpMessage" :class="['text-xs', mbDumpError ? 'text-error' : 'text-ok']">{{ mbDumpMessage }}</p>
        <p v-if="!mbDumpMessage && mbDumpState" class="select-text text-xs text-ink-2">
          Last import: {{ mbDumpState.status }} · {{ mbDumpState.recording_rows }} recordings · {{ mbDumpState.artist_credit_name_rows }} artist credits · {{ mbDumpState.isrc_rows }} isrcs<template v-if="mbDumpState.error"> · {{ mbDumpState.error }}</template>
        </p>
      </div>
    </div>

    <!-- Active Filters Bar -->
    <div v-if="hasRemovableFilters || searchQuery" class="active-filters page-gutter pt-2 flex items-center gap-2 shrink-0 flex-wrap">
      <span class="text-[10px] font-semibold uppercase tracking-[0.12em] text-ink-2">Active filters</span>
      <div class="flex items-center gap-2 flex-wrap">
        <span 
          v-for="filterId in activeFilters.filter(f => f !== 'all')" 
          :key="filterId"
          class="h-8 pl-2 pr-1 rounded-full bg-accent-soft text-accent text-xs font-medium flex items-center gap-1"
        >
          {{ getFilterLabel(filterId) }}
          <button type="button" @click="removeFilter(filterId)" :aria-label="`Remove filter ${getFilterLabel(filterId)}`" class="w-8 h-8 flex items-center justify-center rounded-full hover:bg-accent/20 cursor-pointer"><span class="material-symbols-outlined text-[14px]" aria-hidden="true">close</span></button>
        </span>
        <span 
          v-if="searchQuery"
          class="h-8 pl-2 pr-1 rounded-full bg-accent-soft text-accent text-xs font-medium flex items-center gap-1"
        >
          Search: "{{ searchQuery }}"
          <button type="button" @click="searchQuery = ''" aria-label="Clear search" class="w-8 h-8 flex items-center justify-center rounded-full hover:bg-accent/20 cursor-pointer"><span class="material-symbols-outlined text-[14px]" aria-hidden="true">close</span></button>
        </span>
      </div>
      <button type="button" @click="clearAllFilters" class="ml-auto text-xs font-medium text-ink-2 hover:text-accent transition-colors cursor-pointer target-min">
        Clear all filters
      </button>
    </div>

    <!-- Batch Selection Bar (shared SelectionBar inside the content container — C-58/X-63) -->
    <SelectionBar
      :count="selectedCount"
      :label="selectAllMatching ? `All ${selectedCount} matching tracks` : `${selectedCount} track${selectedCount !== 1 ? 's' : ''} selected`"
      clear-label="Clear selection"
      testid="library-selection-bar"
      class="batch-bar absolute inset-x-4 bottom-3 z-30 max-w-4xl mx-auto"
      @clear="clearSelection"
    >
      <template #meta>
        <button
          v-if="selectAllMatching"
          type="button"
          @click="selectLoadedPageOnly"
          class="text-xs text-ink-2 hover:text-accent-ink text-left transition-colors cursor-pointer target-min"
        >
          Select the loaded page instead
        </button>
        <span v-if="bulkProgress" class="text-xs text-ink-2 tabular-nums">
          {{ bulkProgress.processed }}/{{ bulkProgress.total }} · block {{ bulkProgress.blocksDone }}/{{ bulkProgress.blocksTotal || '?' }}
        </span>
      </template>
      <template #actions>
        <QualitySplitButton
          testid="library-bulk-download"
          placement="up"
          :disabled="isBulkRunning"
          :busy="isBulkRunning"
          button-class="btn btn--primary btn--compact target-min text-xs font-semibold flex items-center gap-2"
          @choose="openBulkDownload"
        >
          <span class="material-symbols-outlined text-[16px]">{{ isBulkRunning ? 'progress_activity' : 'download' }}</span>
          {{ isBulkRunning ? 'Working…' : 'Download' }}
        </QualitySplitButton>
        <button @click="openBulkFavorite(true)" :disabled="isBulkRunning" class="btn btn--secondary btn--compact target-min text-xs font-semibold flex items-center gap-2 text-accent-ink">
          <span class="material-symbols-outlined text-[16px]">favorite</span>
          Favorite
        </button>
        <button @click="openBulkFavorite(false)" :disabled="isBulkRunning" class="btn btn--secondary btn--compact target-min text-xs font-semibold flex items-center gap-2 text-accent-ink" data-testid="library-batch-unfavorite">
          <span class="material-symbols-outlined text-[16px]">heart_minus</span>
          Unfavorite
        </button>
        <button
          @click="openBulkMetadataEdit"
          :disabled="isBulkRunning"
          class="btn btn--secondary btn--compact target-min text-xs font-semibold flex items-center gap-2 text-accent-ink"
          data-testid="library-batch-edit-metadata"
        >
          <span class="material-symbols-outlined text-[16px]">edit_note</span>
          Edit metadata
        </button>
        <select
          v-model="bulkPlaylistId"
          :disabled="isBulkRunning"
          class="filter-field max-w-[9rem] target-min text-xs"
          aria-label="Playlist for the batch action"
        >
          <option :value="null" disabled>Playlist…</option>
          <option v-for="playlist in playlists" :key="playlist.id" :value="playlist.id">{{ playlist.name }}</option>
        </select>
        <button @click="openBulkAddToPlaylist" :disabled="isBulkRunning || bulkPlaylistId === null" class="btn btn--secondary btn--compact target-min text-xs font-semibold text-accent-ink">
          Add
        </button>
        <button v-if="!selectAllMatching" @click="handleBulkRemove" class="btn btn--secondary btn--compact target-min text-xs font-semibold flex items-center gap-2 text-error border-error/40 hover:bg-error/10">
          <span class="material-symbols-outlined text-[16px]">delete</span>
          Remove
        </button>
      </template>
    </SelectionBar>

    <!-- Confirmación de acción por lotes: recuento exacto ANTES de ejecutar -->
    <BaseModal
      :open="!!bulkDialog"
      :title="bulkDialog?.preview.label ?? ''"
      data-testid="library-bulk-confirm"
      @close="bulkDialog = null"
    >
      <div v-if="bulkDialog" class="space-y-3">
        <p class="text-sm text-ink">
          <strong>{{ bulkDialog.preview.eligible }}</strong> of
          <strong>{{ bulkDialog.preview.total }}</strong> selected tracks are eligible.
        </p>
        <ScrollRegion v-if="bulkDialog.preview.omissions.length" as="ul" label="Omitted tracks" class="max-h-40 space-y-1 overflow-y-auto text-xs text-ink-2">
          <li v-for="omission in bulkDialog.preview.omissions" :key="omission.reason">
            {{ omission.count }} · {{ omission.message }}
          </li>
        </ScrollRegion>
        <p class="form-hint">
          The server re-checks the selection when it runs. If sync changed the library, the summary is recalculated.
        </p>
      </div>
      <template #footer>
        <button class="btn btn--secondary" @click="bulkDialog = null">Cancel</button>
        <button
          class="btn btn--primary"
          :disabled="isBulkRunning"
          @click="confirmBulkAction"
        >
          {{ isBulkRunning ? 'Running…' : `Run on ${bulkDialog?.preview.eligible ?? 0}` }}
        </button>
      </template>
    </BaseModal>

    <!-- L06 (#465): edición de metadatos por lotes. La selección elige SOLO
         los campos a escribir; la vista previa explica cada omisión y la
         ejecución devuelve el resumen por bloques de L05. Ni la lista ni el
         panel de detalle editan metadatos: esta acción vive aquí y el panel
         enlaza a /metadata. -->
    <BaseModal
      :open="metadataEditOpen"
      :title="metadataEditSummary ? 'Batch metadata edit finished' : metadataEditPreview ? metadataEditPreview.label : 'Edit metadata'"
      :subtitle="metadataEditSummary ? 'Read-only summary returned by the server (L05).' : metadataEditPreview ? 'Nothing has been written yet.' : 'Choose only the fields this batch should write. Unchecked fields are left untouched.'"
      :icon="ICONS.library.tag"
      close-label="Close metadata edit"
      data-testid="library-metadata-edit-dialog"
      @close="closeMetadataEdit"
    >
      <div class="space-y-3">
        <!-- Paso 1: elegir campos y valores -->
        <template v-if="!metadataEditPreview && !metadataEditSummary">
          <div class="space-y-2">
            <div
              v-for="field in METADATA_EDIT_FIELD_OPTIONS"
              :key="field.key"
              class="grid grid-cols-[auto_7.5rem_1fr] items-center gap-2"
              :data-testid="`metadata-edit-row-${field.key}`"
            >
              <input
                :id="`metadata-edit-toggle-${field.key}`"
                type="checkbox"
                :checked="metadataEditEnabled[field.key]"
                :data-testid="`metadata-edit-toggle-${field.key}`"
                @change="toggleMetadataEditField(field.key, ($event.target as HTMLInputElement).checked)"
              />
              <label :for="`metadata-edit-toggle-${field.key}`" class="text-xs text-ink cursor-pointer">{{ field.label }}</label>
              <select
                v-if="field.input === 'boolean'"
                v-model="metadataEditValues[field.key]"
                :aria-label="`New value for ${field.label}`"
                :disabled="!metadataEditEnabled[field.key]"
                :data-testid="`metadata-edit-value-${field.key}`"
                class="form-field"
              >
                <option value="true">Yes</option>
                <option value="false">No</option>
              </select>
              <input
                v-else
                v-model="metadataEditValues[field.key]"
                :type="field.input === 'number' ? 'number' : 'text'"
                :aria-label="`New value for ${field.label}`"
                :min="field.min"
                :max="field.max"
                step="1"
                :disabled="!metadataEditEnabled[field.key]"
                :placeholder="field.placeholder"
                :data-testid="`metadata-edit-value-${field.key}`"
                class="form-field"
              />
            </div>
          </div>
          <p class="form-hint" data-testid="metadata-edit-locked-note">
            ISRC, MusicBrainz and provider ids are locked. They are never part of a batch edit.
          </p>
          <p v-if="metadataEditError" class="text-xs text-error" data-testid="metadata-edit-error">{{ metadataEditError }}</p>
        </template>

        <!-- Paso 2: vista previa; cada omisión conserva el motivo del servidor -->
        <template v-else-if="metadataEditPreview && !metadataEditSummary">
          <p class="text-sm text-ink" data-testid="metadata-edit-preview-count">
            <strong>{{ metadataEditPreview.eligible }}</strong> of
            <strong>{{ metadataEditPreview.total }}</strong> selected tracks are eligible.
          </p>
          <div v-if="metadataEditPreview.omissions.length" class="space-y-1" data-testid="metadata-edit-omissions">
            <p id="metadata-edit-omissions-heading" class="text-xs font-semibold text-ink">Omitted tracks</p>
            <ScrollRegion as="ul" labelled-by="metadata-edit-omissions-heading" class="text-xs text-ink-2 space-y-1 max-h-40 overflow-y-auto">
              <li v-for="omission in metadataEditPreview.omissions" :key="omission.reason" class="flex items-start justify-between gap-3" :data-testid="`metadata-edit-omission-${omission.reason}`">
                <span>{{ omission.message }}</span>
                <span class="shrink-0 font-mono text-[10px] text-ink-2">{{ omission.count }} · {{ omission.reason }}</span>
              </li>
            </ScrollRegion>
            <p class="form-hint">Each omitted track stays untouched; the count and the reason come from the server-side classification.</p>
          </div>
          <p v-else class="text-xs text-ink-2">No tracks omitted.</p>
          <p class="form-hint">
            The server re-checks the selection when it runs. If sync changed the library, the summary is recalculated.
          </p>
          <p v-if="metadataEditError" class="text-xs text-error" data-testid="metadata-edit-error">{{ metadataEditError }}</p>
        </template>

        <!-- Paso 3: resumen por bloques de L05, con omisiones y recálculo -->
        <template v-else-if="metadataEditSummary">
          <dl class="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-xs" data-testid="metadata-edit-summary">
            <dt class="text-ink-2">Processed</dt>
            <dd data-testid="metadata-edit-summary-processed">{{ metadataEditSummary.processed }} of {{ metadataEditSummary.total }}</dd>
            <dt class="text-ink-2">Succeeded</dt>
            <dd data-testid="metadata-edit-summary-succeeded">{{ metadataEditSummary.succeeded }}</dd>
            <dt class="text-ink-2">Failed</dt>
            <dd data-testid="metadata-edit-summary-failed">{{ metadataEditSummary.failed }}</dd>
            <dt class="text-ink-2">Omitted</dt>
            <dd data-testid="metadata-edit-summary-skipped">{{ metadataEditSummary.skipped }}</dd>
            <dt class="text-ink-2">Blocks</dt>
            <dd data-testid="metadata-edit-summary-blocks">{{ metadataEditSummary.blocks }} ({{ metadataEditSummary.blocksFailed }} failed)</dd>
          </dl>
          <p v-if="metadataEditSummary.recalculated" class="text-[11px] text-warn" data-testid="metadata-edit-recalculated">
            The library changed while previewing; the summary was recalculated.
          </p>
          <div v-if="metadataEditSummary.errors.length" class="space-y-1" data-testid="metadata-edit-summary-errors">
            <p id="metadata-edit-summary-errors-heading" class="text-xs font-semibold text-ink">Block errors</p>
            <ScrollRegion as="ul" labelled-by="metadata-edit-summary-errors-heading" class="text-xs text-error space-y-1 max-h-32 overflow-y-auto">
              <li class="select-text" v-for="error in metadataEditSummary.errors" :key="`${error.block}-${error.message}`">
                Block {{ error.block }}: {{ error.message }} ({{ error.tracks }} tracks)
              </li>
            </ScrollRegion>
          </div>
          <div v-if="metadataEditSummary.omissions.length" class="space-y-1" data-testid="metadata-edit-summary-omissions">
            <p id="metadata-edit-summary-omissions-heading" class="text-xs font-semibold text-ink">Omitted after the run</p>
            <ScrollRegion as="ul" labelled-by="metadata-edit-summary-omissions-heading" class="text-xs text-ink-2 space-y-1 max-h-32 overflow-y-auto">
              <li v-for="omission in metadataEditSummary.omissions" :key="omission.reason" :data-testid="`metadata-edit-summary-omission-${omission.reason}`">
                {{ omission.count }} · {{ omission.message }} <span class="font-mono text-[10px]">({{ omission.reason }})</span>
              </li>
            </ScrollRegion>
          </div>
        </template>

      </div>
      <template #footer>
        <template v-if="!metadataEditPreview && !metadataEditSummary">
          <button type="button" class="btn btn--secondary" @click="closeMetadataEdit">Cancel</button>
          <button
            type="button"
            class="btn btn--primary"
            :disabled="metadataEditBusy || metadataEditSelectedCount === 0"
            data-testid="metadata-edit-preview"
            @click="previewBulkMetadataEdit"
          >
            {{ metadataEditBusy ? 'Checking…' : 'Preview' }}
          </button>
        </template>
        <template v-else-if="metadataEditPreview && !metadataEditSummary">
          <button type="button" class="btn btn--secondary" @click="backToMetadataEditForm">Back</button>
          <button type="button" class="btn btn--secondary" @click="closeMetadataEdit">Cancel</button>
          <button
            type="button"
            class="btn btn--primary"
            :disabled="metadataEditBusy || metadataEditPreview.eligible === 0"
            data-testid="metadata-edit-run"
            @click="runBulkMetadataEdit"
          >
            {{ metadataEditBusy ? 'Running…' : `Run on ${metadataEditPreview.eligible}` }}
          </button>
        </template>
        <template v-else-if="metadataEditSummary">
          <button type="button" class="btn btn--primary" data-testid="metadata-edit-done" @click="closeMetadataEdit">Close</button>
        </template>
      </template>
    </BaseModal>

    <!-- #49: menú contextual central. Qué acciones hay y en qué orden se
         decide en actions/contextMenu.ts; Library aporta sus manejadores. -->
    <ContextMenu
      :open="contextMenu.visible && !!contextMenu.track"
      :x="contextMenu.x"
      :y="contextMenu.y"
      :items="libraryTrackMenu"
      @close="closeContextMenu"
    />
    <ContextMenu
      :open="!!gridMenu"
      :x="gridMenu?.x ?? 0"
      :y="gridMenu?.y ?? 0"
      :items="gridMenuItems"
      testid-prefix="library-grid-context"
      @close="gridMenu = null"
    />

    <!-- Keyboard Shortcuts Modal -->
    <BaseModal
      :open="showShortcutsModal"
      title="Keyboard Shortcuts"
      :icon="ICONS.settings.shortcuts"
      size="sm"
      @close="showShortcutsModal = false"
    >
      <div class="space-y-4">
        <div class="space-y-3">
          <SectionHeading class="text-xs font-bold uppercase tracking-wider text-ink-3">Playback</SectionHeading>
            <div class="flex items-center justify-between text-sm">
              <span class="text-ink-2">Play / Pause</span>
              <kbd class="keyboard-key">Space</kbd>
            </div>
            <div class="flex items-center justify-between text-sm">
              <span class="text-ink-2">Play Next</span>
              <kbd class="keyboard-key">N</kbd>
            </div>
        </div>
        <div class="space-y-3">
          <SectionHeading class="text-xs font-bold uppercase tracking-wider text-ink-3">Library</SectionHeading>
            <div class="flex items-center justify-between text-sm">
              <span class="text-ink-2">Download Track</span>
              <span class="flex gap-1"><kbd class="keyboard-key">D</kbd><kbd class="keyboard-key">Q</kbd></span>
            </div>
            <div class="flex items-center justify-between text-sm">
              <span class="text-ink-2">Toggle Favorite</span>
              <kbd class="keyboard-key">F</kbd>
            </div>
        </div>
      </div>
    </BaseModal>

    <!-- Content Area -->
    <div class="page-body flex-1 min-h-0 overflow-hidden flex flex-col">
      
      <!-- ERROR STATE: a load failure is not an empty library -->
      <!-- L-36: ErrorMessage (texto seleccionable y Copy full message). -->
      <div v-if="loadError && !isLoading" class="library-empty flex-1 flex items-center justify-center py-16" data-testid="library-load-error">
        <ErrorMessage
          class="max-w-xl w-full"
          title="Could not load your library"
          :message="`Your tracks are still there; the app could not read them just now. ${loadError}`"
          retry-label="Try Again"
          @retry="loadLibrary()"
        />
      </div>

      <!-- EMPTY STATE: Syncing in Progress -->
      <div v-else-if="tracks.length === 0 && !isLoading && hasSyncingTask" class="library-empty flex-1 flex flex-col items-center justify-center text-center py-16 rounded-[12px] border border-line bg-surface" role="status">
        <div class="w-11 h-11 rounded-[12px] bg-accent-soft border border-accent/30 flex items-center justify-center text-accent mb-4" aria-hidden="true">
          <span class="material-symbols-outlined text-[28px] animate-spin">sync</span>
        </div>
        <SectionHeading class="text-lg font-semibold text-ink mb-1">Syncing your music collection...</SectionHeading>
        <p class="text-sm text-ink-2 mb-6 max-w-md">Importing albums, playlists, and favorites from your connected services. Your tracks and albums will appear here automatically when sync completes.</p>
        <button
          type="button"
          @click="loadLibrary()"
          class="h-9 px-4 bg-elevated hover:border-line-strong text-ink border border-line-control rounded-[8px] text-sm font-medium transition-colors flex items-center gap-2 cursor-pointer"
        >
          <span class="material-symbols-outlined text-[18px]" aria-hidden="true">refresh</span>
          Refresh Library
        </button>
      </div>

      <!-- EMPTY STATE: No Tracks (nada filtrado: la biblioteca está vacía) -->
      <div v-else-if="tracks.length === 0 && !isLoading && !hasActiveQuery" class="library-empty flex-1 flex flex-col items-center justify-center text-center py-16 rounded-[12px] border border-line bg-surface">
        <div class="w-11 h-11 rounded-[12px] bg-elevated border border-line flex items-center justify-center text-ink-3 mb-4" aria-hidden="true">
          <span class="material-symbols-outlined text-[28px]">library_music</span>
        </div>
        <SectionHeading class="text-lg font-semibold text-ink mb-1">Your library is empty</SectionHeading>
        <p class="text-sm text-ink-2 mb-6 max-w-md">Import music from streaming services or scan local files to get started</p>
        <div class="flex gap-2 flex-wrap justify-center">
          <button
            type="button"
            @click="router.push('/accounts')"
            class="h-9 px-4 bg-elevated border border-line-control hover:border-line-strong text-ink rounded-[8px] text-sm font-medium transition-colors cursor-pointer"
          >
            Scan Local Files
          </button>
          <button
            type="button"
            @click="router.push('/accounts')"
            class="h-9 px-4 bg-accent hover:bg-accent-hover text-on-accent rounded-[8px] text-sm font-semibold transition-colors cursor-pointer"
          >
            Connect Services
          </button>
        </div>
      </div>

      <!-- EMPTY STATE: No Filter Results (antes inalcanzable: repetía la
           condición de la biblioteca vacía) -->
      <div v-else-if="tracks.length === 0 && !isLoading" class="library-empty flex-1 flex flex-col items-center justify-center text-center py-16 rounded-[12px] border border-line bg-surface" data-testid="library-no-results">
        <div class="w-11 h-11 rounded-[12px] bg-elevated border border-line flex items-center justify-center text-ink-3 mb-4" aria-hidden="true">
          <span class="material-symbols-outlined text-[28px]">filter_list_off</span>
        </div>
        <SectionHeading class="text-lg font-semibold text-ink mb-1">No tracks match your filters</SectionHeading>
        <p class="text-sm text-ink-2 mb-6">Try adjusting your search or filters</p>
        <button type="button" @click="clearAllFilters" class="h-9 px-4 bg-elevated border border-line-control hover:border-line-strong text-ink rounded-[8px] text-sm font-medium transition-colors cursor-pointer">
          Clear All Filters
        </button>
      </div>

      <!-- L-27: primera carga sin filas: esqueleto, no una tabla vacía. -->
      <div v-else-if="tracks.length === 0 && isLoading" class="flex-1" data-testid="library-loading">
        <SkeletonRows :count="10" label="Loading tracks…" />
      </div>

      <!-- LIST VIEW (Customizable Columns with Drag & Drop) -->
      <template v-else-if="viewMode === 'list' && groupBy === 'none'">
        <!-- Header Row -->
        <div
          ref="columnsHeaderRef"
          class="track-list flex items-center gap-2 px-3 h-10 border border-line text-[10px] font-semibold text-ink-3 uppercase tracking-[0.1em] shrink-0 bg-elevated rounded-t-[12px] sticky top-0 z-10 select-none"
        >
          <div
            class="sr-only"
            role="status"
            aria-live="polite"
            aria-atomic="true"
            data-testid="library-column-reorder-status"
          >
            {{ columnReorderStatus }}
          </div>
          <!-- Selection Checkbox: «todo el filtro», no solo la página cargada -->
          <div class="library-check-col w-10 text-center shrink-0">
            <input
              type="checkbox"
              :checked="allMatchingSelected"
              :title="selectAllMatching ? 'Clear the selection' : 'Select all tracks matching the current filter'"
              @change="toggleSelectAll"
              aria-label="Select all tracks matching the current filter"
              class="rounded-[4px] text-accent focus:ring-accent bg-surface border-line-strong cursor-pointer"
            >
          </div>

          <!-- Dynamic Draggable Columns: # | Title | Time | Services | Meta | Lyrics | DL | Quality -->
          <template v-for="(col, colIdx) in columns" :key="col.id">
            <div 
              :data-col-id="col.id"
              tabindex="0"
              aria-keyshortcuts="Alt+ArrowLeft Alt+ArrowRight"
              draggable="true"
              @keydown="onColHeaderKeydown($event, colIdx)"
              @dragstart="onColDragStart(colIdx, $event)"
              @dragover="onColDragOver(colIdx, $event)"
              @drop="onColDrop(colIdx, $event)"
              @dragend="onColDragEnd"
              :class="[
                'column-header relative group flex items-center gap-1 cursor-grab active:cursor-grabbing hover:text-ink transition-all rounded focus-visible:focus-ring',
                col.widthClass,
                col.hideBreakpoint || '',
                col.align === 'center' ? 'justify-center text-center' : col.align === 'right' ? 'justify-end text-right' : 'justify-start text-left',
                dragOverCol === colIdx ? 'border-b-2 border-accent text-accent' : '',
                draggedCol === colIdx ? 'opacity-40' : ''
              ]"
              :title="`Drag or use Alt+Left/Right to reorder column: ${col.label}`"
            >
              <!-- Tinta: las columnas con orden en el servidor ordenan al pulsar
                   (otra pulsación invierte el sentido). -->
              <button
                v-if="COLUMN_SORT_KEYS[col.id]"
                type="button"
                class="inline-flex items-center gap-0.5 min-w-0 uppercase tracking-[0.1em] hover:text-ink cursor-pointer"
                :class="sortBy === COLUMN_SORT_KEYS[col.id] ? 'text-ink' : ''"
                :aria-label="columnSortLabel(col)"
                :data-testid="`library-sort-${col.id}`"
                @click="sortByColumn(col.id)"
              >
                <span class="truncate">{{ col.label }}</span>
                <span
                  v-if="sortBy === COLUMN_SORT_KEYS[col.id]"
                  class="material-symbols-outlined text-[14px] text-accent"
                  aria-hidden="true"
                >{{ sortDirection === 'asc' ? 'arrow_upward' : 'arrow_downward' }}</span>
              </button>
              <span v-else class="truncate">{{ col.label }}</span>
              <ReorderControls
                orientation="horizontal"
                :item-label="`${col.label} column`"
                :disable-prev="colIdx === 0"
                :disable-next="colIdx === columns.length - 1"
                class="absolute right-0 top-1/2 -translate-y-1/2 z-20 bg-elevated border border-line rounded-md shadow-sm pointer-events-none group-hover:pointer-events-auto focus-within:pointer-events-auto"
                @move-prev="moveColumn(colIdx, -1, 'prev')"
                @move-next="moveColumn(colIdx, 1, 'next')"
              />
            </div>
          </template>

          <!-- Actions Header spacer -->
          <div class="library-actions-col w-44 shrink-0 text-right pr-1">Actions</div>
        </div>

        <!-- Scrollable List (Virtual Scroller for 23,000+ Items - PR-02) -->
        <div
          ref="listContainerRef"
          class="flex-1 min-h-0 overflow-y-auto custom-scrollbar border-x border-b border-line rounded-b-[12px] bg-surface relative"
          style="contain: strict;"
          @scroll="handleScroll"
        >
          <!-- Virtual scroll spacer -->
          <div :style="{ height: totalVirtualHeight + 'px', position: 'relative', width: '100%' }">
            <!-- Rendered visible items window -->
            <div :style="{ transform: `translateY(${virtualOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }">
              <div
                v-for="(track, index) in visibleTracks"
                :key="trackRowKey(track)"
                :data-track-id="track.id"
                @click="handleTrackClick(track, $event)"
                @dblclick="handleTrackPlay(track)"
                @contextmenu.prevent="openContextMenu($event, track)"
                :style="{ height: rowHeight + 'px' }"
                :class="[
                  'track-row relative flex items-center gap-2 px-3 border-b border-line/60 last:border-0 transition-colors group cursor-pointer box-border',
                  density === 'compact' ? 'py-0.5' : 'py-2',
                  isCurrentTrack(track.id) ? 'border-l-4 border-l-accent' : '',
                  isTrackSelected(track.id) ? '' : 'hover:bg-elevated',
                  trackRowBackground({
                    selected: isTrackSelected(track.id),
                    odd: (virtualStartIndex + index) % 2 === 1,
                    playing: isCurrentTrack(track.id),
                    highlighted: highlightedTrackId === track.id,
                  })
                ]"
              >
                <StretchedButton
                  :label="`Select ${track.title} by ${track.artist}`"
                  @dblclick.stop="handleTrackPlay(track)"
                />
                <!-- Checkbox Cell -->
                <div class="library-check-col track-cell relative z-10 w-10 flex justify-center shrink-0">
                  <input type="checkbox" :checked="isTrackSelected(track.id)" @click.stop="handleCheckboxClick(track.id, $event)" :aria-label="`Select ${track.title}`" class="rounded-[4px] text-accent focus:ring-accent bg-surface border-line-strong cursor-pointer">
                </div>

                <!-- Dynamic Cells based on Columns Order -->
                <template v-for="col in columns" :key="col.id">
                  <!-- # (Index) -->
                  <!-- S194: hover play button REMOVED per owner directive. Playback
                       requires the audio-backend sprint (investigation verdict in
                       S194): no native audio crate, asset protocol disabled,
                       no provider stream commands exist yet. -->
                  <div v-if="col.id === 'index'" :class="['track-cell w-10 text-center shrink-0 text-xs text-ink-3 tabular-nums', col.hideBreakpoint || '']">
                    <span v-if="isCurrentTrack(track.id)" class="material-symbols-outlined material-symbols-filled text-[18px] text-accent animate-pulse" aria-hidden="true">equalizer</span>
                    <span v-else>{{ virtualStartIndex + index + 1 }}</span>
                  </div>

              <!-- Title (Artwork + Title + Artist + Album) -->
              <div v-else-if="col.id === 'title'" :class="['track-cell flex-1 min-w-0 flex items-center gap-3', col.hideBreakpoint || '']">
                <TrackCover
                  :src="track.coverUrl"
                  :item-id="track.id"
                  :alt="track.album || track.title"
                  :size-class="density === 'compact' ? 'h-7 w-7 rounded-[8px] border border-line' : 'h-9 w-9 rounded-[8px] border border-line'"
                />
                <div :class="density === 'compact' ? 'flex flex-row items-center gap-2 overflow-hidden min-w-0 flex-1' : 'flex flex-col gap-0.5 overflow-hidden min-w-0'">
                  <div :class="['flex items-center gap-1 min-w-0', density === 'compact' ? 'shrink-0 max-w-[55%]' : '']">
                    <span class="font-medium text-ink truncate text-sm group-hover:text-accent transition-colors" :title="track.title">{{ track.title }}</span>
                    <ExplicitBadge :explicit="track.explicit" />
                  </div>
                  <!-- #491: la fila virtual mide ROW_HEIGHT (dos líneas); «Known origins»
                       vive en track-actions para no desbordar sobre la vecina. -->
                  <div :class="['flex items-center gap-2 text-xs text-ink-2 min-w-0', density === 'compact' ? 'flex-1' : '']">
                    <span class="truncate" :title="`${track.artist} · ${track.album}`">{{ track.artist }} · {{ track.album }}</span>
                    <span v-if="track.bpm" class="px-2 py-0.5 text-[9px] font-semibold rounded-[4px] bg-elevated text-ink-2 border border-line shrink-0 tabular-nums" :title="'BPM: ' + Math.round(track.bpm)">{{ Math.round(track.bpm) }} BPM</span>
                    <!-- L09 (#457/#466): badge bajo `only`/`include`; en el
                         defecto `exclude` la cuarentena no se lista. -->
                    <span
                      v-if="quarantineMode !== 'exclude' && track.quarantined"
                      class="px-2 py-0.5 text-[9px] font-semibold rounded-[4px] bg-warn/10 text-warn border border-warn/30 shrink-0"
                      data-testid="track-quarantine-badge"
                      :title="[quarantineReasonLabel(track.quarantineReason), track.quarantineLastSeenAt ? `Last seen ${track.quarantineLastSeenAt}` : null].filter(Boolean).join(' · ')"
                    >Quarantined</span>
                    <!-- #108: badge «en playlist» con el número de playlists
                         vivas; los nombres y cuentas viven en el panel. -->
                    <button
                      v-if="track.playlistCount > 0"
                      type="button"
                      class="track-meta-badge relative z-10 inline-flex items-center gap-1 px-1 text-xs font-semibold rounded-[4px] bg-elevated text-ink-2 border border-line-control shrink-0 tabular-nums cursor-pointer hover:text-accent hover:border-accent/40"
                      data-testid="track-in-playlist-badge"
                      :data-playlist-count="track.playlistCount"
                      :title="`In ${track.playlistCount} playlist${track.playlistCount === 1 ? '' : 's'} · click to see which`"
                      :aria-label="`Show the ${track.playlistCount} playlist${track.playlistCount === 1 ? '' : 's'} with this track`"
                      @click.stop="openTrackPlaylists($event, track)"
                      @dblclick.stop
                    ><span aria-hidden="true" class="material-symbols-outlined track-meta-badge__icon">queue_music</span>{{ track.playlistCount }}</button>
                  </div>
                </div>
              </div>

              <!-- Time -->
              <div v-else-if="col.id === 'time'" :class="['track-cell w-14 text-right shrink-0 text-xs text-ink-2 tabular-nums', col.hideBreakpoint || '']">
                {{ track.duration }}
              </div>

              <!-- Services -->
              <div v-else-if="col.id === 'services'" :class="['track-cell service-icons w-28 shrink-0 flex justify-center items-center gap-1', col.hideBreakpoint || '']" :title="track.availabilitySummary ? 'Availability: ' + track.availabilitySummary : (track.availableServices && track.availableServices.length > 0 ? 'Verified available on: ' + track.availableServices.join(', ') : 'Unverified / Unchecked')">
                <template v-if="track.availableServices && track.availableServices.length > 0">
                  <!-- Tinta: insignias neutras; el nombre del servicio va en aria-label. -->
                  <span
                    v-for="service in track.availableServices.slice(0, 3)"
                    :key="service"
                    role="img"
                    :aria-label="formatServiceName(service)"
                    class="service-badge min-w-5 h-5 px-1 rounded-full flex items-center justify-center text-[10px] font-semibold bg-elevated border border-line text-ink-2"
                  ><ServiceLogo v-if="hasServiceLogo(service)" :service="service" size="xs" /><template v-else>{{ getServiceInitial(service) }}</template></span>
                  <span v-if="track.availableServices.length > 3" class="text-[10px] text-ink-3 font-medium">+{{ track.availableServices.length - 3 }}</span>
                </template>
                <template v-else>
                  <span class="text-[10px] text-ink-3 px-2 py-0.5 rounded-[4px] bg-elevated">Unchecked</span>
                </template>
              </div>

              <!-- Meta -->
              <div v-else-if="col.id === 'meta'" :class="['track-cell w-14 text-center shrink-0 flex items-center justify-center', col.hideBreakpoint || '']">
                <div :class="['min-w-8 h-5 px-2 rounded-full flex items-center justify-center text-[10px] font-semibold tabular-nums border bg-elevated', getMetadataScoreStyle(track.metadataScore)]" :aria-label="`Metadata score ${track.metadataScore}`">{{ track.metadataScore }}</div>
              </div>

              <!-- Lyrics -->
              <div v-else-if="col.id === 'lyrics'" :class="['track-cell w-14 text-center shrink-0 flex items-center justify-center', col.hideBreakpoint || '']">
                <span :class="['material-symbols-outlined text-[16px]', getLyricsTypeIcon(track.lyricsType).class]" :title="getLyricsTypeIcon(track.lyricsType).title">{{ getLyricsTypeIcon(track.lyricsType).icon }}</span>
              </div>

              <!-- DL (Effective Provider or one of the five download states, L14 #109) -->
              <div
                v-else-if="col.id === 'dl'"
                :class="['track-cell w-14 text-center shrink-0 flex items-center justify-center', col.hideBreakpoint || '']"
                data-testid="track-download-badge"
                :data-download-status="track.downloadStatus"
                :title="downloadStatusLabel(track.downloadStatus)"
              >
                <template v-if="track.downloadStatus === 'downloaded'">
                  <span 
                    v-if="track.downloadedFrom" 
                    role="img"
                    :aria-label="`Downloaded from ${formatServiceName(track.downloadedFrom)}`"
                    class="min-w-5 h-5 px-1 rounded-full flex items-center justify-center text-[10px] font-semibold border border-ok/50 bg-elevated text-ok"
                    :title="getEffectiveDownloadTooltip(track.downloadedFrom)"
                  >
                    <ServiceLogo v-if="hasServiceLogo(track.downloadedFrom)" :service="track.downloadedFrom" size="xs" />
                    <template v-else>{{ getServiceInitial(track.downloadedFrom) }}</template>
                  </span>
                  <span 
                    v-else 
                    class="material-symbols-outlined text-[18px] text-ok" 
                    title="Downloaded"
                  >
                    check_circle
                  </span>
                </template>
                <template v-else-if="track.downloadStatus === 'downloading'">
                  <span class="material-symbols-outlined text-[18px] text-info animate-spin" :title="downloadStatusLabel('downloading')">progress_activity</span>
                </template>
                <template v-else-if="track.downloadStatus === 'queued'">
                  <span class="material-symbols-outlined text-[18px] text-warn" :title="downloadStatusLabel('queued')">schedule</span>
                </template>
                <template v-else-if="track.downloadStatus === 'failed'">
                  <span class="material-symbols-outlined text-[18px] text-error" :title="downloadStatusLabel('failed')">error</span>
                </template>
                <template v-else-if="track.downloadStatus === 'stale'">
                  <span class="material-symbols-outlined text-[18px] text-warn" title="File stale or missing">warning</span>
                </template>
                <template v-else>
                  <span class="text-xs text-ink-3" :title="downloadStatusLabel('not_downloaded')">—</span>
                </template>
              </div>

              <!-- Quality: effective file quality when downloaded (L14 #109) -->
              <div v-else-if="col.id === 'quality'" :class="['track-cell w-20 text-center shrink-0 flex items-center justify-center', col.hideBreakpoint || '']">
                <span 
                  v-if="track.downloadStatus === 'downloaded' && effectiveQuality(track) !== '—'"
                  :class="['quality-badge-compact text-[10px] leading-4 px-2 rounded-full border', getQualityStyle(effectiveQuality(track))]"
                  data-testid="track-quality-badge"
                  :data-quality="effectiveQuality(track)"
                  :title="`Effective quality: ${effectiveQuality(track)}`"
                >
                  {{ effectiveQuality(track) }}
                </span>
                <span v-else class="text-xs text-ink-3" title="Not downloaded">—</span>
              </div>
            </template>

            <!-- Actions Cell -->
            <!-- S194: fixed row actions (always visible, dimmed when idle) —
                 the hover-only floating buttons rendered unreliably. -->
            <div class="library-actions-col track-cell track-actions relative z-10 w-44 shrink-0 flex justify-end items-center gap-0.5">
              <button
                type="button"
                class="w-8 h-8 flex items-center justify-center rounded-[8px] text-ink-3 hover:text-accent hover:bg-elevated transition-colors"
                :aria-label="`Show known origins for ${track.title}`"
                title="Known origins"
                @click.stop="provenanceTrack = track"
              ><span class="material-symbols-outlined text-[18px]" aria-hidden="true">account_tree</span></button>
              <button @click.stop="openTrackDetail(track.id)" class="library-action-extra w-8 h-8 flex items-center justify-center rounded-[8px] text-ink-3 hover:text-accent hover:bg-elevated transition-colors" title="Track detail" :aria-label="`Track detail for ${track.title}`" :data-testid="`track-detail-open-${track.id}`"><span class="material-symbols-outlined text-[18px]" aria-hidden="true">right_panel_open</span></button>
              <button
                @click.stop="handleToggleFavorite(track)"
                :aria-pressed="!!(favoriteState('track', track.id) ?? track.isFavorite)"
                :aria-label="(favoriteState('track', track.id) ?? track.isFavorite) ? `Remove ${track.title} from favorites` : `Add ${track.title} to favorites`"
                :class="[
                  'library-action-extra w-8 h-8 flex items-center justify-center rounded-[8px] transition-colors hover:bg-elevated',
                  (favoriteState('track', track.id) ?? track.isFavorite) ? 'text-heart' : 'text-ink-3 hover:text-heart'
                ]"
                :title="(favoriteState('track', track.id) ?? track.isFavorite) ? 'Remove from favorites' : 'Add to favorites'"
              >
                <span :class="['material-symbols-outlined text-[18px]', (favoriteState('track', track.id) ?? track.isFavorite) ? 'material-symbols-filled' : '']" aria-hidden="true">favorite</span>
              </button>
              <button v-if="track.downloadStatus !== 'downloaded'" @click.stop="handleDownload(track)" class="library-action-extra w-8 h-8 flex items-center justify-center rounded-[8px] text-ink-3 hover:text-accent hover:bg-elevated transition-colors" title="Download" :aria-label="`Download ${track.title}`"><span class="material-symbols-outlined text-[18px]" aria-hidden="true">download</span></button>
              <button @click.stop="openContextMenu($event, track)" class="w-8 h-8 flex items-center justify-center rounded-[8px] text-ink-3 hover:text-ink hover:bg-elevated transition-colors" title="More options" :aria-label="`More options for ${track.title}`"><span class="material-symbols-outlined text-[18px]" aria-hidden="true">more_vert</span></button>
            </div>
          </div>
          
              <!-- Loading More Indicator -->
              <div v-if="isLoadingMore" class="py-4 flex items-center justify-center gap-2 text-ink-2">
                <span class="material-symbols-outlined text-[20px] animate-spin">progress_activity</span>
                <span class="text-sm">Loading more tracks...</span>
              </div>

              <!-- End of List Indicator -->
              <div v-else-if="!hasMore && tracks.length > 0 && virtualEndIndex >= tracks.length" class="py-4 text-center text-xs text-ink-3">
                Showing all {{ totalTracks.toLocaleString() }} tracks
              </div>
            </div>
          </div>
        </div>
      </template>

      <!-- GRID VIEW (L13, #110): virtualizado por filas de baldosas. Solo se
           renderiza la ventana visible con overscan; el alto de fila se deriva
           del ancho de baldosa para no depender del layout del navegador. -->
      <template v-else-if="viewMode === 'grid' && groupBy === 'none'">
        <div
          ref="gridContainerRef"
          class="library-grid flex-1 min-h-0 overflow-y-auto custom-scrollbar border border-line rounded-[12px] bg-surface p-3 relative"
          style="contain: strict;"
          data-testid="library-grid"
          @scroll="handleGridScroll"
        >
          <div :style="{ height: totalGridHeight + 'px', position: 'relative', width: '100%' }">
            <div :style="{ transform: `translateY(${gridOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }">
              <div
                v-for="(gridRow, gridRowIndex) in visibleGridRows"
                :key="gridRowIndex"
                class="grid-row flex gap-5 px-1"
                :style="{ height: (gridTileSize + GRID_INFO_PX) + 'px', marginBottom: GRID_GAP_PX + 'px' }"
              >
                <div
                  v-for="album in gridRow"
                  :key="album.key"
                  @click="handleAlbumClick(album.albumId || album.id)"
                  @contextmenu.prevent="openGridAlbumMenu($event, album)"
                  :class="[
                    'grid-tile relative group bg-elevated border border-line rounded-[12px] overflow-hidden hover:border-line-strong transition-colors cursor-pointer shrink-0',
                    album.isSelected ? 'ring-2 ring-accent' : ''
                  ]"
                  :style="{ width: gridTileSize + 'px', height: (gridTileSize + GRID_INFO_PX) + 'px' }"
                >
                  <StretchedButton
                    :label="`Open album ${album.title} by ${album.artist}`"
                    rounded-class="rounded-[12px]"
                  />
                  <!-- Image Area -->
                  <div class="tile-image relative overflow-hidden bg-surface" :style="{ height: gridTileSize + 'px' }">
                    <img v-if="album.coverUrl" :src="album.coverUrl" :alt="album.title" class="absolute inset-0 w-full h-full object-cover transition-transform duration-500 group-hover:scale-105" loading="lazy" />
                    <div v-else :class="['absolute inset-0 w-full h-full', album.artGradient]"></div>

                    <!-- Grid Placeholder Icon -->
                    <div v-if="!album.coverUrl && !album.artGradient.includes('bg-')" class="absolute inset-0 flex items-center justify-center opacity-30">
                      <span class="material-symbols-outlined text-[48px]">album</span>
                    </div>

                    <!-- Top-left: Download status -->
                    <div class="absolute top-2 left-2 z-10">
                      <span v-if="album.downloadStatus === 'downloaded'" class="w-6 h-6 rounded-full bg-ok text-on-accent flex items-center justify-center" role="img" aria-label="Downloaded">
                        <span class="material-symbols-outlined text-[14px]" aria-hidden="true">check</span>
                      </span>
                      <span v-else class="w-6 h-6 rounded-full bg-shell/80 text-ink border border-line flex items-center justify-center" role="img" aria-label="Not downloaded">
                        <span class="material-symbols-outlined text-[14px]" aria-hidden="true">cloud</span>
                      </span>
                    </div>

                    <!-- Top-right: Quality badge -->
                    <div class="absolute top-2 right-2">
                      <span :class="['px-2 py-0.5 rounded-[4px] text-[9px] font-semibold', getQualityBadgeStyle(album.quality)]">
                        {{ album.quality }}
                      </span>
                    </div>

                    <!-- Hover Overlay -->
                    <div class="tile-overlay absolute inset-0 bg-shell/0 group-hover:bg-shell/75 transition-all duration-300 flex flex-col items-center justify-center opacity-0 group-hover:opacity-100 pointer-events-none">
                      <button type="button" @click.stop="handleAlbumPlay(album)" class="relative z-10 pointer-events-auto w-12 h-12 rounded-full bg-accent text-on-accent flex items-center justify-center shadow-xl transform scale-75 group-hover:scale-100 transition-transform duration-300" title="Play album" :aria-label="`Play ${album.title}`">
                        <span class="material-symbols-outlined text-[28px]" aria-hidden="true">play_arrow</span>
                      </button>
                      <span class="absolute bottom-3 text-ink text-xs font-medium">{{ album.trackCount }} track{{ album.trackCount !== 1 ? 's' : '' }}</span>
                    </div>
                  </div>

                  <!-- Info Area: altura fija para que la ventana virtual sea exacta -->
                  <div class="tile-info p-3 space-y-1 overflow-hidden" :style="{ height: GRID_INFO_PX + 'px' }">
                    <SectionHeading class="text-sm font-semibold text-ink line-clamp-2 leading-tight">{{ album.title }}</SectionHeading>
                    <p class="text-xs text-ink-2 truncate">{{ album.artist }}</p>
                    <div class="flex items-center justify-between gap-2 pt-1">
                      <div class="flex items-center gap-1 min-w-0">
                        <span v-for="service in album.services.slice(0, 3)" :key="service" role="img" :aria-label="formatServiceName(service)" class="min-w-4 h-4 px-0.5 rounded-full flex items-center justify-center text-[8px] font-semibold bg-surface border border-line text-ink-2">
                          <ServiceLogo v-if="hasServiceLogo(service)" :service="service" size="xs" />
                          <template v-else>{{ getServiceInitial(service) }}</template>
                        </span>
                      </div>
                      <AppBadge
                        :tone="getAlbumMetadataScoreTone(album.metadataScore)"
                        :icon="getAlbumMetadataScoreIcon(album.metadataScore)"
                        :title="`Metadata score ${album.metadataScore}`"
                        data-testid="album-metadata-score"
                        class="shrink-0"
                      ><span class="sr-only">Metadata score </span>{{ album.metadataScore }}</AppBadge>
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>
      </template>

      <!-- GROUPED VIEWS (L13, #110): una sola rama para artista/álbum/género/
           calidad. Las filas se aplanan en cabeceras y pistas con altura fija
           por tipo y se virtualizan con el kernel variable: solo se pinta la
           ventana visible. El orden de los grupos es el del servidor (sin
           comparadores en JavaScript). -->
      <template v-else-if="groupBy !== 'none'">
        <div
          ref="groupContainerRef"
          class="flex-1 min-h-0 overflow-y-auto custom-scrollbar border border-line rounded-[12px] bg-surface relative"
          style="contain: strict;"
          data-testid="library-groups"
          @scroll="handleGroupScroll"
        >
          <div :style="{ height: totalGroupHeight + 'px', position: 'relative', width: '100%' }">
            <div :style="{ transform: `translateY(${groupOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }">
              <div v-for="row in visibleGroupRows" :key="row.id" :style="{ height: row.height + 'px' }" class="box-border">
                <!-- Group header -->
                <div
                  v-if="row.rowType === 'header' && row.header"
                  @click="toggleGroupExpand(row.groupKey)"
                  class="group-header relative h-full flex items-center gap-4 px-4 border-b border-line bg-elevated cursor-pointer hover:bg-highest transition-colors"
                >
                  <StretchedButton
                    :label="`Toggle ${row.header.label} group`"
                    :expanded="expandedGroups.includes(row.groupKey)"
                  />
                  <template v-if="row.groupKind === 'artist'">
                    <div class="w-11 h-11 rounded-full bg-accent-soft border border-accent/30 flex items-center justify-center text-accent font-bold text-lg shrink-0" aria-hidden="true">
                      {{ row.header.label.charAt(0) }}
                    </div>
                  </template>
                  <template v-else-if="row.groupKind === 'album' && row.header.album">
                    <div :class="['w-11 h-11 rounded-[8px] border border-line shrink-0 overflow-hidden', !row.header.album.coverUrl && row.header.album.artGradient]">
                      <img v-if="row.header.album.coverUrl" :src="row.header.album.coverUrl" :alt="row.header.label" class="w-full h-full object-cover" loading="lazy" />
                    </div>
                  </template>
                  <template v-else-if="row.groupKind === 'genre'">
                    <div class="w-11 h-11 rounded-[12px] bg-accent-soft border border-accent/30 flex items-center justify-center text-accent shrink-0" aria-hidden="true">
                      <span class="material-symbols-outlined text-[20px]">category</span>
                    </div>
                  </template>
                  <template v-else>
                    <div :class="['w-11 h-11 rounded-[12px] border flex items-center justify-center font-semibold text-[10px] text-center leading-tight shrink-0', getQualityStyle(row.header.label)]">
                      {{ row.header.label }}
                    </div>
                  </template>

                  <div class="flex-1 min-w-0">
                    <div class="flex items-center gap-2">
                      <SectionHeading class="text-sm font-semibold text-ink truncate">{{ row.header.label }}</SectionHeading>
                      <button
                        v-if="row.groupKind === 'album' && row.header.album?.albumId"
                        type="button"
                        @click.stop="handleAlbumClick(row.header.album?.albumId)"
                        class="relative z-10 h-8 px-2 rounded-[4px] bg-accent-soft hover:bg-accent/20 text-accent text-xs font-medium flex items-center gap-1 transition-colors"
                        title="View Album Details"
                      >
                        <span>View Album</span>
                        <span class="material-symbols-outlined text-[14px]">arrow_forward</span>
                      </button>
                    </div>
                    <p class="text-xs text-ink-2 truncate">
                      <template v-if="row.groupKind === 'album' && row.header.album">
                        {{ row.header.album.artist }} · {{ row.header.album.trackCount }} track{{ row.header.album.trackCount !== 1 ? 's' : '' }}
                      </template>
                      <template v-else>{{ row.header.tracks.length }} track{{ row.header.tracks.length !== 1 ? 's' : '' }}</template>
                    </p>
                  </div>
                  <span v-if="row.groupKind === 'album' && row.header.album" :class="['px-2 py-1 rounded text-xs font-bold', getQualityBadgeStyle(row.header.album.quality)]">{{ row.header.album.quality }}</span>
                  <span :class="['material-symbols-outlined text-[20px] text-ink-3 transition-transform', expandedGroups.includes(row.groupKey) ? 'rotate-180' : '']" aria-hidden="true">expand_more</span>
                </div>

                <!-- Track row inside an expanded group -->
                <button
                  v-else-if="row.track"
                  type="button"
                  :data-track-id="row.track.id"
                  :class="['group-track w-full text-left appearance-none bg-transparent border-0 h-full flex items-center gap-3 px-4 border-b border-line/60 hover:bg-elevated cursor-pointer group focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent', highlightedTrackId === row.track.id ? 'bg-accent-soft' : '']"
                  @click="handleTrackClick(row.track)"
                  @contextmenu.prevent="openContextMenu($event, row.track)"
                >
                  <span class="w-6 text-center text-xs text-ink-3 group-hover:text-accent tabular-nums">{{ (row.trackIndex ?? 0) + 1 }}</span>
                  <TrackCover
                    v-if="row.groupKind !== 'album'"
                    :src="row.track.coverUrl"
                    :item-id="row.track.id"
                    :alt="row.track.album || row.track.title"
                    :size-class="density === 'compact' ? 'w-7 h-7' : 'w-10 h-10'"
                    rounded="rounded"
                  />
                  <span :class="density === 'compact' ? 'flex-1 min-w-0 flex items-center gap-2 overflow-hidden' : 'flex-1 min-w-0 block'">
                    <span :class="['flex items-center gap-1 min-w-0', density === 'compact' ? 'shrink-0 max-w-[55%]' : '']">
                      <span class="block text-sm font-medium text-ink truncate" :title="row.track.title">{{ row.track.title }}</span>
                      <ExplicitBadge :explicit="row.track.explicit" />
                    </span>
                    <span class="block text-xs text-ink-2 truncate" :title="`${row.track.artist} · ${row.track.album}`">{{ row.track.artist }} · {{ row.track.album }}</span>
                  </span>
                  <span
                    class="shrink-0"
                    data-testid="track-download-badge"
                    :data-download-status="row.track.downloadStatus"
                    :title="downloadStatusLabel(row.track.downloadStatus)"
                  >
                    <span v-if="row.track.downloadStatus === 'downloaded'" class="material-symbols-outlined text-[16px] text-ok" aria-hidden="true">check_circle</span>
                    <span v-else-if="row.track.downloadStatus === 'downloading'" class="material-symbols-outlined text-[16px] text-info animate-spin" aria-hidden="true">progress_activity</span>
                    <span v-else-if="row.track.downloadStatus === 'queued'" class="material-symbols-outlined text-[16px] text-warn" aria-hidden="true">schedule</span>
                    <span v-else-if="row.track.downloadStatus === 'failed'" class="material-symbols-outlined text-[16px] text-error" aria-hidden="true">error</span>
                    <span v-else class="text-xs text-ink-3">—</span>
                  </span>
                  <span class="text-xs text-ink-2 tabular-nums">{{ row.track.duration }}</span>
                </button>
              </div>
            </div>
          </div>
        </div>
      </template>

      <!-- Existing summary is service-level only; account/collection provenance needs a new backend contract. -->
      <BaseModal
        :open="!!provenanceTrack"
        :title="`Known origins · ${provenanceTrack?.title ?? ''}`"
        size="sm"
        close-label="Close known origins"
        @close="provenanceTrack = null"
      >
        <div v-if="provenanceTrack" class="space-y-3 text-sm text-ink">
          <p class="form-hint">Service-level summary only. Accounts, collections and multiple editions are not available from this library response; no single origin is implied.</p>
          <p v-if="provenanceTrack.importedFrom">Imported from: {{ provenanceTrack.importedFrom }}</p>
          <p v-if="provenanceTrack.downloadedFrom">Downloaded from: {{ provenanceTrack.downloadedFrom }}</p>
          <p v-if="provenanceTrack.services.length">Services: {{ provenanceTrack.services.join(', ') }}</p>
          <p v-else>No service origins recorded.</p>
        </div>
      </BaseModal>

      <!-- #47: playlists en las que está la pista (desde el badge) -->
      <div
        v-if="trackPlaylists"
        ref="trackPlaylistsRef"
        class="fixed z-50 w-64 max-h-72 overflow-y-auto rounded-[12px] bg-surface border border-line shadow-xl p-2"
        :style="{ left: `${trackPlaylists.x}px`, top: `${trackPlaylists.y}px` }"
        role="dialog"
        :aria-label="`Playlists with ${trackPlaylists.title}`"
        data-testid="track-playlists-popover"
        @keydown.esc="trackPlaylists = null"
      >
        <p class="px-2 pt-1 pb-2 text-[10px] font-semibold uppercase tracking-[0.12em] text-ink-2 truncate">In playlists · {{ trackPlaylists.title }}</p>
        <p v-if="trackPlaylists.loading" class="px-2 py-2 text-xs text-ink-2">Loading…</p>
        <p v-else-if="trackPlaylists.error" class="px-2 py-2 text-xs text-error select-text">{{ trackPlaylists.error }}</p>
        <p v-else-if="trackPlaylists.items.length === 0" class="px-2 py-2 text-xs text-ink-2">No live playlist found for this track.</p>
        <button
          v-for="item in trackPlaylists.items"
          :key="item.id"
          type="button"
          class="w-full flex items-center gap-2 px-2 py-2 rounded-[8px] text-left text-sm text-ink hover:bg-elevated cursor-pointer"
          data-testid="track-playlists-item"
          @click="openPlaylistFromBadge(item.id)"
        >
          <span class="material-symbols-outlined text-[16px] text-ink-3" aria-hidden="true">queue_music</span>
          <span class="truncate flex-1">{{ item.name }}</span>
          <span class="text-[10px] text-ink-3 shrink-0">{{ item.service }}</span>
        </button>
      </div>

      <BulkDownloadDialog
        v-if="bulkDownloadScope"
        v-model="bulkDownloadOpen"
        :scope="bulkDownloadScope"
        @advanced="showDownloadFavoritesModal = true"
      />
      <!-- Download Favorites Modal -->
      <DownloadFavoritesModal
        v-model="showDownloadFavoritesModal"
        @enqueued="handleFavoritesEnqueued"
      />

      <!-- L04 (#101): panel lateral de detalle de pista. Solo lectura de
           metadatos; una sola consulta al abrirse (get_library_track_detail).
           Escape, el fondo o un cambio de ruta lo cierran. La cuarentena
           muestra su evidencia y permite restaurar la pista; duplicados sigue
           deshabilitado hasta #73. La edición de metadatos vive en /metadata
           («Open in Metadata»). -->
      <BaseModal
        :open="detailTrackId !== null"
        title="Track detail"
        size="md"
        placement="right"
        hide-header
        flush-body
        data-testid="track-detail-backdrop"
        card-testid="track-detail-panel"
        @close="closeTrackDetail"
      >
        <div class="shrink-0 bg-surface border-b border-line px-4 py-3 flex items-start justify-between gap-2 text-ink">
          <div class="min-w-0">
            <h2 class="font-semibold text-sm truncate" data-testid="track-detail-title">{{ detailData?.track.display_title || detailData?.track.title || 'Track detail' }}</h2>
            <p class="text-xs text-ink-2 truncate">{{ detailData?.track.artist_name || 'Unknown Artist' }} · {{ detailData?.track.album_name || 'Unknown Album' }}</p>
          </div>
          <button type="button" class="btn btn--ghost btn--compact target-min p-1 text-ink-2 hover:text-ink" data-testid="track-detail-close" aria-label="Close track detail" @click="closeTrackDetail">
            <AppIcon :name="ICONS.nav.close" size="md" />
          </button>
        </div>

        <div class="flex-1 min-h-0 overflow-y-auto custom-scrollbar text-ink">
          <div v-if="detailLoading" class="px-4 py-8 flex items-center justify-center gap-2 text-ink-2" data-testid="track-detail-loading">
            <AppIcon :name="ICONS.status.loading" size="lg" class="animate-spin" />
            <span class="text-sm">Loading detail…</span>
          </div>

          <!-- Pista inexistente: error tipado del backend, no una fila vacía. -->
          <div v-else-if="detailError" class="px-4 py-6 space-y-1" data-testid="track-detail-error">
            <p class="text-sm font-medium text-error">{{ detailError.kind === 'track_not_found' ? 'Track not found' : 'Could not load track detail' }}</p>
            <p class="text-xs text-ink-2">{{ detailError.kind === 'track_not_found' ? `No track with id ${detailError.trackId}.` : detailError.message }}</p>
          </div>

          <template v-else-if="detailData">
            <!-- Fuentes por servicio: formato, profundidad, frecuencia, bitrate y disponibilidad -->
            <section class="px-4 py-3 border-b border-line" data-testid="track-detail-sources">
              <h3 class="text-[11px] font-bold uppercase tracking-wider text-ink-2 mb-2">Sources</h3>
              <p v-if="detailData.sources.length === 0" class="text-xs text-ink-3 italic">No service sources recorded.</p>
              <ul v-else class="space-y-2">
                <li v-for="source in detailData.sources" :key="source.serviceId" class="flex items-center justify-between gap-2 text-xs">
                  <span class="flex items-center gap-2 min-w-0">
                    <span v-if="hasServiceLogo(source.serviceName)" class="w-4 h-4 rounded-full flex items-center justify-center bg-elevated border border-line shrink-0"><ServiceLogo :service="source.serviceName" size="xs" /></span>
                    <span v-else :class="['w-4 h-4 rounded-full flex items-center justify-center text-[8px] font-bold border shrink-0', getServiceSolidBadgeClass(source.serviceName)]">{{ getServiceInitial(source.serviceName) }}</span>
                    <span class="font-medium truncate">{{ source.serviceName }}</span>
                  </span>
                  <span class="text-ink-2 text-right" :title="source.availabilityReason ?? undefined">
                    {{ [source.format, source.bitDepth && source.sampleRate ? `${source.bitDepth}/${source.sampleRate}` : null, source.bitrate ? `${source.bitrate}kbps` : null].filter(Boolean).join(' · ') || '—' }}
                    <span :class="source.available ? 'text-ok' : 'text-warn'">{{ source.available ? 'available' : source.availabilityStatus }}</span>
                  </span>
                </li>
              </ul>
            </section>

            <!-- Cuentas y pertenencias por colección -->
            <section class="px-4 py-3 border-b border-line" data-testid="track-detail-memberships">
              <h3 class="text-[11px] font-bold uppercase tracking-wider text-ink-2 mb-2">Accounts &amp; collections</h3>
              <p v-if="detailData.memberships.length === 0" class="text-xs text-ink-3 italic">No library memberships recorded.</p>
              <ul v-else class="space-y-2">
                <li v-for="(membership, idx) in detailData.memberships" :key="`${membership.accountId}-${membership.collection}-${membership.collectionId ?? 'fav'}-${idx}`" class="flex items-center justify-between gap-2 text-xs" data-testid="track-detail-membership">
                  <span class="truncate">{{ membership.displayName || `Account ${membership.accountId}` }} <span class="text-ink-2">({{ membership.serviceName }})</span></span>
                  <span class="text-ink-2 text-right shrink-0">
                    {{ membership.collection === 'playlist' ? `playlist: ${membership.collectionName ?? ''}` : 'favorite' }}
                    <!-- #108: posición y fechas de la aparición de #77. -->
                    <span v-if="membership.position !== null" class="ml-1 text-ink-2" data-testid="track-detail-membership-position">#{{ membership.position }}</span>
                    <span v-if="membership.firstSeenAt || membership.lastSeenAt" class="block text-[10px]" data-testid="track-detail-membership-dates">
                      {{ [membership.firstSeenAt ? `first ${membership.firstSeenAt}` : null, membership.lastSeenAt ? `last ${membership.lastSeenAt}` : null].filter(Boolean).join(' · ') }}
                    </span>
                  </span>
                </li>
              </ul>
            </section>

            <!-- Descarga: estado, servicio efectivo, calidad y ruta -->
            <section class="px-4 py-3 border-b border-line" data-testid="track-detail-download">
              <h3 class="text-[11px] font-bold uppercase tracking-wider text-ink-2 mb-2">Download</h3>
              <p v-if="!detailData.download" class="text-xs text-ink-3 italic">Not downloaded.</p>
              <dl v-else class="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-xs">
                <dt class="text-ink-2">Status</dt>
                <dd data-testid="track-detail-download-status">{{ detailData.download.status }}</dd>
                <template v-if="detailData.download.effectiveService">
                  <dt class="text-ink-2">Service</dt>
                  <dd>{{ detailData.download.effectiveService }}</dd>
                </template>
                <template v-if="detailDownloadQuality(detailData.download)">
                  <dt class="text-ink-2">Quality</dt>
                  <dd data-testid="track-detail-download-quality">{{ detailDownloadQuality(detailData.download) }}</dd>
                </template>
                <template v-if="detailData.download.filePath">
                  <dt class="text-ink-2">Path</dt>
                  <dd class="break-all font-mono text-[10px]" data-testid="track-detail-download-path">{{ detailData.download.filePath }}</dd>
                </template>
              </dl>
            </section>

            <!-- L09 (#457/#466): evidencia de cuarentena y restauración por
                 pista. Con una pertenencia viva y otra marcada, la pista sigue
                 visible y aquí se dice qué cuenta/playlist ya no la devuelve. -->
            <section class="px-4 py-3 border-b border-line" data-testid="track-detail-quarantine">
              <h3 class="text-[11px] font-bold uppercase tracking-wider text-ink-2 mb-2">Quarantine</h3>
              <template v-if="detailHasQuarantine">
                <p
                  v-if="detailQuarantinePartial"
                  class="text-xs text-warn mb-2"
                  data-testid="track-detail-quarantine-partial"
                >
                  Still live in {{ detailLiveMemberships.length }} account(s)/collection(s), but these no longer return it:
                </p>
                <p v-else class="text-xs text-warn mb-2" data-testid="track-detail-quarantine-summary">
                  No live membership remains; these accounts or playlists no longer return it:
                </p>
                <ul
                  v-if="detailQuarantinedMemberships.length"
                  class="space-y-2 mb-2"
                  data-testid="track-detail-quarantine-memberships"
                >
                  <li
                    v-for="(membership, idx) in detailQuarantinedMemberships"
                    :key="`${membership.accountId}-${membership.collection}-${membership.collectionId ?? 'fav'}-${idx}`"
                    class="flex items-start justify-between gap-2 text-xs"
                    data-testid="track-detail-quarantine-membership"
                  >
                    <span class="min-w-0 truncate">
                      {{ membership.displayName || `Account ${membership.accountId}` }}
                      <span class="text-ink-2">({{ membership.serviceName }})</span>
                    </span>
                    <span class="text-ink-2 text-right shrink-0">
                      {{ membershipCollectionLabel(membership) }} no longer returns this track
                    </span>
                  </li>
                </ul>
                <p v-if="detailData.quarantine" class="text-xs text-ink-2 mb-2" data-testid="track-detail-quarantine-reason">
                  {{ quarantineReasonLabel(detailData.quarantine.reason) }}
                  <template v-if="detailData.quarantine.collectionName"> · {{ detailData.quarantine.collectionName }}</template>
                  <template v-if="detailData.quarantine.lastSeenAt"> · last seen {{ detailData.quarantine.lastSeenAt }}</template>
                </p>
                <button
                  type="button"
                  class="btn btn--secondary btn--compact target-min w-full text-xs font-medium text-warn border-warn/30 hover:bg-warn/10 flex items-center justify-center gap-1"
                  data-testid="track-detail-restore-quarantine"
                  :disabled="restoringQuarantine"
                  @click="panelRestoreQuarantine"
                >
                  <span class="material-symbols-outlined text-[16px]">restore</span>
                  {{ restoringQuarantine ? 'Restoring…' : 'Restore from quarantine' }}
                </button>
              </template>
              <p v-else class="text-xs text-ink-3 italic" data-testid="track-detail-quarantine-none">
                No quarantine evidence: the provider still returns every account and collection listed here.
              </p>
            </section>
            <section class="px-4 py-3 border-b border-line" data-testid="track-detail-duplicates-disabled">
              <h3 class="text-[11px] font-bold uppercase tracking-wider text-ink-3 mb-1">Duplicates</h3>
              <p class="text-xs text-ink-3 italic">Duplicate detection is not available yet.</p>
            </section>

            <!-- Acciones que no editan la ficha -->
            <section class="px-4 py-3 space-y-2" data-testid="track-detail-actions">
              <div class="grid grid-cols-2 gap-2">
                <button type="button" class="btn btn--secondary btn--compact target-min text-xs font-medium text-accent-ink flex items-center justify-center gap-1" data-testid="track-detail-play" @click="panelTrack && handleTrackPlay(panelTrack)">
                  <AppIcon :name="ICONS.media.play" size="sm" /> Play
                </button>
                <button type="button" class="btn btn--secondary btn--compact target-min text-xs font-medium text-accent-ink flex items-center justify-center gap-1" data-testid="track-detail-download" @click="panelTrack && handlePanelDownload(panelTrack, panelHasDownload)">
                  <AppIcon :name="ICONS.nav.downloads" size="sm" /> {{ panelHasDownload ? 'Re-download' : 'Download' }}
                </button>
                <button type="button" class="btn btn--secondary btn--compact target-min text-xs font-medium text-accent-ink flex items-center justify-center gap-1" data-testid="track-detail-favorite" @click="panelFavorite">
                  <AppIcon :name="ICONS.nav.favorites" size="sm" :active="!!panelTrack?.isFavorite" :class="panelTrack?.isFavorite ? 'text-heart' : ''" /> {{ panelTrack?.isFavorite ? 'Unfavorite' : 'Favorite' }}
                </button>
                <button type="button" class="btn btn--secondary btn--compact target-min text-xs font-medium text-accent-ink flex items-center justify-center gap-1" data-testid="track-detail-open-metadata" @click="panelTrack && handleShowMetadata(panelTrack)">
                  <AppIcon :name="ICONS.nav.external" size="sm" /> Open in Metadata
                </button>
              </div>
              <div class="flex items-center gap-2">
                <select v-model="detailPlaylistChoice" aria-label="Add track to playlist" class="filter-field flex-1 min-w-0 target-min text-xs" data-testid="track-detail-playlist-select">
                  <option :value="null" disabled>Add to playlist…</option>
                  <option v-for="playlist in playlists" :key="playlist.id" :value="playlist.id">{{ playlist.name }}</option>
                </select>
                <button type="button" class="btn btn--secondary btn--compact target-min text-xs font-medium text-accent-ink" data-testid="track-detail-playlist-add" :disabled="detailPlaylistChoice === null" @click="panelAddToPlaylist">Add</button>
              </div>
              <button type="button" class="btn btn--secondary btn--compact target-min w-full text-xs font-medium text-error border-error/30 hover:bg-error/10 flex items-center justify-center gap-1" data-testid="track-detail-delete-audio" @click="panelDeleteAudio">
                <AppIcon :name="ICONS.action.delete" size="sm" /> Delete audio
              </button>
            </section>
          </template>
        </div>
      </BaseModal>

    </div>
  </div>
</template>

<script setup lang="ts">
import { playFailureToast } from '@/utils/playFailure';
// FE-PERF-01: nombre explícito — el `include` de <KeepAlive> (App.vue /
// keepAliveViews.ts) filtra por `name`, y debe coincidir exactamente.
defineOptions({ name: 'LibraryView' })
import { rangeIds } from '@/utils/rangeSelection'
import { trackRowBackground } from '@/utils/trackRowState'
import BaseModal from '@/components/ui/BaseModal.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import ServiceLogo from '@/components/ui/ServiceLogo.vue'
import { hasServiceLogo } from '@/utils/serviceLogos'
import PageHeader from '@/components/ui/PageHeader.vue'
import ScrollRegion from '@/components/ui/ScrollRegion.vue'
import SectionHeading from '@/components/ui/SectionHeading.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import ReorderControls from '@/components/ui/ReorderControls.vue'
import StretchedButton from '@/components/ui/StretchedButton.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import ExplicitBadge from '@/components/ui/ExplicitBadge.vue'
import SelectionBar from '@/components/ui/SelectionBar.vue'
import { isSelectAllShortcut } from '@/utils/selectAllShortcut'
import { toPlayerTrack as buildPlayerTrack } from '@/utils/playerTrack'
import { ICONS } from '@/design/icons'
import { DENSITY_ROW_HEIGHTS } from '@/design/system'
import { useDensity } from '@/composables/useDensity'
import {
  computeAdjacentIndex,
  moveItemInList,
  resolveReorderFocusTarget,
  useListReorder,
  type ReorderDirection,
} from '@/composables/useListReorder'
import { clampContextMenuPosition, measureAndClampContextMenu } from '@/composables/useContextMenuPosition'
import { ref, computed, onMounted, onUnmounted, onActivated, onDeactivated, watch, nextTick } from 'vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import ContextMenu from '@/components/ui/ContextMenu.vue'
import { albumMenu, trackMenu, type MenuItem } from '@/actions/contextMenu'
import { useEntityActions } from '@/composables/useEntityActions'
import { favoriteState } from '@/composables/favoriteState'
import { useFavoriteToggle } from '@/composables/useFavoriteToggle'
import { openExternal } from '@/utils/openExternal'
import { useRouter, useRoute, type LocationQueryValue } from 'vue-router'
import { libraryApi, queryLibrary, reconcileQueue, importMbDump, getMbDumpImportState, type TrackDetail, type TrackDetailError, type MbDumpImportState, type MbDumpProgress }  from '@/api/library'
import type {
  LibraryQuery,
  LibraryQueryCounts,
  LibraryQueryResult,
  LibrarySortKey,
  DownloadStatusFilter,
  QualityBucketFilter,
  LibrarySelection,
  LibraryBatchAction,
  LibraryActionPreview,
  LibraryActionProgress,
  LibraryActionSummary,
  LibraryMetadataEditField,
  LibraryMetadataEditFields,
  QuarantineMode,
} from '@/api/types'
import { queueApi } from '@/api/queue'
import { enqueueDownloads, enqueueRefusal } from '@/api/downloadEnqueue'
import QualitySplitButton from '@/components/QualitySplitButton.vue'
import type { JobQuality } from '@/utils/downloadQuality'
import { playlistsApi } from '@/api/playlists'
import { metadataApi } from '@/api/metadata'
import { settingsApi } from '@/api/settings'
import type { LibraryTrack, Playlist, LyricsType, QueueStats, WorkerStatus, EffectiveDownloadPreferences } from '@/api/types'
import { useToast, confirm as askConfirm, prompt } from '@/composables/useToast'
import { formatActionError, reportActionError } from '@/composables/useActionError'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import { useGlobalTasks } from '@/composables/useGlobalTasks'
import { usePlayer } from '@/composables/usePlayer'
import { useVirtualWindow } from '@/composables/useVirtualWindow'
import { useTrackBrowser } from '@/composables/useTrackBrowser'
import { createQueryFeeder, PLAY_FROM_HERE_FIRST_WINDOW } from '@/composables/libraryPlayFromHere'
import { pageQueryKey, usePagedQueryCache } from '@/composables/usePagedQueryCache'
import { invalidateLibraryPages, onLibraryPagesInvalidated } from '@/composables/libraryCacheInvalidation'
import { useLibraryCacheInvalidation, isTerminalDownloadEvent } from '@/composables/useLibraryCacheInvalidation'
import { useEnrichmentProgress } from '@/composables/useEnrichmentProgress'
import {
  buildLibraryUrlQuery,
  parseLibraryUrlQuery,
  libraryTabQuery,
  LIBRARY_URL_KEYS,
  QUALITY_BUCKET_LABELS,
  type LibraryUrlState,
} from '@/composables/libraryUrlState'
import LibraryTabs from '@/components/LibraryTabs.vue'
import DownloadFavoritesModal from '@/components/DownloadFavoritesModal.vue'
import BulkDownloadDialog from '@/components/BulkDownloadDialog.vue'
import TrackCover from '@/components/TrackCover.vue'
import { getArtGradient } from '@/utils/artGradient'
import { deriveActiveLyricsType } from '@/utils/lyricsType'
import { formatServiceName, getServiceInitial, getServiceSolidBadgeClass } from '@/utils/serviceMetadata';
import { getQualityStyle } from '@/utils/serviceBadges';

const router = useRouter()
const entityActions = useEntityActions()
const route = useRoute()
const toast = useToast()
const favorites = useFavoriteToggle()

// TIDAL-QUAL: the download decision (top tier to ask for, and whether Tidal may
// answer with a worse one) belongs to Settings, not to this view. `null` means
// "not loaded yet", which falls back to the historical behaviour so a failed
// read never blocks downloading.
let effectivePrefsPromise: Promise<EffectiveDownloadPreferences | null> | null = null
const effectivePrefs = ref<EffectiveDownloadPreferences | null>(null)

function loadEffectivePrefs(): Promise<EffectiveDownloadPreferences | null> {
  if (effectivePrefsPromise) return effectivePrefsPromise
  effectivePrefsPromise = settingsApi
    .getEffectiveDownloadPreferences()
    .then((prefs) => {
      effectivePrefs.value = prefs
      return prefs
    })
    .catch(() => null)
  return effectivePrefsPromise
}

/** The quality ceiling the user configured, in the queue's vocabulary. */
function effectiveMaxQualityLabel(): string {
  switch (effectivePrefs.value?.maxQuality) {
    case 'high':
      return 'high'
    case 'lossless':
      return 'lossless'
    default:
      // 'hires', 'any'/'max', or "settings unavailable": ask for the top tier
      // and let the provider serve the best the account entitles.
      return 'hires'
  }
}

/** False when the user chose to skip a track rather than accept a downgrade. */
function isDowngradeAllowed(): boolean {
  return effectivePrefs.value?.strictQuality === false
}
const eventBus = useEventBus()
const { activeTasks } = useGlobalTasks()

const hasSyncingTask = computed(() => {
  return activeTasks.value.some(t => t.type === 'sync' || t.type === 'import')
})

const showDownloadFavoritesModal = ref(false)
const bulkDownloadScope = ref<'favorites' | 'library' | null>(null)
const bulkDownloadOpen = computed({
  get: () => bulkDownloadScope.value !== null,
  set: (open: boolean) => { if (!open) bulkDownloadScope.value = null },
})

function handleFavoritesEnqueued(res: { message: string }) {
  toast.success('Favorites Enqueued', res.message)
}

// Navigation to detail views (Sprint 4)
function handleAlbumClick(albumId: number | null | undefined) {
  if (albumId) router.push({ name: 'AlbumDetail', params: { id: albumId.toString() } })
}

function handleArtistClick(artistId: number | null | undefined) {
  if (artistId) router.push({ name: 'ArtistDetail', params: { id: artistId.toString() } })
}

// FE-9: the grid tile's play affordance was decorative — the click only bubbled
// up to the album navigation. Play the album's first track instead, and stop
// the event so the tile does not also navigate.
function handleAlbumPlay(album: { tracks: Track[] }) {
  const first = album.tracks[0]
  if (first) {
    void handleTrackPlay(first)
  }
}

// State - will be updated from backend
const searchQuery = ref('')
let searchDebounceTimer: ReturnType<typeof setTimeout> | null = null
// #656: búsqueda tecleada que no llegó a aplicarse porque la vista se
// desactivó antes del debounce; se aplica al volver.
let searchPendingOnReturn = false

const sortBy = ref('dateAdded')
const sortDirection = ref<'asc' | 'desc'>('desc')

// Metadata enrichment
const isEnriching = ref(false)
const {
  progress: enrichProgress,
  start: startEnrichmentProgress,
  stop: stopEnrichmentProgress,
} = useEnrichmentProgress()

async function enrichMetadata() {
  if (isEnriching.value) return

  isEnriching.value = true
  await startEnrichmentProgress()

  try {
    const result = await metadataApi.enrichMetadataMusicBrainz()

    if (result.enriched > 0) {
      await loadLibrary({ keepSelection: true })
    }
  } catch (error) {
    reportActionError({
      title: 'Could not enrich metadata',
      error,
      context: 'Failed to enrich metadata:',
      retry: () => enrichMetadata(),
    })
  } finally {
    stopEnrichmentProgress()
    isEnriching.value = false
  }
}

// View State
const viewMode = ref<'list' | 'grid'>('list')
// El tipo 'year' murió sin uso (sin dropdown, computed ni template): fuera.
const groupBy = ref<'none' | 'artist' | 'album' | 'genre' | 'quality'>('none')

const groupOptions: Array<{ value: typeof groupBy.value; label: string }> = [
  { value: 'none', label: 'No grouping' },
  { value: 'artist', label: 'By Artist' },
  { value: 'album', label: 'By Album' },
  { value: 'genre', label: 'By Genre' },
  { value: 'quality', label: 'By Quality' },
]

// Dropdowns
const showSortDropdown = ref(false)
// Tinta: menú «Más» con las acciones secundarias de la barra.
const showMoreMenu = ref(false)
const moreMenuRef = ref<HTMLElement | null>(null)
const moreMenuPanelRef = ref<HTMLElement | null>(null)
const sortMenuRef = ref<HTMLElement | null>(null)
const sortPanelRef = ref<HTMLElement | null>(null)
const menuAnchorRef = ref<HTMLElement | null>(null)
const showFiltersMenu = ref(false)
// #47: lista de playlists de una pista, abierta desde su badge.
const trackPlaylists = ref<{
  x: number
  y: number
  title: string
  loading: boolean
  error: string | null
  items: Array<{ id: number; name: string; service: string }>
} | null>(null)
const trackPlaylistsRef = ref<HTMLElement | null>(null)

async function openTrackPlaylists(event: MouseEvent, track: { id: number; title: string }) {
  const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
  const width = 256
  const x = Math.max(8, Math.min(rect.left, window.innerWidth - width - 8))
  const y = Math.max(8, Math.min(rect.bottom + 4, window.innerHeight - 300))
  const state = { x, y, title: track.title, loading: true, error: null as string | null, items: [] as Array<{ id: number; name: string; service: string }> }
  trackPlaylists.value = state
  try {
    const detail = await libraryApi.getTrackDetail(track.id)
    const seen = new Set<number>()
    const items: Array<{ id: number; name: string; service: string }> = []
    for (const m of detail.memberships) {
      if (m.collection !== 'playlist' || m.quarantined || m.collectionId === null || seen.has(m.collectionId)) continue
      seen.add(m.collectionId)
      items.push({ id: m.collectionId, name: m.collectionName || `Playlist ${m.collectionId}`, service: m.serviceName })
    }
    if (trackPlaylists.value?.title === track.title) trackPlaylists.value = { ...state, loading: false, items }
  } catch (err) {
    const message = (err as { message?: string })?.message ?? String((err as { kind?: string })?.kind ?? err)
    if (trackPlaylists.value?.title === track.title) trackPlaylists.value = { ...state, loading: false, error: `Could not load the playlists: ${message}` }
  }
}

function openPlaylistFromBadge(id: number) {
  trackPlaylists.value = null
  void router.push({ path: '/playlists', query: { id: String(id) } })
}
const filtersMenuRef = ref<HTMLElement | null>(null)
const sortPanelLeft = ref(0)

// El menú de orden se dibuja fuera de la barra (que se desplaza en
// horizontal); se alinea con su botón al abrirse.
function toggleSortMenu() {
  if (!showSortDropdown.value) {
    const button = sortMenuRef.value?.getBoundingClientRect()
    const anchor = menuAnchorRef.value?.getBoundingClientRect()
    if (button && anchor) {
      const panelWidth = 208
      sortPanelLeft.value = Math.max(0, Math.min(button.left - anchor.left, anchor.width - panelWidth))
    }
  }
  showSortDropdown.value = !showSortDropdown.value
}

function closeMenusOnOutsideClick(event: MouseEvent) {
  const target = event.target as Node | null
  if (!target) return
  if (showMoreMenu.value
    && !moreMenuRef.value?.contains(target)
    && !moreMenuPanelRef.value?.contains(target)) {
    showMoreMenu.value = false
  }
  if (showFiltersMenu.value && !filtersMenuRef.value?.contains(target)) {
    showFiltersMenu.value = false
  }
  if (trackPlaylists.value && !trackPlaylistsRef.value?.contains(target)) {
    trackPlaylists.value = null
  }
  if (showSortDropdown.value
    && !sortMenuRef.value?.contains(target)
    && !sortPanelRef.value?.contains(target)) {
    showSortDropdown.value = false
  }
}

// Keyboard shortcuts modal
const showShortcutsModal = ref(false)

// Context menu state
const contextMenuRef = ref<HTMLElement | null>(null)
const contextMenu = ref<{
  visible: boolean
  x: number
  y: number
  openSubmenuLeft: boolean
  openSubmenuUp: boolean
  track: Track | null
}>({
  visible: false,
  x: 0,
  y: 0,
  openSubmenuLeft: false,
  openSubmenuUp: false,
  track: null
})

// Filter pills (Consolidated single source of filters)
// L01 (#98): los pills se traducen a dimensiones de LibraryQuery. Las piezas
// sin semántica en el contrato quedan expuestas DESHABILITADAS con su motivo,
// no eliminadas ni inventadas: «Multi-Source» no es dimensión del contrato
// (la cabecera con badges de servicio llega con L03) y «Duplicates» espera la
// identidad ISRC/huella de L10 (#73).
const filterPills: Array<{ id: string; label: string; disabled?: boolean; reason?: string }> = [
  { id: 'all', label: 'All' },
  // L14 (#109): los cinco estados del badge, cada uno filtrable. «Not
  // Downloaded» es la ausencia de descarga y de cola, no un cajón que mezcle
  // los otros cuatro estados.
  { id: 'downloaded', label: 'Downloaded' },
  { id: 'queued', label: 'Queued' },
  { id: 'downloading', label: 'Downloading' },
  { id: 'failed', label: 'Failed' },
  { id: 'notDownloaded', label: 'Not Downloaded' },
  { id: 'favorites', label: 'Favorites' },
  // #108: pertenencia viva a una playlist (aparición de #77, fila legacy o
  // pertenencia L00). La píldora escribe `inPlaylists=true` en el contrato.
  { id: 'inPlaylist', label: 'In Playlist' },
  // C-09/L-25 (decisión del usuario, 22 dic): «Hi-Res» solo trae 24-bit y
  // «Lossless» la calidad CD; antes «Hi-Res» traía las dos.
  { id: 'hires', label: 'Hi-Res' },
  { id: 'flac', label: 'Lossless' },
  { id: 'mp3', label: 'Lossy' },
  { id: 'multiSource', label: 'Multi-Source', disabled: true, reason: 'Not available: the server query (L01) has no multi-source dimension; service badges arrive with L03' },
  // 107b (#447): las pistas que comparten ISRC canónico o huella con otra.
  // La vista agrupada vive en /library/duplicates y lee la misma vista SQL.
  { id: 'duplicates', label: 'Duplicates' },
]

// Tinta: la línea de filtros muestra los rápidos; los estados de descarga van
// en una fila compacta debajo. «Downloaded» y «Duplicates» ya son chips con
// contador y «Multi-Source» no tiene dimensión en el contrato: no se repiten.
const PRIMARY_FILTER_IDS = ['all', 'favorites', 'hires', 'flac', 'mp3', 'inPlaylist']
const STATE_FILTER_IDS = ['queued', 'downloading', 'failed', 'notDownloaded']
const primaryFilterPills = PRIMARY_FILTER_IDS.map(id => filterPills.find(f => f.id === id)!)
const stateFilterPills = STATE_FILTER_IDS.map(id => filterPills.find(f => f.id === id)!)

const activeFilters = ref(['all'])

// L09 (#457/#466): la cuarentena tiene su propio chip y selector de modo. El
// defecto `exclude` la mantiene fuera del total y de los contadores; `only`
// pide el conjunto «ya no está» y `include` mezcla ambas con badge. La
// dimensión viaja en cada LibraryQuery construida por la vista.
const quarantineMode = ref<QuarantineMode>('exclude')
const quarantineModeOptions: Array<{ value: QuarantineMode; label: string }> = [
  { value: 'exclude', label: 'Hide quarantined' },
  { value: 'only', label: 'Only quarantined' },
  { value: 'include', label: 'Show all' },
]

// FE-10: the deep-link 'quality' filter is not a pill, so the pills row cannot
// show it as selected — and any single active filter was hidden from the bar
// too. Keep the Active Filters bar visible whenever something removable is
// applied so every filter (pills and deep-links alike) can be cleared.
const hasRemovableFilters = computed(() => activeFilters.value.some(f => f !== 'all'))

// FE-10: dashboard deep-link /library?filter=quality&quality=<bucket label>.
// The bucket label comes from get_audio_quality_distribution ('Hi-Res
// (24-bit+)', 'CD Quality', 'Lossy') and is matched against the
// quality_bucket the backend computes per track.
const qualityFilter = ref('')
// Hay algo que restringe la lista: sin resultados no es «biblioteca vacía».
const hasActiveQuery = computed(() => hasRemovableFilters.value || searchQuery.value.trim() !== '' || quarantineMode.value !== 'exclude')

const sortOptions = [
  { value: 'title', label: 'Title' },
  { value: 'artist', label: 'Artist' },
  { value: 'album', label: 'Album' },
  { value: 'dateAdded', label: 'Date Added' },
  { value: 'quality', label: 'Quality' },
  { value: 'metadataScore', label: 'Metadata Score' },
  { value: 'duration', label: 'Duration' },
]

// Tinta: columnas de la lista que ordenan en el servidor al pulsar su cabecera.
const COLUMN_SORT_KEYS: Partial<Record<string, string>> = {
  title: 'title',
  time: 'duration',
  meta: 'metadataScore',
  quality: 'quality',
}

function sortByColumn(columnId: string) {
  const key = COLUMN_SORT_KEYS[columnId]
  if (!key) return
  if (sortBy.value === key) {
    sortDirection.value = sortDirection.value === 'asc' ? 'desc' : 'asc'
  } else {
    sortBy.value = key
    sortDirection.value = key === 'title' ? 'asc' : 'desc'
  }
}

function columnSortLabel(col: { id: string; label: string }): string {
  const key = COLUMN_SORT_KEYS[col.id]
  if (key && sortBy.value === key) {
    return `${col.label}, sorted ${sortDirection.value === 'asc' ? 'ascending' : 'descending'}. Click to reverse`
  }
  return `Sort by ${col.label}`
}

const sortLabel = computed(() => {
  return sortOptions.find(o => o.value === sortBy.value)?.label || 'Date Added'
})

// ==============================================
// TABLE COLUMN DEFINITIONS & DRAG AND DROP
// ==============================================
type ColumnId = 'index' | 'title' | 'time' | 'services' | 'meta' | 'lyrics' | 'dl' | 'quality'

interface ColumnDef {
  id: ColumnId
  label: string
  widthClass: string
  align?: 'left' | 'center' | 'right'
  hideBreakpoint?: string
}

const DEFAULT_COLUMNS: ColumnDef[] = [
  { id: 'index', label: '#', widthClass: 'w-10', align: 'center', hideBreakpoint: 'library-col--index' },
  { id: 'title', label: 'Title', widthClass: 'flex-1 min-w-0', align: 'left' },
  { id: 'time', label: 'Time', widthClass: 'w-14', align: 'right', hideBreakpoint: 'library-col--time' },
  { id: 'services', label: 'Services', widthClass: 'w-28', align: 'center', hideBreakpoint: 'library-col--services' },
  { id: 'meta', label: 'Meta', widthClass: 'w-14', align: 'center', hideBreakpoint: 'library-col--meta' },
  { id: 'lyrics', label: 'Lyrics', widthClass: 'w-14', align: 'center', hideBreakpoint: 'library-col--lyrics' },
  { id: 'dl', label: 'DL', widthClass: 'w-14', align: 'center', hideBreakpoint: 'library-col--dl' },
  { id: 'quality', label: 'Quality', widthClass: 'w-20', align: 'center', hideBreakpoint: 'library-col--quality' },
]

const columns = ref<ColumnDef[]>([...DEFAULT_COLUMNS])
const columnsHeaderRef = ref<HTMLElement | null>(null)
const draggedCol = ref<number | null>(null)
const dragOverCol = ref<number | null>(null)
const {
  statusMessage: columnReorderStatus,
  announceMove: announceColumnMove,
  restoreFocus: restoreColumnFocus,
} = useListReorder()

async function moveColumn(
  fromIndex: number,
  delta: -1 | 1,
  focusMode: 'header' | 'sort' | ReorderDirection = delta < 0 ? 'prev' : 'next',
) {
  const targetIndex = computeAdjacentIndex(fromIndex, columns.value.length, delta)
  if (targetIndex === null) return
  const movedCol = columns.value[fromIndex]
  if (!movedCol) return
  columns.value = moveItemInList(columns.value, fromIndex, targetIndex)
  saveColumnsOrder()
  announceColumnMove(`${movedCol.label} column`, targetIndex, columns.value.length)
  await restoreColumnFocus(() => {
    const headerEl = columnsHeaderRef.value?.querySelector<HTMLElement>(
      `[data-col-id="${movedCol.id}"]`,
    )
    if (!headerEl) return null
    if (focusMode === 'sort') {
      return headerEl.querySelector<HTMLElement>(`[data-testid="library-sort-${movedCol.id}"]`) ?? headerEl
    }
    if (focusMode === 'header') return headerEl
    return resolveReorderFocusTarget(headerEl, focusMode)
  })
}

function onColHeaderKeydown(event: KeyboardEvent, colIdx: number) {
  if (!event.altKey || event.ctrlKey || event.metaKey) return
  if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return
  event.preventDefault()
  const delta: -1 | 1 = event.key === 'ArrowLeft' ? -1 : 1
  const target = event.target as HTMLElement | null
  let focusMode: 'header' | 'sort' | ReorderDirection = 'header'
  if (target?.closest('button[data-reorder-control]')) {
    focusMode = delta < 0 ? 'prev' : 'next'
  } else if (target?.closest('button[data-testid^="library-sort-"]')) {
    focusMode = 'sort'
  }
  void moveColumn(colIdx, delta, focusMode)
}

function onColDragStart(index: number, e: DragEvent) {
  draggedCol.value = index
  if (e.dataTransfer) {
    e.dataTransfer.effectAllowed = 'move'
    e.dataTransfer.setData('text/plain', String(index))
  }
}

function onColDragOver(index: number, e: DragEvent) {
  e.preventDefault()
  if (draggedCol.value !== null && draggedCol.value !== index) {
    dragOverCol.value = index
  }
}

function onColDrop(targetIndex: number, e: DragEvent) {
  if (e && typeof e.preventDefault === 'function') {
    e.preventDefault()
  }
  let sourceIndex = draggedCol.value
  if ((sourceIndex === null || isNaN(sourceIndex)) && e && e.dataTransfer) {
    try {
      const raw = e.dataTransfer.getData('text/plain') || e.dataTransfer.getData('text') || ''
      if (raw !== '') {
        const parsed = parseInt(raw, 10)
        if (!isNaN(parsed)) {
          sourceIndex = parsed
        }
      }
    } catch {
      // ignore
    }
  }

  if (sourceIndex === null || isNaN(sourceIndex) || sourceIndex === targetIndex || sourceIndex < 0 || sourceIndex >= columns.value.length) {
    draggedCol.value = null
    dragOverCol.value = null
    return
  }
  const movedCol = columns.value[sourceIndex]
  columns.value = moveItemInList(columns.value, sourceIndex, targetIndex)
  draggedCol.value = null
  dragOverCol.value = null
  saveColumnsOrder()
  if (movedCol) {
    announceColumnMove(`${movedCol.label} column`, targetIndex, columns.value.length)
  }
}

function onColDragEnd() {
  draggedCol.value = null
  dragOverCol.value = null
}

function getStorage(): Storage | null {
  try {
    if (typeof window !== 'undefined' && window.localStorage && typeof window.localStorage.getItem === 'function') {
      return window.localStorage
    }
  } catch {
    // ignore
  }
  return null
}

function saveColumnsOrder() {
  try {
    const storage = getStorage()
    if (!storage) return
    const ids = columns.value.map(c => c.id)
    storage.setItem('syncify_library_columns_order', JSON.stringify(ids))
  } catch (err) {
    console.warn('Failed to save column order:', err)
  }
}

function loadColumnsOrder() {
  try {
    const storage = getStorage()
    if (!storage) {
      columns.value = [...DEFAULT_COLUMNS]
      return
    }
    const raw = storage.getItem('syncify_library_columns_order')
    if (raw) {
      const ids: unknown[] = JSON.parse(raw)
      // L-06: purge removed column ids (e.g. 'special') persisted before the
      // column was retired, so stale local state cannot resurrect it.
      const sanitizedIds = (Array.isArray(ids) ? ids : [])
        .filter((id): id is ColumnId => DEFAULT_COLUMNS.some(c => c.id === id))

      const mapped = sanitizedIds
        .map(id => DEFAULT_COLUMNS.find(c => c.id === id))
        .filter((c): c is ColumnDef => !!c)
      const missing = DEFAULT_COLUMNS.filter(c => !sanitizedIds.includes(c.id))
      columns.value = [...mapped, ...missing]
      return
    }
  } catch (err) {
    console.warn('Failed to load column order:', err)
  }
  columns.value = [...DEFAULT_COLUMNS]
}

function resetColumnsOrder() {
  columns.value = [...DEFAULT_COLUMNS]
  saveColumnsOrder()
  toast.info('Columns reset to default')
}

// Track type interface
interface Track {
  id: number
  title: string
  artist: string
  album: string
  albumId?: number | null
  artistId?: number | null
  coverUrl: string | null
  artGradient: string
  services: string[]
  importedFrom: string | null
  /** #108: número de playlists vivas a las que pertenece la pista. */
  playlistCount: number
  downloadedFrom: string | null
  availableServices: string[]
  availabilitySummary: string | null
  quality: string
  qualityBucket?: string | null
  /** L14 (#109): calidad efectiva del fichero descargado (p. ej. "FLAC 24/96"). */
  downloadQuality: string | null
  downloadStatus: 'downloaded' | 'queued' | 'downloading' | 'failed' | 'stale' | 'not_downloaded'
  metadataScore: number
  bpm: number | null
  lyricsType: LyricsType
  spotifyTrackId?: string | null
  genre?: string | null
  filePath?: string | null
  displayTitle?: string | null
  sourceTitle?: string | null
  fileDisambiguator?: string | null
  duration: string
  durationMs: number | null
  explicit: boolean
  isFavorite: boolean
  isPlaying: boolean
  /** L09 (#457): alguna pertenencia de esta pista está en cuarentena. */
  quarantined: boolean
  quarantineReason: string | null
  quarantineLastSeenAt: string | null
  // Route 2 (2026-10-18): identifies the favorited release when the same track
  // appears once per release in the expanded favorites list.
  editionItemId?: string | null
}

// Las filas viven en el composable (`tracks` es alias de `browser.rows`).
const provenanceTrack = ref<Track | null>(null)

// Convert LibraryTrack to UI Track
function mapToTrack(item: LibraryTrack, index: number): Track {
  const durationSec = (item.duration_ms ?? 0) / 1000;
  const mins = Math.floor(durationSec / 60);
  const secs = Math.floor(durationSec % 60);
  
  // Parse services from comma-separated string
  const servicesList = item.services 
    ? item.services.split(',').map(s => s.trim()).filter(Boolean)
    : [];

  const availableList = item.available_services
    ? item.available_services.split(',').map(s => s.trim()).filter(Boolean)
    : [];
  
  const artDisplay = item.cover_art_url || getArtGradient(item.id);
  
  return {
    id: item.id,
    title: item.display_title || item.title,
    artist: item.artist_name || 'Unknown Artist',
    album: item.album_name || 'Unknown Album',
    albumId: item.album_id ?? null,
    artistId: item.artist_id ?? null,
    coverUrl: item.cover_art_url || null,
    artGradient: artDisplay,
    services: servicesList,
    importedFrom: item.imported_from || null,
    playlistCount: item.playlist_count ?? 0,
    downloadedFrom: item.downloaded_from || null,
    availableServices: availableList,
    availabilitySummary: item.availability_summary || null,
    quality: item.quality || '—',
    qualityBucket: item.quality_bucket ?? null,
    downloadQuality: item.download_quality ?? null,
    downloadStatus: (item.download_status ?? 'not_downloaded') as Track['downloadStatus'],
    metadataScore: item.metadata_score ?? 0,
    bpm: item.bpm,
    lyricsType: (item.lyrics_type ?? 'none') as Track['lyricsType'],
    spotifyTrackId: item.spotify_track_id ?? null,
    genre: item.genre || null,
    filePath: item.file_path || null,
    displayTitle: item.display_title || null,
    sourceTitle: item.source_title || item.title,
    fileDisambiguator: item.file_disambiguator || null,
    duration: `${mins}:${secs.toString().padStart(2, '0')}`,
    durationMs: item.duration_ms ?? null,
    explicit: item.explicit === true,
    isFavorite: !!item.is_favorite,
    isPlaying: false,
    quarantined: item.quarantined === true,
    quarantineReason: item.quarantine_reason ?? null,
    quarantineLastSeenAt: item.quarantine_last_seen_at ?? null,
    editionItemId: item.edition_item_id ?? null,
  };
}

// L01: una fila por tracks.id — la expansión por release de favoritos
// desapareció de la vista con get_favorite_tracks; el id basta de clave.
function trackRowKey(track: Track): string {
  return String(track.id)
}

// ==============================================
// Navegador de pistas (ADR-0025, decisiones 2 y 3): la vista declara la fuente
// (triple fuente según filtros + búsqueda FTS), el mapeo y el tamaño de
// página; el composable posee la paginación, los resultados de búsqueda y la
// selección por ids. Debajo, los nombres históricos quedan como alias para que
// el resto del script y el template no cambien.
// ==============================================
const PAGE_SIZE = 100;
const SEARCH_PAGE_SIZE = 100;

// L01 (#98): fuente ÚNICA. query_library resuelve en servidor filtros, orden
// y búsqueda; desde #619 los contadores llegan en una llamada aparte. El
// renderer deja de filtrar, ordenar o sustituir la lista por una búsqueda.

// L02 (#99): el token de secuencia de la consulta vive en `useTrackBrowser`
// (load/loadMore) desde L13 (#110). La caché de páginas deduplica peticiones
// simultáneas de la misma clave: dos cargas seguidas de la misma consulta
// comparten una sola consulta al servidor.

/** Caché de páginas por clave de consulta (L13, #110). Sin TTL: los eventos
 * invalidan (sync, importación, favorito, playlist, descarga, metadatos,
 * cuarentena). Una página ya leída no vuelve a pedirse. */
const libraryPages = usePagedQueryCache<LibraryQuery, LibraryQueryResult>({
  keyOf: pageQueryKey,
  fetchPage: (query) => libraryApi.queryLibrary(query),
})

const libraryCounts = ref<LibraryQueryCounts | null>(null);
// #619: los contadores ya no vienen con la primera página. Se piden en una
// llamada aparte, DESPUÉS de devolver las filas, y su estado de carga no
// bloquea la lista. El contador anterior se conserva hasta que llega el
// nuevo (sin parpadeos) y el token de secuencia descarta respuestas viejas.
const libraryCountsLoading = ref(false);
let libraryCountsSeq = 0;

async function refreshLibraryCounts(
  query: LibraryQuery,
  requestKey: string,
  generation: number,
): Promise<void> {
  const seq = ++libraryCountsSeq;
  libraryCountsLoading.value = true;
  try {
    const counts = await libraryApi.queryLibraryCounts(query);
    if (seq !== libraryCountsSeq) return;
    // Mismas guardas que antes: la clave pedida sigue siendo la del estado
    // actual y la generación no fue invalidada.
    if (
      generation !== libraryPages.generation.value ||
      requestKey !== pageQueryKey(buildLibraryQuery(0, query.limit ?? PAGE_SIZE))
    ) {
      return;
    }
    libraryCounts.value = counts;
  } catch (error) {
    console.warn('Could not refresh library header counts:', error);
  } finally {
    if (seq === libraryCountsSeq) libraryCountsLoading.value = false;
  }
}

async function fetchLibraryPage(offset: number, limit: number): Promise<LibraryQueryResult> {
  const query = buildLibraryQuery(offset, limit)
  const requestKey = pageQueryKey(query)
  const result = await libraryPages.load(query)
  // Contadores: solo de la primera página, solo si la clave pedida sigue
  // siendo la del estado actual y solo si la generación no fue invalidada.
  // Al paginar (offset > 0) no se recalculan: la cabecera conserva los de la
  // consulta. No se espera su promesa: las filas ya están pintadas.
  if (
    offset === 0 &&
    result.generation === libraryPages.generation.value &&
    requestKey === pageQueryKey(buildLibraryQuery(0, limit))
  ) {
    void refreshLibraryCounts({ ...query, offset: 0 }, requestKey, result.generation)
  }
  return result.page
}

// ==============================================
// L03 (#100): estado de la vista → LibraryQuery y → URL
// ==============================================
// UNA traducción compartida: la consulta (buildLibraryQuery) y la URL
// (syncUrlFromView) leen el mismo estado, para que no puedan divergir. Las
// dimensiones del contrato que la vista todavía no dirige (servicios,
// cuentas, colecciones además de favoritos, «en playlist», cuarentena,
// género) no tienen ni control ni contador: no se inventan.

/** Estado gestionado por la vista, en la forma del contrato LibraryQuery. */
function currentLibraryState(): LibraryUrlState {
  const filters = activeFilters.value;
  // OR dentro de la dimensión de estado de descarga.
  const downloadStatuses: DownloadStatusFilter[] = [];
  if (filters.includes('downloaded')) downloadStatuses.push('downloaded');
  if (filters.includes('queued')) downloadStatuses.push('queued');
  if (filters.includes('downloading')) downloadStatuses.push('downloading');
  if (filters.includes('failed')) downloadStatuses.push('failed');
  if (filters.includes('notDownloaded')) downloadStatuses.push('not_downloaded');
  // OR dentro de la dimensión de calidad (buckets del servidor, mismas
  // etiquetas que el deep-link FE-10 del dashboard). Orden canónico del
  // contrato para que el round-trip URL → vista → URL sea estable.
  let qualityBuckets: QualityBucketFilter[] = [];
  if (filters.includes('hires')) qualityBuckets.push('hi_res');
  if (filters.includes('flac')) qualityBuckets.push('cd_quality');
  if (filters.includes('mp3')) qualityBuckets.push('lossy');
  if (filters.includes('quality') && qualityFilter.value) {
    for (const label of qualityFilter.value.split(', ')) {
      const bucket = (Object.entries(QUALITY_BUCKET_LABELS) as Array<[QualityBucketFilter, string]>)
        .find(([, l]) => l === label)?.[0];
      if (bucket && !qualityBuckets.includes(bucket)) qualityBuckets.push(bucket);
    }
  }
  qualityBuckets = (['hi_res', 'cd_quality', 'lossy'] as QualityBucketFilter[]).filter((b) =>
    qualityBuckets.includes(b)
  );
  return {
    text: searchQuery.value.trim(),
    sort: sortBy.value as LibrarySortKey,
    direction: sortDirection.value,
    downloadStatuses,
    qualityBuckets,
    favoritesOnly: filters.includes('favorites'),
    duplicates: filters.includes('duplicates') ? 'only' : null,
    inPlaylists: filters.includes('inPlaylist') ? true : null,
  };
}

/** Contrato LibraryQuery: el estado de la vista se traduce a dimensiones. */
function buildLibraryQuery(offset: number, limit: number | null): LibraryQuery {
  const state = currentLibraryState();
  return {
    text: state.text || null,
    serviceIds: [],
    accountIds: [],
    collections: [],
    favoritesOnly: state.favoritesOnly,
    downloadStatuses: state.downloadStatuses,
    qualityBuckets: state.qualityBuckets,
    inPlaylists: state.inPlaylists,
    duplicates: state.duplicates,
    quarantine: quarantineMode.value,
    genre: [],
    sort: state.sort,
    direction: state.direction,
    offset,
    limit,
  };
}

// ---------------------------------------------
// Estado de la vista EN LA URL (deep-linking).
// La URL es la fuente al montar y al volver atrás (atrás restaura lista y
// filtro); la vista escribe en ella en cada cambio — `push` en cambios
// discretos (filtros, orden) para que atrás recorra estados, `replace` en
// el texto para no inundar el historial por tecla. `lastWrittenUrl`
// recuerda la última serialización aplicada o escrita: los cambios propios
// no se re-aplican (guard del watcher de ruta).
// ---------------------------------------------
let lastWrittenUrl: string | null = null;
let suppressSearchWatcher = false;
let suppressSortWatcher = false;

/** Query canónico para el estado actual: claves gestionadas reemplazadas,
 * legacy FE-10 (`filter=`) canonicalizado, params ajenos (p. ej. `track`)
 * conservados. */
function canonicalQuery(state: LibraryUrlState): Record<string, unknown> {
  const query: Record<string, unknown> = { ...(route?.query ?? {}) };
  for (const key of Object.values(LIBRARY_URL_KEYS)) delete query[key];
  delete query.filter;
  Object.assign(query, buildLibraryUrlQuery(state));
  return query;
}

/** Escribe el estado actual en la URL. No-op si ya coincide. */
function syncUrlFromView(push: boolean) {
  if (!router) return;
  const query = canonicalQuery(currentLibraryState());
  const serialized = JSON.stringify(query);
  if (serialized === lastWrittenUrl) return;
  lastWrittenUrl = serialized;
  const navigate = push ? router.push : router.replace;
  void navigate.call(router, { query: query as Record<string, string> }).catch(() => {
    // Navegación redundante o a la misma URL: inofensiva.
  });
}

/**
 * URL → estado de la vista. Devuelve si algo cambió (y por tanto toca
 * recargar). Asignaciones solo con diff real: si nada cambia, ningún
 * watcher se dispara y no hay recarga (un back a la misma vista no relanza
 * la consulta). Las dimensiones pendientes que llegan por deep-link se
 * reportan y NO se aplican.
 */
function applyUrlState(): boolean {
  const parsed = parseLibraryUrlQuery(route?.query as Record<string, unknown> | undefined);
  const state = parsed.state;
  lastWrittenUrl = JSON.stringify(canonicalQuery(state));

  let changed = false;
  if (searchQuery.value !== state.text) {
    suppressSearchWatcher = true;
    searchQuery.value = state.text;
    // Un debounce en vuelo del texto anterior pediría dos veces: se cancela.
    if (searchDebounceTimer) {
      clearTimeout(searchDebounceTimer);
      searchDebounceTimer = null;
    }
    changed = true;
  }
  if (sortBy.value !== state.sort || sortDirection.value !== state.direction) {
    suppressSortWatcher = true;
    sortBy.value = state.sort;
    sortDirection.value = state.direction;
    changed = true;
  }
  const previousQualityLabel = qualityFilter.value;
  const nextFilters = filtersFromState(state, parsed.legacyQualityLabel);
  if (nextFilters.join('|') !== activeFilters.value.join('|')) {
    activeFilters.value = nextFilters;
    changed = true;
  }
  // Un cambio de bucket del deep-link FE-10 cambia la representación
  // ('quality' + etiqueta) sin cambiar los ids de filtro: también recarga.
  if (qualityFilter.value !== previousQualityLabel) {
    changed = true;
  }
  if (parsed.unsupported.length) {
    console.warn('[library] deep-link params sin semántica todavía, ignorados:', parsed.unsupported.join(', '));
  }
  return changed;
}

/** Filtros (ids de píldora / 'quality') que representan el estado.
 * Con etiqueta legacy FE-10 se conserva SU representación exacta
 * ('quality' + etiqueta): colapsarla a la píldora 'flac' ampliaría el
 * filtro (flac = hi_res + cd_quality) y rompería el deep-link del
 * dashboard. Los buckets sin píldora exacta usan la misma vía. */
function filtersFromState(state: LibraryUrlState, legacyLabel: string | null): string[] {
  const filters: string[] = [];
  if (state.downloadStatuses.includes('downloaded')) filters.push('downloaded');
  if (state.downloadStatuses.includes('queued')) filters.push('queued');
  if (state.downloadStatuses.includes('downloading')) filters.push('downloading');
  if (state.downloadStatuses.includes('failed')) filters.push('failed');
  if (state.downloadStatuses.includes('not_downloaded')) filters.push('notDownloaded');
  if (state.favoritesOnly) filters.push('favorites');
  if (state.duplicates === 'only') filters.push('duplicates');
  if (state.inPlaylists === true) filters.push('inPlaylist');
  let buckets = state.qualityBuckets;
  if (legacyLabel !== null) {
    // FE-10 legacy con etiqueta: representación exacta, sin colapsar los
    // buckets a píldoras (los demás filtros de la URL se conservan).
    qualityFilter.value = legacyLabel;
    filters.push('quality');
    return filters;
  }
  if (buckets.includes('hi_res')) {
    filters.push('hires');
    buckets = buckets.filter((b) => b !== 'hi_res');
  }
  if (buckets.includes('cd_quality')) {
    filters.push('flac');
    buckets = buckets.filter((b) => b !== 'cd_quality');
  }
  if (buckets.includes('lossy')) {
    filters.push('mp3');
    buckets = buckets.filter((b) => b !== 'lossy');
  }
  if (buckets.length) {
    filters.push('quality');
    qualityFilter.value = buckets.map((b) => QUALITY_BUCKET_LABELS[b]).join(', ');
  } else {
    qualityFilter.value = '';
  }
  return filters;
}

// ==============================================
// L03 (#100): cabecera con chips de estado (spec #96, historias 9-11)
// ==============================================
// El contador de cada chip se calcula en servidor sobre el filtro actual
// SIN la condición del propio chip (`query_library_counts`, #619; la vista
// los conserva al paginar): el número del chip
// coincide con el total que se ve al aplicarlo. El chip Álbumes (L07, #104)
// cuenta álbumes distintos con pistas vivas y navega a su lista. Artistas y
// duplicados aplican o navegan; cuarentena (L09, #457/#466) aplica `only` y
// comparte su dimensión con el selector de modo de al lado.
type HeaderChipId = 'albums' | 'artists' | 'downloaded' | 'quarantine' | 'duplicates';

interface HeaderChip {
  id: HeaderChipId;
  label: string;
  icon: string;
  disabled: boolean;
  reason: string;
  /** `null` = sin contador (pendiente o primera página aún en vuelo). */
  count: number | null;
  active: boolean;
}

const headerChips = computed<HeaderChip[]>(() => [
  {
    id: 'albums',
    label: 'Albums',
    icon: 'album',
    // L07 (#104): la pestaña de álbumes ya existe. El chip cuenta álbumes
    // distintos con al menos una pista viva en el filtro (contador del
    // servidor) y navega a la lista; no aplica una dimensión de pista.
    disabled: false,
    reason: 'Browse albums with at least one live track in the current filter',
    count: libraryCounts.value?.albums ?? null,
    active: false,
  },
  {
    id: 'artists',
    label: 'Artists',
    icon: 'artist',
    // L08 (#105): la pestaña de artistas ya existe. El chip cuenta artistas
    // distintos con al menos una pista viva en el filtro (contador del
    // servidor) y navega a la lista; no aplica una dimensión de pista. El
    // tooltip no promete «el filtro actual»: al navegar solo heredan texto y
    // orden (#336), no estado de descarga, calidad ni favoritos.
    disabled: false,
    reason: 'Browse artists with at least one live track; only the search text and order carry over to the artists list',
    count: libraryCounts.value?.artists ?? null,
    active: false,
  },
  {
    id: 'downloaded',
    label: 'Downloaded',
    icon: 'download_done',
    disabled: false,
    reason: 'Filter downloaded tracks',
    count: libraryCounts.value?.downloaded ?? null,
    active: activeFilters.value.includes('downloaded'),
  },
  {
    id: 'quarantine',
    label: 'Quarantine',
    icon: 'rule',
    // L09 (#457/#466): el contador es el conjunto `only` con el filtro
    // actual; el chip aplica ese modo y el selector de al lado permite
    // mezclar (`include`) o volver al defecto (`exclude`).
    disabled: false,
    reason:
      quarantineMode.value === 'exclude'
        ? 'Show the tracks the provider no longer returns (quarantine is hidden by default)'
        : 'Quarantine filter is on; use the mode selector to hide it again',
    count: libraryCounts.value?.quarantine ?? null,
    active: quarantineMode.value !== 'exclude',
  },
  {
    id: 'duplicates',
    label: 'Duplicates',
    icon: 'content_copy',
    disabled: false,
    reason: 'Filter tracks that share an ISRC or fingerprint, or are the same recording; merge them in the Duplicates tab',
    count: libraryCounts.value?.duplicates ?? null,
    active: activeFilters.value.includes('duplicates'),
  },
]);

// Tinta: Álbumes y Artistas navegan (resumen de la cabecera); el resto son
// filtros y viven en la línea de filtros.
const summaryChips = computed(() => headerChips.value.filter(c => c.id === 'albums' || c.id === 'artists'))
const toolbarChips = computed(() => headerChips.value.filter(c => c.id !== 'albums' && c.id !== 'artists'))
// Filtros activos dentro del popover «Filters», para que se vean con él cerrado.
const secondaryFilterCount = computed(() =>
  toolbarChips.value.filter(c => !c.disabled && c.active).length
  + STATE_FILTER_IDS.filter(id => activeFilters.value.includes(id)).length
  + (quarantineMode.value !== 'exclude' ? 1 : 0)
  + (groupBy.value !== 'none' ? 1 : 0))

function toggleHeaderChip(chip: HeaderChip) {
  if (chip.disabled) return;
  if (chip.id === 'albums' || chip.id === 'artists') {
    // L07/L08: las pestañas comparten texto y orden con la vista de pistas;
    // el resto de dimensiones de pista no aplican a esas listas.
    router.push({
      path: chip.id === 'albums' ? '/library/albums' : '/library/artists',
      query: libraryTabQuery(chip.id, route.query),
    });
    return;
  }
  if (chip.id === 'downloaded' || chip.id === 'duplicates') {
    toggleFilter(chip.id);
  }
  if (chip.id === 'quarantine') {
    // El clic del chip aplica/retira `only`; el selector de al lado cubre
    // `include`. Ambos escriben la MISMA dimensión de la consulta.
    quarantineMode.value = quarantineMode.value === 'exclude' ? 'only' : 'exclude';
  }
}

const browser = useTrackBrowser<LibraryTrack, Track>({
  source: { kind: 'paged', load: fetchLibraryPage },
  mapRow: mapToTrack,
  pageSize: PAGE_SIZE,
});

const selection = browser.selection;
const tracks = browser.rows;
const totalTracks = browser.total;
const currentOffset = browser.currentOffset;
const hasMore = browser.hasMore;
const isLoadingMore = browser.isLoadingMore;

// L05 (#102): la selección tiene dos modos. En «todo el filtro» el contador
// sale del total del servidor (no de la página cargada) menos las exclusiones;
// en ids explícitos sale de los ids marcados. Nunca se mezclan.
const selectAllMatching = ref(false);
const excludedIds = ref<number[]>([]);
const excludedIdSet = computed(() => new Set(excludedIds.value));
const selectedCount = computed(() =>
  selectAllMatching.value
    ? Math.max(0, totalTracks.value - excludedIdSet.value.size)
    : selection.selectedCount.value
);
const allMatchingSelected = computed(
  () => selectAllMatching.value && excludedIds.value.length === 0
);

function isTrackSelected(id: number): boolean {
  return selectAllMatching.value ? !excludedIdSet.value.has(id) : selection.isSelected(id);
}

function toggleTrackSelection(id: number): void {
  if (!selectAllMatching.value) {
    selection.toggle(id);
    return;
  }
  const index = excludedIds.value.indexOf(id);
  if (index === -1) {
    excludedIds.value.push(id);
  } else {
    excludedIds.value.splice(index, 1);
  }
}


/** Failure of the last load; distinguishes "empty library" from "could not read". */
const isLoading = browser.isLoading;
const loadError = browser.loadError;

// L13 (#110): la vista sigue activa o cacheada por <KeepAlive>. La caché se
// invalida siempre que una mutación de la app cambia la consulta; si la vista
// está oculta, la recarga espera a onActivated (una sola consulta al volver).
let viewActive = true
let cacheDirty = false
useLibraryCacheInvalidation()
const offLibraryInvalidated = onLibraryPagesInvalidated(() => {
  libraryPages.invalidate()
  cacheDirty = true
  if (viewActive) {
    debouncedReloadLibrary()
  }
})

// Load tracks from backend
//
// `keepSelection` (#825) distingue un REFRESCO (llegó una notificación, acabó
// una descarga o una sincronización: la consulta es la misma) de una consulta
// nueva (filtro, orden, búsqueda, acción en lote). El refresco conserva la
// selección por ids; la consulta nueva parte de cero.
async function loadLibrary(options: { keepSelection?: boolean } = {}) {
  const keepSelection = options.keepSelection === true;
  const previousRowCount = tracks.value.length;
  // Solo en un refresco: la primera carga corre antes de declarar el scroll.
  const previousScrollTop = keepSelection ? libraryScrollTop.value : 0;
  await browser.load();
  // L-21: un refresco (favorito, descarga terminada, sync) no devuelve la
  // lista a 100 filas ni salta arriba: se vuelven a cargar las páginas que ya
  // estaban y se restaura la posición.
  if (keepSelection && browser.loadError.value === null) {
    let pages = 0
    while (tracks.value.length < previousRowCount && hasMore.value && pages < TRACK_DEEP_LINK_MAX_PAGES) {
      const before = tracks.value.length
      await loadMore()
      pages++
      if (tracks.value.length === before) break
    }
    await nextTick()
    if (listContainerRef.value && previousScrollTop > 0) {
      listContainerRef.value.scrollTop = previousScrollTop
      libraryScrollTop.value = listContainerRef.value.scrollTop
    }
  }
  // Los flags de selección morían con las filas al recargar: por ids, la
  // recarga parte de selección vacía (solo con carga exitosa; el contador
  // derivado no puede quedar huérfano como antes quedaba el incremental).
  if (browser.loadError.value === null) {
    if (keepSelection) await restoreSelectionAfterRefresh(previousRowCount);
    else clearSelection();
    cacheDirty = false
    // Q-14 (#266): la recarga vuelve a la primera página. Si el contenedor
    // estaba pegado al fondo del contenido nuevo, su scrollTop no cambia, el
    // navegador no emite scroll y `maybeLoadMore` no pide la página siguiente:
    // la lista se queda en 100 filas sin forma de avanzar. Se vuelve arriba,
    // que es el estado que deja entrar de nuevo en la vista.
    await nextTick()
    if (
      hasMore.value &&
      libraryScrollTop.value > 0 &&
      listContainerRef.value &&
      libraryScrollTop.value + listContainerRef.value.clientHeight >= totalVirtualHeight.value
    ) {
      // L-21: en un refresco se conserva la posición; pegado al fondo, se pide
      // la página siguiente en vez de volver arriba (Q-14 sigue cubierto: la
      // lista no queda encerrada).
      if (keepSelection) await loadMore()
      else resetVirtualScroll()
    }
  }
}

/**
 * #825: tras un refresco la lista vuelve a la primera página, pero lo
 * seleccionado puede estar más abajo. Se cargan páginas hasta cubrir lo que
 * había antes (o hasta encontrar todos los ids); lo que sigue sin aparecer ya
 * no está en la biblioteca y sale de la selección. El ancla de Shift se
 * conserva si su pista sigue ahí.
 */
async function restoreSelectionAfterRefresh(previousRowCount: number) {
  if (!selectAllMatching.value) {
    const selectedMissing = () => {
      const present = new Set(tracks.value.map(row => row.id));
      return selection.selectedIds.value.some(id => !present.has(id));
    };
    while (hasMore.value && tracks.value.length < previousRowCount && selectedMissing()) {
      const before = tracks.value.length;
      await browser.loadMore();
      if (tracks.value.length === before) break;
    }
    selection.preserve(tracks.value.map(row => row.id));
  }
  if (selectionAnchorId !== null && !tracks.value.some(row => row.id === selectionAnchorId)) {
    selectionAnchorId = null;
  }
}

// Load more tracks (infinite scroll)
const loadMore = browser.loadMore;

// #602/#603: al desactivarse la vista, KeepAlive mueve su subárbol fuera del
// documento y el navegador devuelve el contenedor a scrollTop 0. El kernel
// conserva la posición (libraryScrollTop), así que al reactivar hay que
// devolvérsela al nodo reinsertado: si no, la ventana virtual pinta filas
// muy por debajo del viewport y la lista parece vacía hasta que llega un
// evento de scroll.
function restoreVirtualScroll() {
  // #609-C: cada modo tiene su propio contenedor y su propio kernel con su
  // scrollTop propio; el original solo reescribía el de la lista y grid y
  // grupos quedaban en scrollTop 0 al reactivar o recuperar foco/visibilidad.
  // Se reescribe cada offset no cero en su contenedor, saltando los refs
  // ausentes (solo el modo activo tiene contenedor montado).
  const containers = [
    [listContainerRef, libraryScrollTop],
    [gridContainerRef, gridScrollTop],
    [groupContainerRef, groupScrollTop],
  ] as const
  for (const [container, saved] of containers) {
    const el = container.value
    const top = saved.value
    if (!el || top <= 0 || el.scrollTop === top) continue
    el.scrollTop = top
  }
}

// Al recuperar el foco o la visibilidad, el webview puede haber devuelto el
// contenedor a 0 sin emitir scroll; el rango virtual seguiría apuntando al
// índice anterior y el viewport quedaría sin filas. Se vuelve a alinear.
function restoreVirtualScrollOnVisible() {
  if (document.visibilityState !== 'hidden') {
    restoreVirtualScroll()
  }
}

// ==============================================
// VIRTUAL SCROLLING LOGIC FOR LIBRARY (23,000+ ROWS)
// La mecánica de ventana vive en el kernel compartido useVirtualWindow
// (ADR-0025); aquí queda la config congelada de esta vista (filas de 56 px,
// overscan 10, throttle de 120 ms, footer de fin de lista de 48 px).
// ==============================================
const { density } = useDensity()
const rowHeight = computed(() => DENSITY_ROW_HEIGHTS.track[density.value])
const groupTrackHeight = computed(() => DENSITY_ROW_HEIGHTS.trackGroup[density.value])
const OVERSCAN = 10   // extra rows above and below visible area
const SCROLL_THROTTLE_MS = 120
// Reserva vertical del indicador "Showing all N tracks" al acabar la lista.
const END_OF_LIST_FOOTER_PX = 48

// ==============================================
// DOWNLOAD QUEUE STATS & CONCURRENCY (L-12)
// Réplica del panel de la cola de DownloadsView; la ventana virtual de esa
// vista ya no se duplica: vive en el kernel useVirtualWindow (ADR-0025).
// ==============================================
const queueStats = ref<QueueStats>({ total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 })
const queueActiveCount = computed(() => queueStats.value?.active ?? queueStats.value?.downloading ?? 0)
const workerStatus = ref<WorkerStatus>({ running: true, paused: false, active_downloads: 0, max_concurrent: 3 })
const showQueueDetails = ref(false)

const currentConcurrency = computed(() => {
  return workerStatus.value?.max_concurrent ?? 3
})

async function setConcurrency(threads: number) {
  try {
    // El backend expone `set_max_concurrent_downloads(max: usize)`; el wrapper
    // de la API es la unica via (el nombre anterior, `set_max_concurrency`, no
    // existia en Rust y el fallo se tragaba en el catch).
    await settingsApi.setMaxConcurrentDownloads(threads)
    workerStatus.value.max_concurrent = threads
    toast.success('Concurrency Updated', `Max concurrent downloads set to ${threads}`)
  } catch (err) {
    reportActionError({
      title: 'Could not update download concurrency',
      error: err,
      context: 'Failed to set worker live concurrency:',
      logLevel: 'warn',
      retry: () => setConcurrency(threads),
    })
  }
}

async function fetchQueueStats() {
  try {
    const [stats, worker] = await Promise.all([
      queueApi.getQueueStats().catch(() => null),
      queueApi.getWorkerStatus().catch(() => null),
    ])
    if (stats) queueStats.value = stats
    if (worker) workerStatus.value = worker
  } catch {
    // Non-blocking in Library
  }
}

// Infinite scroll fires a burst of scroll events per flick (B-4). El kernel
// mide la distancia al fondo DENTRO del corte de throttle (PR-01/PR-02);
// aquí solo se decide si toca pedir la página siguiente.
function maybeLoadMore(scrollBottom: number) {
  if (scrollBottom < 300 && hasMore.value && !isLoadingMore.value) {
    loadMore();
  }
}

// Initialize data
loadColumnsOrder();
// L03 (#100): la URL es la fuente del estado inicial — se aplica ANTES de la
// primera carga para que el deep-link llegue a la primera consulta y no se
// pida dos veces. Los watchers aún no están registrados (van más abajo),
// así que los flags de supresión que applyUrlState deja puestos no los
// consume nadie y se limpian aquí.
applyUrlState();
suppressSearchWatcher = false;
suppressSortWatcher = false;
loadLibrary();

// L02 (#99): la búsqueda alimenta `query_library.text` (FTS con relevancia
// en servidor) y se combina con los filtros EN SERVIDOR. Espera 250 ms desde
// la ÚLTIMA tecla (una sola consulta por pausa, ninguna por pulsación) y el
// token de secuencia de fetchLibraryPage descarta la respuesta vieja.
// L03 (#100): el texto también vive en la URL — la carga del debounce es la
// que lo escribe (replace, sin entradas de historial por tecla). Si el texto
// llegó de la URL (applyUrlState), el flag suprime el debounce: la carga la
// hizo quien aplicó el estado.
const SEARCH_DEBOUNCE_MS = 250
watch(searchQuery, () => {
  if (suppressSearchWatcher) {
    suppressSearchWatcher = false
    return
  }
  if (searchDebounceTimer) {
    clearTimeout(searchDebounceTimer)
  }
  searchDebounceTimer = setTimeout(() => {
    searchDebounceTimer = null
    loadLibrary()
    syncUrlFromView(false)
  }, SEARCH_DEBOUNCE_MS)
})

// Playlists
const playlists = ref<Playlist[]>([]);

async function loadPlaylists() {
  try {
    playlists.value = (await libraryApi.getPlaylists()) || [];
  } catch (error) {
    console.error('Failed to load playlists:', error);
    playlists.value = [];
  }
}

loadPlaylists();

/**
 * #49: «New Playlist…» del menú contextual. Antes creaba una playlist con la
 * cuenta 1 fija, sin esperar y sin añadir la pista. Ahora crea una playlist
 * local con el mismo comando que la vista Playlists y le añade la pista.
 */
async function createPlaylistWithTrack(track: Track) {
  closeContextMenu()
  // C-07/L-24: pide el nombre antes de crear; cancelar no crea nada.
  const raw = await prompt('Name the new playlist', { title: 'New Playlist', defaultValue: 'New Playlist', confirmLabel: 'Create' })
  const name = raw?.trim()
  if (!name) return
  try {
    const playlist = await playlistsApi.createPlaylist({ name })
    await loadPlaylists()
    await addTrackToPlaylist(playlist.id, track.id)
    toast.success('Playlist created', `"${track.title}" is in "${name}".`)
  } catch (error) {
    toast.error('Could not create the playlist', String(error))
  }
}

async function addTrackToPlaylist(playlistId: number, trackId: number) {
  try {
    const track = tracks.value.find(t => t.id === trackId);
    // #108: añadir desde la biblioteca pasa por el runner de acciones (L05),
    // que es idempotente y no duplica la pista en la playlist. No hay un
    // camino de escritura paralelo desde la vista.
    const summary = await libraryApi.runLibraryAction(
      { mode: 'ids', ids: [trackId] },
      { action: 'add_to_playlist', playlistId }
    );
    closeContextMenu();
    await reconcilePlaylistCounts();
    if (summary.succeeded > 0) {
      toast.success('Added to playlist', `"${track?.title ?? 'Track'}" added`);
    } else if (summary.skipped > 0) {
      toast.info('Already in playlist', `"${track?.title ?? 'Track'}" is already in that playlist`);
    } else {
      toast.error('Failed to add to playlist', summary.errors[0]?.message ?? 'No track was added');
    }
  } catch (error) {
    console.error('Failed to add to playlist:', error);
    toast.error('Failed to add to playlist', String(error));
  }
}

// Track selection & downloads. La selección vive en el composable por ids
// (ADR-0025, decisión 3): el contador se deriva de los ids, no se lleva a mano.
// #747: Shift+clic marca desde la última pista marcada; el clic (y Ctrl/Cmd+clic)
// alterna una sola.
let selectionAnchorId: number | null = null;

function handleTrackClick(track: Track, event?: MouseEvent) {
  selectByClick(track.id, event);
}

function selectByClick(id: number, event?: MouseEvent) {
  if (event?.shiftKey) {
    const ids = rangeIds(tracks.value.map(row => row.id), selectionAnchorId, id);
    ids.filter(rowId => !isTrackSelected(rowId)).forEach(toggleTrackSelection);
  } else {
    toggleTrackSelection(id);
  }
  selectionAnchorId = id;
}

// El navegador ya ha volteado la casilla: se repone según la selección.
function handleCheckboxClick(id: number, event: MouseEvent) {
  selectByClick(id, event);
  (event.target as HTMLInputElement).checked = isTrackSelected(id);
}

const { play, playFrom, playNext, enqueue, toggle: togglePlayback, current: playerCurrent } = usePlayer();
/** C-08: la fila de la pista que suena se marca (antes `isPlaying` era siempre false). */
const isCurrentTrack = (trackId: number): boolean => playerCurrent?.value?.id === trackId;

async function handleTrackPlay(track: Track) {
  try {
    await play(toPlayerTrack(track));
  } catch (error: any) {
    console.error('Failed to play track:', error);
    surfacePlayFailure(track, error);
  }
}

function toPlayerTrack(track: Track) {
  return buildPlayerTrack(track);
}

/**
 * #798: «Reproducir desde aquí» encola la biblioteca con el filtro y el orden
 * actuales a partir de la pista. La primera ventana sale de las filas ya
 * cargadas y el resto se pide por páginas a la consulta del momento del clic
 * (no se carga la biblioteca entera). Una pista que falla se salta.
 */
async function handlePlayFromHere(track: Track) {
  closeContextMenu();
  const index = tracks.value.findIndex(t => t.id === track.id);
  if (index < 0) {
    void handleTrackPlay(track);
    return;
  }
  const first = tracks.value
    .slice(index, index + PLAY_FROM_HERE_FIRST_WINDOW)
    .map(toPlayerTrack);
  // La consulta se congela ahora: cambiar filtro u orden después no altera la cola.
  const query = buildLibraryQuery(0, null);
  const loadMore = createQueryFeeder({
    fetchPage: (offset, limit) => libraryApi.queryLibrary({ ...query, offset, limit }),
    startOffset: index + first.length,
    toPlayerTrack: item => toPlayerTrack(mapToTrack(item, 0)),
  });
  try {
    await playFrom(first, { loadMore });
  } catch (error: any) {
    console.error('Failed to play from here:', error);
    surfacePlayFailure(track, error);
  }
}

// FE-9: context-menu playback actions wired to the real player.
function handlePlayNow(track: Track) {
  closeContextMenu();
  void handleTrackPlay(track);
}

async function handlePlayNext(track: Track) {
  closeContextMenu();
  try {
    const outcome = await playNext({
      id: track.id,
      title: track.title,
      artist: track.artist,
      album: track.album ?? null,
      coverUrl: track.coverUrl ?? null,
    });
    if (outcome === 'started') {
      toast.success(`Now playing "${track.title}"`);
    } else {
      toast.success('Playing Next', `"${track.title}" will play next`);
    }
  } catch (error: any) {
    console.error('Failed to play next:', error);
    surfacePlayFailure(track, error);
  }
}

// Phase 1: "Add to Play Queue" appends the track to the END of the play queue
// (playNext inserts at the front); with the player stopped it starts playback.
async function handleAddToPlayQueue(track: Track) {
  closeContextMenu();
  try {
    const outcome = await enqueue({
      id: track.id,
      title: track.title,
      artist: track.artist,
      album: track.album ?? null,
      coverUrl: track.coverUrl ?? null,
    });
    if (outcome === 'started') {
      toast.success(`Now playing "${track.title}"`);
    } else {
      toast.success('Added to Play Queue', `"${track.title}" will play at the end of the queue`);
    }
  } catch (error: any) {
    console.error('Failed to add to play queue:', error);
    surfacePlayFailure(track, error);
  }
}

/**
 * A playback-start failure only touches player.error: with no track in progress
 * the bar does not render and the message would never reach the user (these
 * catches used to be silent). With current the bar already shows the error;
 * without it, a toast.
 */
function surfacePlayFailure(track: Track, error: unknown) {
  // L-01 / C-44: siempre la causa real y el siguiente paso, con el texto común.
  const { title, detail } = playFailureToast(track.title, error, !!track.filePath || track.downloadStatus === 'downloaded');
  toast.error(title, detail);
}

// La tecla Q encola la descarga igual que D. El menú contextual tenía además
// «Add to Downloads», que hacía exactamente lo mismo que «Download»; en las
// pruebas de v0.6.6 se quitó el duplicado y queda solo «Download ›».
async function handleAddToQueue(track: Track) {
  closeContextMenu();
  await handleDownload(track);
}

/** L14 (#109): re-descargar una pista ya descargada. Reutiliza la única
 * ruta de re-descarga existente (destino `redownload`: limpia las filas
 * de cola de esa pista y la vuelve a encolar por `perform_add_to_queue`). No
 * es una segunda cola. El Download y el fichero anteriores se conservan
 * hasta que la entrega nueva se promueve (#563). */
async function handleReDownload(track: Track) {
  closeContextMenu()
  try {
    await loadEffectivePrefs()
    const { jobId } = await enqueueDownloads({
      target: 'redownload',
      trackIds: [track.id],
      priority: 50,
      qualityPreference: effectiveMaxQualityLabel(),
    })
    if (!jobId) {
      toast.error('Could not re-download', `No source could be re-queued for "${track.title}".`)
      return
    }
    track.downloadStatus = 'queued'
    track.downloadQuality = null
    toast.success(`Re-download queued for "${track.title}"`)
  } catch (error: any) {
    console.error('Failed to re-download:', error)
    toast.error(`Failed to re-download: ${String(error?.message || error || '')}`)
  }
}

/** Acción del panel: «Download» encola una pista sin fichero y «Re-download»
 * usa la ruta de re-descarga para una pista ya descargada. */
async function handlePanelDownload(track: Track, alreadyDownloaded: boolean) {
  if (alreadyDownloaded || track.downloadStatus === 'downloaded') {
    await handleReDownload(track)
    return
  }
  await handleDownload(track)
}

async function handleDownload(track: Track) {
  await loadEffectivePrefs()
  await queueTrack(track, {
    qualityPreference: effectiveMaxQualityLabel(),
    // TIDAL-QUAL: "best possible quality" means asking for the top tier and
    // NOT letting Tidal silently hand back AAC in its place. The UI used to
    // pin allowFallback:true, which inverted the download setting: even with
    // "skip on downgrade" configured, every Tidal download came back m4a.
    allowFallback: isDowngradeAllowed(),
  })
}

/** Una pista a la cola; lo que no entra dice por qué (#739). */
async function queueTrack(
  track: Track,
  options: { serviceName?: string; qualityPreference: string; allowFallback: boolean },
) {
  const from = options.serviceName ? ` from ${options.serviceName}` : ' for download'
  try {
    const result = await enqueueDownloads({ target: 'tracks', trackIds: [track.id], ...options })
    const refusal = enqueueRefusal(result)
    if (refusal) {
      toast.error(`"${track.title}" was not queued`, refusal)
      return
    }
    track.downloadStatus = 'queued';
    toast.success(`Enqueued "${track.title}"${from}`)
  } catch (error: any) {
    console.error('Failed to queue download:', error);
    toast.error(`Failed to enqueue: ${String(error?.message || error || '')}`);
  }
}

// L05 (#102): TODA acción por lotes pasa por preview + run_library_action.
// La selección se envía como ids explícitos o como «todo el filtro» con
// exclusiones; el servidor resuelve, bloquea en 500 y agrega el resumen.
const isBulkRunning = ref(false)
const bulkDialog = ref<{ action: LibraryBatchAction; preview: LibraryActionPreview } | null>(null)
const bulkPlaylistId = ref<number | null>(null)
const bulkProgress = ref<LibraryActionProgress | null>(null)

function currentSelection(): LibrarySelection {
  if (selectAllMatching.value) {
    return {
      mode: 'filter',
      // offset/limit no intervienen: el servidor selecciona todo el filtro.
      query: buildLibraryQuery(0, null),
      excludedIds: [...excludedIds.value],
    }
  }
  return { mode: 'ids', ids: [...selection.selectedIds.value] }
}

function bulkDownloadAction(quality?: JobQuality): LibraryBatchAction {
  return {
    action: 'queue_download',
    priority: 50,
    qualityPreference: quality ?? effectiveMaxQualityLabel(),
    allowFallback: isDowngradeAllowed(),
  }
}

function omissionSummary(omissions: Array<{ count: number; message: string }>): string {
  return omissions
    .filter((omission) => omission.count > 0)
    .map((omission) => `${omission.count} ${omission.message.toLowerCase()}`)
    .join(', ')
}

async function openBulkAction(action: LibraryBatchAction) {
  if (isBulkRunning.value) return
  const selection = currentSelection()
  try {
    const preview = await libraryApi.previewLibraryAction(selection, action)
    if (preview.total === 0) {
      toast.info('Nothing selected', 'The current selection has no tracks.')
      return
    }
    if (preview.eligible === 0) {
      const reasons = omissionSummary(preview.omissions)
      toast.info(
        'No eligible tracks',
        `0 of ${preview.total} selected tracks can run.${reasons ? ` ${reasons}.` : ''}`
      )
      return
    }
    bulkDialog.value = { action, preview }
  } catch (error) {
    console.error('Failed to preview library action:', error)
    toast.error('Could not preview the action', String(error))
  }
}

async function openBulkDownload(quality?: JobQuality) {
  await loadEffectivePrefs()
  await openBulkAction(bulkDownloadAction(quality))
}

async function openBulkFavorite(favorite: boolean) {
  await openBulkAction({ action: 'set_favorite', favorite })
}

async function openBulkAddToPlaylist() {
  if (bulkPlaylistId.value === null) return
  await openBulkAction({ action: 'add_to_playlist', playlistId: bulkPlaylistId.value })
}

async function confirmBulkAction() {
  const dialog = bulkDialog.value
  if (!dialog || isBulkRunning.value) return
  const selection = currentSelection()
  if (selection.mode === 'ids' && selection.ids.length === 0) {
    bulkDialog.value = null
    return
  }

  isBulkRunning.value = true
  try {
    const summary: LibraryActionSummary = await libraryApi.runLibraryAction(
      selection,
      dialog.action,
      dialog.preview.total,
      dialog.preview.eligible
    )
    const details = [
      `${summary.succeeded} succeeded`,
      `${summary.failed} failed`,
      `${summary.skipped} omitted`,
    ].join(' · ')
    const reasons = omissionSummary(summary.omissions)
    const recalculated = summary.recalculated
      ? ' The library changed while previewing; the summary was recalculated.'
      : ''
    const sync = summary.favoriteSync
    const services = sync
      ? ` Services: ${sync.pushed} pushed, ${sync.failed} failed, ${sync.localOnly} local only.${sync.errors.length ? ` ${sync.errors.join(' · ')}.` : ''}`
      : ''
    const message = `${details}.${reasons ? ` ${reasons}.` : ''}${recalculated}${services}`
    if (summary.failed > 0) {
      toast.error('Batch action finished with failures', message)
    } else if (sync && sync.failed > 0) {
      toast.warning('Batch action finished, not on every service', message)
    } else {
      toast.success('Batch action finished', message)
    }
    bulkDialog.value = null
    clearSelection()
    await loadLibrary()
  } catch (error) {
    console.error('Failed to run library action:', error)
    toast.error('Batch action failed', String(error))
  } finally {
    isBulkRunning.value = false
    bulkProgress.value = null
  }
}

// L06 (#465): edición de metadatos por lotes desde la selección. La vista
// solo compone los campos elegidos; el wrapper de `@/api/library` habla con
// la acción `edit_metadata` de #456 y el servidor decide elegibilidad,
// bloqueos y contradicciones. No hay `invoke` aquí.
type MetadataEditInputKind = 'text' | 'number' | 'boolean'

interface MetadataEditFieldOption {
  key: LibraryMetadataEditField
  label: string
  input: MetadataEditInputKind
  placeholder: string
  min?: number
  max?: number
}

const METADATA_EDIT_FIELD_OPTIONS: MetadataEditFieldOption[] = [
  { key: 'title', label: 'Title', input: 'text', placeholder: 'New title' },
  { key: 'artist', label: 'Artist', input: 'text', placeholder: 'New artist' },
  { key: 'album', label: 'Album', input: 'text', placeholder: 'New album' },
  { key: 'year', label: 'Year', input: 'number', placeholder: '1999', min: 1000, max: 9999 },
  { key: 'genre', label: 'Genre', input: 'text', placeholder: 'New genre' },
  { key: 'label', label: 'Label', input: 'text', placeholder: 'New label' },
  { key: 'trackNumber', label: 'Track number', input: 'number', placeholder: '1', min: 0 },
  { key: 'discNumber', label: 'Disc number', input: 'number', placeholder: '1', min: 0 },
  { key: 'explicit', label: 'Explicit', input: 'boolean', placeholder: '' },
]

function emptyMetadataEditEnabled(): Record<LibraryMetadataEditField, boolean> {
  return Object.fromEntries(
    METADATA_EDIT_FIELD_OPTIONS.map((option) => [option.key, false])
  ) as Record<LibraryMetadataEditField, boolean>
}

function emptyMetadataEditValues(): Record<LibraryMetadataEditField, string> {
  return Object.fromEntries(
    METADATA_EDIT_FIELD_OPTIONS.map((option) => [
      option.key,
      option.input === 'boolean' ? 'true' : '',
    ])
  ) as Record<LibraryMetadataEditField, string>
}

const metadataEditOpen = ref(false)
const metadataEditBusy = ref(false)
const metadataEditError = ref('')
const metadataEditEnabled = ref(emptyMetadataEditEnabled())
const metadataEditValues = ref(emptyMetadataEditValues())
const metadataEditFields = ref<LibraryMetadataEditFields | null>(null)
const metadataEditPreview = ref<LibraryActionPreview | null>(null)
const metadataEditSummary = ref<LibraryActionSummary | null>(null)
const metadataEditSelectedCount = computed(
  () => METADATA_EDIT_FIELD_OPTIONS.filter((option) => metadataEditEnabled.value[option.key]).length
)

function metadataEditErrorMessage(error: unknown): string {
  return formatActionError(error)
}

function toggleMetadataEditField(key: LibraryMetadataEditField, enabled: boolean): void {
  metadataEditEnabled.value[key] = enabled
  metadataEditError.value = ''
}

/** Solo los campos marcados y con valor viajan al servidor. */
function collectMetadataEditFields(): LibraryMetadataEditFields {
  const fields: LibraryMetadataEditFields = {}
  for (const option of METADATA_EDIT_FIELD_OPTIONS) {
    if (!metadataEditEnabled.value[option.key]) continue
    const raw = metadataEditValues.value[option.key].trim()
    if (!raw) throw new Error(`Enter a value for ${option.label}.`)
    if (option.input === 'boolean') {
      fields[option.key] = raw === 'true'
      continue
    }
    if (option.input === 'number') {
      const value = Number(raw)
      if (!Number.isInteger(value)) throw new Error(`${option.label} must be a whole number.`)
      if (option.min !== undefined && value < option.min) {
        throw new Error(`${option.label} must be at least ${option.min}.`)
      }
      if (option.max !== undefined && value > option.max) {
        throw new Error(`${option.label} must be at most ${option.max}.`)
      }
      fields[option.key] = value
      continue
    }
    fields[option.key] = raw
  }
  if (Object.keys(fields).length === 0) throw new Error('Choose at least one field to edit.')
  return fields
}

function openBulkMetadataEdit(): void {
  if (isBulkRunning.value) return
  metadataEditEnabled.value = emptyMetadataEditEnabled()
  metadataEditValues.value = emptyMetadataEditValues()
  metadataEditFields.value = null
  metadataEditPreview.value = null
  metadataEditSummary.value = null
  metadataEditError.value = ''
  metadataEditOpen.value = true
}

async function previewBulkMetadataEdit(): Promise<void> {
  if (metadataEditBusy.value) return
  metadataEditError.value = ''
  let fields: LibraryMetadataEditFields
  try {
    fields = collectMetadataEditFields()
  } catch (error) {
    metadataEditError.value = metadataEditErrorMessage(error)
    return
  }
  const selection = currentSelection()
  if (selection.mode === 'ids' && selection.ids.length === 0) {
    metadataEditError.value = 'The current selection has no tracks.'
    return
  }

  metadataEditBusy.value = true
  try {
    const preview = await libraryApi.previewLibraryMetadataEdit(selection, fields)
    if (preview.total === 0) {
      metadataEditError.value = 'The current selection has no tracks.'
      return
    }
    metadataEditFields.value = fields
    metadataEditPreview.value = preview
  } catch (error) {
    console.error('Failed to preview metadata edit:', error)
    toast.error('Could not preview the metadata edit', String(error))
  } finally {
    metadataEditBusy.value = false
  }
}

function backToMetadataEditForm(): void {
  if (metadataEditBusy.value) return
  metadataEditPreview.value = null
  metadataEditFields.value = null
  metadataEditError.value = ''
}

async function runBulkMetadataEdit(): Promise<void> {
  const preview = metadataEditPreview.value
  const fields = metadataEditFields.value
  if (!preview || !fields || metadataEditBusy.value) return
  const selection = currentSelection()
  if (selection.mode === 'ids' && selection.ids.length === 0) {
    closeMetadataEdit()
    return
  }

  metadataEditBusy.value = true
  isBulkRunning.value = true
  metadataEditError.value = ''
  try {
    const summary = await libraryApi.runLibraryMetadataEdit(
      selection,
      fields,
      preview.total,
      preview.eligible
    )
    metadataEditSummary.value = summary
    // Como en L05, la selección se limpia al terminar; el diálogo conserva
    // el resumen del servidor para leerlo antes de cerrar.
    clearSelection()
    await loadLibrary()
  } catch (error) {
    console.error('Failed to run metadata edit:', error)
    toast.error('Batch metadata edit failed', String(error))
  } finally {
    metadataEditBusy.value = false
    isBulkRunning.value = false
  }
}

function closeMetadataEdit(): void {
  if (metadataEditBusy.value) return
  metadataEditOpen.value = false
  metadataEditPreview.value = null
  metadataEditSummary.value = null
  metadataEditFields.value = null
  metadataEditError.value = ''
}

function clearSelection() {
  selectionAnchorId = null;
  selectAllMatching.value = false
  excludedIds.value = []
  selection.clear()
}

// Context menu with measured viewport bounds protection
function openContextMenu(event: MouseEvent, track: Track) {
  // ContextMenu coloca el menú dentro de la ventana y decide hacia dónde se
  // abren los submenús; aquí solo se guarda el punto del clic.
  contextMenu.value = {
    visible: true,
    x: event.clientX,
    y: event.clientY,
    openSubmenuLeft: false,
    openSubmenuUp: false,
    track,
  }
}

const gridMenu = ref<{ x: number; y: number; album: { id: number; albumId?: number | null; artistId?: number | null; title: string; artist: string; coverUrl: string | null } } | null>(null)
function openGridAlbumMenu(event: MouseEvent, album: { id: number; albumId?: number | null; artistId?: number | null; title: string; artist: string; coverUrl: string | null }) {
  gridMenu.value = { x: event.clientX, y: event.clientY, album }
}
const gridMenuItems = computed<MenuItem[]>(() => {
  const album = gridMenu.value?.album
  if (!album) return []
  const targetAlbumId = album.albumId || null
  if (targetAlbumId) {
    return albumMenu(entityActions.albumHandlers({ id: targetAlbumId, artistId: album.artistId }))
  }
  return trackMenu(
    { id: album.id, title: album.title, artist: album.artist, coverUrl: album.coverUrl },
    entityActions.trackHandlers({ id: album.id, title: album.title, artist: album.artist, coverUrl: album.coverUrl }),
  )
})

function closeContextMenu() {
  contextMenu.value.visible = false;
  contextMenu.value.track = null;
}

/**
 * X-15: con varias pistas elegidas y el clic derecho sobre una de ellas, el
 * menú actúa sobre toda la selección (las mismas acciones por lotes de la
 * barra de selección, con su vista previa). Sobre una fila no elegida, solo
 * sobre esa fila.
 */
function selectionMenu(count: number): MenuItem[] {
  const label = `${count.toLocaleString()} tracks`
  const run = (fn: () => unknown) => () => { closeContextMenu(); return fn() }
  const items: MenuItem[] = [
    { id: 'selection-download', label: `Download ${label}`, icon: 'download', run: run(() => openBulkDownload()) },
  ]
  const lists = playlists.value ?? []
  if (lists.length > 0) {
    items.push({
      id: 'selection-add-to-playlist',
      label: `Add ${label} to playlist`,
      icon: 'playlist_add',
      children: lists.map(p => ({
        id: `selection-playlist-${p.id}`,
        label: p.name,
        run: run(() => { bulkPlaylistId.value = p.id; return openBulkAddToPlaylist() }),
      })),
    })
  }
  items.push(
    { id: 'selection-favorite', label: `Add ${label} to favorites`, icon: 'favorite', run: run(() => openBulkFavorite(true)) },
    { id: 'selection-unfavorite', label: `Remove ${label} from favorites`, icon: 'heart_minus', run: run(() => openBulkFavorite(false)) },
    { id: 'selection-edit-metadata', label: `Edit metadata of ${label}…`, icon: 'edit', run: run(() => openBulkMetadataEdit()) },
  )
  if (!selectAllMatching.value) {
    items.push({ id: 'selection-remove', label: `Remove ${label} from library`, icon: 'delete', danger: true, separatorBefore: true, run: run(() => handleBulkRemove()) })
  }
  return items
}

const libraryTrackMenu = computed<MenuItem[]>(() => {
  const track = contextMenu.value.track
  if (!track) return []
  if (selectedCount.value > 1 && (selectAllMatching.value || isTrackSelected(track.id))) {
    return selectionMenu(selectedCount.value)
  }
  const base = entityActions.trackHandlers(track)
  return trackMenu(track, {
    showShortcuts: true,
    playNow: () => handlePlayNow(track),
    // #798: solo con la lista plana: agrupada, el orden de la pantalla no es el de la consulta.
    playFromHere: groupBy.value === 'none' ? () => handlePlayFromHere(track) : undefined,
    playNext: () => handlePlayNext(track),
    addToPlayQueue: () => handleAddToPlayQueue(track),
    startRadio: base.startRadio,
    // #740: clic = lo mismo que la tecla D; el submenú sale al pasar el ratón.
    download: () => handleDownloadBestQuality(track),
    downloadFrom: (service, quality) => handleDownloadFromService(track, service, quality),
    playlists: (playlists.value ?? []).map(p => ({ id: p.id, name: p.name })),
    addToPlaylist: (playlistId) => addTrackToPlaylist(playlistId, track.id),
    newPlaylist: () => createPlaylistWithTrack(track),
    toggleFavorite: () => handleToggleFavorite(track),
    goToAlbum: base.goToAlbum,
    goToArtist: base.goToArtist,
    viewOnSpotify: () => handleViewOnSpotify(track),
    viewOnQobuz: () => handleViewOnQobuz(track),
    trackDetail: () => openTrackDetail(track.id),
    showMetadata: () => handleShowMetadata(track),
    showInFolder: () => handleShowInFolder(track),
    reDownload: () => handleReDownload(track),
    deleteAudio: () => deleteAudioFromContextMenu(track),
    removeFromLibrary: () => handleRemoveFromLibrary(track),
  })
})

// Action Handlers
async function handleDownloadBestQuality(track: Track) {
  closeContextMenu()
  await handleDownload(track)
}

async function handleDownloadFromService(track: Track, service: string, tidalQuality?: 'HI_RES_LOSSLESS' | 'LOSSLESS' | 'HIGH') {
  closeContextMenu()
  await queueTrack(track, {
    serviceName: service.toLowerCase(),
    // L-36: niveles canónicos (hires/lossless), no etiquetas como «24-96».
    qualityPreference: service.toLowerCase() === 'qobuz' ? 'hires' : service.toLowerCase() === 'tidal' ? (tidalQuality ?? 'HI_RES_LOSSLESS') : 'lossless',
    allowFallback: false,
  })
}

async function handleToggleFavorite(track: Track) {
  const previousState = !!track.isFavorite
  track.isFavorite = !previousState
  closeContextMenu()
  const result = await favorites.apply('track', track.id, !previousState, `"${track.title}"`)
  track.isFavorite = result ? result.isFavorite : previousState
}

function isNonEmptySpotifyId(value: string | null | undefined): value is string {
  return typeof value === 'string' && value.trim().length > 0;
}

function handleViewOnSpotify(track: Track) {
  const spotifyId = track.spotifyTrackId;
  if (isNonEmptySpotifyId(spotifyId)) {
    void openExternal(`https://open.spotify.com/track/${encodeURIComponent(spotifyId.trim())}`).catch(e => toast.error('Could not open Spotify', String(e)));
  } else {
    const query = `${track.title || ''} ${track.artist || ''}`.trim();
    void openExternal(`https://open.spotify.com/search/${encodeURIComponent(query)}`).catch(e => toast.error('Could not open Spotify', String(e)));
  }
  closeContextMenu();
}

function handleViewOnQobuz(track: Track) {
  const query = `${track.title || ''} ${track.artist || ''}`.trim();
  void openExternal(`https://www.qobuz.com/search?q=${encodeURIComponent(query)}`).catch(e => toast.error('Could not open Qobuz', String(e)));
  closeContextMenu();
}

function handleShowMetadata(track: Track) {
  router.push({
    path: '/metadata',
    query: { trackId: String(track.id) }
  });
  closeContextMenu();
}

async function handleShowInFolder(track: Track) {
  try {
    await libraryApi.showInFolder(track.id);
    closeContextMenu();
  } catch (error) {
    toast.error('Cannot show in folder', String(error));
  }
}

/**
 * Deleting a track cascades to `playlist_tracks`, but not to
 * `playlists.track_count`: without this, the Playlists sidebar would keep
 * advertising songs that no longer exist. It is a maintenance pass, so a
 * failure here must not take down the deletion that already completed.
 */
async function reconcilePlaylistCounts() {
  try {
    await playlistsApi.sanitizePlaylists()
  } catch (error) {
    console.warn('Could not refresh playlist track counts:', error)
  }
}

async function handleRemoveFromLibrary(track: Track) {
  closeContextMenu();
  const confirmed = await askConfirm(`Remove "${track.title}" from your library? This cannot be undone.`, {
    title: 'Remove from library',
    variant: 'danger',
    confirmLabel: 'Remove',
  });
  if (!confirmed) return;

  try {
    await libraryApi.removeTrack(track.id);
    const index = tracks.value.findIndex(t => t.id === track.id);
    if (index > -1) {
      tracks.value.splice(index, 1);
    }
    await reconcilePlaylistCounts();
    toast.success('Track removed', `"${track.title}" removed from library`);
  } catch (error) {
    toast.error('Failed to remove track', String(error));
  }
}

async function handleBulkRemove() {
  if (selectAllMatching.value) {
    // Acción destructiva: no se ofrece en «seleccionar todo».
    toast.info(
      'Per-track action',
      'Removing tracks is not offered for all matching tracks. Select the tracks explicitly.'
    );
    return;
  }
  const selectedTracks = tracks.value.filter(t => selection.isSelected(t.id));
  if (selectedTracks.length === 0) return;

  const ok = await askConfirm(`Remove ${selectedTracks.length} track(s) from your library? This cannot be undone.`, {
    title: 'Remove from library',
    variant: 'danger',
    confirmLabel: 'Remove',
  });
  if (!ok) return;

  try {
    const ids = selectedTracks.map(t => t.id);
    const removed = await libraryApi.bulkRemoveTracks(ids);
    tracks.value = tracks.value.filter(t => !selection.isSelected(t.id));
    clearSelection();
    await reconcilePlaylistCounts();
    if (removed === 0) toast.warning('No tracks removed', 'The selected tracks were already gone or could not be removed.');
    else toast.success('Tracks removed', `${removed} tracks removed from library`);
  } catch (error) {
    toast.error('Failed to remove tracks', String(error));
  }
}

let reloadDebounceTimer: ReturnType<typeof setTimeout> | null = null;
function debouncedReloadLibrary() {
  if (reloadDebounceTimer) {
    clearTimeout(reloadDebounceTimer);
  }
  reloadDebounceTimer = setTimeout(() => {
    // Refresco por notificación (descarga, sync...): la selección sobrevive (#825).
    loadLibrary({ keepSelection: true });
  }, 350);
}

// Helpers
/** L14 (#109): etiqueta accesible de los cinco estados de descarga. */
function downloadStatusLabel(status: Track['downloadStatus']): string {
  switch (status) {
    case 'downloaded': return 'Downloaded'
    case 'queued': return 'Queued for download'
    case 'downloading': return 'Downloading'
    case 'failed': return 'Download failed'
    case 'stale': return 'File stale or missing'
    default: return 'Not downloaded'
  }
}

/** L09 (#457): motivos estables de `sync_quarantine` → texto del panel. */
function quarantineReasonLabel(reason: string | null | undefined): string {
  switch (reason) {
    case 'favorite_removed': return 'No longer in favorites'
    case 'playlist_track_removed': return 'No longer in the playlist'
    case 'playlist_removed': return 'Playlist no longer returned'
    case 'album_removed': return 'Album no longer returned'
    case 'artist_removed': return 'Artist no longer returned'
    case 'purchase_removed': return 'Purchase no longer returned'
    case 'library_removed': return 'Library no longer returned'
    default: return reason ? `No longer returned (${reason})` : 'No longer returned'
  }
}

/** Colección de una pertenencia con su nombre local, para el panel. */
function membershipCollectionLabel(membership: { collection: string; collectionName: string | null }): string {
  const name = membership.collectionName ? ` "${membership.collectionName}"` : ''
  switch (membership.collection) {
    case 'playlist': return `playlist${name}`
    case 'album': return `album${name}`
    case 'artist': return `artist${name}`
    case 'purchase': return 'purchases'
    case 'library': return 'library'
    default: return 'favorites'
  }
}

/** Calidad efectiva del fichero; si el backend aún no la proyecta (filas
 * antiguas o fixtures), cae al formato que ya mostraba la columna. */
function effectiveQuality(track: Track): string {
  return track.downloadQuality || track.quality || '—'
}

function getEffectiveDownloadTooltip(service: string | null | undefined): string {
  if (!service) return 'Downloaded'
  // C-24: el formateador común (antes un mapa propio sin «apple_music»).
  return `Downloaded from ${formatServiceName(service)}`
}

function getMetadataScoreStyle(score: number): string {
  if (score >= 80) return 'text-ok border-ok/40';
  if (score >= 60) return 'text-warn border-warn/40';
  return 'text-error border-error/40';
}

function getAlbumMetadataScoreTone(score: number): 'ok' | 'warn' | 'error' {
  if (score >= 90) return 'ok';
  if (score >= 70) return 'warn';
  return 'error';
}

function getAlbumMetadataScoreIcon(score: number) {
  if (score >= 90) return ICONS.status.success;
  if (score >= 70) return ICONS.status.warning;
  return ICONS.status.error;
}

function getLyricsTypeIcon(type: string | null): { icon: string; class: string; title: string } {
  const kind = deriveActiveLyricsType({ lyricsType: type });
  switch (kind) {
    case 'synced':
      return { icon: 'lyrics', class: 'text-accent-ink', title: 'Word-synced lyrics' };
    case 'timed':
      return { icon: 'timer', class: 'text-info', title: 'Line-synced lyrics' };
    case 'plain':
      return { icon: 'notes', class: 'text-ink-2', title: 'Plain lyrics' };
    case 'instrumental':
      return { icon: 'music_note', class: 'text-ink-2', title: 'Instrumental' };
    default:
      return { icon: 'help', class: 'text-ink-3', title: 'Unknown lyrics (no active version)' };
  }
}

function toggleSelectAll() {
  // L05 (#102): la casilla de cabecera selecciona TODO el filtro, no la página
  // cargada (el total lo da el servidor). Si ya está todo seleccionado, vacía.
  if (selectAllMatching.value || (selectedCount.value > 0 && tracks.value.every(t => isTrackSelected(t.id)))) {
    clearSelection()
    return
  }
  selectAllMatching.value = true
  excludedIds.value = []
}

/** Cambia de «todo el filtro» a los ids de las filas ya cargadas. */
function selectLoadedPageOnly() {
  selectAllMatching.value = false
  excludedIds.value = []
  selection.selectAll(tracks.value)
}

// L01 (#98): filtros, búsqueda y orden viven EN SERVIDOR (query_library:
// orden con desempates NOCASE estables y nulos al final). L13 (#110): el
// renderer no filtra, no ordena y no conserva un alias «filtered»: las filas
// que pinta son exactamente las páginas que devuelve el servidor.
//
// La dirección y la clave de orden son parte de la consulta: al cambiarlas
// se pide la página de nuevo (la dirección afecta SOLO a la clave primaria
// y los desempates los fija el servidor). L03 (#100): también viven en la
// URL; si llegaron de ella (applyUrlState) la carga ya se hizo.
watch([sortBy, sortDirection], () => {
  if (suppressSortWatcher) {
    suppressSortWatcher = false
    return
  }
  syncUrlFromView(true)
  scheduleLibraryReload()
})

// Ventana virtual de la lista: kernel compartido (useVirtualWindow,
// ADR-0025). Filas de 56 px, overscan 10, throttle de 120 ms y footer de fin
// de lista de 48 px.
const {
  containerRef: listContainerRef,
  scrollTop: libraryScrollTop,
  viewportHeight: libraryViewportHeight,
  totalHeight: totalVirtualHeight,
  startIndex: virtualStartIndex,
  endIndex: virtualEndIndex,
  offsetY: virtualOffsetY,
  visibleItems: visibleTracks,
  handleScroll,
  reset: resetVirtualScroll,
} = useVirtualWindow(tracks, {
  rowHeight,
  overscan: OVERSCAN,
  footerHeight: () => (!hasMore.value && tracks.value.length > 0 ? END_OF_LIST_FOOTER_PX : 0),
  scrollThrottleMs: SCROLL_THROTTLE_MS,
  onScrollMeasured: maybeLoadMore,
})

watch([() => tracks.value.length, searchQuery, () => activeFilters.value], () => {
  if (listContainerRef.value && libraryScrollTop.value > totalVirtualHeight.value) {
    resetVirtualScroll()
  }
})

// Album interface for grid view
interface Album {
  /** Identidad estable del grupo (albumId real o título+artista). */
  key: string
  id: number
  albumId?: number | null
  title: string
  artist: string
  coverUrl: string | null
  artGradient: string
  services: string[]
  quality: string
  downloadStatus: 'downloaded' | 'queued' | 'not_downloaded'
  metadataScore: number
  trackCount: number
  isSelected: boolean
  tracks: Track[]
}

// L13 (#110): agrupar NO es filtrar ni ordenar. Los grupos se forman en el
// orden en que el servidor devuelve las filas (Map conserva la primera
// aparición) y las pistas dentro de cada grupo mantienen ese mismo orden. No
// hay `localeCompare` ni comparador de «fecha añadida» en el renderer.
const expandedGroups = ref<string[]>([])

type GroupKind = 'artist' | 'album' | 'genre' | 'quality'

interface GroupSection {
  key: string
  kind: GroupKind
  label: string
  tracks: Track[]
  album?: Album
}

const groupedByAlbum = computed<Album[]>(() => {
  const albumMap = new Map<string, Track[]>()

  for (const track of tracks.value) {
    const key = track.albumId ? `id_${track.albumId}` : `${track.album}||${track.artist}`
    const existing = albumMap.get(key)
    if (existing) {
      existing.push(track)
    } else {
      albumMap.set(key, [track])
    }
  }

  const albums: Album[] = []
  let idCounter = 1

  albumMap.forEach((albumTracks, groupKey) => {
    const firstTrack = albumTracks[0]
    const albumRealId = firstTrack.albumId ?? idCounter++
    const uniqueServices = new Set<string>()
    albumTracks.forEach(t => t.services.forEach(s => uniqueServices.add(s)))

    albums.push({
      key: groupKey,
      id: albumRealId,
      albumId: firstTrack.albumId ?? null,
      title: firstTrack.album,
      artist: firstTrack.artist,
      coverUrl: firstTrack.coverUrl,
      artGradient: firstTrack.artGradient,
      services: Array.from(uniqueServices),
      quality: firstTrack.quality,
      downloadStatus: albumTracks.every(t => t.downloadStatus === 'downloaded') ? 'downloaded' :
                      albumTracks.some(t => t.downloadStatus === 'queued') ? 'queued' : 'not_downloaded',
      metadataScore: Math.round(albumTracks.reduce((sum, t) => sum + (t.metadataScore ?? 0), 0) / albumTracks.length),
      trackCount: albumTracks.length,
      isSelected: false,
      tracks: albumTracks
    })
  })

  return albums
})

const groupedByArtist = computed<GroupSection[]>(() => {
  const artistMap = new Map<string, Track[]>()
  for (const track of tracks.value) {
    const existing = artistMap.get(track.artist)
    if (existing) {
      existing.push(track)
    } else {
      artistMap.set(track.artist, [track])
    }
  }
  return Array.from(artistMap, ([artist, groupTracks]) => ({
    key: `artist:${artist}`,
    kind: 'artist' as const,
    label: artist,
    tracks: groupTracks,
  }))
})

const albumSections = computed<GroupSection[]>(() => groupedByAlbum.value.map(album => ({
  key: `album:${album.key}`,
  kind: 'album' as const,
  label: album.title,
  tracks: album.tracks,
  album,
})))

const groupedByGenre = computed<GroupSection[]>(() => {
  const genreMap = new Map<string, Track[]>()
  for (const track of tracks.value) {
    const genre = track.genre ? track.genre.trim() : 'Unknown Genre'
    const existing = genreMap.get(genre)
    if (existing) {
      existing.push(track)
    } else {
      genreMap.set(genre, [track])
    }
  }
  return Array.from(genreMap, ([genre, groupTracks]) => ({
    key: `genre:${genre}`,
    kind: 'genre' as const,
    label: genre,
    tracks: groupTracks,
  }))
})

const groupedByQuality = computed<GroupSection[]>(() => {
  const qualityMap = new Map<string, Track[]>()
  for (const track of tracks.value) {
    const quality = (!track.quality || track.quality === '—') ? 'Unknown' : track.quality
    const existing = qualityMap.get(quality)
    if (existing) {
      existing.push(track)
    } else {
      qualityMap.set(quality, [track])
    }
  }
  return Array.from(qualityMap, ([quality, groupTracks]) => ({
    key: `quality:${quality}`,
    kind: 'quality' as const,
    label: quality,
    tracks: groupTracks,
  }))
})

const groupSections = computed<GroupSection[]>(() => {
  switch (groupBy.value) {
    case 'artist': return groupedByArtist.value
    case 'album': return albumSections.value
    case 'genre': return groupedByGenre.value
    case 'quality': return groupedByQuality.value
    default: return []
  }
})

// Filas heterogéneas de la vista agrupada: una cabecera por grupo y, si está
// expandido, una fila por pista. Alturas fijas por tipo: el kernel variable
// usa los prefijos acumulados para saber qué ventana pintar.
const GROUP_HEADER_HEIGHT = 64
const GROUP_OVERSCAN = 8

interface GroupDisplayRow {
  id: string
  rowType: 'header' | 'track'
  groupKind: GroupKind
  groupKey: string
  height: number
  header?: GroupSection
  track?: Track
  trackIndex?: number
}

const groupDisplayRows = computed<GroupDisplayRow[]>(() => {
  const rows: GroupDisplayRow[] = []
  for (const section of groupSections.value) {
    rows.push({
      id: `header:${section.key}`,
      rowType: 'header',
      groupKind: section.kind,
      groupKey: section.key,
      height: GROUP_HEADER_HEIGHT,
      header: section,
    })
    if (expandedGroups.value.includes(section.key)) {
      section.tracks.forEach((track, trackIndex) => {
        rows.push({
          id: `track:${section.key}:${track.id}`,
          rowType: 'track',
          groupKind: section.kind,
          groupKey: section.key,
          height: groupTrackHeight.value,
          track,
          trackIndex,
        })
      })
    }
  }
  return rows
})

const {
  containerRef: groupContainerRef,
  scrollTop: groupScrollTop,
  totalHeight: totalGroupHeight,
  offsetY: groupOffsetY,
  visibleItems: visibleGroupRows,
  handleScroll: handleGroupScroll,
  reset: resetGroupScroll,
} = useVirtualWindow(groupDisplayRows, {
  rowHeight: groupTrackHeight,
  rowHeightFor: (index) => groupDisplayRows.value[index]?.height ?? groupTrackHeight.value,
  overscan: GROUP_OVERSCAN,
  scrollThrottleMs: SCROLL_THROTTLE_MS,
  onScrollMeasured: maybeLoadMore,
})

// Grid virtualizado: las columnas responden a los breakpoints del diseño
// (mismos que el grid de Tailwind) y el alto de fila se deriva del ancho de
// baldosa, para que la ventana visible no dependa de un `aspect-square`
// calculado por el navegador.
const GRID_GAP_PX = 20
const GRID_INFO_PX = 92
const GRID_HORIZONTAL_PADDING_PX = 72
const GRID_OVERSCAN = 3

const gridColumns = ref(2)
const gridAvailableWidth = ref(1024)

function updateGridMetrics() {
  const width = typeof window !== 'undefined' && window.innerWidth ? window.innerWidth : 1024
  gridAvailableWidth.value = width
  gridColumns.value = width >= 1536 ? 6 : width >= 1024 ? 5 : width >= 768 ? 4 : width >= 640 ? 3 : 2
}
updateGridMetrics()

const gridTileSize = computed(() => Math.max(
  120,
  Math.floor((gridAvailableWidth.value - GRID_HORIZONTAL_PADDING_PX - GRID_GAP_PX * (gridColumns.value - 1)) / gridColumns.value)
))
const gridRowHeight = computed(() => gridTileSize.value + GRID_INFO_PX + GRID_GAP_PX)

const gridRows = computed<Album[][]>(() => {
  const rows: Album[][] = []
  const albums = groupedByAlbum.value
  for (let index = 0; index < albums.length; index += gridColumns.value) {
    rows.push(albums.slice(index, index + gridColumns.value))
  }
  return rows
})

const {
  containerRef: gridContainerRef,
  scrollTop: gridScrollTop,
  totalHeight: totalGridHeight,
  offsetY: gridOffsetY,
  visibleItems: visibleGridRows,
  handleScroll: handleGridScroll,
} = useVirtualWindow(gridRows, {
  rowHeight: gridRowHeight,
  overscan: GRID_OVERSCAN,
  footerHeight: () => (!hasMore.value && gridRows.value.length > 0 ? END_OF_LIST_FOOTER_PX : 0),
  scrollThrottleMs: SCROLL_THROTTLE_MS,
  onScrollMeasured: maybeLoadMore,
})

function toggleGroupExpand(groupName: string) {
  const idx = expandedGroups.value.indexOf(groupName)
  if (idx >= 0) {
    expandedGroups.value.splice(idx, 1)
  } else {
    expandedGroups.value.push(groupName)
  }
}

function getQualityBadgeStyle(quality: string): string {
  if (quality.includes('24/')) {
    return 'bg-warn text-on-accent'
  } else if (quality.includes('16/') || quality === 'FLAC') {
    return 'bg-elevated text-ink border border-line'
  } else {
    return 'bg-surface text-ink-2 border border-line'
  }
}

// Methods
/**
 * Recarga coalescida de la vista (L13, #110): una ráfaga síncrona de cambios
 * de filtro/orden produce UNA consulta cuando el estado ya está asentado, no
 * una por clic. La caché se encarga de que volver a un filtro ya visitado no
 * consulte de nuevo.
 */
let reloadQueued = false
function scheduleLibraryReload() {
  if (reloadQueued) return
  reloadQueued = true
  void Promise.resolve().then(() => {
    reloadQueued = false
    void loadLibrary()
  })
}

function toggleFilter(filterId: string) {
  // Piezas deshabilitadas con su motivo: no activan un filtro sin semántica.
  if (filterPills.find(f => f.id === filterId)?.disabled) return
  if (filterId === 'all') {
    activeFilters.value = ['all']
  } else {
    activeFilters.value = activeFilters.value.filter(f => f !== 'all')
    
    if (activeFilters.value.includes(filterId)) {
      activeFilters.value = activeFilters.value.filter(f => f !== filterId)
      if (activeFilters.value.length === 0) {
        activeFilters.value = ['all']
      }
    } else {
      activeFilters.value.push(filterId)
    }
  }

  // Cualquier cambio de filtro cambia la consulta: se piden de nuevo las
  // filas y, después, los contadores (#619) y se refleja en
  // la URL (push: atrás recorre estados de filtro). La recarga se coalesce:
  // una ráfaga de clics deja una sola consulta.
  scheduleLibraryReload()
  syncUrlFromView(true)
}

function removeFilter(filterId: string) {
  activeFilters.value = activeFilters.value.filter(f => f !== filterId)
  if (activeFilters.value.length === 0) {
    activeFilters.value = ['all']
  }
  scheduleLibraryReload()
  syncUrlFromView(true)
}

function getFilterLabel(filterId: string) {
  if (filterId === 'quality') {
    return qualityFilter.value ? `Quality: ${qualityFilter.value}` : 'Quality'
  }
  return filterPills.find(f => f.id === filterId)?.label || filterId
}

function clearAllFilters() {
  activeFilters.value = ['all']
  qualityFilter.value = ''
  if (searchQuery.value !== '') {
    // La carga la hace el loadLibrary de abajo: sin doble consulta ni
    // replace posterior del debounce.
    suppressSearchWatcher = true
    searchQuery.value = ''
  }
  scheduleLibraryReload()
  syncUrlFromView(true)
}

// Keep the deep-link value in sync with the chip: whenever the 'quality'
// filter leaves activeFilters (chip removed, clear all, switch to All), the
// bucket value is dropped too.
watch(() => activeFilters.value.includes('quality'), (hasQuality) => {
  if (!hasQuality) {
    qualityFilter.value = ''
  }
})

// El modo de cuarentena es una dimensión más de la consulta: cambiarlo pide
// la primera página (y sus contadores aparte, #619) y conserva el resto del
// filtro.
watch(quarantineMode, () => {
  scheduleLibraryReload()
})

function handleKeydown(event: KeyboardEvent) {
  // X-01/L-20: la vista queda viva en el KeepAlive; sus atajos solo valen
  // mientras se ve. Ctrl+F, Alt+D o un atajo ya atendido no son suyos.
  if (!viewActive) return
  if (isSelectAllShortcut(event)) {
    if (tracks.value.length > 0) {
      event.preventDefault()
      selectAllMatching.value = true
      excludedIds.value = []
    }
    return
  }
  if (event.ctrlKey || event.metaKey || event.altKey) return
  if (event.defaultPrevented) return
  const target = event.target as HTMLElement
  if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT' || target.isContentEditable)) {
    return
  }
  if (target?.closest?.('[role="dialog"], [role="menu"]')) return

  if (event.key === 'd' || event.key === 'D') {
    if (selectedCount.value > 0) {
      void openBulkDownload()
    } else if (contextMenu.value.track) {
      handleDownload(contextMenu.value.track)
    }
  } else if (event.key === 'q' || event.key === 'Q') {
    // FE-9: "Add to Downloads" — same enqueue path as D (download queue).
    if (selectedCount.value > 0) {
      void openBulkDownload()
    } else if (contextMenu.value.track) {
      void handleAddToQueue(contextMenu.value.track)
    }
  } else if (event.key === 'n' || event.key === 'N') {
    // FE-9: "Play Next" on the context track or the first selected track.
    const nextTarget = contextMenu.value.track ?? tracks.value.find(t => isTrackSelected(t.id))
    if (nextTarget) void handlePlayNext(nextTarget)
  } else if (event.key === 'f' || event.key === 'F') {
    if (contextMenu.value.track) {
      handleToggleFavorite(contextMenu.value.track)
    } else {
      const selected = tracks.value.find(t => isTrackSelected(t.id))
      if (selected) handleToggleFavorite(selected)
    }
  } else if (event.key === ' ' || event.code === 'Space') {
    // FE-9: with the context menu open on an idle player, Space starts that
    // track ("Play Now"). General play/pause is a window shortcut since P04
    // (#135): if the registry already dispatched it (preventDefault), it is
    // not repeated here — two toggles would leave the transport as it was.
    if (contextMenu.value.visible && contextMenu.value.track && !playerCurrent.value) {
      event.preventDefault()
      void handleTrackPlay(contextMenu.value.track)
    } else {
      event.preventDefault()
      togglePlayback()
    }
  } else if (event.key === 'Escape') {
    // L04 (#101): el panel de detalle es la capa superior; Escape lo cierra.
    if (detailTrackId.value !== null) {
      closeTrackDetail()
      return
    }
    clearSelection()
    closeContextMenu()
    showShortcutsModal.value = false
    showDownloadFavoritesModal.value = false
  } else if (event.key === 'v' || event.key === 'V') {
    viewMode.value = viewMode.value === 'list' ? 'grid' : 'list'
  }
}

// FE-10 / L03 (#100): consume los deep-links de la biblioteca. El legacy del
// dashboard (`?filter=quality&quality=<bucket>`; desde #447 `filter=duplicates`
// activa el mismo filtro que el chip) y las claves nuevas (q, sort, dir, dl,
// quality, fav, duplicates) los parsea `applyUrlState`
// (composables/libraryUrlState.ts). Leerlo solo al montar dejaba un filtro
// viejo cuando el query cambia en el sitio (back/forward u otro deep-link a la
// misma ruta), así que el watcher de ruta de abajo re-aplica el estado
// serializado.

// ==============================================
// Item 45: deep-link /library?track=<id>
// ==============================================
// On mount, with the library already loaded, if the query carries `track` it
// scrolls to that row, highlights it for a few seconds and clears the
// parameter so reloading does not repeat the jump.
const highlightedTrackId = ref<number | null>(null)
let highlightClearTimer: ReturnType<typeof setTimeout> | null = null

/** Cap on pages loaded while looking for the linked track (50 × PAGE_SIZE). */
const TRACK_DEEP_LINK_MAX_PAGES = 50

let focusingTrack = false
async function focusTrackFromQuery() {
  const raw = route?.query?.track
  if (raw === undefined || raw === null || raw === '') return
  // El montaje y onActivated llegan juntos: un solo salto por enlace.
  if (focusingTrack) return
  focusingTrack = true
  try {
    await focusTrackFromQueryOnce(raw)
  } finally {
    focusingTrack = false
  }
}

async function focusTrackFromQueryOnce(raw: LocationQueryValue | LocationQueryValue[]) {

  // The parameter is ALWAYS consumed, whether or not the track exists: that way
  // a reload or going back does not repeat the scroll.
  const rest: Record<string, LocationQueryValue | LocationQueryValue[]> = { ...route.query }
  delete rest.track
  await router.replace({ query: rest })

  const trackId = typeof raw === 'string' ? Number.parseInt(raw, 10) : NaN
  if (!Number.isFinite(trackId)) return

  // If the track falls on pages not loaded yet, page until it is found.
  let pagesLoaded = 0
  while (
    !tracks.value.some(t => t.id === trackId) &&
    hasMore.value &&
    !isLoadingMore.value &&
    pagesLoaded < TRACK_DEEP_LINK_MAX_PAGES
  ) {
    await loadMore()
    pagesLoaded++
  }

  const trackIdx = tracks.value.findIndex(t => t.id === trackId)
  if (trackIdx >= 0 && listContainerRef.value) {
    listContainerRef.value.scrollTop = Math.max(0, trackIdx * rowHeight.value - (libraryViewportHeight.value / 2))
    libraryScrollTop.value = listContainerRef.value.scrollTop
  }

  await nextTick()
  const row = document.querySelector(`[data-track-id="${trackId}"]`)
  if (!row) return

  row.scrollIntoView({ behavior: 'smooth', block: 'center' })
  highlightedTrackId.value = trackId
  if (highlightClearTimer) {
    clearTimeout(highlightClearTimer)
  }
  highlightClearTimer = setTimeout(() => {
    highlightedTrackId.value = null
    highlightClearTimer = null
  }, 5000)

  // L04 (#101): el deep link también abre el panel de esa pista.
  openTrackDetail(trackId)
}

// ==============================================
// L04 (#101): panel lateral de detalle de pista
// ==============================================
// UNA consulta al abrirse (get_library_track_detail: Track, fuentes,
// pertenencias y descarga en una llamada — no por campo, fuente o
// pertenencia). Tras una acción o un evento de sync se refresca el panel
// entero con la misma llamada. Una pista inexistente muestra el error
// tipado (`track_not_found`), no una fila vacía.
const detailTrackId = ref<number | null>(null)
const detailData = ref<TrackDetail | null>(null)

/** L14 (#109): calidad efectiva del panel = formato + profundidad/frecuencia
 * reales del fichero. No decide calidad ni fallback: solo muestra lo que el
 * Download ya tiene. */
function detailDownloadQuality(download: NonNullable<TrackDetail['download']>): string {
  const parts: string[] = []
  if (download.fileFormat) parts.push(download.fileFormat)
  if (download.bitDepth !== null && download.sampleRate !== null) {
    parts.push(`${download.bitDepth}/${download.sampleRate / 1000}`)
  }
  return parts.join(' · ')
}
const detailError = ref<TrackDetailError | null>(null)
const detailLoading = ref(false)
const detailPlaylistChoice = ref<number | null>(null)
// Token de secuencia: si el panel cambia de pista o se cierra mientras una
// respuesta está en vuelo, la respuesta vieja se descarta.
let detailQuerySeq = 0

/** La fila canónica del panel, mapeada al Track de la vista para reusar los
 * manejadores existentes (play, descarga, favorito, abrir ficha). */
const panelTrack = computed<Track | null>(() => (detailData.value ? mapToTrack(detailData.value.track, 0) : null))
/** L14 (#109): hay Download aunque el fichero se haya verificado como
 * ausente (fila `downloads` presente): la acción correcta es re-descargar. */
const panelHasDownload = computed<boolean>(() => {
  const download = detailData.value?.download
  return !!download && (download.status === 'downloaded' || !!download.filePath)
})

// L09 (#457/#466): el panel distingue las pertenencias vivas de las que el
// proveedor ya no devuelve. Con una viva y otra marcada la pista sigue
// visible y el panel dice QUÉ cuenta o playlist dejó de devolverla.
const detailQuarantinedMemberships = computed(() =>
  (detailData.value?.memberships ?? []).filter((membership) => membership.quarantined)
)
const detailLiveMemberships = computed(() =>
  (detailData.value?.memberships ?? []).filter((membership) => !membership.quarantined)
)
const detailHasQuarantine = computed(() => {
  const detail = detailData.value
  return !!detail && (detail.quarantine !== null || detailQuarantinedMemberships.value.length > 0)
})
const detailQuarantinePartial = computed(
  () => detailLiveMemberships.value.length > 0 && detailQuarantinedMemberships.value.length > 0
)
const restoringQuarantine = ref(false)

/** Restaura UNA pista desde la cuarentena. La confirmación es explícita y
 * nombra las cuentas/playlists afectadas; el servidor recibe `confirm: true`.
 * Solo retira marcas de `sync_quarantine`: ni pista, ni fuentes, ni
 * pertenencias, ni audio. */
async function panelRestoreQuarantine() {
  const track = panelTrack.value
  const detail = detailData.value
  if (!track || !detail || restoringQuarantine.value) return
  const affected = detailQuarantinedMemberships.value.map(
    (membership) =>
      `${membership.displayName || `Account ${membership.accountId}`} (${membership.serviceName}) — ${membershipCollectionLabel(membership)}`
  )
  const cause = detail.quarantine
    ? `${quarantineReasonLabel(detail.quarantine.reason)}${detail.quarantine.collectionName ? `: ${detail.quarantine.collectionName}` : ''}`
    : 'Quarantine marks recorded by the provider'
  const affectedText = affected.length
    ? `\n\nNo longer returned by:\n${affected.map((line) => `• ${line}`).join('\n')}`
    : ''
  const message =
    `Restore "${track.title}" from quarantine?\n\n` +
    `Cause: ${cause}${affectedText}\n\n` +
    'Only the quarantine marks are removed. The track, its sources, its memberships and its audio are kept.'
  if (!(await askConfirm(message, { title: 'Restore from quarantine', confirmLabel: 'Restore' }))) return
  restoringQuarantine.value = true
  try {
    const result = await libraryApi.restoreTrackFromQuarantine({ trackId: track.id, confirm: true })
    toast.success(
      'Restored from quarantine',
      `${result.membershipsRestored} membership mark(s) and ${result.playlistSourcesRestored} playlist source mark(s) removed`
    )
    await refreshPanelAndList()
  } catch (error) {
    toast.error('Could not restore from quarantine', String(error))
  } finally {
    restoringQuarantine.value = false
  }
}

async function openTrackDetail(trackId: number) {
  detailTrackId.value = trackId
  detailPlaylistChoice.value = null
  await refreshTrackDetail()
}

async function refreshTrackDetail() {
  const trackId = detailTrackId.value
  if (trackId === null) return
  const seq = ++detailQuerySeq
  detailLoading.value = true
  detailError.value = null
  try {
    const detail = await libraryApi.getTrackDetail(trackId)
    if (seq !== detailQuerySeq || detailTrackId.value !== trackId) return
    detailData.value = detail
  } catch (error) {
    if (seq !== detailQuerySeq || detailTrackId.value !== trackId) return
    // El wrapper normaliza el rechazo al error tipado del contrato.
    detailError.value = error as TrackDetailError
    detailData.value = null
  } finally {
    if (seq === detailQuerySeq) detailLoading.value = false
  }
}

function closeTrackDetail() {
  // Un token nuevo invalida cualquier respuesta en vuelo del panel cerrado.
  detailQuerySeq++
  detailTrackId.value = null
  detailData.value = null
  detailError.value = null
  detailLoading.value = false
  detailPlaylistChoice.value = null
}

/** Tras una acción del panel: refresca el panel y la lista sin esperar al
 * debounce (el debounce es para tormentas de eventos, no para una acción
 * explícita del usuario). */
async function refreshPanelAndList() {
  await Promise.allSettled([refreshTrackDetail(), loadLibrary({ keepSelection: true })])
}

async function panelFavorite() {
  const track = panelTrack.value
  if (!track) return
  await handleToggleFavorite(track)
  // El estado confirmado llega del backend; la fila canónica manda.
  await refreshTrackDetail()
}

async function panelAddToPlaylist() {
  const trackId = detailTrackId.value
  const playlistId = detailPlaylistChoice.value
  if (trackId === null || playlistId === null) return
  await addTrackToPlaylist(playlistId, trackId)
  await refreshTrackDetail()
}

/** Borrar audio con confirmación: elimina solo el Download y el fichero,
 * nunca el Track, sus fuentes ni su pertenencia (story 22 del spec #96). */
async function panelDeleteAudio() {
  const trackId = detailTrackId.value
  const track = panelTrack.value
  if (trackId === null || !track) return
  const deleted = await confirmDeleteAudio(track)
  if (deleted) await refreshPanelAndList()
}

/** L14 (#109): borrado de audio por pista y con confirmación. Elimina solo
 * el Download, sus entradas de cola y el fichero; el Track, sus TrackSource,
 * su pertenencia y la evidencia de edición se conservan (lo garantiza el
 * backend de L04, reutilizado aquí). */
async function deleteAudioFromContextMenu(fromMenu?: Track) {
  const track = fromMenu ?? contextMenu.value.track
  closeContextMenu()
  if (!track) return
  const deleted = await confirmDeleteAudio(track)
  if (!deleted) return
  if (detailTrackId.value === track.id) await refreshTrackDetail()
  await loadLibrary({ keepSelection: true })
}

async function confirmDeleteAudio(track: Track): Promise<boolean> {
  const confirmed = await askConfirm(`Delete downloaded audio for "${track.title}"? The track, its sources and memberships are kept.`, {
    title: 'Delete downloaded audio',
    variant: 'danger',
    confirmLabel: 'Delete audio',
  })
  if (!confirmed) return false
  try {
    const summary = await libraryApi.deleteTrackAudio(track.id)
    track.downloadStatus = 'not_downloaded'
    track.downloadQuality = null
    track.downloadedFrom = null
    track.filePath = null
    toast.success('Audio deleted', `Download removed${summary.audioFileDeleted ? ' and file deleted' : ''}`)
    return true
  } catch (error) {
    toast.error('Failed to delete audio', String(error))
    return false
  }
}

// Lifecycle
let queueStatsInterval: ReturnType<typeof setInterval> | null = null

// MB dump catalog import (#264 punto 1)
const mbDumpPanelOpen = ref(false)
const mbDumpPath = ref('')
const mbDumpImporting = ref(false)
const mbDumpProgressLine = ref('')
const mbDumpMessage = ref('')
const mbDumpError = ref(false)
const mbDumpState = ref<MbDumpImportState | null>(null)

function toggleMbDumpPanel() {
  mbDumpPanelOpen.value = !mbDumpPanelOpen.value
  if (mbDumpPanelOpen.value) {
    getMbDumpImportState()
      .then((s) => { mbDumpState.value = s })
      .catch(() => { mbDumpState.value = null })
  }
}

async function startMbDumpImport() {
  if (mbDumpImporting.value || !mbDumpPath.value.trim()) return
  mbDumpImporting.value = true
  mbDumpError.value = false
  mbDumpMessage.value = ''
  mbDumpProgressLine.value = ''
  try {
    const counts = await importMbDump(mbDumpPath.value.trim())
    mbDumpMessage.value = `Catalog imported: ${counts.recording} recordings · ${counts.artist_credit_name} artist credits · ${counts.isrc} isrcs · ${counts.artist} artists`
  } catch (e) {
    mbDumpError.value = true
    mbDumpMessage.value = `Import failed: ${formatActionError(e)}`
  } finally {
    mbDumpImporting.value = false
    getMbDumpImportState()
      .then((s) => { mbDumpState.value = s })
      .catch(() => { mbDumpState.value = null })
  }
}

onMounted(async () => {
  document.addEventListener('click', closeContextMenu)
  document.addEventListener('click', closeMenusOnOutsideClick)
  window.addEventListener('keydown', handleKeydown)
  // #602/#603: si el webview pierde y recupera foco/visibilidad con el
  // contenedor en scrollTop 0, la ventana virtual quedaría fuera del viewport.
  window.addEventListener('focus', restoreVirtualScrollOnVisible)
  document.addEventListener('visibilitychange', restoreVirtualScrollOnVisible)
  // Si el viewport cambia de ancho, las columnas del grid cambian: el kernel
  // recalcula la ventana con el nuevo alto de fila.
  window.addEventListener('resize', updateGridMetrics)
  window.addEventListener('resize', closeContextMenu)

  // L03 (#100): la URL es la fuente del estado inicial (deep-linking).
  // applyUrlState asigna sin disparar watchers suprimidos; la carga única
  // es la de abajo.
  applyUrlState()

  await loadLibrary()
  await fetchQueueStats()

  // Item 45: after the initial load, handle the ?track=<id> deep-link.
  await focusTrackFromQuery()

  // FE-PERF-01: startQueueStatsInterval hace de guard (véase su comentario).
  startQueueStatsInterval()

  // L04 (#101): con el panel abierto, un evento de sync refresca también el
  // panel entero (misma llamada única), sin recargar la página.
  const refreshDetailIfOpen = () => {
    if (detailTrackId.value !== null) void refreshTrackDetail()
  }
  // La invalidación de caché y la recarga con debounce las dispara
  // `useLibraryCacheInvalidation` (matriz de eventos, L13); aquí solo se
  // refresca el panel abierto con la misma llamada única.
  eventBus.on(TauriEvents.LIBRARY_UPDATED, async () => {
    refreshDetailIfOpen()
  })
  eventBus.on(TauriEvents.IMPORT_COMPLETE, async () => {
    refreshDetailIfOpen()
  })
  eventBus.on(TauriEvents.SYNC_COMPLETE, async () => {
    refreshDetailIfOpen()
  })
  eventBus.on(TauriEvents.MB_DUMP_PROGRESS, (progress: MbDumpProgress) => {
    mbDumpProgressLine.value = `${progress.table}: ${progress.rows}/${progress.expected} rows`
  })
  // Un tick de bytes no cambia los contadores; el sondeo de 4 s cubre el
  // avance en vivo. Oculta, ni eso: onActivated relee.
  eventBus.on(TauriEvents.DOWNLOAD_PROGRESS, (payload: { status?: unknown; terminal?: unknown }) => {
    if (viewActive && isTerminalDownloadEvent(payload)) void fetchQueueStats()
  })
  // L05 (#102): los eventos del runner son agregados (uno por bloque / final);
  // la barra de lote muestra el avance sin una fila por pista.
  eventBus.on(TauriEvents.LIBRARY_ACTION_PROGRESS, (progress: LibraryActionProgress) => {
    bulkProgress.value = progress
  })
  eventBus.on(TauriEvents.LIBRARY_ACTION_FINISHED, () => {
    bulkProgress.value = null
  })
})

// FE-10 / L03 (#100): react to query changes on the same route (browser
// back/forward between filter states, dashboard deep-links, tab round-trip)
// instead of keeping the mount-time state. La clave es el query SERIALIZADO
// (no la identidad del objeto route) y solo cuando la vista es la activa:
// una instancia cacheada por KeepAlive no debe pedir en la sombra. La vista
// no se re-aplica a sí misma: `syncUrlFromView` dejó `lastWrittenUrl` antes
// de navegar y el guard evita el eco.
watch(
  () => (route && route.path === '/library' ? JSON.stringify(route.query) : ''),
  () => {
    if (!route || route.path !== '/library') return
    const serialized = JSON.stringify(route.query)
    // L-28: con la vista ya cacheada, «ir a la pista» llega como cambio de query.
    if (route.query.track !== undefined) {
      void focusTrackFromQuery()
      return
    }
    if (serialized === lastWrittenUrl) return
    if (applyUrlState()) {
      void loadLibrary()
    }
  }
)

// L04 (#101): un cambio de ruta cierra el panel. Con KeepAlive la instancia
// sigue montada al navegar a otra vista; el panel no debe quedar flotando
// al volver.
watch(
  () => route?.path,
  (path, previous) => {
    if (previous !== undefined && path !== '/library' && detailTrackId.value !== null) {
      closeTrackDetail()
    }
  }
)

// FE-PERF-01: con LibraryView cacheada por <KeepAlive>, el sondeo de 4s de la
// cola no debe seguir latiendo mientras la vista está oculta. onActivated/
// onDeactivated SOLO disparan en instancias dentro de un KeepAlive, así que
// una vista fuera del include conserva el comportamiento de siempre (start en
// onMounted, stop en onUnmounted). El guard evita el doble intervalo: con
// KeepAlive, onActivated llega justo tras el mount y antes de que acaben los
// `await` de onMounted, que ya arrancan el sondeo.
function startQueueStatsInterval() {
  if (queueStatsInterval) return
  queueStatsInterval = setInterval(fetchQueueStats, 4000)
}

function stopQueueStatsInterval() {
  if (queueStatsInterval) {
    clearInterval(queueStatsInterval)
    queueStatsInterval = null
  }
}

onActivated(() => {
  viewActive = true
  // #602/#603: el nodo reinsertado nace en scrollTop 0; devolver la posición
  // antes de la recarga conserva la ventana pintada (la recarga puede
  // decidir volver arriba si estaba al fondo, ver Q-14).
  restoreVirtualScroll()
  startQueueStatsInterval()
  // L-28: «ir a la pista» desde la paleta también al volver a la vista cacheada.
  if (route?.query?.track !== undefined) void focusTrackFromQuery()
  if (searchPendingOnReturn) {
    searchPendingOnReturn = false
    void loadLibrary()
    syncUrlFromView(false)
    return
  }
  // Una mutación ocurrida mientras la vista estaba cacheada invalidó la
  // caché; al volver se relee una vez en vez de mostrar filas viejas.
  if (cacheDirty) {
    void loadLibrary({ keepSelection: true })
  }
})

onDeactivated(() => {
  viewActive = false
  stopQueueStatsInterval()
  // Sin recargas en la sombra: si un evento invalidó la caché mientras la
  // vista estaba oculta, `cacheDirty` hace la única recarga al volver.
  if (reloadDebounceTimer) {
    clearTimeout(reloadDebounceTimer)
    reloadDebounceTimer = null
  }
  // #656: el debounce de la búsqueda no puede vencer con la vista oculta: su
  // `router.replace` reescribiría la URL de la pestaña activa.
  if (searchDebounceTimer) {
    clearTimeout(searchDebounceTimer)
    searchDebounceTimer = null
    searchPendingOnReturn = true
  }
})

onUnmounted(() => {
  document.removeEventListener('click', closeContextMenu)
  document.removeEventListener('click', closeMenusOnOutsideClick)
  window.removeEventListener('keydown', handleKeydown)
  window.removeEventListener('focus', restoreVirtualScrollOnVisible)
  document.removeEventListener('visibilitychange', restoreVirtualScrollOnVisible)
  window.removeEventListener('resize', updateGridMetrics)
  window.removeEventListener('resize', closeContextMenu)
  offLibraryInvalidated()
  stopQueueStatsInterval()
  if (searchDebounceTimer) {
    clearTimeout(searchDebounceTimer)
  }
  if (reloadDebounceTimer) {
    clearTimeout(reloadDebounceTimer)
  }
  if (highlightClearTimer) {
    clearTimeout(highlightClearTimer)
    highlightClearTimer = null
  }
})
</script>

<style scoped>
/* Márgenes de la vista de pistas: los de densidad, como el resto de páginas. */
.tinta-library {
  --lp-margin: var(--density-margin);
  --lp-gap: var(--density-gutter);
}

/* #47: el badge «en N playlists» mide lo mismo que la línea de texto (16px)
   y centra su icono; antes el icono de 11px con su propio alto de línea lo
   empujaba fuera de la fila, sobre todo en Compact. */
.track-meta-badge {
  height: 16px;
  line-height: 14px;
}
.track-meta-badge__icon {
  display: block;
  font-size: 11px;
  line-height: 1;
  width: 11px;
  height: 11px;
  overflow: hidden;
}

/* La barra nunca se desplaza en horizontal: si no cabe, se parte en filas. */
.library-toolbar {
  flex-wrap: wrap;
  justify-content: flex-start;
}

/* Una bandeja redonda nunca se parte en dos líneas: con esquinas de píldora
   la segunda fila queda con bordes duros (#8). Si no cabe, baja entera. */
.filter-pills,
.library-state-tray {
  flex-wrap: nowrap;
  max-width: 100%;
  overflow-x: auto;
}

/* X-42/X-49: track columns respond to #page-content width, not window width. */
@container page-content (max-width: 1000px) {
  .library-col--services,
  .library-col--meta,
  .library-col--lyrics {
    display: none;
  }
}

@container page-content (max-width: 859px) {
  .library-col--dl,
  .library-col--quality {
    display: none;
  }
}

@container page-content (max-width: 599px) {
  .library-col--index,
  .library-col--time,
  .library-action-extra {
    display: none;
  }

  .library-actions-col {
    width: 4.25rem;
  }

  .library-check-col {
    width: 2rem;
  }

  .track-list,
  .track-row {
    padding-inline: var(--space-2);
  }
}

@media (max-width: 639px) {
  .batch-bar {
    inset-inline: var(--space-3);
    padding: var(--space-2) var(--space-3);
    flex-wrap: wrap;
  }
}

.library-filters-panel {
  width: max-content;
  max-width: min(32rem, calc(100vw - 2rem));
}

.custom-scrollbar::-webkit-scrollbar {
  width: 6px;
  height: 6px;
}

.custom-scrollbar::-webkit-scrollbar-track {
  background: transparent;
}

.custom-scrollbar::-webkit-scrollbar-thumb {
  background: var(--surface-2);
  border-radius: 3px;
}

.custom-scrollbar::-webkit-scrollbar-thumb:hover {
  background: var(--accent);
}

.filter-pills::-webkit-scrollbar {
  height: 4px;
}

/* Slow spin animation for active icon (L-12) */
@keyframes spin-slow {
  from {
    transform: rotate(0deg);
  }
  to {
    transform: rotate(360deg);
  }
}

.animate-spin-slow {
  animation: spin-slow 3s linear infinite;
}

/* Fade transition for context menu and modals */
.fade-enter-active,
.fade-leave-active {
  transition: opacity 0.15s ease;
}
.fade-enter-from,
.fade-leave-to {
  opacity: 0;
}

/* Slide down transition for batch selection bar */
.slide-down-enter-active,
.slide-down-leave-active {
  transition: all 0.2s ease;
}
.slide-down-enter-from,
.slide-down-leave-to {
  opacity: 0;
  transform: translateY(-10px);
}
</style>
