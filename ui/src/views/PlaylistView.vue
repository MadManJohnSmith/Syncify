<template>
  <div class="playlist-page h-full flex flex-col bg-base overflow-hidden">
    <div class="page-top">
      <PageHeader
        :icon="ICONS.nav.playlists"
        eyebrow="Collection"
        title="Playlists"
        subtitle="Local, smart, and synced service playlists"
      >
        <template #badges>
          <AppBadge tone="accent" data-testid="playlists-total">{{ totalPlaylists }} playlist{{ totalPlaylists === 1 ? '' : 's' }}</AppBadge>
        </template>
        <template #actions>
          <button
            @click="triggerSyncPlaylists"
            :disabled="isSyncing"
            class="btn btn--compact btn--secondary"
            data-testid="playlists-sync"
            title="Sync only your playlists from every connected account. Nothing is downloaded."
          >
            <AppIcon :name="ICONS.sync.sync" size="sm" :class="{ 'animate-spin': isSyncing }" />
            {{ isSyncing ? 'Syncing…' : 'Sync playlists' }}
          </button>
          <button @click="showImportModal = true" class="btn btn--compact btn--secondary">
            <AppIcon :name="ICONS.sync.linked" size="sm" />
            Import URL
          </button>
          <button @click="openSmartBuilder()" class="btn btn--compact btn--secondary">
            <AppIcon :name="ICONS.library.smart" size="sm" />
            Smart Playlist
          </button>
          <button @click="showCreateModal = true" class="btn btn--compact btn--primary">
            <AppIcon :name="ICONS.action.add" size="sm" />
            New Playlist
          </button>
        </template>
      </PageHeader>
      <!-- Tarjeta de filtros a todo el ancho (Stitch 03): tipo, búsqueda y orden. -->
      <FilterBar
        v-model="playlistKind"
        v-model:query="searchQuery"
        :options="playlistKindTabs"
        label="Playlist type"
        searchable
        search-placeholder="Search playlists..."
        search-label="Search playlists by name"
      >
        <template #controls>
          <select
            v-model="playlistSort"
            data-testid="playlist-sort"
            class="filter-field"
            aria-label="Sort playlists"
          >
            <option value="default">Default order</option>
            <option value="name">Name</option>
            <option value="tracks">Track count</option>
          </select>
        </template>
      </FilterBar>
    </div>
    <div class="playlist-view page-body flex flex-1 min-h-0 fluid-gap" :data-has-selection="selectedPlaylist ? 'true' : 'false'">
    <!-- Playlist Sidebar (30%) -->
    <div class="playlist-sidebar w-80 shrink-0 rounded-xl border border-line flex flex-col bg-surface overflow-hidden">
      <!-- #410: conflictos de playlist pendientes de revisión -->
      <div v-if="pendingConflictReviews.length" class="fluid-card-pad border-b border-line">
        <button
          v-if="pendingConflictReviews.length"
          type="button"
          data-testid="playlist-conflicts-button"
          class="btn btn--secondary btn--compact target-min w-full  text-xs text-warn border-warn/30 hover:bg-warn/10 flex items-center justify-center gap-1 font-medium"
          @click="showConflictReviewsDialog = true"
        >
          <AppIcon :name="ICONS.status.warning" size="sm" />
          Playlist conflicts ({{ pendingConflictReviews.length }})
        </button>
      </div>

      <!-- Playlist Categories -->
      <div class="flex-1 overflow-y-auto custom-scrollbar">
        <!-- Favorites (System) -->
        <button
          v-if="(playlistKind === 'all' || playlistKind === 'local') && matchesSearch('Favorites')"
          type="button"
          class="playlist-item w-[calc(100%-1rem)] text-left appearance-none p-3 mx-2 mt-2 rounded-xl cursor-pointer transition-colors flex items-center gap-3 border focus-visible:outline-2 focus-visible:outline-accent"
          :class="selectedPlaylist?.id === FAVORITES_PLAYLIST_ID ? 'bg-accent-soft border-accent/50' : 'border-transparent hover:bg-elevated bg-transparent'"
          @click="selectPlaylist(favoritesPlaylist)"
        >
          <span class="w-10 h-10 rounded-lg bg-heart flex items-center justify-center shrink-0" aria-hidden="true">
            <AppIcon :name="ICONS.nav.favorites" size="md" active class="text-on-accent" />
          </span>
          <span class="flex-1 min-w-0 block">
            <span class="block text-sm font-medium text-ink truncate">Favorites</span>
            <span class="block text-xs text-ink-2">{{ favoritesPlaylist.track_count }} tracks</span>
          </span>
        </button>
        
        <div v-if="playlistsLoadError" class="px-2 mt-4" data-testid="playlists-load-error">
          <ErrorMessage
            title="Could not load your playlists"
            :message="playlistsLoadError"
            retry-label="Retry"
            retry-testid="playlists-retry"
            @retry="loadPlaylists()"
          />
        </div>
        <div v-else-if="playlistsLoading && playlists.length === 0" class="px-2 mt-4" data-testid="playlists-loading">
          <SkeletonRows :count="6" label="Loading playlists…" />
        </div>

        <p v-if="hasNoSearchMatches" class="px-4 mt-4 text-xs text-ink-2" data-testid="playlists-no-match">
          No playlists match “{{ searchQuery }}”.
        </p>

        <!-- My Playlists -->
        <div v-if="!playlistsLoadError && (playlistKind === 'all' || playlistKind === 'local')" class="mt-4">
          <button
            type="button"
            class="w-full px-4 py-2 flex items-center justify-between text-xs font-semibold text-ink-2 uppercase tracking-wide hover:bg-elevated target-min"
            data-testid="playlist-section-local"
            :data-count="filteredMyPlaylists.length"
            @click="expandedCategories.myPlaylists = !expandedCategories.myPlaylists"
          >
            My Playlists ({{ filteredMyPlaylists.length }})
            <AppIcon :name="isExpanded('myPlaylists') ? ICONS.nav.less : ICONS.nav.expand" size="sm" />
          </button>
          <Transition name="accordion">
            <div v-if="isExpanded('myPlaylists')" class="px-2 space-y-1">
              <template v-for="playlist in filteredMyPlaylists" :key="playlist.id">
              <div
                v-on-visible="(visible: boolean) => onPlaylistRowVisibility(playlist, visible)"
                class="playlist-item relative p-2 rounded-xl cursor-pointer transition-colors flex items-center gap-3 group border"
                :class="selectedPlaylist?.id === playlist.id ? 'bg-accent-soft border-accent/50' : 'border-transparent hover:bg-elevated'"
                @click="selectPlaylist(playlist)"
                @contextmenu.prevent="openPlaylistMenu($event, playlist)"
                draggable="true"
                @dragstart="onDragStart($event, playlist)"
                @dragover="onSidebarDragOver"
                @drop="onSidebarDrop($event, playlist)"
              >
                <StretchedButton :label="playlist.name" rounded-class="rounded-xl" />
                <PlaylistCover
                  :src="playlist.coverImageUrl"
                  :tiles="playlist.mosaicTiles"
                  :item-id="playlist.id"
                  :alt="playlist.name"
                  size-class="w-10 h-10"
                  rounded="rounded-lg"
                  icon="queue_music"
                />
                <div class="flex-1 min-w-0">
                  <p class="text-sm font-medium text-ink truncate" :title="playlist.name">{{ playlist.name }}</p>
                  <p class="text-xs text-ink-2">{{ playlist.track_count }} tracks</p>
                </div>
                <div class="relative z-10 flex items-center gap-1">
                  <IconButton
                    class="btn btn--ghost btn--compact target-min p-1 text-ink-2 hover:text-ink"
                    :label="formatActionLabel('Play playlist', playlist.name)"
                    :icon="ICONS.media.play"
                    icon-size="sm"
                    @click.stop="playPlaylist(playlist)"
                  />
                  <IconButton
                    class="btn btn--ghost btn--compact target-min p-1 text-ink-2 hover:text-ink"
                    :label="formatActionLabel('Playlist options', playlist.name)"
                    :icon="ICONS.nav.rowMenu"
                    icon-size="sm"
                    @click.stop="openPlaylistMenu($event, playlist)"
                  />
                </div>
              </div>
              <PlaylistMergedSources
                v-if="playlist.mergedSources.length"
                :sources="playlist.mergedSources"
                :selected-id="selectedPlaylist?.id ?? null"
                @select="selectPlaylist"
                @menu="openPlaylistMenu"
              />
              </template>
            </div>
          </Transition>
        </div>
        
        <!-- Imported Playlists (per service) -->
        <div v-for="service in (!playlistsLoadError && (playlistKind === 'all' || playlistKind === 'imported') ? filteredImportedServices : [])" :key="service.id" class="mt-2">
          <button
            type="button"
            class="w-full px-4 py-2 flex items-center justify-between text-xs font-semibold text-ink-2 uppercase tracking-wide hover:bg-elevated target-min"
            @click="expandedCategories[service.id] = !expandedCategories[service.id]"
          >
            <span class="flex items-center gap-2">
              <span :class="['w-3 h-3 rounded-full', getServiceColor(service.id)]"></span>
              Imported from {{ service.name }} ({{ service.playlists.length }})
            </span>
            <AppIcon :name="isExpanded(service.id) ? ICONS.nav.less : ICONS.nav.expand" size="sm" />
          </button>
          <Transition name="accordion">
            <div v-if="isExpanded(service.id)" class="px-2 space-y-1">
              <template v-for="playlist in service.playlists" :key="playlist.id">
              <div
                v-on-visible="(visible: boolean) => onPlaylistRowVisibility(playlist, visible)"
                class="playlist-item relative p-2 rounded-xl cursor-pointer transition-colors flex items-center gap-3 group border"
                :class="selectedPlaylist?.id === playlist.id ? 'bg-accent-soft border-accent/50' : 'border-transparent hover:bg-elevated'"
                @click="selectPlaylist(playlist)"
                @contextmenu.prevent="openPlaylistMenu($event, playlist)"
                @dragover="onSidebarDragOver"
                @drop="onSidebarDrop($event, playlist)"
              >
                <StretchedButton :label="playlist.name" rounded-class="rounded-xl" />
                <PlaylistCover
                  :src="playlist.coverImageUrl"
                  :tiles="playlist.mosaicTiles"
                  :item-id="playlist.id"
                  :alt="playlist.name"
                  size-class="w-10 h-10"
                  rounded="rounded-lg"
                  icon="queue_music"
                />
                <div class="flex-1 min-w-0">
                  <p class="text-sm font-medium text-ink truncate" :title="playlist.name">{{ playlist.name }}</p>
                  <div class="flex items-center gap-2 text-xs text-ink-2">
                    <span>{{ playlist.track_count }} tracks</span>
                    <AppBadge
                      v-if="incompleteLabel(playlist)"
                      tone="warn"
                      :data-testid="`playlist-incomplete-${playlist.id}`"
                    >
                      {{ incompleteLabel(playlist) }}
                    </AppBadge>
                    <span v-if="playlist.last_synced" class="flex items-center gap-1 text-ok">
                      <AppIcon :name="ICONS.sync.sync" size="xs" />
                      Synced
                    </span>
                  </div>
                </div>
                <div class="relative z-10 flex items-center gap-1">
                  <IconButton
                    class="btn btn--ghost btn--compact target-min p-1 text-ink-2 hover:text-ink"
                    :label="formatActionLabel('Play playlist', playlist.name)"
                    :icon="ICONS.media.play"
                    icon-size="sm"
                    @click.stop="playPlaylist(playlist)"
                  />
                  <IconButton
                    class="btn btn--ghost btn--compact target-min p-1 text-ink-2 hover:text-ink"
                    :label="formatActionLabel('Playlist options', playlist.name)"
                    :icon="ICONS.nav.rowMenu"
                    icon-size="sm"
                    @click.stop="openPlaylistMenu($event, playlist)"
                  />
                </div>
              </div>
              <PlaylistMergedSources
                v-if="playlist.mergedSources.length"
                :sources="playlist.mergedSources"
                :selected-id="selectedPlaylist?.id ?? null"
                @select="selectPlaylist"
                @menu="openPlaylistMenu"
              />
              </template>
            </div>
          </Transition>
        </div>

        <!-- Smart Playlists -->
        <div v-if="!playlistsLoadError && (playlistKind === 'all' || playlistKind === 'smart')" class="mt-2">
          <button
            type="button"
            class="w-full px-4 py-2 flex items-center justify-between text-xs font-semibold text-ink-2 uppercase tracking-wide hover:bg-elevated target-min"
            data-testid="playlist-section-smart"
            :data-count="filteredSmartPlaylists.length"
            @click="expandedCategories.smart = !expandedCategories.smart"
          >
            <span class="flex items-center gap-2">
              <AppIcon :name="ICONS.library.smart" size="sm" class="text-warn" />
              Smart Playlists ({{ filteredSmartPlaylists.length }})
            </span>
            <AppIcon :name="isExpanded('smart') ? ICONS.nav.less : ICONS.nav.expand" size="sm" />
          </button>
          <Transition name="accordion">
            <div v-if="isExpanded('smart')" class="px-2 space-y-1">
              <div
                v-for="playlist in filteredSmartPlaylists"
                :key="playlist.id"
                v-on-visible="(visible: boolean) => onPlaylistRowVisibility(playlist, visible)"
                class="playlist-item relative p-2 rounded-xl cursor-pointer transition-colors flex items-center gap-3 group border"
                :class="selectedPlaylist?.id === playlist.id ? 'bg-accent-soft border-accent/50' : 'border-transparent hover:bg-elevated'"
                @click="selectPlaylist(playlist)"
                @contextmenu.prevent="openPlaylistMenu($event, playlist)"
              >
                <StretchedButton :label="playlist.name" rounded-class="rounded-xl" />
                <PlaylistCover
                  :tiles="playlist.mosaicTiles"
                  :item-id="playlist.id"
                  :alt="playlist.name"
                  size-class="w-10 h-10"
                  rounded="rounded-lg"
                  icon="auto_awesome"
                />
                <div class="flex-1 min-w-0">
                  <p class="text-sm font-medium text-ink truncate" :title="playlist.name">{{ playlist.name }}</p>
                  <p class="text-xs text-ink-2">{{ playlist.track_count }} tracks · Auto-updates</p>
                </div>
                <div class="relative z-10 flex items-center gap-1">
                  <IconButton
                    class="btn btn--ghost btn--compact target-min p-1 text-ink-2 hover:text-ink"
                    :label="formatActionLabel('Play playlist', playlist.name)"
                    :icon="ICONS.media.play"
                    icon-size="sm"
                    @click.stop="playPlaylist(playlist)"
                  />
                  <IconButton
                    class="btn btn--ghost btn--compact target-min p-1 text-ink-2 hover:text-ink"
                    :label="formatActionLabel('Playlist options', playlist.name)"
                    :icon="ICONS.nav.rowMenu"
                    icon-size="sm"
                    @click.stop="openPlaylistMenu($event, playlist)"
                  />
                </div>
              </div>
            </div>
          </Transition>
        </div>
      </div>
    </div>
    
    <!-- Playlist Contents (70%) -->
    <div class="playlist-contents flex-1 flex flex-col bg-surface rounded-xl border border-line overflow-hidden">
      <!-- Empty State -->
      <div v-if="!selectedPlaylist" class="flex-1 flex items-center justify-center p-6">
        <EmptyState
          :icon="ICONS.nav.playlists"
          title="Select a Playlist"
          hint="Choose a playlist from the sidebar to view its contents"
          action-label="Create Playlist"
          @action="showCreateModal = true"
        />
      </div>
      
      <!-- Playlist Header: compacta (#13). Portada pequeña, nombre y datos en
           dos líneas y acciones a la derecha; en ancho estrecho las acciones
           bajan a su propia fila. No se quitó nada: la descripción, el modo de
           conflicto y las insignias de servicio siguen aquí. -->
      <div v-else class="playlist-header px-4 py-3 border-b border-line bg-lowest/40">
        <div class="flex flex-wrap gap-x-4 gap-y-3 items-center">
          <!-- X-44: narrow-width back step to the playlist list -->
          <button
            type="button"
            class="playlist-mobile-back btn btn--ghost btn--compact target-min shrink-0"
            data-testid="playlist-back-to-list"
            aria-label="Back to playlists"
            @click="leaveSelectedPlaylist"
          >
            <AppIcon :name="ICONS.nav.wizardBack" size="sm" />
            <span>Playlists</span>
          </button>

          <!-- Cover Art -->
          <div class="relative group shrink-0">
            <PlaylistCover
              :src="playlistPresentation[selectedPlaylist.id]?.providerImageUrl ?? null"
              :tiles="playlistPresentation[selectedPlaylist.id]?.tiles ?? []"
              :item-id="selectedPlaylist.id"
              :alt="selectedPlaylist.name"
              size-class="w-16 h-16 shadow-card"
              rounded="rounded-lg"
              icon="queue_music"
            />
          </div>

          <!-- Playlist Info -->
          <div class="flex-1 min-w-[min(14rem,100%)]">
            <div class="flex items-center gap-2 min-w-0">
              <h2
                v-if="!isEditingName"
                data-testid="playlist-name-heading"
                class="text-xl font-bold text-ink truncate"
                :title="selectedPlaylist.name"
                @click="startEditName"
              >
                <button
                  type="button"
                  class="max-w-full truncate text-left appearance-none bg-transparent border-0 p-0 font-inherit text-inherit cursor-pointer hover:text-accent-ink focus-visible:outline-2 focus-visible:outline-accent rounded"
                  :aria-label="`Edit playlist name: ${selectedPlaylist.name}`"
                  @click.stop="startEditName"
                >
                  {{ selectedPlaylist.name }}
                </button>
              </h2>
              <input
                v-else
                ref="nameInput"
                v-model="editingName"
                aria-label="Playlist name"
                data-testid="playlist-name-input"
                class="text-xl font-bold bg-transparent text-ink border border-line-control focus-visible:focus-ring rounded px-1 min-w-0 flex-1"
                @blur="saveName"
                @keyup.enter="saveName"
                @keyup.escape="cancelEditName"
              >
              <!-- Service Badges -->
              <div v-if="selectedLinkedServices.length" class="flex items-center gap-1 shrink-0" data-testid="playlist-linked-services">
                <span
                  v-for="service in selectedLinkedServices"
                  :key="service"
                  :title="`Synced with ${formatServiceName(service)}`"
                  :aria-label="`Synced with ${formatServiceName(service)}`"
                >
                  <ServiceLogo :service="service" size="sm" />
                </span>
              </div>
            </div>

            <!-- Tipo · pistas · duración · tamaño · última sincronización -->
            <div class="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-ink-2">
              <span class="font-semibold text-accent-ink uppercase tracking-wider">
                {{ isSelectedSmartPlaylist ? 'Smart Playlist' : selectedPlaylistServiceName ? `Imported from ${selectedPlaylistServiceName}` : 'Local Playlist' }}
              </span>
              <span aria-hidden="true">·</span>
              <span>{{ selectedPlaylist.track_count }} tracks</span>
              <AppBadge
                v-if="incompleteLabel(selectedPlaylist)"
                tone="warn"
                data-testid="playlist-incomplete"
                title="The service lists more tracks than the last sync could read. Refresh this playlist to try again."
              >
                {{ incompleteLabel(selectedPlaylist) }}
              </AppBadge>
              <span aria-hidden="true">·</span>
              <span data-testid="playlist-duration">{{ formatPlaylistDuration(selectedPlaylist.total_duration_ms) }}</span>
              <span aria-hidden="true">·</span>
              <span data-testid="playlist-size">{{ formatPlaylistSize(selectedPlaylist.downloaded_size_bytes) }}</span>
              <template v-if="selectedPlaylist.last_synced">
                <span aria-hidden="true">·</span>
                <span class="flex items-center gap-1" data-testid="playlist-last-synced">
                  <AppIcon :name="ICONS.sync.sync" size="xs" />
                  Synced {{ formatSqliteDate(selectedPlaylist.last_synced, true) }}
                </span>
              </template>
              <!-- #410: modo de conflicto persistido de una playlist remota -->
              <template v-if="selectedConflictState?.is_remote">
                <span aria-hidden="true">·</span>
                <label class="flex items-center gap-1" data-testid="playlist-conflict-mode">
                  <AppIcon :name="ICONS.sync.conflict" size="xs" />
                  <span>Conflict mode</span>
                  <select
                    data-testid="playlist-conflict-mode-select"
                    :value="selectedConflictState.conflict_mode"
                    class="filter-field"
                    @change="onConflictModeSelected"
                  >
                    <option value="gana_proveedor">Provider wins</option>
                    <option value="editable">Editable (review conflicts)</option>
                    <option value="gana_local">Local wins</option>
                  </select>
                </label>
              </template>
            </div>

            <button
              v-if="!isEditingDescription"
              type="button"
              class="mt-1 block max-w-full text-left appearance-none bg-transparent border-0 p-0 text-xs text-ink-3 truncate cursor-pointer hover:text-accent-ink focus-visible:outline-2 focus-visible:outline-accent rounded"
              :title="selectedPlaylist.description || undefined"
              @click="startEditDescription"
            >
              {{ selectedPlaylist.description || 'Add description...' }}
            </button>
            <textarea
              v-else
              ref="descriptionInput"
              v-model="editingDescription"
              aria-label="Playlist description"
              rows="2"
              class="mt-1 w-full text-sm bg-transparent text-ink border border-line-control focus-visible:focus-ring rounded px-1 resize-none"
              @blur="saveDescription"
              @keyup.escape="cancelEditDescription"
            ></textarea>
          </div>

          <!-- Actions -->
          <div class="flex flex-wrap items-center gap-2 min-w-0">
            <button
              v-if="canMutateSelectedPlaylist"
              type="button"
              class="btn btn--secondary btn--compact target-min flex items-center gap-2"
              data-testid="playlist-add-tracks"
              @click="openAddTracks"
            >
              <AppIcon :name="ICONS.action.add" size="sm" />
              Add Tracks
            </button>
            <button type="button" :disabled="isPlaylistPlaybackBusy" class="btn btn--primary btn--compact target-min flex items-center gap-2" @click="playAll">
              <AppIcon :name="isPlaylistPlaybackBusy ? ICONS.status.loading : ICONS.media.play" size="sm" :class="{ 'animate-spin': isPlaylistPlaybackBusy }" />
              {{ isPlaylistPlaybackBusy ? 'Loading…' : 'Play All' }}
            </button>
            <button type="button" :disabled="isPlaylistPlaybackBusy" class="btn btn--ghost btn--compact target-min" aria-label="Shuffle play" title="Shuffle play" @click="shufflePlay">
              <AppIcon :name="ICONS.media.shuffle" size="md" />
            </button>
            <button
              v-if="isSelectedSmartPlaylist"
              type="button"
              class="btn btn--secondary btn--compact target-min flex items-center gap-2"
              data-testid="smart-playlist-edit"
              @click="openSmartBuilder(selectedPlaylist)"
            >
              <AppIcon :name="ICONS.action.tune" size="sm" />
              Edit rules
            </button>
            <!-- #17: descarga con calidad elegible, como en Favorites. -->
            <QualitySplitButton
              testid="playlist-download"
              title="Download playlist"
              button-class="btn btn--compact btn--secondary target-min"
              @choose="openDownloadModal($event)"
            >
              <AppIcon :name="ICONS.nav.downloads" size="sm" /> Download Playlist
            </QualitySplitButton>
            <button
              v-if="canDeleteSelectedPlaylist"
              type="button"
              class="btn btn--secondary btn--compact target-min flex items-center gap-2"
              data-testid="playlist-tools-button"
              aria-haspopup="menu"
              :aria-expanded="!!playlistToolsMenu"
              @click="openPlaylistToolsMenu($event)"
            >
              <AppIcon :name="ICONS.action.tools" size="sm" />
              Tools
              <AppIcon :name="ICONS.nav.dropdown" size="xs" />
            </button>
            <!-- #888: nada se envía sin la vista previa y su confirmación. -->
            <button
              v-if="canDeleteSelectedPlaylist"
              type="button"
              class="btn btn--secondary btn--compact target-min flex items-center gap-2"
              data-testid="playlist-send-button"
              @click="openSendDialog(selectedPlaylist)"
            >
              <AppIcon :name="ICONS.sync.export" size="sm" />
              Send to account
            </button>
            <!-- #78 (ADR-0006, decisión 25): refresca solo esta playlist
                 desde su proveedor, sin barrer la cuenta. -->
            <button
              v-if="selectedConflictState?.is_remote"
              type="button"
              :disabled="isRefreshingPlaylist"
              class="btn btn--ghost btn--compact target-min"
              aria-label="Refresh from provider"
              title="Refresh this playlist from its provider"
              data-testid="playlist-refresh-button"
              @click="refreshSelectedPlaylist"
            >
              <AppIcon :name="ICONS.sync.sync" size="md" :class="{ 'animate-spin': isRefreshingPlaylist }" />
            </button>
            <button v-if="canDeleteSelectedPlaylist" type="button" class="btn btn--ghost btn--compact target-min text-error hover:bg-error/10" aria-label="Delete playlist" title="Delete playlist" @click="deleteSelectedPlaylist">
              <AppIcon :name="ICONS.action.delete" size="md" />
            </button>
          </div>
        </div>

        <!-- Avisos y resultados: a todo el ancho, bajo la cabecera -->
        <div>
            <!-- #410: conflictos pendientes de esta playlist; nada se pisó -->
            <div v-if="selectedConflictReviews.length" class="mt-3" data-testid="playlist-conflict-banner">
              <ShellBanner tone="warn">
                {{ selectedConflictReviews.length }} conflict{{ selectedConflictReviews.length === 1 ? '' : 's' }} need review.
                Your local values were preserved.
                <template #actions>
                  <button
                    type="button"
                    class="btn btn--secondary btn--compact target-min text-xs"
                    @click="showConflictReviewsDialog = true"
                  >
                    Review conflicts
                  </button>
                </template>
              </ShellBanner>
            </div>

            <!-- #75: casi duplicados; solo se fusionan con una decisión manual -->
            <div v-if="pendingDuplicates.length" class="mt-3" data-testid="playlist-duplicate-banner">
              <ShellBanner tone="info">
                {{ pendingDuplicates.length === 1
                  ? `Possible duplicate of “${pendingDuplicates[0].other_playlist_name}”.`
                  : `${pendingDuplicates.length} possible duplicates.` }}
                Nothing was merged.
                <template #actions>
                  <button
                    type="button"
                    data-testid="playlist-duplicate-review-button"
                    class="btn btn--secondary btn--compact target-min text-xs"
                    @click="showDuplicatesDialog = true"
                  >
                    Review and merge
                  </button>
                </template>
              </ShellBanner>
            </div>
            <button
              v-else-if="playlistDuplicates.length"
              type="button"
              data-testid="playlist-merged-duplicates-button"
              class="btn btn--ghost btn--compact target-min mt-3 text-xs text-ink-2 flex items-center gap-1"
              @click="showDuplicatesDialog = true"
            >
              <AppIcon :name="ICONS.sync.route" size="sm" />
              Merged with {{ playlistDuplicates.length }} near-duplicate{{ playlistDuplicates.length === 1 ? '' : 's' }}
            </button>

            <!-- S201: Download Playlist result banner -->
            <div v-if="downloadResult" class="mt-3 p-3 rounded-lg border border-line bg-elevated text-sm">
              <!-- Mode A: M3U export -->
              <template v-if="downloadResult.mode === 'm3u'">
                <div class="flex items-center justify-between gap-2">
                  <span class="select-text text-ink">
                    M3U exported · {{ downloadResult.verified }}/{{ downloadResult.total }} tracks verified<template v-if="downloadResult.filePath"> → {{ downloadResult.filePath }}</template>
                  </span>
                  <span class="flex items-center gap-1 shrink-0">
                    <button
                      v-if="downloadResult.missing.length"
                      type="button"
                      class="btn btn--secondary btn--compact target-min text-xs text-accent-ink flex items-center gap-1"
                      @click="showMissingDetails = !showMissingDetails"
                    >
                      <AppIcon :name="showMissingDetails ? ICONS.nav.less : ICONS.nav.expand" size="sm" />
                      Missing ({{ downloadResult.missing.length }})
                    </button>
                    <button type="button" class="btn btn--ghost btn--compact target-min p-1 text-ink-2" aria-label="Close" @click="downloadResult = null">
                      <AppIcon :name="ICONS.nav.close" size="sm" />
                    </button>
                  </span>
                </div>
                <div v-if="showMissingDetails && downloadResult.missing.length" class="mt-2 pt-2 border-t border-line max-h-40 overflow-y-auto custom-scrollbar">
                  <ul class="space-y-1">
                    <li v-for="m in downloadResult.missing" :key="m.track_id" class="flex items-center justify-between gap-2 text-xs">
                      <span class="truncate text-ink-2">{{ m.title }}<template v-if="m.artist_name"> — {{ m.artist_name }}</template></span>
                      <AppBadge :tone="m.reason === 'sin_archivo_local' ? 'neutral' : 'warn'" class="shrink-0">
                        {{ missingReasonLabel(m.reason) }}
                      </AppBadge>
                    </li>
                  </ul>
                </div>
              </template>
              <!-- Mode B: queue engine summary -->
              <template v-else>
                <div class="flex items-center justify-between gap-2">
                  <span class="text-ink">
                    Download queue: {{ downloadResult.enqueued }} queued<template v-if="downloadResult.deduplicated !== undefined"> · {{ downloadResult.deduplicated }} already downloaded or queued</template><template v-if="downloadResult.skipped > 0"> · {{ downloadResult.skipped }} skipped<template v-if="downloadResult.skipReason"> ({{ downloadResult.skipReason }})</template></template>.
                  </span>
                  <button type="button" class="btn btn--ghost btn--compact target-min p-1 text-ink-2 shrink-0" aria-label="Close" @click="downloadResult = null">
                    <AppIcon :name="ICONS.nav.close" size="sm" />
                  </button>
                </div>
              </template>
            </div>

            <!-- #422, #888: cuentas con copia y si les faltan cambios locales.
                 Nada de aquí escribe en el servicio: «Review and send» abre la
                 vista previa. -->
            <section
              v-if="selectedPushState?.sources.length"
              data-testid="playlist-push-panel"
              class="mt-3"
            >
              <button
                type="button"
                data-testid="playlist-push-summary"
                class="target-min w-full flex items-center gap-2 px-3 py-1 rounded-lg border border-line-control bg-elevated text-xs text-left hover:border-line-hover focus-visible:focus-ring"
                :aria-expanded="showPushDetails"
                aria-controls="playlist-push-details"
                @click="showPushDetails = !showPushDetails"
              >
                <AppIcon :name="ICONS.sync.synced" size="sm" class="shrink-0" />
                <span class="font-medium text-ink shrink-0">Copies in your accounts</span>
                <span data-testid="playlist-push-summary-status" class="flex-1 min-w-0 truncate" :class="pushSummary.tone" :title="pushSummary.text">{{ pushSummary.text }}</span>
                <AppBadge v-if="selectedPushState.read_only" tone="warn" class="shrink-0" data-testid="playlist-push-readonly-badge">Read-only</AppBadge>
                <AppIcon :name="showPushDetails ? ICONS.nav.less : ICONS.nav.expand" size="sm" class="shrink-0" />
              </button>

              <div
                v-show="showPushDetails"
                id="playlist-push-details"
                data-testid="playlist-push-details"
                class="mt-2 p-3 rounded-lg border border-line bg-elevated"
              >
                <div class="flex items-start justify-between gap-3">
                  <p class="min-w-0 text-xs text-ink-2">
                    Syncify only changes them when you review and send.
                  </p>
                  <label
                    v-if="selectedPushState.is_remote && !selectedPushState.read_only"
                    class="flex items-center gap-2 min-h-6 text-xs text-ink shrink-0 cursor-pointer"
                    title="Marks the accounts that don't have your latest changes. It never sends them."
                  >
                    <input
                      type="checkbox"
                      data-testid="playlist-push-toggle"
                      class="h-4 w-4 accent-accent"
                      :checked="selectedPushState.playlist_mode === 'push'"
                      :disabled="isSavingPush"
                      @change="onPlaylistPushToggle"
                    >
                    Flag unsent changes:
                    <span data-testid="playlist-push-mode">{{ selectedPushState.playlist_mode === 'push' ? 'On' : 'Off' }}</span>
                  </label>
                </div>

                <div
                  v-if="selectedPushState.read_only"
                  data-testid="playlist-push-readonly"
                  class="mt-3"
                >
                  <ShellBanner tone="warn">
                    Provider wins is read-only: every sync replaces this playlist with the
                    provider's copy, so your changes can't be sent back. Change Conflict mode to
                    Editable or Local wins to send them.
                  </ShellBanner>
                </div>

                <div class="mt-3 space-y-2">
                  <div
                    v-for="source in selectedPushState.sources"
                    :key="source.account_id"
                    :data-testid="`playlist-push-source-${source.account_id}`"
                    class="flex flex-wrap items-start justify-between gap-3 rounded-lg bg-surface border border-line px-3 py-2"
                  >
                    <div class="min-w-0 flex-1">
                      <p class="text-xs font-medium text-ink truncate">
                        {{ formatPlaylistServiceName(source.service_name) }} · {{ source.account_label }}
                      </p>
                      <p class="text-xs mt-0.5">
                        <span :class="pushStatusClass(source.status)" :data-testid="`playlist-push-source-status-${source.account_id}`">
                          {{ pushStatusText(source) }}
                        </span>
                      </p>
                      <ErrorMessage
                        v-if="source.last_error"
                        :data-testid="`playlist-push-source-error-${source.account_id}`"
                        class="mt-1"
                        variant="inline"
                        :title="source.orphaned ? 'This copy is no longer on the service' : 'The last send failed'"
                        :message="source.last_error"
                      />
                    </div>
                    <div class="flex items-center gap-3 shrink-0">
                      <label
                        v-if="source.linked && !selectedPushState.read_only"
                        class="flex items-center gap-2 min-h-6 text-xs text-ink-2 cursor-pointer"
                        title="Flag unsent changes for this account"
                      >
                        <input
                          type="checkbox"
                          :data-testid="`playlist-push-source-toggle-${source.account_id}`"
                          class="h-4 w-4 accent-accent"
                          :checked="source.push_mode === 'push'"
                          :disabled="isSavingPush"
                          @change="onSourcePushToggle(source, $event)"
                        >
                        {{ source.push_mode === 'push' ? 'On' : 'Off' }}
                      </label>
                      <button
                        v-if="!(source.linked && selectedPushState.read_only)"
                        type="button"
                        :data-testid="`playlist-push-review-${source.account_id}`"
                        class="btn btn--secondary btn--compact target-min text-xs"
                        @click="openSendDialog(selectedPlaylist, source.account_id)"
                      >
                        Review and send
                      </button>
                    </div>
                  </div>
                </div>
              </div>
            </section>
        </div>
      </div>
      
      <!-- Track List -->
      <div v-if="selectedPlaylist" class="flex-1 min-h-0 flex flex-col">
        <SelectionBar
          :count="selectedTracks.length"
          :label="`${selectedTracks.length} track${selectedTracks.length !== 1 ? 's' : ''} selected`"
          clear-label="Clear selection"
          testid="playlist-selection-bar"
          class="mx-4 my-2 shrink-0"
          @clear="clearSelectedTracks"
        >
          <template #actions>
            <button type="button" class="btn btn--secondary btn--compact target-min text-xs" data-testid="playlist-selection-play" @click="playSelectedTracks">
              <AppIcon :name="ICONS.media.play" size="sm" /> Play
            </button>
            <button type="button" class="btn btn--secondary btn--compact target-min text-xs" data-testid="playlist-selection-queue" @click="queueSelectedTracks">
              <AppIcon :name="ICONS.library.queue" size="sm" /> Add to queue
            </button>
            <button type="button" class="btn btn--secondary btn--compact target-min text-xs" data-testid="playlist-selection-download" @click="downloadSelectedTracks">
              <AppIcon :name="ICONS.nav.downloads" size="sm" /> Download
            </button>
            <button
              v-if="canMutateSelectedPlaylist"
              type="button"
              class="btn btn--ghost btn--compact target-min text-xs text-error hover:bg-error/10"
              data-testid="playlist-selection-remove"
              @click="removeSelectedTracks"
            >
              <AppIcon :name="ICONS.action.remove" size="sm" /> Remove
            </button>
          </template>
        </SelectionBar>
        <!-- View-only sort banner -->
        <div
          v-if="activeTrackSort"
          data-testid="playlist-sort-banner"
          class="shrink-0 bg-accent-soft/60 border-b border-line px-4 py-2 flex flex-wrap items-center justify-between gap-2 text-xs"
        >
          <div class="flex items-center gap-2 min-w-0">
            <AppIcon
              :name="activeTrackSort.direction === 'asc' ? ICONS.nav.sortAscending : ICONS.nav.sortDescending"
              size="sm"
              class="text-accent-ink shrink-0"
            />
            <span class="text-ink font-medium">{{ activeTrackSortLabel }}</span>
            <span class="text-ink-2">View-only sort — saved playlist order is unchanged.</span>
          </div>
          <div class="flex items-center gap-2 shrink-0">
            <button
              v-if="canMutateSelectedPlaylist"
              type="button"
              class="btn btn--primary btn--compact text-xs"
              :disabled="isSortingPlaylist"
              data-testid="playlist-sort-save-order"
              @click="saveActiveTrackSort"
            >
              Save current order
            </button>
            <button
              type="button"
              class="btn btn--secondary btn--compact text-xs"
              :disabled="isSortingPlaylist"
              data-testid="playlist-sort-reset-order"
              @click="resetViewTrackSort"
            >
              Reset to saved order
            </button>
          </div>
        </div>
        <!-- Track Table Header -->
        <div class="pl-track-header shrink-0 bg-lowest/60 border-b border-line px-4 py-2 flex items-center text-label-sm font-semibold text-ink-3 uppercase tracking-wider">
          <div class="pl-col-index w-10">#</div>
          <div class="pl-col-art w-12"></div>
          <div class="flex-1 min-w-0 overflow-hidden pr-2 flex items-center gap-2">
            <button
              type="button"
              class="inline-flex items-center gap-1 text-xs uppercase tracking-wider hover:text-ink transition-colors shrink-0"
              :class="activeTrackSort?.by === 'title' ? 'text-ink' : ''"
              :disabled="isSortingPlaylist"
              :aria-pressed="activeTrackSort?.by === 'title'"
              :aria-label="trackSortAriaLabel('title', 'Title')"
              data-testid="playlist-sort-title"
              @click="toggleViewTrackSort('title')"
            >
              Title
              <AppIcon
                v-if="activeTrackSort?.by === 'title'"
                :name="activeTrackSort.direction === 'asc' ? ICONS.nav.sortAscending : ICONS.nav.sortDescending"
                size="xs"
                data-testid="playlist-sort-arrow-title"
              />
            </button>
            <span class="text-ink-3 select-none shrink-0" aria-hidden="true">/</span>
            <button
              type="button"
              class="inline-flex items-center gap-1 text-xs uppercase tracking-wider hover:text-ink transition-colors truncate"
              :class="activeTrackSort?.by === 'artist' ? 'text-ink' : 'text-ink-3'"
              :disabled="isSortingPlaylist"
              :aria-pressed="activeTrackSort?.by === 'artist'"
              :aria-label="trackSortAriaLabel('artist', 'Artist')"
              data-testid="playlist-sort-artist"
              @click="toggleViewTrackSort('artist')"
            >
              Artist
              <AppIcon
                v-if="activeTrackSort?.by === 'artist'"
                :name="activeTrackSort.direction === 'asc' ? ICONS.nav.sortAscending : ICONS.nav.sortDescending"
                size="xs"
                data-testid="playlist-sort-arrow-artist"
              />
            </button>
          </div>
          <div class="pl-col-album w-40 shrink-0">
            <button
              type="button"
              class="inline-flex items-center gap-1 text-xs uppercase tracking-wider hover:text-ink transition-colors"
              :class="activeTrackSort?.by === 'album' ? 'text-ink' : ''"
              :disabled="isSortingPlaylist"
              :aria-pressed="activeTrackSort?.by === 'album'"
              :aria-label="trackSortAriaLabel('album', 'Album')"
              data-testid="playlist-sort-album"
              @click="toggleViewTrackSort('album')"
            >
              Album
              <AppIcon
                v-if="activeTrackSort?.by === 'album'"
                :name="activeTrackSort.direction === 'asc' ? ICONS.nav.sortAscending : ICONS.nav.sortDescending"
                size="xs"
                data-testid="playlist-sort-arrow-album"
              />
            </button>
          </div>
          <div class="pl-col-added w-32">
            <button
              type="button"
              class="inline-flex items-center gap-1 text-xs uppercase tracking-wider hover:text-ink transition-colors"
              :class="activeTrackSort?.by === 'added_at' ? 'text-ink' : ''"
              :disabled="isSortingPlaylist"
              :aria-pressed="activeTrackSort?.by === 'added_at'"
              :aria-label="trackSortAriaLabel('added_at', 'Added')"
              data-testid="playlist-sort-added"
              @click="toggleViewTrackSort('added_at')"
            >
              Added
              <AppIcon
                v-if="activeTrackSort?.by === 'added_at'"
                :name="activeTrackSort.direction === 'asc' ? ICONS.nav.sortAscending : ICONS.nav.sortDescending"
                size="xs"
                data-testid="playlist-sort-arrow-added_at"
              />
            </button>
          </div>
          <div class="pl-col-dl w-10"></div>
          <div class="w-8"></div>
          <div class="pl-col-duration w-20 text-right">
            <button
              type="button"
              class="inline-flex items-center justify-end gap-1 text-xs uppercase tracking-wider hover:text-ink transition-colors ml-auto"
              :class="activeTrackSort?.by === 'duration' ? 'text-ink' : ''"
              :disabled="isSortingPlaylist"
              :aria-pressed="activeTrackSort?.by === 'duration'"
              :aria-label="trackSortAriaLabel('duration', 'Duration')"
              data-testid="playlist-sort-duration"
              @click="toggleViewTrackSort('duration')"
            >
              <AppIcon
                v-if="activeTrackSort?.by === 'duration'"
                :name="activeTrackSort.direction === 'asc' ? ICONS.nav.sortAscending : ICONS.nav.sortDescending"
                size="xs"
                data-testid="playlist-sort-arrow-duration"
              />
              Duration
            </button>
          </div>
          <div :class="['pl-col-actions flex items-center justify-end', canMutateSelectedPlaylist ? 'w-28' : 'w-10']">
            <button
              v-if="canMutateSelectedPlaylist"
              type="button"
              class="inline-flex items-center gap-1 px-2 py-1 rounded hover:text-ink hover:bg-hover transition-colors"
              :disabled="isSortingPlaylist || playlistTotal < 2"
              aria-label="Shuffle track order"
              title="Shuffle track order"
              data-testid="playlist-sort-shuffle"
              @click="shuffleSelectedPlaylistTracks"
            >
              <AppIcon :name="ICONS.media.shuffle" size="xs" />
            </button>
          </div>
        </div>
        <div
          class="sr-only"
          role="status"
          aria-live="polite"
          aria-atomic="true"
          data-testid="playlist-reorder-status"
        >
          {{ playlistReorderStatus }}
        </div>

        <div
          ref="playlistTracksContainer"
          data-testid="playlist-tracks-scroller"
          class="flex-1 min-h-0 overflow-y-auto custom-scrollbar relative"
          style="contain: strict;"
          @scroll="handlePlaylistTracksScroll"
        >
          <!-- Loading: until tracks arrive we cannot claim the list is empty -->
          <div v-if="isLoading" class="py-2" data-testid="playlist-tracks-loading">
            <SkeletonRows :count="10" label="Loading tracks…" />
          </div>

          <!-- Error: a load failure is not an empty playlist -->
          <div v-else-if="tracksError" class="min-h-full flex items-center justify-center py-16 px-6" data-testid="playlist-tracks-error">
            <ErrorMessage title="Could not load tracks" :message="tracksError" retry-label="Try Again" @retry="loadPlaylistTracks" />
          </div>

          <!-- Empty Playlist -->
          <div v-else-if="!playlistTracks.length" class="min-h-full flex items-center justify-center py-16" data-testid="playlist-tracks-empty">
            <EmptyState
              :icon="ICONS.media.track"
              title="This playlist is empty"
              :hint="emptyTracksHint"
              :action-label="canMutateSelectedPlaylist ? 'Add Tracks' : undefined"
              @action="openAddTracks"
            />
          </div>

          <template v-else>
            <div :style="{ height: totalPlaylistTracksHeight + 'px', position: 'relative', width: '100%' }">
              <div :style="{ transform: `translateY(${virtualOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }">
                <div
                  v-for="(track, index) in visiblePlaylistTracks"
                  :key="track.rowKey"
                  :data-track-id="track.id"
                  :data-row-key="track.rowKey"
                  :style="{ height: playlistRowHeight + 'px' }"
                  class="track-row px-4 flex items-center group cursor-pointer box-border border-b border-line/60 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent"
                  :class="[density === 'compact' ? 'py-0.5' : 'py-2', selectedTracks.includes(track.id) ? 'bg-accent-soft' : 'hover:bg-elevated/60', { 'is-now-playing': player.current?.value?.id === track.id }]"
                  :aria-current="player.current?.value?.id === track.id ? 'true' : undefined"
                  :aria-keyshortcuts="canMutateSelectedPlaylist && !activeTrackSort ? 'Alt+ArrowUp Alt+ArrowDown' : undefined"
                  tabindex="0"
                  :draggable="canMutateSelectedPlaylist && !activeTrackSort"
                  :title="canMutateSelectedPlaylist && activeTrackSort ? SORT_REORDER_DISABLED_TOOLTIP : undefined"
                  @keydown="onTrackRowKeydown($event, virtualStartIndex + index)"
                  @click="handleTrackRowClick(track, $event)"
                  @dblclick="playFromTrack(track)"
                  @dragstart="onTrackDragStart($event, track, virtualStartIndex + index)"
                  @dragover.prevent
                  @drop="onTrackDrop($event, virtualStartIndex + index)"
                  @contextmenu.prevent="trackMenuAt = { x: $event.clientX, y: $event.clientY, track }"
                >
                  <!-- Index / Play -->
                  <div class="pl-col-index pl-row-index w-10 font-mono text-xs text-ink-3 tabular-nums group-hover:hidden">{{ virtualStartIndex + index + 1 }}</div>
                  <div class="pl-col-index pl-row-play w-10 hidden group-hover:block">
                    <button type="button" :disabled="isPlaylistPlaybackBusy" class="btn btn--ghost btn--compact target-min p-1 text-accent-ink" :aria-label="formatActionLabel('Play track', track.title)" @click.stop="playFromTrack(track)">
                      <AppIcon :name="ICONS.media.play" size="sm" />
                    </button>
                  </div>

                  <!-- Album Art -->
                  <div class="pl-col-art w-12 pr-3">
                    <TrackCover
                      :src="track.albumArt"
                      :item-id="track.id"
                      :alt="track.album || track.title"
                      :size-class="density === 'compact' ? 'w-7 h-7' : 'w-10 h-10'"
                    />
                  </div>

                  <!-- Title & Artist -->
                  <div class="flex-1 min-w-0 leading-tight">
                    <p class="text-sm font-medium text-ink flex items-center gap-1 min-w-0">
                      <span class="truncate" data-testid="playlist-track-title">{{ track.title }}</span>
                      <ExplicitBadge :explicit="track.explicit" data-testid="playlist-track-explicit" />
                    </p>
                    <p class="text-xs text-ink-2 truncate">{{ track.artist }}</p>
                  </div>

                  <!-- Album -->
                  <div class="pl-col-album w-40 text-sm text-ink-2 truncate">{{ track.album }}</div>

                  <!-- Added Date -->
                  <div class="pl-col-added w-32 text-xs text-ink-2 tabular-nums">{{ track.addedDate }}</div>

                  <!-- Download status -->
                  <div
                    class="pl-col-dl w-10 flex justify-center"
                    :data-download-status="track.download_status"
                    data-testid="playlist-track-download-status"
                  >
                    <span
                      v-if="downloadStatusIndicator(track.download_status)"
                      role="img"
                      :title="downloadStatusIndicator(track.download_status)!.label"
                      :aria-label="downloadStatusIndicator(track.download_status)!.label"
                    >
                      <AppIcon
                        :name="downloadStatusIndicator(track.download_status)!.icon"
                        size="sm"
                        :class="downloadStatusIndicator(track.download_status)!.tone"
                      />
                    </span>
                    <span v-else class="text-xs text-ink-3" title="Not downloaded">—</span>
                  </div>

                  <div class="w-8 flex justify-center">
                    <FavoriteButton :id="Number(track.id)" :name="track.title" size="sm" />
                  </div>

                  <!-- Duration -->
                  <div class="pl-col-duration w-20 text-right font-mono text-xs text-ink-2 tabular-nums">{{ track.duration }}</div>

                  <!-- Actions (S194: fixed, always visible) -->
                  <div :class="['pl-col-actions flex items-center justify-end gap-1', canMutateSelectedPlaylist ? 'w-28' : 'w-10']">
                    <ReorderControls
                      v-if="canMutateSelectedPlaylist"
                      :item-label="track.title"
                      :disable-prev="virtualStartIndex + index === 0"
                      :disable-next="virtualStartIndex + index >= Math.max(playlistTotal, playlistTracks.length) - 1"
                      :disabled="isReorderingTracks || !!activeTrackSort"
                      :disabled-reason="activeTrackSort ? SORT_REORDER_DISABLED_TOOLTIP : undefined"
                      @move-prev="moveTrackByDelta(virtualStartIndex + index, -1, 'prev')"
                      @move-next="moveTrackByDelta(virtualStartIndex + index, 1, 'next')"
                    />
                    <button v-if="canMutateSelectedPlaylist" type="button" class="btn btn--ghost btn--compact target-min p-1 text-error hover:bg-error/10" :aria-label="`Remove ${track.title} from playlist`" title="Remove from playlist" @click.stop="removeTrack(track)">
                      <AppIcon :name="ICONS.action.remove" size="md" />
                    </button>
                  </div>
                </div>
              </div>

              <div
                v-if="playlistFooterHeight > 0"
                class="absolute left-0 right-0 flex items-center justify-center gap-2 px-4 text-sm text-ink-2"
                :style="{ top: playlistTracks.length * playlistRowHeight + 'px', height: PLAYLIST_FOOTER_HEIGHT + 'px' }"
              >
                <div v-if="isLoadingMore" class="flex items-center gap-2" data-testid="playlist-tracks-loading-more">
                  <AppIcon :name="ICONS.status.loading" size="md" class="animate-spin" />
                  Loading more tracks…
                </div>
                <div v-else-if="tracksLoadMoreError" class="flex items-center gap-2 min-w-0" data-testid="playlist-tracks-load-more-error">
                  <span class="select-text truncate">{{ tracksLoadMoreError }}</span>
                  <button type="button" class="btn btn--secondary btn--compact target-min shrink-0 text-xs text-accent-ink" @click="loadMorePlaylistTracks">
                    Retry
                  </button>
                </div>
                <div v-else-if="!hasMoreTracks">
                  Showing all {{ playlistTotal.toLocaleString() }} tracks
                </div>
              </div>
            </div>
          </template>
        </div>
      </div>
    </div>
    
    <!-- Create Playlist Modal -->
    <BaseModal v-model:open="showCreateModal" title="Create Playlist" size="sm">
      <div class="space-y-4">
        <div>
          <label class="form-label" for="new-playlist-name">Name</label>
          <input
            id="new-playlist-name"
            v-model="newPlaylist.name"
            type="text"
            placeholder="My Playlist"
            class="form-field"
            data-autofocus
          >
        </div>
        <div>
          <label class="form-label" for="new-playlist-description">Description (optional)</label>
          <textarea
            id="new-playlist-description"
            v-model="newPlaylist.description"
            rows="3"
            placeholder="Add a description..."
            class="form-field"
          ></textarea>
        </div>
        <label class="form-check">
          <input v-model="newPlaylist.public" type="checkbox">
          <span>Make playlist public</span>
        </label>
      </div>
      <template #footer="{ close }">
        <button type="button" class="btn btn--secondary" @click="close">Cancel</button>
        <button type="button" class="btn btn--primary" data-testid="create-playlist-submit" :disabled="isCreatingPlaylist" @click="createPlaylist">{{ isCreatingPlaylist ? 'Creating…' : 'Create' }}</button>
      </template>
    </BaseModal>

    <!-- Smart Playlist Modal (builder v2, #430) -->
    <BaseModal
      :open="showSmartModal"
      :title="smartEditingPlaylist ? 'Edit Smart Playlist' : 'Create Smart Playlist'"
      subtitle="Groups combine with AND/OR. The preview evaluates exactly the rules that get saved."
      size="xl"
      close-label="Close"
      :persistent="isSavingSmartPlaylist || isSmartPlaylistDirty"
      @close="closeSmartBuilder"
      @dismiss-attempt="closeSmartBuilder"
    >
      <div class="space-y-4">
        <div>
          <label class="form-label" for="smart-playlist-name">Name</label>
          <input
            id="smart-playlist-name"
            v-model="smartPlaylistName"
            type="text"
            placeholder="Smart Playlist"
            class="form-field"
            data-testid="smart-playlist-name"
            data-autofocus
          >
        </div>

        <SmartPlaylistBuilder v-model="smartRulesDocument" />
      </div>
      <template #footer>
        <span
          v-if="isSmartPlaylistDirty"
          data-testid="smart-playlist-unsaved-indicator"
          class="inline-flex items-center gap-2 text-xs font-medium text-warn mr-auto"
        >
          <span class="w-1.5 h-1.5 rounded-full bg-warn" aria-hidden="true"></span>
          Unsaved changes
        </span>
        <button type="button" class="btn btn--secondary" @click="closeSmartBuilder">Cancel</button>
        <button
          type="button"
          :disabled="isSavingSmartPlaylist"
          class="btn btn--primary"
          data-testid="smart-playlist-save"
          @click="saveSmartPlaylist"
        >
          {{ isSavingSmartPlaylist ? 'Saving…' : smartEditingPlaylist ? 'Save changes' : 'Create' }}
        </button>
      </template>
    </BaseModal>

    <!-- Import Playlist Modal -->
    <BaseModal v-model:open="showImportModal" title="Import Playlist" size="sm" :persistent="isImporting">
      <div>
        <label class="form-label" for="import-playlist-url">Playlist URL</label>
        <input
          id="import-playlist-url"
          v-model="importUrl"
          type="url"
          placeholder="https://open.spotify.com/playlist/..."
          class="form-field"
          data-autofocus
        >
        <p class="form-hint">Imports only this Spotify, Qobuz, Tidal or Deezer playlist. It has to be in the library of one of your connected accounts; for Tidal, a playlist you created.</p>
        <p class="form-hint">A Tidal mix link imports only that mix. Import it again to update it.</p>
        <template v-if="importAccounts.length > 1 && !isTidalMixUrl(importUrl)">
          <label class="form-label mt-3" for="import-playlist-account">Account</label>
          <select
            id="import-playlist-account"
            v-model="importAccountId"
            class="form-field"
            data-testid="import-playlist-account"
          >
            <option :value="null">Whichever account has it</option>
            <option v-for="account in importAccounts" :key="account.id" :value="account.id">
              {{ account.display_name || account.email || `Account ${account.id}` }}
            </option>
          </select>
        </template>
      </div>
      <template #footer="{ close }">
        <button type="button" class="btn btn--secondary" :disabled="isImporting" @click="close">Cancel</button>
        <button type="button" :disabled="isImporting" class="btn btn--primary" @click="importPlaylist">
          {{ isImporting ? 'Importing…' : 'Import' }}
        </button>
      </template>
    </BaseModal>

    <!-- S201: Download Playlist Modal — two modes -->
    <BaseModal
      :open="showDownloadModal"
      title="Download Playlist"
      :subtitle="selectedPlaylist?.name"
      :persistent="isDownloadBusy"
      @close="closeDownloadModal"
    >
      <div class="space-y-3">
        <!-- Mode A -->
        <button
          type="button"
          :disabled="isDownloadBusy"
          class="choice-card flex gap-3"
          @click="downloadExistingAsM3u"
        >
          <AppIcon :name="ICONS.action.save" class="text-accent mt-1" />
          <span>
            <span class="block text-sm font-medium text-ink">Only the ones I already have</span>
            <span class="block text-xs text-ink-2 mt-1">Exports an .m3u file with only the tracks whose local file exists on your disk. Downloads nothing new.</span>
          </span>
        </button>
        <!-- Mode B -->
        <button
          type="button"
          :disabled="isDownloadBusy"
          class="choice-card flex gap-3"
          @click="downloadMissingTracks"
        >
          <AppIcon :name="ICONS.action.cloudDownload" class="text-accent mt-1" />
          <span>
            <span class="block text-sm font-medium text-ink">Download missing tracks</span>
            <span class="block text-xs text-ink-2 mt-1">Queues only the tracks you don't have yet in the regular download queue. Requires a connection.</span>
          </span>
        </button>
        <p v-if="isDownloadBusy" class="text-xs text-ink-2 flex items-center gap-2" role="status">
          <AppIcon :name="ICONS.status.loading" size="sm" class="animate-spin" />
          Processing…
        </p>
      </div>
      <template #footer>
        <button type="button" class="btn btn--secondary" :disabled="isDownloadBusy" @click="closeDownloadModal">Close</button>
      </template>
    </BaseModal>

    <!-- Portable Track List Export Modal (CSV / JSON / TXT) -->
    <BaseModal
      :open="showExportModal"
      title="Export Track List"
      :subtitle="exportTargetPlaylist?.name ?? selectedPlaylist?.name"
      :persistent="isExportingFile"
      @close="closeExportModal"
    >
      <div class="space-y-4">
        <p class="text-xs text-ink-2">
          Export <span class="text-ink font-medium">{{ exportTargetPlaylist?.name ?? selectedPlaylist?.name }}</span>
          as a portable track list without needing local audio files.
        </p>
        <div class="rounded-xl border border-line bg-elevated p-3 flex gap-3" data-testid="portable-playlist-export">
          <AppIcon :name="ICONS.sync.export" class="text-accent-ink mt-1 shrink-0" />
          <div class="min-w-0 flex-1">
            <span class="block text-sm font-medium text-ink">Choose export format</span>
            <span class="block text-xs text-ink-2 mt-1">Exports all playlist tracks in saved order as CSV, JSON, or TXT.</span>
            <div class="mt-3 flex flex-wrap gap-2">
              <button
                type="button"
                data-testid="export-playlist-csv"
                :disabled="isExportingFile"
                class="btn btn--secondary btn--compact text-xs"
                @click="exportPlaylistAs('csv')"
              >
                Export CSV
              </button>
              <button
                type="button"
                data-testid="export-playlist-json"
                :disabled="isExportingFile"
                class="btn btn--secondary btn--compact text-xs"
                @click="exportPlaylistAs('json')"
              >
                Export JSON
              </button>
              <button
                type="button"
                data-testid="export-playlist-txt"
                :disabled="isExportingFile"
                class="btn btn--secondary btn--compact text-xs"
                @click="exportPlaylistAs('txt')"
              >
                Export TXT
              </button>
            </div>
          </div>
        </div>
        <p v-if="isExportingFile" class="text-xs text-ink-2 flex items-center gap-2" role="status">
          <AppIcon :name="ICONS.status.loading" size="sm" class="animate-spin" />
          Exporting…
        </p>
      </div>
      <template #footer>
        <button type="button" class="btn btn--secondary" :disabled="isExportingFile" @click="closeExportModal">Close</button>
      </template>
    </BaseModal>

    <AddTracksDialog
      :open="showAddTracks"
      :playlist-name="selectedPlaylist?.name ?? ''"
      :busy="isAddingTracks"
      @add="addTracks"
      @close="showAddTracks = false"
    />

    <!-- Playlist options menu (central ContextMenu registry — C-38) -->
    <ContextMenu
      :open="!!playlistMenu"
      :x="playlistMenu?.x ?? 0"
      :y="playlistMenu?.y ?? 0"
      :items="playlistOptionsItems"
      testid-prefix="playlist-options"
      @close="closePlaylistMenu"
    />

    <!-- Playlist tools toolbar menu -->
    <ContextMenu
      :open="!!playlistToolsMenu"
      :x="playlistToolsMenu?.x ?? 0"
      :y="playlistToolsMenu?.y ?? 0"
      :items="playlistToolsItems"
      testid-prefix="playlist-tools"
      @close="closePlaylistToolsMenu"
    />

    <!-- Merge Playlists Modal -->
    <BaseModal
      v-model:open="showMergeModal"
      title="Merge Playlists"
      subtitle="Append tracks into an existing playlist or join multiple playlists into a new one."
      size="md"
      :persistent="isMergingPlaylists"
    >
      <div class="space-y-4" data-testid="merge-playlists-modal">
        <div class="flex gap-2" role="group" aria-label="Merge mode">
          <button
            type="button"
            class="btn btn--compact flex-1"
            :class="mergeMode === 'append' ? 'btn--primary' : 'btn--secondary'"
            :disabled="!canAppendToMergeAnchor"
            :aria-pressed="mergeMode === 'append'"
            data-testid="merge-mode-append"
            @click="setMergeMode('append')"
          >
            Append to {{ mergeAnchorPlaylist?.name || 'playlist' }}
          </button>
          <button
            type="button"
            class="btn btn--compact flex-1"
            :class="mergeMode === 'join' ? 'btn--primary' : 'btn--secondary'"
            :aria-pressed="mergeMode === 'join'"
            data-testid="merge-mode-join"
            @click="setMergeMode('join')"
          >
            Join into new playlist
          </button>
        </div>

        <div v-if="mergeMode === 'join'">
          <label class="form-label" for="merge-new-name">New playlist name</label>
          <input
            id="merge-new-name"
            v-model="mergeNewName"
            type="text"
            placeholder="Merged Playlist"
            class="form-field"
            data-testid="merge-new-name"
          >
        </div>

        <fieldset class="border-0 p-0 m-0 min-w-0">
          <legend class="form-label p-0">
            {{ mergeMode === 'append' ? 'Select playlists to append' : 'Select playlists to join (at least 2)' }}
          </legend>
          <div class="max-h-56 overflow-y-auto custom-scrollbar border border-line rounded-lg divide-y divide-line">
            <label
              v-for="pl in mergeCandidatePlaylists"
              :key="pl.id"
              class="flex items-center gap-3 px-3 py-2 cursor-pointer hover:bg-hover text-sm"
            >
              <input
                type="checkbox"
                class="rounded border-line-control"
                :checked="mergeSourceIds.includes(pl.id)"
                :data-testid="`merge-source-${pl.id}`"
                @change="toggleMergeSource(pl.id)"
              >
              <span class="flex-1 truncate text-ink">{{ pl.name }}</span>
              <span class="text-xs text-ink-3">{{ pl.track_count ?? 0 }} tracks</span>
            </label>
            <div v-if="!mergeCandidatePlaylists.length" class="px-3 py-4 text-xs text-ink-3 text-center">
              No other playlists available.
            </div>
          </div>
        </fieldset>

        <label class="flex items-center gap-2 text-sm text-ink cursor-pointer">
          <input
            v-model="mergeDeduplicate"
            type="checkbox"
            class="rounded border-line-control"
            data-testid="merge-deduplicate"
          >
          Skip duplicate tracks
        </label>
      </div>
      <template #footer="{ close }">
        <button type="button" class="btn btn--secondary" :disabled="isMergingPlaylists" @click="close">Cancel</button>
        <button
          type="button"
          class="btn btn--primary"
          :disabled="isMergingPlaylists || !canSubmitMerge"
          data-testid="merge-submit"
          @click="submitMergePlaylists"
        >
          {{ isMergingPlaylists ? 'Merging…' : mergeMode === 'append' ? 'Append' : 'Join Playlists' }}
        </button>
      </template>
    </BaseModal>

    <!-- Split Playlist Modal -->
    <BaseModal
      v-model:open="showSplitModal"
      title="Split Playlist"
      :subtitle="splitTargetPlaylist ? `Split “${splitTargetPlaylist.name}” (${splitTargetTrackCount} tracks) into multiple local playlists.` : ''"
      size="sm"
      :persistent="isSplittingPlaylist"
    >
      <div class="space-y-4" data-testid="split-playlist-modal">
        <div class="flex gap-2" role="group" aria-label="Split mode">
          <button
            type="button"
            class="btn btn--compact flex-1"
            :class="splitMode === 'by_part_count' ? 'btn--primary' : 'btn--secondary'"
            :aria-pressed="splitMode === 'by_part_count'"
            data-testid="split-mode-parts"
            @click="splitMode = 'by_part_count'"
          >
            Number of parts
          </button>
          <button
            type="button"
            class="btn btn--compact flex-1"
            :class="splitMode === 'by_track_count' ? 'btn--primary' : 'btn--secondary'"
            :aria-pressed="splitMode === 'by_track_count'"
            data-testid="split-mode-tracks"
            @click="splitMode = 'by_track_count'"
          >
            Tracks per part
          </button>
        </div>

        <div>
          <label class="form-label" for="split-value">
            {{ splitMode === 'by_part_count' ? 'Number of parts' : 'Tracks per part' }}
          </label>
          <input
            id="split-value"
            v-model.number="splitValue"
            type="number"
            :min="splitMode === 'by_part_count' ? 2 : 1"
            :max="Math.max(2, splitTargetTrackCount)"
            aria-required="true"
            :aria-invalid="splitValueField.ariaInvalid.value"
            :aria-describedby="splitValueField.describedBy.value"
            :class="['form-field', { 'border-error': splitValueField.isInvalid.value }]"
            data-testid="split-value"
          >
          <div role="alert" aria-live="assertive" aria-atomic="true" data-testid="split-value-error-live">
            <p
              v-if="!canSubmitSplit"
              :id="splitValueField.errorId.value"
              class="form-hint text-error"
              data-testid="split-value-error"
            >
              {{ splitPreviewText }}
            </p>
          </div>
          <p v-if="canSubmitSplit" id="split-value-hint" class="form-hint">{{ splitPreviewText }}</p>
        </div>

        <div>
          <label class="form-label" for="split-name-prefix">Name prefix</label>
          <input
            id="split-name-prefix"
            v-model="splitNamePrefix"
            type="text"
            placeholder="Playlist name"
            class="form-field"
            data-testid="split-name-prefix"
          >
        </div>
      </div>
      <template #footer="{ close }">
        <button type="button" class="btn btn--secondary" :disabled="isSplittingPlaylist" @click="close">Cancel</button>
        <button
          type="button"
          class="btn btn--primary"
          :disabled="isSplittingPlaylist || !canSubmitSplit"
          data-testid="split-submit"
          @click="submitSplitPlaylist"
        >
          {{ isSplittingPlaylist ? 'Splitting…' : 'Split Playlist' }}
        </button>
      </template>
    </BaseModal>

    <!-- #410: primera edición local de una playlist remota -->
    <PlaylistConflictModeDialog
      :open="showConflictModeDialog"
      :playlist-name="selectedPlaylist?.name ?? ''"
      :service-name="selectedConflictState?.service_name ?? null"
      :busy="isSavingConflictMode"
      @choose="onConflictModeChosen"
      @cancel="onConflictModeCancelled"
    />

    <!-- #888: elegir cuenta, revisar y confirmar el envío -->
    <SendPlaylistDialog
      :open="!!sendTarget"
      :playlist-id="sendTarget?.id ?? null"
      :playlist-name="sendTarget?.name ?? ''"
      :account-id="sendTarget?.accountId ?? null"
      @sent="onPlaylistSent"
      @close="closeSendDialog"
      @open-accounts="openAccountsFromSend"
    />

    <!-- #75: revisión manual de casi duplicados -->
    <PlaylistDuplicatesDialog
      :open="showDuplicatesDialog"
      :candidates="playlistDuplicates"
      :busy="isResolvingDuplicate"
      @decide="onDecideDuplicate"
      @close="showDuplicatesDialog = false"
    />

    <!-- #410: revisión de conflictos en needs_review -->
    <PlaylistConflictReviewsDialog
      :open="showConflictReviewsDialog"
      :reviews="pendingConflictReviews"
      :busy="isResolvingConflict"
      :focus-id="focusedConflictId"
      @resolve="onResolveConflict"
      @close="showConflictReviewsDialog = false; focusedConflictId = null"
    />
  </div>
    <!-- #49: menú contextual central en las pistas de la playlist -->
    <ContextMenu
      :open="!!trackMenuAt"
      :x="trackMenuAt?.x ?? 0"
      :y="trackMenuAt?.y ?? 0"
      :items="playlistTrackMenu"
      testid-prefix="playlist-track-context"
      @close="trackMenuAt = null"
    />
  </div>
</template>

<script setup lang="ts">
import { getFavoriteQueueTracks } from '@/api/favorites'
import { formatActionError } from '@/composables/useActionError'
import { useFieldError } from '@/composables/useFieldError'
import FilterBar, { type FilterOption } from '@/components/ui/FilterBar.vue'
import { ICONS } from '@/design/icons'
import PageHeader from '@/components/ui/PageHeader.vue'
import QualitySplitButton from '@/components/QualitySplitButton.vue'
import ContextMenu from '@/components/ui/ContextMenu.vue'
import { playlistMenu as buildPlaylistMenu, trackMenu, type MenuItem } from '@/actions/contextMenu'
import { useEntityActions } from '@/composables/useEntityActions'
import { ExplicitBadge, SelectionBar } from '@/components/ui'
import { rangeIds } from '@/utils/rangeSelection'
import { isSelectAllShortcut } from '@/utils/selectAllShortcut'
import { toPlayerTrack as buildPlayerTrack } from '@/utils/playerTrack'
import { createQueryFeeder, PLAY_FROM_HERE_FIRST_WINDOW } from '@/composables/libraryPlayFromHere'
import type { JobQuality } from '@/utils/downloadQuality'
import AppBadge from '@/components/ui/AppBadge.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import ShellBanner from '@/components/ui/ShellBanner.vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import ReorderControls from '@/components/ui/ReorderControls.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import IconButton from '@/components/IconButton.vue'
import StretchedButton from '@/components/ui/StretchedButton.vue'
import { formatActionLabel } from '@/utils/actionLabel'
import { ref, computed, nextTick, onActivated, onDeactivated, onBeforeUnmount, onMounted, onUnmounted, watch } from 'vue'
import { normalizeText, useUnsavedChangesGuard } from '@/composables/useUnsavedChangesGuard'
import { useRouter, useRoute, type LocationQueryRaw } from 'vue-router'
import { libraryApi } from '@/api/library'
import { toolsApi } from '@/api/tools'
import {
  playlistsApi,
  exportPlaylistM3u,
  exportPlaylistFile,
  writePlaylistM3u8,
  importPlaylistUrl,
  importTidalMix,
  isTidalMixUrl,
  type MissingPlaylistFile,
  type PlaylistRefreshResult,
  type MergePlaylistsMode,
  type SplitPlaylistMode,
  type PlaylistTrackSortBy,
  type PlaylistTrackSortDirection,
} from '@/api/playlists'
import { accountsApi } from '@/api/accounts'
import { syncRunsApi } from '@/api/syncRuns'
import { enqueueDownloads, enqueueRefusal } from '@/api/downloadEnqueue'
import { defaultDownloadQuality } from '@/api/settings'
import type {
  Account,
  Playlist,
  LibraryTrack,
  LibraryPage,
  PlaylistConflictMode,
  PlaylistConflictResolution,
  PlaylistConflictReview,
  PlaylistConflictState,
  PlaylistDuplicateCandidate,
  PlaylistDuplicateDecision,
  PlaylistPushMode,
  PlaylistPushSourceState,
  PlaylistPushState,
  PlaylistPushStatus,
  PlaylistSendResult,
  SmartPlaylistRulesDocument,
} from '@/api/types'
// R13: unified in-app `confirm` dialog instead of
// `window.confirm`, which opens outside the window.
import { useToast, confirm } from '@/composables/useToast'
import { usePlayer } from '@/composables/usePlayer'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import { useVirtualWindow } from '@/composables/useVirtualWindow'
import { useDensity } from '@/composables/useDensity'
import {
  computeAdjacentIndex,
  moveItemInList,
  resolveReorderFocusTarget,
  useListReorder,
  type ReorderDirection,
} from '@/composables/useListReorder'
import { DENSITY_ROW_HEIGHTS, TOUCH_TARGET_PX } from '@/design/system'
import { vOnVisible } from '@/directives/onVisible'
import TrackCover from '@/components/TrackCover.vue'
import FavoriteButton from '@/components/FavoriteButton.vue'
import PlaylistCover from '@/components/PlaylistCover.vue'
import PlaylistConflictModeDialog from '@/components/PlaylistConflictModeDialog.vue'
import PlaylistMergedSources from '@/components/PlaylistMergedSources.vue'
import PlaylistConflictReviewsDialog from '@/components/PlaylistConflictReviewsDialog.vue'
import PlaylistDuplicatesDialog from '@/components/PlaylistDuplicatesDialog.vue'
import AddTracksDialog from '@/components/playlists/AddTracksDialog.vue'
import SendPlaylistDialog from '@/components/playlists/SendPlaylistDialog.vue'
import SmartPlaylistBuilder from '@/components/playlists/SmartPlaylistBuilder.vue'
import {
    aggregatePlaylists,
    displayPlaylistName,
    formatPlaylistServiceName,
    getPlaylistServiceKey,
    reconcilePlaylistMosaic,
    UNTITLED_PLAYLIST_NAME,
    type PlaylistMosaicCache,
    type PlaylistCoverTrack,
    type PlaylistPresentation,
  type PlaylistListItem,
} from '@/utils/playlistCatalog'
import { parseSqliteUtc } from '@/utils/statusTelemetry'
import ServiceLogo from '@/components/ui/ServiceLogo.vue'
import { formatServiceName } from '@/utils/serviceMetadata'
import { useRouteQuery } from '@/composables/useRouteQuery'
import {
    emptySmartPlaylistRules,
    hasSmartCondition,
    parseSmartPlaylistRules,
    serializeSmartPlaylistRules,
} from '@/utils/smartPlaylistRules'

/** Synthetic Favorites entry ID: it does not exist in the `playlists` table. */
const FAVORITES_PLAYLIST_ID = -1

const toast = useToast()
const eventBus = useEventBus()
const player = usePlayer()
// Chained to the router (optional chaining like SettingsView/LibraryView:
// the view also mounts in tests without a router instance).
const router = useRouter()
const route = useRoute()

// State
const searchQuery = ref('')
// Tipo de playlist en el filtro estándar: oculta las secciones de la lista.
const playlistKind = ref<'all' | 'local' | 'smart' | 'imported'>('all')
const selectedPlaylist = ref<any>(null)
const selectedTracks = ref<number[]>([])
const selectionAnchorId = ref<number | null>(null)
const showCreateModal = ref(false)
const showSmartModal = ref(false)
const showImportModal = ref(false)

// Playlist tools: clone, merge, split, track sort, export
const SORT_REORDER_DISABLED_TOOLTIP = 'Reset or save the current sort before reordering tracks'
const UNDO_TOAST_DURATION_MS = 8000
type ViewTrackSortBy = Exclude<PlaylistTrackSortBy, 'shuffle'>

const playlistToolsMenu = ref<{ x: number; y: number } | null>(null)
const isCloningPlaylist = ref(false)
const isSortingPlaylist = ref(false)
const activeTrackSort = ref<{ by: ViewTrackSortBy; direction: PlaylistTrackSortDirection } | null>(null)
const showExportModal = ref(false)
const exportTargetPlaylist = ref<Playlist | null>(null)

const activeTrackSortLabel = computed(() => {
  const sort = activeTrackSort.value
  if (!sort) return ''
  const labels: Record<ViewTrackSortBy, string> = {
    title: 'Title',
    artist: 'Artist',
    album: 'Album',
    added_at: 'Added',
    duration: 'Duration',
  }
  const dirLabel = sort.direction === 'asc' ? 'ascending' : 'descending'
  return `Sorted by ${labels[sort.by]} (${dirLabel})`
})

const showMergeModal = ref(false)
const mergeAnchorPlaylist = ref<Playlist | null>(null)
const mergeMode = ref<MergePlaylistsMode>('append')
const mergeSourceIds = ref<number[]>([])
const mergeNewName = ref('')
const mergeDeduplicate = ref(true)
const isMergingPlaylists = ref(false)

const showSplitModal = ref(false)
const splitTargetPlaylist = ref<Playlist | null>(null)
const splitMode = ref<SplitPlaylistMode>('by_part_count')
const splitValue = ref(2)
const splitNamePrefix = ref('')
const isSplittingPlaylist = ref(false)

// #410: modo de conflicto y revisión de conflictos de playlists.
const conflictState = ref<PlaylistConflictState | null>(null)
const pendingConflictReviews = ref<PlaylistConflictReview[]>([])
const showConflictReviewsDialog = ref(false)
const focusedConflictId = ref<number | null>(null)
const showConflictModeDialog = ref(false)
const isResolvingConflict = ref(false)
const isSavingConflictMode = ref(false)
let conflictModeResolver: ((allowed: boolean) => void) | null = null
/** Playlist sobre la que pregunta el diálogo; puede no ser ya la abierta. */
let conflictModeTargetId: number | null = null

// #422: aviso de cambios sin enviar por playlist y por cuenta, con su estado.
const pushState = ref<PlaylistPushState | null>(null)
const isSavingPush = ref(false)

// #888: playlist que se está enviando; `accountId` salta la elección de cuenta.
const sendTarget = ref<{ id: number; name: string; accountId: number | null } | null>(null)

// #75: casi duplicados de la playlist seleccionada (pendientes y fusionados).
const playlistDuplicates = ref<PlaylistDuplicateCandidate[]>([])
const showDuplicatesDialog = ref(false)
const isResolvingDuplicate = ref(false)
const pendingDuplicates = computed(() =>
  playlistDuplicates.value.filter(candidate => candidate.status === 'possible_duplicate')
)

// S201: "Download Playlist" — two modes
const showDownloadModal = ref(false)
const isExportingM3u = ref(false)
const isExportingFile = ref(false)
const isQueueingMissing = ref(false)
const isDownloadBusy = computed(() => isExportingM3u.value || isQueueingMissing.value)

type DownloadPlaylistBanner =
  | { mode: 'm3u'; total: number; verified: number; missing: MissingPlaylistFile[]; filePath?: string | null }
  | { mode: 'queue'; enqueued: number; deduplicated?: number; skipped: number; skipReason?: string }
const downloadResult = ref<DownloadPlaylistBanner | null>(null)
const showMissingDetails = ref(false)
const isEditingName = ref(false)
const isEditingDescription = ref(false)
const editingName = ref('')
const editingDescription = ref('')
const nameInput = ref<HTMLInputElement | null>(null)
const descriptionInput = ref<HTMLTextAreaElement | null>(null)

// Expanded categories
const expandedCategories = ref<Record<string, boolean>>({
  myPlaylists: true,
  spotify: true,
  qobuz: false,
  smart: true,
})

// New playlist form
const newPlaylist = ref({
  name: '',
  description: '',
  public: false,
})

// Smart playlist builder (#430): create and edit share the same document.
const smartEditingPlaylist = ref<Playlist | null>(null)
const smartPlaylistName = ref('')
const smartRulesDocument = ref<SmartPlaylistRulesDocument>(emptySmartPlaylistRules())
const smartBaselineName = ref('')
const smartBaselineRulesJson = ref('')
const isSavingSmartPlaylist = ref(false)

const isSmartPlaylistDirty = computed(() => {
  if (!showSmartModal.value) return false
  if (normalizeText(smartPlaylistName.value) !== normalizeText(smartBaselineName.value)) {
    return true
  }
  return serializeSmartPlaylistRules(smartRulesDocument.value) !== smartBaselineRulesJson.value
})

const { confirmDiscard: confirmSmartDiscard } = useUnsavedChangesGuard(isSmartPlaylistDirty)

// Import
const importUrl = ref('')
const isImporting = ref(false)

const favoritesPlaylist = ref<any>({
  id: FAVORITES_PLAYLIST_ID,
  name: 'Favorites',
  track_count: 0,
  duration: '0h 0m',
  size: '0 GB',
})

const playlists = ref<Playlist[]>([])
const playlistPresentation = ref<Record<number, PlaylistPresentation>>({})
const playlistMosaicCache: PlaylistMosaicCache = new Map()
const playlistCatalog = computed(() => aggregatePlaylists(playlists.value, playlistPresentation.value))
const myPlaylists = computed(() => playlistCatalog.value.local)
const importedServices = computed(() => playlistCatalog.value.services)
const smartPlaylists = computed(() => playlistCatalog.value.smart)
const playlistTracks = ref<any[]>([])
const playlistTotal = ref(0)
const nextPlaylistOffset = ref(0)
const hasMoreTracks = ref(false)
const isLoading = ref(false)
const isLoadingMore = ref(false)
const isPlaylistPlaybackBusy = ref(false)
/** Last track load failure; distinguishes "empty" from "could not read". */
const tracksError = ref<string | null>(null)
/** A later-page failure keeps the rows already loaded and can be retried. */
const tracksLoadMoreError = ref<string | null>(null)
const PLAYLIST_PAGE_SIZE = 100
/** Tope de página del backend; para releer lo ya cargado en menos viajes. */
const PLAYLIST_COMPARE_SIZE = 500
const PLAYLIST_ARTWORK_PAGE_SIZE = 4
const PLAYLIST_OVERSCAN = 6
const PLAYLIST_LOAD_MORE_THRESHOLD_PX = 280
const PLAYLIST_FOOTER_HEIGHT = 56
let playlistLoadSeq = 0
let playlistCatalogLoadSeq = 0
let playlistPlaybackSeq = 0

function updatePlaylistPresentation(playlistId: number, patch: Partial<PlaylistPresentation>) {
  playlistPresentation.value = {
    ...playlistPresentation.value,
    [playlistId]: { ...playlistPresentation.value[playlistId], ...patch },
  }
}

function updatePlaylistMosaic(playlistId: number, tracks: readonly PlaylistCoverTrack[]) {
  const tiles = reconcilePlaylistMosaic(playlistMosaicCache, playlistId, tracks)
  updatePlaylistPresentation(playlistId, { tiles })
}

function updateLoadedPlaylistMosaic() {
  const playlistId = selectedPlaylist.value?.id
  if (typeof playlistId !== 'number') return
  updatePlaylistMosaic(playlistId, playlistTracks.value.map(track => ({
    id: track.id,
    position: track.position,
    cover_art_url: track.albumArt || null,
  })))
}

function reconcilePlaylistCount(playlistId: number, total: number) {
  const playlist = playlists.value.find(item => item.id === playlistId)
  if (playlist) playlist.track_count = total
  if (selectedPlaylist.value?.id === playlistId) {
    selectedPlaylist.value = { ...selectedPlaylist.value, track_count: total }
  }
}

function cancelPendingPlaylistPlayback() {
  playlistPlaybackSeq += 1
  isPlaylistPlaybackBusy.value = false
}

const playlistFooterHeight = computed(() =>
  playlistTracks.value.length > 0 && (isLoadingMore.value || tracksLoadMoreError.value || !hasMoreTracks.value)
    ? PLAYLIST_FOOTER_HEIGHT
    : 0
)

const selectedPlaylistServiceName = computed(() => {
  const serviceKey = selectedPlaylist.value?.serviceKey
  return serviceKey ? formatPlaylistServiceName(serviceKey) : null
})

/** Nombre y descripción: cualquier playlist real, también las smart. */
const canEditSelectedDetails = computed(() => {
  const playlist = selectedPlaylist.value
  return Boolean(playlist && typeof playlist.id === 'number' && playlist.id > 0)
})

/** Pistas: en una smart mandan las reglas, que pisarían cualquier cambio a mano. */
const canMutateSelectedPlaylist = computed(() => acceptsManualTracks(selectedPlaylist.value))

function acceptsManualTracks(playlist: any): boolean {
  return Boolean(playlist && typeof playlist.id === 'number' && playlist.id > 0
    && !playlist.is_smart && playlist.category !== 'smart')
}

const canDeleteSelectedPlaylist = computed(() => {
  const playlist = selectedPlaylist.value
  return Boolean(playlist && typeof playlist.id === 'number' && playlist.id > 0)
})

const isSelectedSmartPlaylist = computed(() =>
  selectedPlaylist.value?.is_smart === true ||
  selectedPlaylist.value?.category === 'smart'
)

const selectedConflictState = computed(() => {
  const state = conflictState.value
  const playlist = selectedPlaylist.value
  return state && playlist && state.playlist_id === playlist.id ? state : null
})

const selectedConflictReviews = computed(() => selectedConflictState.value?.pending_reviews ?? [])

const selectedPushState = computed(() => {
  const state = pushState.value
  const playlist = selectedPlaylist.value
  return state && playlist && state.playlist_id === playlist.id ? state : null
})

function pushStatusLabel(status: PlaylistPushStatus): string {
  switch (status) {
    case 'pending': return 'Changes not sent'
    case 'in_progress': return 'Sending'
    case 'error': return 'Not sent'
    case 'synced': return 'Sent'
    default: return 'Nothing sent from Syncify'
  }
}

/** Estado y último envío. Sin aviso activo (`idle`) solo se sabe cuándo se envió. */
function pushStatusText(source: PlaylistPushSourceState): string {
  if (!source.last_synced_at) return pushStatusLabel(source.status)
  const sentAt = parseSqliteUtc(source.last_synced_at)?.toLocaleString() ?? source.last_synced_at
  return source.status === 'idle' ? `Last sent ${sentAt}` : `${pushStatusLabel(source.status)} · last sent ${sentAt}`
}

const PUSH_STATUS_URGENCY: readonly PlaylistPushStatus[] = ['error', 'pending', 'in_progress', 'synced', 'idle']

/** Una línea: la única cuenta, o cuántas hay y el estado que más importa. */
const pushSummary = computed(() => {
  const sources = selectedPushState.value?.sources ?? []
  const status = PUSH_STATUS_URGENCY.find(candidate => sources.some(source => source.status === candidate)) ?? 'idle'
  const tone = pushStatusClass(status)
  if (sources.length === 1) {
    const [source] = sources
    return { tone, text: `${formatPlaylistServiceName(source.service_name)} · ${source.account_label} · ${pushStatusText(source)}` }
  }
  const matching = sources.filter(source => source.status === status).length
  const label = status === 'idle' ? '' : ` · ${pushStatusLabel(status)}: ${matching}`
  return { tone, text: `${sources.length} accounts${label}` }
})

// Plegado salvo que un envío haya fallado: un error no se esconde.
const showPushDetails = ref(false)
watch(
  [() => selectedPushState.value?.playlist_id, () => selectedPushState.value?.sources.some(source => source.last_error)],
  ([, failed]) => { showPushDetails.value = Boolean(failed) },
)

function pushStatusClass(status: PlaylistPushStatus): string {
  if (status === 'synced') return 'text-ok'
  if (status === 'error') return 'text-error'
  if (status === 'pending' || status === 'in_progress') return 'text-warn'
  return 'text-ink-2'
}

// Map LibraryTrack to UI Track
function mapToTrack(item: LibraryTrack, index: number) {
  const durationSec = (item.duration_ms ?? 0) / 1000;
  const mins = Math.floor(durationSec / 60);
  const secs = Math.floor(durationSec % 60);

  // PL02 (#155): la misma pista puede aparecer varias veces en una playlist.
  // `position` distingue las ocurrencias y `rowKey` da a cada fila una clave
  // estable dentro de la carga (un `:key` por track.id duplicaría claves).
  const position = item.position ?? null;
  return {
    id: item.id,
    position,
    rowKey: position === null ? `${item.id}:i${index}` : `${item.id}:p${position}`,
    title: item.display_title || item.title,
    explicit: typeof item.explicit === 'boolean' ? item.explicit : null,
    download_status: item.download_status ?? 'not_downloaded',
    available_services: item.available_services ?? '',
    services: (item.services ?? '').split(',').map(s => s.trim()).filter(Boolean),
    artist: item.artist_name || 'Unknown Artist',
    album: item.album_name || 'Unknown Album',
    albumId: item.album_id ?? null,
    artistId: item.artist_id ?? null,
    durationMs: item.duration_ms ?? null,
    quality: item.download_quality || item.quality || null,
    duration: `${mins}:${secs.toString().padStart(2, '0')}`,
    // P-04: fecha real de alta en la playlist (`playlist_tracks.added_at`).
    addedDate: item.playlist_added_at ? formatSqliteDate(item.playlist_added_at, false) : '—',
    albumArt: item.cover_art_url || '',
  };
}

const { density } = useDensity()
/** Con puntero grueso los botones de fila miden 44px: una fila más baja los solaparía. */
const coarsePointer = typeof window.matchMedia === 'function' && window.matchMedia('(pointer: coarse)').matches
const playlistRowHeight = computed(() =>
  Math.max(DENSITY_ROW_HEIGHTS.playlistTrack[density.value], coarsePointer ? TOUCH_TARGET_PX : 0))

const {
  containerRef: playlistTracksContainer,
  totalHeight: totalPlaylistTracksHeight,
  startIndex: virtualStartIndex,
  offsetY: virtualOffsetY,
  visibleItems: visiblePlaylistTracks,
  handleScroll: handlePlaylistTracksScroll,
  scrollToOffset: scrollPlaylistTracksToOffset,
  reset: resetPlaylistVirtualScroll,
} = useVirtualWindow(playlistTracks, {
  rowHeight: playlistRowHeight,
  overscan: PLAYLIST_OVERSCAN,
  footerHeight: playlistFooterHeight,
  onScrollMeasured: (scrollBottom) => {
    if (scrollBottom <= PLAYLIST_LOAD_MORE_THRESHOLD_PX) {
      void loadMorePlaylistTracks()
    }
  },
})

// Computed
// Favorites es una vista del sistema, no una playlist: no cuenta.
const totalPlaylists = computed(() => myPlaylists.value.length +
  importedServices.value.reduce((acc, s) => acc + s.playlists.length, 0) +
  smartPlaylists.value.length)

const playlistKindTabs = computed<FilterOption[]>(() => {
  // X-56: los contadores siguen a la búsqueda.
  const local = filteredMyPlaylists.value.length
  const smart = filteredSmartPlaylists.value.length
  const imported = filteredImportedServices.value.reduce((acc, s) => acc + s.playlists.length, 0)
  return [
    { value: 'all', label: 'All', icon: ICONS.system.batches, count: local + smart + imported, testid: 'playlist-kind-all' },
    { value: 'local', label: 'Local', icon: ICONS.nav.playlists, count: local, testid: 'playlist-kind-local' },
    { value: 'smart', label: 'Smart', icon: ICONS.library.smart, count: smart, testid: 'playlist-kind-smart' },
    { value: 'imported', label: 'Imported', icon: ICONS.sync.linked, count: imported, testid: 'playlist-kind-imported' },
  ]
})

// Orden de la lista: «default» conserva el del backend (más recientes primero).
type PlaylistSort = 'default' | 'name' | 'tracks'
const playlistSort = ref<PlaylistSort>('default')

function sortPlaylists<T extends { name: string; track_count: number }>(rows: T[]): T[] {
  if (playlistSort.value === 'name') return rows.slice().sort((a, b) => a.name.localeCompare(b.name))
  if (playlistSort.value === 'tracks') return rows.slice().sort((a, b) => b.track_count - a.track_count)
  return rows
}

function matchesSearch(name: string): boolean {
  return !searchQuery.value || name.toLowerCase().includes(searchQuery.value.toLowerCase())
}

function entryMatchesSearch(entry: PlaylistListItem): boolean {
  return matchesSearch(entry.name) || entry.mergedSources.some(source => matchesSearch(source.name))
}

const filteredMyPlaylists = computed(() =>
  sortPlaylists(myPlaylists.value.filter(entryMatchesSearch)),
)

const filteredSmartPlaylists = computed(() =>
  sortPlaylists(smartPlaylists.value.filter(p => matchesSearch(p.name))),
)

const filteredImportedServices = computed(() =>
  importedServices.value
    .map(service => ({
      ...service,
      playlists: sortPlaylists(service.playlists.filter(entryMatchesSearch)),
    }))
    .filter(service => !searchQuery.value || service.playlists.length > 0),
)

/** Al buscar, un grupo plegado no esconde sus coincidencias. */
function isExpanded(category: string): boolean {
  return Boolean(searchQuery.value) || Boolean(expandedCategories.value[category])
}

const hasNoSearchMatches = computed(() => {
  if (!searchQuery.value || playlistsLoadError.value) return false
  const kind = playlistKind.value
  const shows = (section: typeof kind) => kind === 'all' || kind === section
  if (shows('local') && (filteredMyPlaylists.value.length || matchesSearch('Favorites'))) return false
  if (shows('smart') && filteredSmartPlaylists.value.length) return false
  return !(shows('imported') && filteredImportedServices.value.length)
})

const emptyTracksHint = computed(() => {
  if (canMutateSelectedPlaylist.value) {
    return 'Click Add Tracks, or drag a track from another playlist onto this playlist in the sidebar.'
  }
  return isSelectedSmartPlaylist.value
    ? 'No tracks match this smart playlist\'s rules.'
    : 'Favorite a track to see it here.'
})

function downloadStatusIndicator(status: string) {
  switch (status) {
    case 'downloaded': return { icon: ICONS.sync.downloaded, tone: 'text-ok', label: 'Downloaded' }
    case 'downloading': return { icon: ICONS.sync.downloading, tone: 'text-info', label: 'Downloading' }
    case 'queued': return { icon: ICONS.status.scheduled, tone: 'text-warn', label: 'Queued' }
    case 'failed': return { icon: ICONS.status.error, tone: 'text-error', label: 'Download failed' }
    default: return null
  }
}

onUnmounted(() => {
  playlistLoadSeq += 1
  playlistCatalogLoadSeq += 1
  playlistMosaicCache.clear()
  cancelPendingPlaylistPlayback()
  document.removeEventListener('click', closePlaylistMenu)
  document.removeEventListener('keydown', onMenuKeydown)
  window.removeEventListener('resize', closePlaylistMenu)
  window.removeEventListener('resize', closePlaylistToolsMenu)
})

// Methods
async function fetchPlaylistPage(
  playlistId: number,
  offset: number,
  limit: number,
  sort = selectedPlaylist.value?.id === playlistId ? activeTrackSort.value : null,
): Promise<LibraryPage> {
  if (playlistId === FAVORITES_PLAYLIST_ID) {
    return libraryApi.getFavoriteTracks(offset, limit, sort?.by ?? null, sort?.direction ?? null)
  }
  return libraryApi.getPlaylistTracks(playlistId, offset, limit, sort?.by ?? null, sort?.direction ?? null)
}

function leaveSelectedPlaylist() {
  playlistLoadSeq += 1
  refreshAfterLoad = false
  isLoading.value = false
  isLoadingMore.value = false
  isEditingName.value = false
  isEditingDescription.value = false
  cancelPendingPlaylistPlayback()
  selectedPlaylist.value = null
  activeTrackSort.value = null
}

async function selectPlaylist(playlist: any) {
  const seq = ++playlistLoadSeq
  refreshAfterLoad = false
  cancelPendingPlaylistPlayback()
  const previousPlaylistId = selectedPlaylist.value?.id ?? null
  selectedPlaylist.value = playlist
  if (previousPlaylistId !== playlist.id) {
    activeTrackSort.value = null
  }
  selectedTracks.value = []
  selectionAnchorId.value = null
  playlistTracks.value = []
  playlistTotal.value = 0
  nextPlaylistOffset.value = 0
  hasMoreTracks.value = false
  tracksError.value = null
  tracksLoadMoreError.value = null
  isLoading.value = true
  isLoadingMore.value = false
  resetPlaylistVirtualScroll()
  await loadPlaylistConflictState(playlist.id)
  void loadPlaylistPushState(playlist.id)
  void loadPendingConflictReviews()
  void loadPlaylistDuplicates(playlist.id)

  try {
    const page = await fetchPlaylistPage(playlist.id, 0, PLAYLIST_PAGE_SIZE)
    if (seq !== playlistLoadSeq) return

    playlistTracks.value = page.tracks.map((track, index) => mapToTrack(track, page.offset + index))
    playlistTotal.value = page.total
    nextPlaylistOffset.value = page.offset + page.tracks.length
    hasMoreTracks.value = page.has_more && page.tracks.length > 0
    updatePlaylistMosaic(playlist.id, page.tracks)

    // PL02 (#155): `total` cuenta ocurrencias, no pistas distintas.
    if (playlist.id === FAVORITES_PLAYLIST_ID) {
      favoritesPlaylist.value.track_count = page.total
    } else {
      reconcilePlaylistCount(playlist.id, page.total)
    }
  } catch (error) {
    if (seq !== playlistLoadSeq) return
    playlistTracks.value = []
    tracksError.value = String(error)
    toast.error('Failed to load playlist tracks', String(error))
  } finally {
    if (seq === playlistLoadSeq) isLoading.value = false
  }
  if (seq === playlistLoadSeq && refreshAfterLoad) {
    refreshAfterLoad = false
    await refreshOpenSmartPlaylist()
  }
}

/** Un sync cerró mientras cargaba la playlist abierta: hay que releerla al terminar. */
let refreshAfterLoad = false

/**
 * Un sync recalcula las smart playlists en el backend. Relee la lista y, si la
 * abierta es smart, sus pistas: solo se repintan si cambiaron, para no mover el
 * scroll ni la selección cuando el sync no le afecta.
 */
async function reloadAfterSync() {
  if (isLoading.value) refreshAfterLoad = true
  await loadPlaylists()
  if (!isLoading.value) await refreshOpenSmartPlaylist()
}

/** Compara todo lo cargado, no solo la primera página: el cambio puede estar más abajo. */
async function refreshOpenSmartPlaylist() {
  const open = selectedPlaylist.value
  if (!open?.is_smart || typeof open.id !== 'number') return
  const seq = playlistLoadSeq
  try {
    let offset = 0
    do {
      const page = await fetchPlaylistPage(open.id, offset, PLAYLIST_COMPARE_SIZE)
      if (seq !== playlistLoadSeq) return
      const loaded = playlistTracks.value.slice(offset, offset + page.tracks.length)
      const same = page.total === playlistTotal.value
        && loaded.every((track, index) => track.id === page.tracks[index]?.id)
      if (!same) return void await selectPlaylist(open)
      if (page.tracks.length === 0) return
      offset += page.tracks.length
    } while (offset < playlistTracks.value.length)
  } catch (error) {
    // Lo que se ve sigue siendo válido; abrir la playlist lo reintenta.
    console.error('Failed to refresh the open smart playlist:', error)
  }
}

/** Reloads the current selection's tracks after an error or a retry. */
async function loadPlaylistTracks() {
  if (!selectedPlaylist.value) return
  await selectPlaylist(selectedPlaylist.value)
}

async function loadMorePlaylistTracks() {
  const playlist = selectedPlaylist.value
  if (!playlist || isLoading.value || isLoadingMore.value || isReorderingTracks.value || tracksError.value || !hasMoreTracks.value) return

  const seq = playlistLoadSeq
  isLoadingMore.value = true
  tracksLoadMoreError.value = null
  try {
    let page: LibraryPage
    let offset: number
    let generation: number
    do {
      await rowRemovals
      if (seq !== playlistLoadSeq) return
      generation = rowGeneration
      offset = nextPlaylistOffset.value
      page = await fetchPlaylistPage(playlist.id, offset, PLAYLIST_PAGE_SIZE)
      if (seq !== playlistLoadSeq) return
    } while (generation !== rowGeneration)
    if (page.tracks.length === 0 && offset < page.total) {
      throw new Error('Playlist returned an empty page before the end')
    }

    playlistTracks.value.push(...page.tracks.map((track, index) => mapToTrack(track, offset + index)))
    playlistTotal.value = page.total
    nextPlaylistOffset.value = offset + page.tracks.length
    hasMoreTracks.value = page.has_more
    updateLoadedPlaylistMosaic()
  } catch (error) {
    if (seq !== playlistLoadSeq) return
    tracksLoadMoreError.value = String(error)
    toast.error('Failed to load more playlist tracks', String(error))
  } finally {
    if (seq === playlistLoadSeq) isLoadingMore.value = false
  }
}

const ARTWORK_CONCURRENCY = 4
const visiblePlaylistIds = new Set<number>()
const artworkRequested = new Set<number>()
const artworkQueue: Array<() => Promise<void>> = []
let artworkInFlight = 0

function pumpArtworkQueue() {
  while (artworkInFlight < ARTWORK_CONCURRENCY && artworkQueue.length > 0) {
    const job = artworkQueue.shift()!
    artworkInFlight += 1
    void job().finally(() => {
      artworkInFlight -= 1
      pumpArtworkQueue()
    })
  }
}

function onPlaylistRowVisibility(playlist: Playlist, visible: boolean) {
  if (typeof playlist.id !== 'number') return
  if (!visible) {
    visiblePlaylistIds.delete(playlist.id)
    return
  }
  visiblePlaylistIds.add(playlist.id)
  requestPlaylistArtwork(playlist)
}

/** Pistas de portada y detalle del proveedor de una playlist, una vez por carga. */
function requestPlaylistArtwork(playlist: Playlist) {
  if (typeof playlist.id !== 'number' || artworkRequested.has(playlist.id)) return
  artworkRequested.add(playlist.id)
  const seq = playlistCatalogLoadSeq
  artworkQueue.push(async () => {
    if (seq !== playlistCatalogLoadSeq) return
    const serviceKey = playlist.is_smart ? null : getPlaylistServiceKey(playlist)
    const [trackPage, detail] = await Promise.all([
      libraryApi.getPlaylistTracks(playlist.id, 0, PLAYLIST_ARTWORK_PAGE_SIZE).catch(error => {
        console.error(`Failed to load artwork for playlist ${playlist.id}:`, error)
        return null
      }),
      serviceKey
        ? playlistsApi.getPlaylist(playlist.id).catch(error => {
            console.error(`Failed to load provider artwork for playlist ${playlist.id}:`, error)
            return null
          })
        : Promise.resolve(null),
    ])
    if (seq !== playlistCatalogLoadSeq) return
    if (trackPage) {
      reconcilePlaylistCount(playlist.id, trackPage.total)
      if (selectedPlaylist.value?.id !== playlist.id) {
        updatePlaylistMosaic(playlist.id, trackPage.tracks)
      }
    }
    if (serviceKey) updatePlaylistPresentation(playlist.id, { providerImageUrl: detail?.image_url ?? null })
  })
  pumpArtworkQueue()
}

// P-13: primera carga con esqueleto y un fallo con Retry, en vez de
// «My Playlists (0)», que parecía que no había playlists.
const playlistsLoading = ref(true)
const playlistsLoadError = ref<string | null>(null)

async function loadPlaylists() {
  const seq = ++playlistCatalogLoadSeq
  playlistsLoadError.value = null
  try {
    const loadedPlaylists = await libraryApi.getPlaylists()
    if (seq !== playlistCatalogLoadSeq) return

    playlists.value = loadedPlaylists
    playlistPresentation.value = {}
    playlistMosaicCache.clear()
    if (typeof selectedPlaylist.value?.id === 'number' && selectedPlaylist.value.id > 0) {
      updateLoadedPlaylistMosaic()
    }

    // Portadas y recuentos: solo de las filas visibles (prueba 2026-11-30:
    // con 354 playlists eran ~700 llamadas IPC a la vez al abrir la vista).
    artworkRequested.clear()
    for (const playlist of loadedPlaylists) {
      if (visiblePlaylistIds.has(playlist.id)) requestPlaylistArtwork(playlist)
    }
  } catch (error) {
    console.error('Failed to load playlists:', error)
    if (seq === playlistCatalogLoadSeq) playlistsLoadError.value = String(error)
  } finally {
    if (seq === playlistCatalogLoadSeq) playlistsLoading.value = false
  }
}

const isSyncing = ref(false)

// Pruebas v0.6.6: «Sync playlists» sincroniza SOLO las playlists de cada
// cuenta activa, con el mismo orquestador que «Sync now › Playlists» de
// Accounts (antes solo contaba el catálogo local y no hablaba con nadie).
// Dos cuentas del mismo servicio se serializan en el backend; servicios
// distintos corren en paralelo.
async function triggerSyncPlaylists() {
  if (isSyncing.value) return
  isSyncing.value = true
  try {
    const accounts = (await accountsApi.getAccounts()).filter((a) => a.is_active)
    if (accounts.length === 0) {
      toast.warning('No connected accounts', 'Connect a service in Accounts to sync its playlists.')
      return
    }
    const results = await Promise.allSettled(
      accounts.map((account) => syncRunsApi.syncAccountScope(account.id, 'playlists')),
    )
    const failed: string[] = []
    let needsReconnect = false
    let playlists = 0
    results.forEach((result, index) => {
      const name = accounts[index].display_name || accounts[index].service_name
      if (result.status === 'rejected' || !result.value.success) {
        // P-24: el motivo de cada cuenta, y si es de sesión, que reconecte.
        const reason = result.status === 'rejected'
          ? formatActionError(result.reason)
          : (result.value.errors?.find((e: string) => e.trim().length > 0) || result.value.message || 'unknown error')
        const sessionProblem = /token|credential|auth|unauthori[sz]ed|401|expired|login/i.test(reason)
        needsReconnect ||= sessionProblem
        failed.push(`${name}: ${reason}${sessionProblem ? ' (reconnect it in Accounts)' : ''}`)
        return
      }
      playlists += result.value.playlists_total ?? result.value.playlistsTotal ?? 0
    })
    if (failed.length > 0) {
      toast.error(
        'Playlist sync incomplete',
        `Failed: ${failed.join('; ')}. ${playlists} playlists synced from the other accounts.`,
        needsReconnect
          ? [{ label: 'Open Accounts', route: '/accounts', kind: 'navigate', handler: () => { void router.push('/accounts') } }]
          : undefined,
      )
    } else {
      toast.success('Playlists synced', `${playlists} playlists from ${accounts.length} account(s).`)
    }
    await loadPlaylists()
    await loadPendingConflictReviews()
  } catch (e) {
    toast.error('Could not sync playlists', formatActionError(e))
  } finally {
    isSyncing.value = false
  }
}

// #47: /playlists?id=N abre esa playlist (lo usa el badge «en N playlists»
// de Library). Se consume el parámetro para que volver atrás no lo repita.
async function consumePlaylistIdQuery() {
  const raw = route?.query?.id
  const id = Number(Array.isArray(raw) ? raw[0] : raw)
  if (!Number.isFinite(id) || id <= 0) return
  if (playlists.value.length === 0) await loadPlaylists()
  const target = playlists.value.find(p => p.id === id)
  const rest: LocationQueryRaw = { ...route.query }
  delete rest.id
  await router.replace({ query: rest })
  if (target) await selectPlaylist(target)
}

// S-52 / P-28: /playlists?playlist=N&conflicts=1 (o &duplicates=1) abre la
// playlist y su diálogo. Los parámetros se consumen.
async function consumeReviewQuery() {
  const id = Number(route?.query?.playlist)
  const conflicts = route?.query?.conflicts === '1'
  const duplicates = route?.query?.duplicates === '1'
  const conflict = Number(route?.query?.conflict) || null
  if (!Number.isFinite(id) || id <= 0) return
  const rest: LocationQueryRaw = { ...route.query }
  delete rest.playlist
  delete rest.conflicts
  delete rest.conflict
  delete rest.duplicates
  await router.replace({ query: rest })
  if (playlists.value.length === 0) await loadPlaylists()
  const target = playlists.value.find(p => p.id === id)
  if (target) await selectPlaylist(target)
  if (conflicts) {
    await loadPendingConflictReviews()
    focusedConflictId.value = conflict
    showConflictReviewsDialog.value = pendingConflictReviews.value.length > 0
  }
  if (duplicates && target) {
    await loadPlaylistDuplicates(target.id)
    showDuplicatesDialog.value = playlistDuplicates.value.length > 0
  }
}

watch(() => route?.query?.playlist, (id) => {
  if (id !== undefined) void consumeReviewQuery()
})

watch(() => route?.query?.id, (id) => {
  if (id !== undefined) void consumePlaylistIdQuery()
})

onMounted(() => {
  loadPlaylists()
  void consumePlaylistIdQuery()
  void consumeReviewQuery()
  void loadPendingConflictReviews()
  document.addEventListener('click', closePlaylistMenu)
  document.addEventListener('keydown', onMenuKeydown)
  window.addEventListener('resize', closePlaylistMenu)
  window.addEventListener('resize', closePlaylistToolsMenu)
  void eventBus.on(TauriEvents.SYNC_COMPLETE, () => { void reloadAfterSync() })
  void eventBus.on(TauriEvents.SYNC_RUN_FINISHED, () => { void reloadAfterSync() })
})

// Item 46: the "New Playlist" quick action (App.handleNewPlaylist) navigates to
// /playlists?create=1. Opening the creation form works on initial mount and on
// same-view navigation, and the parameter is ALWAYS consumed so reloading or
// going back does not reopen it (same pattern as LibraryView with ?track=).
function consumeCreateQuery(value: string): boolean {
  if (value !== '1') return false
  showCreateModal.value = true
  return true
}

useRouteQuery('create', consumeCreateQuery, { consume: true })

function clearSelectedTracks() {
  selectedTracks.value = []
  selectionAnchorId.value = null
}

function handleTrackRowClick(track: any, event: MouseEvent) {
  const orderedIds = playlistTracks.value.map(row => row.id)
  if (event.shiftKey) {
    const ids = rangeIds(orderedIds, selectionAnchorId.value, track.id)
    selectedTracks.value = Array.from(new Set([...selectedTracks.value, ...ids]))
    return
  }
  if (event.ctrlKey || event.metaKey) {
    const set = new Set(selectedTracks.value)
    if (set.has(track.id)) set.delete(track.id)
    else set.add(track.id)
    selectedTracks.value = Array.from(set)
    selectionAnchorId.value = track.id
    return
  }
  if (selectedTracks.value.length === 1 && selectedTracks.value[0] === track.id) {
    clearSelectedTracks()
    return
  }
  selectedTracks.value = [track.id]
  selectionAnchorId.value = track.id
}

function selectedRowObjects() {
  const ids = new Set(selectedTracks.value)
  return playlistTracks.value.filter(row => ids.has(row.id))
}

async function playSelectedTracks() {
  const rows = selectedRowObjects()
  if (rows.length === 0) return
  try {
    await player.replaceQueueAndPlay(rows.map(toPlayerTrack))
  } catch (err) {
    toast.error('Could not play selected tracks', String(err))
  }
}

async function queueSelectedTracks() {
  const rows = selectedRowObjects()
  if (rows.length === 0) return
  try {
    await player.enqueueMany?.(rows.map(toPlayerTrack))
    toast.success('Added to play queue', `${rows.length} track${rows.length === 1 ? '' : 's'}`)
  } catch (err) {
    toast.error('Could not queue selected tracks', String(err))
  }
}

async function downloadSelectedTracks() {
  const ids = selectedTracks.value
  if (ids.length === 0) return
  try {
    const res = await enqueueDownloads({
      target: 'tracks',
      trackIds: ids,
      qualityPreference: await defaultDownloadQuality(),
      allowFallback: true,
    })
    const refusal = enqueueRefusal(res)
    if (refusal) toast.warning('Nothing queued', refusal)
    else toast.success('Queued for download', `${res.enqueued} track${res.enqueued === 1 ? '' : 's'}`)
  } catch (err) {
    toast.error('Could not queue downloads', String(err))
  }
}

async function removeSelectedTracks() {
  if (!canMutateSelectedPlaylist.value) return
  const rows = selectedRowObjects().filter(row => typeof row.position === 'number')
  if (rows.length === 0) return
  if (!(await ensureConflictModeBeforeEdit())) return
  const playlistId = selectedPlaylist.value.id
  try {
    const removed = await playlistsApi.removeTracksFromPlaylist(
      playlistId,
      rows.map(row => ({ trackId: row.id, position: row.position })),
    )
    if (removed > 0) {
      clearSelectedTracks()
      await selectPlaylist(selectedPlaylist.value)
      toast.success(`Removed ${removed} track${removed === 1 ? '' : 's'} from playlist`)
    }
  } catch (err) {
    toast.error('Failed to remove selected tracks', String(err))
  }
}

watch([searchQuery, playlistKind], () => {
  clearSelectedTracks()
})

onDeactivated(clearSelectedTracks)
onBeforeUnmount(clearSelectedTracks)
onActivated(() => {
  // Ensure stale selections never linger across KeepAlive transitions.
})

function onMenuKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape' && (playlistMenu.value || playlistToolsMenu.value)) {
    closePlaylistMenu()
    closePlaylistToolsMenu()
    return
  }
  if (selectedPlaylist.value && playlistTracks.value.length > 0 && isSelectAllShortcut(event)) {
    event.preventDefault()
    selectedTracks.value = Array.from(new Set(playlistTracks.value.map(row => row.id)))
  }
}

async function loadPendingConflictReviews() {
  try {
    pendingConflictReviews.value = await playlistsApi.listPlaylistConflictReviews()
  } catch (error) {
    console.error('Failed to load playlist conflict reviews', error)
  }
}

const isRefreshingPlaylist = ref(false)

/** #78: una línea por fuente que no quedó completa; nada se oculta. */
function describePlaylistRefresh(result: PlaylistRefreshResult): { ok: boolean; message: string } {
  const failed = result.sources.filter(source => source.status !== 'completed')
  if (failed.length === 0) {
    const tracks = result.sources.reduce((sum, source) => sum + source.tracks_imported, 0)
    return { ok: true, message: `Playlist refreshed (${tracks} new track${tracks === 1 ? '' : 's'})` }
  }
  const detail = failed
    .map(source => `${source.service}: ${source.status === 'unsupported' ? source.message : source.errors[0] ?? source.status}`)
    .join('; ')
  return { ok: false, message: detail }
}

/** Un refresco puede completar la playlist: relee cuántas pistas declara el servicio. */
async function reloadIncompleteTotal(playlistId: number) {
  const detail = await playlistsApi.getPlaylist(playlistId)
  if (!detail) return
  const total = detail.provider_track_total ?? null
  if (selectedPlaylist.value?.id === playlistId) {
    selectedPlaylist.value = { ...selectedPlaylist.value, provider_track_total: total }
  }
  const row = playlists.value.find(item => item.id === playlistId)
  if (row) row.provider_track_total = total
}

async function refreshSelectedPlaylist() {
  const playlist = selectedPlaylist.value
  if (!playlist || typeof playlist.id !== 'number' || playlist.id <= 0 || isRefreshingPlaylist.value) return
  isRefreshingPlaylist.value = true
  try {
    const result = await playlistsApi.refreshPlaylist(playlist.id)
    const summary = describePlaylistRefresh(result)
    if (summary.ok) {
      toast.success(summary.message)
    } else {
      toast.error('Playlist refresh incomplete', summary.message)
    }
    if (selectedPlaylist.value?.id === playlist.id) {
      await selectPlaylist(selectedPlaylist.value)
      await reloadIncompleteTotal(playlist.id)
    }
  } catch (error) {
    toast.error('Failed to refresh playlist', String(error))
  } finally {
    isRefreshingPlaylist.value = false
  }
}

async function loadPlaylistDuplicates(playlistId: number) {
  playlistDuplicates.value = []
  showDuplicatesDialog.value = false
  if (!Number.isSafeInteger(playlistId) || playlistId <= 0) return
  try {
    const candidates = await playlistsApi.getPlaylistDuplicates(playlistId)
    if (selectedPlaylist.value?.id === playlistId) playlistDuplicates.value = candidates
  } catch (error) {
    console.error('Failed to load playlist duplicates', error)
  }
}

async function onDecideDuplicate(otherPlaylistId: number, decision: PlaylistDuplicateDecision) {
  const playlist = selectedPlaylist.value
  if (!playlist || isResolvingDuplicate.value) return
  isResolvingDuplicate.value = true
  try {
    playlistDuplicates.value = await playlistsApi.resolvePlaylistDuplicate(
      playlist.id,
      otherPlaylistId,
      decision
    )
    toast.success(decision === 'merge' ? 'Playlists merged; all sources kept' : 'Marked as not a duplicate')
    if (!playlistDuplicates.value.length) showDuplicatesDialog.value = false
    // P-29: la lista agrupa o separa las entradas según la decisión.
    await loadPlaylists()
  } catch (error) {
    toast.error('Failed to update duplicate', String(error))
  } finally {
    isResolvingDuplicate.value = false
  }
}

async function loadPlaylistConflictState(playlistId: number) {
  if (!Number.isSafeInteger(playlistId) || playlistId <= 0) {
    conflictState.value = null
    return
  }
  try {
    conflictState.value = await playlistsApi.getPlaylistConflictState(playlistId)
  } catch (error) {
    conflictState.value = null
    console.error('Failed to load playlist conflict state', error)
  }
}

async function loadPlaylistPushState(playlistId: number) {
  if (!Number.isSafeInteger(playlistId) || playlistId <= 0) {
    pushState.value = null
    return
  }
  try {
    pushState.value = await playlistsApi.getPlaylistPushState(playlistId)
  } catch (error) {
    pushState.value = null
    console.error('Failed to load playlist push state', error)
  }
}

/**
 * #422: el interruptor devuelve la ficha completa, así que el estado que se ve
 * es el persistido. Solo activa el aviso: no envía nada (#888).
 */
async function onPlaylistPushToggle(event: Event) {
  const playlist = selectedPlaylist.value
  const state = selectedPushState.value
  if (!playlist || !state || isSavingPush.value) return
  const input = event.target as HTMLInputElement
  const mode: PlaylistPushMode = input.checked ? 'push' : 'off'
  isSavingPush.value = true
  try {
    pushState.value = await playlistsApi.setPlaylistPushMode(playlist.id, mode)
    toast.success(mode === 'push' ? 'Unsent changes will be flagged for this playlist' : 'Unsent changes won\'t be flagged for this playlist')
  } catch (error) {
    input.checked = mode !== 'push'
    toast.error('Failed to change the unsent changes flag', String(error))
  } finally {
    isSavingPush.value = false
  }
}

async function onSourcePushToggle(source: PlaylistPushSourceState, event: Event) {
  const playlist = selectedPlaylist.value
  if (!playlist || isSavingPush.value) return
  const input = event.target as HTMLInputElement
  const mode: PlaylistPushMode = input.checked ? 'push' : 'off'
  isSavingPush.value = true
  try {
    pushState.value = await playlistsApi.setPlaylistSourcePushMode(playlist.id, source.account_id, mode)
    toast.success(mode === 'push' ? 'Unsent changes will be flagged for this account' : 'Unsent changes won\'t be flagged for this account')
  } catch (error) {
    input.checked = mode !== 'push'
    toast.error('Failed to change the unsent changes flag for this account', String(error))
  } finally {
    isSavingPush.value = false
  }
}

function openSendDialog(playlist: { id: number; name: string }, accountId: number | null = null) {
  sendTarget.value = { id: playlist.id, name: playlist.name, accountId }
}

/** El envío pudo enlazar la cuenta: relee la ficha y el modo de conflicto. */
async function onPlaylistSent(result: PlaylistSendResult) {
  if (selectedPlaylist.value?.id !== result.playlist_id) return
  await Promise.all([
    loadPlaylistPushState(result.playlist_id),
    loadPlaylistConflictState(result.playlist_id),
  ])
}

function closeSendDialog() {
  const playlistId = sendTarget.value?.id
  sendTarget.value = null
  if (playlistId && selectedPlaylist.value?.id === playlistId) void loadPlaylistPushState(playlistId)
}

function openAccountsFromSend() {
  sendTarget.value = null
  void router?.push('/accounts')
}

/** «Incomplete (N of M)» cuando el servicio declara más pistas de las leídas. */
function incompleteLabel(playlist: Playlist): string | null {
  const total = playlist.provider_track_total
  if (!total || total <= playlist.track_count) return null
  return `Incomplete (${playlist.track_count.toLocaleString()} of ${total.toLocaleString()})`
}

/**
 * #410: la primera edición local de una playlist remota en el modo de fábrica
 * «gana el proveedor» pregunta si pasa a editable o a local. Cancelar aborta la
 * edición: nunca se guarda un cambio que el sync pueda pisar en silencio.
 */
async function ensureConflictModeBeforeEdit(playlist: any = selectedPlaylist.value): Promise<boolean> {
  if (!playlist || typeof playlist.id !== 'number' || playlist.id <= 0) return true

  let state = conflictState.value
  if (!state || state.playlist_id !== playlist.id) {
    try {
      state = await playlistsApi.getPlaylistConflictState(playlist.id)
      if (selectedPlaylist.value?.id === playlist.id) conflictState.value = state
    } catch (error) {
      toast.error('Failed to load conflict mode', String(error))
      return false
    }
  }
  if (!state.requires_mode_choice) return true

  conflictModeTargetId = playlist.id
  showConflictModeDialog.value = true
  return new Promise(resolve => {
    conflictModeResolver = resolve
  })
}

async function onConflictModeChosen(mode: 'editable' | 'gana_local') {
  const playlistId = conflictModeTargetId
  if (playlistId === null) return
  isSavingConflictMode.value = true
  try {
    const state = await playlistsApi.setPlaylistConflictMode(playlistId, mode)
    if (selectedPlaylist.value?.id === playlistId) {
      conflictState.value = state
      void loadPlaylistPushState(playlistId)
    }
    toast.success(
      mode === 'editable'
        ? 'Playlist is now editable; conflicts will go to review'
        : 'Local changes now win for this playlist'
    )
    conflictModeResolver?.(true)
  } catch (error) {
    toast.error('Failed to save conflict mode', String(error))
    conflictModeResolver?.(false)
  } finally {
    isSavingConflictMode.value = false
    showConflictModeDialog.value = false
    conflictModeResolver = null
  }
}

function onConflictModeCancelled() {
  showConflictModeDialog.value = false
  conflictModeResolver?.(false)
  conflictModeResolver = null
}

async function onConflictModeSelected(event: Event) {
  const playlist = selectedPlaylist.value
  if (!playlist) return
  const select = event.target as HTMLSelectElement
  const mode = select.value as PlaylistConflictMode
  const previousMode = conflictState.value?.conflict_mode ?? 'gana_proveedor'
  // P-17: «Provider wins» pisa los cambios locales en la próxima sync; se
  // confirma antes de aplicarlo.
  if (mode === 'gana_proveedor' && previousMode !== 'gana_proveedor') {
    const confirmed = await confirm(
      `With “Provider wins”, the next sync replaces the tracks and name of “${playlist.name}” with the service's version. Edits you made in Syncify are lost.`,
      { title: 'Let the service win?', variant: 'danger', confirmLabel: 'Use provider version' },
    )
    if (!confirmed) {
      select.value = previousMode
      return
    }
  }
  try {
    conflictState.value = await playlistsApi.setPlaylistConflictMode(playlist.id, mode)
    void loadPlaylistPushState(playlist.id)
    toast.success('Conflict mode updated')
  } catch (error) {
    select.value = conflictState.value?.conflict_mode ?? 'gana_proveedor'
    toast.error('Failed to update conflict mode', String(error))
  }
}

async function onResolveConflict(reviewId: number, resolution: PlaylistConflictResolution) {
  if (isResolvingConflict.value) return
  isResolvingConflict.value = true
  try {
    const seen = pendingConflictReviews.value.find(review => review.id === reviewId)?.provider_value
    const entry = await playlistsApi.resolvePlaylistConflictReview(reviewId, resolution, seen)
    pendingConflictReviews.value = pendingConflictReviews.value.filter(review => review.id !== reviewId)
    if (selectedPlaylist.value?.id === entry.playlist_id) {
      if (resolution === 'provider' && entry.conflict_kind === 'name' && entry.provider_value) {
        const name = entry.provider_value
        selectedPlaylist.value = { ...selectedPlaylist.value, name }
        const index = playlists.value.findIndex(playlist => playlist.id === entry.playlist_id)
        if (index >= 0) playlists.value[index] = { ...playlists.value[index], name }
      }
      await loadPlaylistConflictState(entry.playlist_id)
      if (resolution === 'provider' && entry.conflict_kind === 'membership') {
        await selectPlaylist(selectedPlaylist.value)
      }
    }
    if (resolution === 'dismiss') toast.success('Conflict dismissed', 'The playlist was not changed.')
    else toast.success(resolution === 'provider' ? 'Provider value applied' : 'Local value kept')
    if (!pendingConflictReviews.value.length) showConflictReviewsDialog.value = false
  } catch (error) {
    toast.error('Failed to resolve playlist conflict', String(error))
    // Si un refresco cambió la revisión, el diálogo tiene que enseñar la nueva.
    await loadPendingConflictReviews()
  } finally {
    isResolvingConflict.value = false
  }
}

function startEditName() {
  if (!canEditSelectedDetails.value) return
  editingName.value = selectedPlaylist.value.name
  isEditingName.value = true
  nextTick(() => nameInput.value?.focus())
}

async function saveName() {
  if (!canEditSelectedDetails.value) {
    isEditingName.value = false
    return
  }
  const name = editingName.value.trim()
  if (!name || name === selectedPlaylist.value.name) {
    isEditingName.value = false
    return
  }
  if (!(await ensureConflictModeBeforeEdit())) {
    isEditingName.value = false
    return
  }
  try {
    const updated = await playlistsApi.updatePlaylist({ id: selectedPlaylist.value.id, name })
    applyUpdatedPlaylist(updated)
    toast.success('Playlist name saved')
  } catch (error) {
    toast.error('Failed to update playlist name', String(error))
  } finally {
    isEditingName.value = false
  }
}

function cancelEditName() {
  isEditingName.value = false
}

function startEditDescription() {
  if (!canEditSelectedDetails.value) return
  editingDescription.value = selectedPlaylist.value.description || ''
  isEditingDescription.value = true
  nextTick(() => descriptionInput.value?.focus())
}

async function saveDescription() {
  if (!canEditSelectedDetails.value) {
    isEditingDescription.value = false
    return
  }
  const description = editingDescription.value.trim()
  if (description === (selectedPlaylist.value.description || '')) {
    isEditingDescription.value = false
    return
  }
  if (!(await ensureConflictModeBeforeEdit())) {
    isEditingDescription.value = false
    return
  }
  try {
    const updated = await playlistsApi.updatePlaylist({ id: selectedPlaylist.value.id, description })
    applyUpdatedPlaylist(updated)
    toast.success('Playlist description saved')
  } catch (error) {
    toast.error('Failed to update playlist description', String(error))
  } finally {
    isEditingDescription.value = false
  }
}

function cancelEditDescription() {
  isEditingDescription.value = false
}

function applyUpdatedPlaylist(updated: Playlist) {
  if (selectedPlaylist.value?.id === updated.id) {
    selectedPlaylist.value = { ...selectedPlaylist.value, ...updated }
  }
  const index = playlists.value.findIndex(p => p.id === updated.id)
  if (index >= 0) playlists.value[index] = { ...playlists.value[index], ...updated }
}

async function deleteSelectedPlaylist() {
  if (!canDeleteSelectedPlaylist.value) return
  await deletePlaylistWithConfirm(selectedPlaylist.value)
}

async function deletePlaylistWithConfirm(playlist: any) {
  // P-18: en una importada solo se borra la copia de Syncify; se dice cómo volver.
  const service = playlist.is_smart ? null : getPlaylistServiceKey(playlist)
  // Import URL recupera lo que sabe importar; SoundCloud y Apple Music no tienen enlace aún.
  const restore = service && ['spotify', 'qobuz', 'tidal', 'deezer'].includes(service)
    ? ' To restore it, use Import URL with its link.'
    : ''
  const message = service
    ? `Delete playlist “${playlist.name}” from Syncify? It stays on ${formatPlaylistServiceName(service)} and syncs won't bring it back.${restore} The .m3u8 file Syncify wrote for it goes too; your music files stay.`
    : `Delete playlist “${playlist.name}”? The .m3u8 file Syncify wrote for it goes too. Your music files and any copies in your accounts stay.`
  // R13: unified in-app confirmation (previously native window.confirm).
  const confirmed = await confirm(message, {
    title: 'Delete Playlist',
    variant: 'danger',
    confirmLabel: 'Delete'
  })
  if (!confirmed) return
  try {
    await playlistsApi.deletePlaylist(playlist.id)
    playlists.value = playlists.value.filter(p => p.id !== playlist.id)
    playlistMosaicCache.delete(playlist.id)
    const remainingPresentation = { ...playlistPresentation.value }
    delete remainingPresentation[playlist.id]
    playlistPresentation.value = remainingPresentation
    if (selectedPlaylist.value?.id === playlist.id) {
      playlistLoadSeq += 1
      isLoading.value = false
      isLoadingMore.value = false
      cancelPendingPlaylistPlayback()
      selectedPlaylist.value = null
      playlistTracks.value = []
    }
    toast.success('Playlist deleted')
  } catch (error) {
    toast.error('Failed to delete playlist', String(error))
  }
}

const showAddTracks = ref(false)
const isAddingTracks = ref(false)

function openAddTracks() {
  if (canMutateSelectedPlaylist.value) showAddTracks.value = true
}

/** El destino se fija al llamar: cambiar de playlist a mitad no lo desvía. */
async function addTracks(trackIds: number[], target: any = selectedPlaylist.value) {
  if (!acceptsManualTracks(target) || !trackIds.length || isAddingTracks.value) return
  isAddingTracks.value = true
  try {
    if (!(await ensureConflictModeBeforeEdit(target))) return
    await playlistsApi.addTracksToPlaylist(target.id, trackIds)
    showAddTracks.value = false
    if (selectedPlaylist.value?.id === target.id) await selectPlaylist(selectedPlaylist.value)
    await loadPlaylists()
    toast.success(`Added ${trackIds.length} track${trackIds.length === 1 ? '' : 's'} to “${target.name}”`)
  } catch (error) {
    toast.error('Failed to add tracks', String(error))
  } finally {
    isAddingTracks.value = false
  }
}

async function removeTrack(track: any) {
  if (!canMutateSelectedPlaylist.value) return
  const position = track.position
  if (typeof position !== 'number') {
    toast.error('Track position is unavailable; reload the playlist')
    return
  }
  if (!(await ensureConflictModeBeforeEdit())) return
  // Una página pedida antes de borrar trae posiciones que el backend va a
  // recompactar: se descarta y la siguiente espera a `dropRow`.
  rowGeneration += 1
  let releaseRemoval = () => {}
  const removal = new Promise<void>(resolve => { releaseRemoval = resolve })
  rowRemovals = Promise.all([rowRemovals, removal])
  try {
    // PL02 (#155, #367): se quita la ocurrencia clicada, no la de menor
    // posición de esa pista. La `position` viaja junto al track id y el
    // backend borra por `(playlist_id, position)`.
    // Recargar en vez de filtrar por id mantiene las demás repeticiones y el
    // contador tal como quedaron en la base.
    const playlistId = selectedPlaylist.value.id
    const removed = await playlistsApi.removeTracksFromPlaylist(playlistId, [
      { trackId: track.id, position },
    ])
    if (!removed) {
      await selectPlaylist(selectedPlaylist.value)
      toast.error('Track was no longer in the playlist')
      return
    }
    dropRow(playlistId, position)
    toast.success('Track removed from playlist')
  } catch (error) {
    toast.error('Failed to remove track', String(error))
  } finally {
    releaseRemoval()
  }
}

let rowGeneration = 0
let rowRemovals: Promise<unknown> = Promise.resolve()

/** El backend recompacta a 0..n-1: las filas de abajo suben una posición. */
function dropRow(playlistId: number, position: number) {
  if (selectedPlaylist.value?.id !== playlistId) return
  playlistTracks.value = playlistTracks.value
    .filter(row => row.position !== position)
    .map(row => row.position === null || row.position < position
      ? row
      : { ...row, position: row.position - 1, rowKey: `${row.id}:p${row.position - 1}` })
  const aliveIds = new Set(playlistTracks.value.map(row => row.id))
  selectedTracks.value = selectedTracks.value.filter(id => aliveIds.has(id))
  playlistTotal.value = Math.max(0, playlistTotal.value - 1)
  nextPlaylistOffset.value = playlistTracks.value.length
  reconcilePlaylistCount(playlistId, playlistTotal.value)
  updateLoadedPlaylistMosaic()
}

// P-14: un doble clic en Create ya no crea dos playlists.
const isCreatingPlaylist = ref(false)

async function createPlaylist() {
  if (isCreatingPlaylist.value) return
  if (!newPlaylist.value.name.trim()) {
    toast.error('Playlist name is required')
    return
  }

  isCreatingPlaylist.value = true
  try {
    const playlist = await playlistsApi.createPlaylist({
      name: newPlaylist.value.name.trim(),
      description: newPlaylist.value.description.trim() || undefined,
      is_public: newPlaylist.value.public
    })
    
    playlists.value.unshift(playlist)
    showCreateModal.value = false
    newPlaylist.value = { name: '', description: '', public: false }
    selectPlaylist(playlist)
  } catch (error) {
    toast.error('Failed to create playlist', String(error))
  } finally {
    isCreatingPlaylist.value = false
  }
}

function openSmartBuilder(playlist?: Playlist | null) {
  const target = playlist ?? (isSelectedSmartPlaylist.value ? selectedPlaylist.value : null)
  smartEditingPlaylist.value = target ?? null
  smartPlaylistName.value = target?.name ?? ''
  smartRulesDocument.value = parseSmartPlaylistRules(target?.rules_json ?? null)
  smartBaselineName.value = smartPlaylistName.value
  smartBaselineRulesJson.value = serializeSmartPlaylistRules(smartRulesDocument.value)
  showSmartModal.value = true
}

async function closeSmartBuilder() {
  if (isSavingSmartPlaylist.value) return
  if (isSmartPlaylistDirty.value) {
    const confirmed = await confirmSmartDiscard()
    if (!confirmed) return
  }
  showSmartModal.value = false
}

async function saveSmartPlaylist() {
  const editing = smartEditingPlaylist.value
  const name = smartPlaylistName.value.trim()
  if (!hasSmartCondition(smartRulesDocument.value.rules)) {
    toast.error('Add a condition', 'A smart playlist needs at least one condition with a value.')
    return
  }
  const rulesJson = serializeSmartPlaylistRules(smartRulesDocument.value)
  isSavingSmartPlaylist.value = true

  try {
    const saved = editing
      // P-20: sin nombre, el backend conserva el que tenía.
      ? await playlistsApi.updateSmartPlaylist({ playlistId: editing.id, name: name || undefined, rulesJson })
      : await playlistsApi.createSmartPlaylist({ name: name || 'Smart Playlist', rulesJson })
    toast.success(editing ? `Smart playlist "${saved.name}" updated` : `Smart playlist "${saved.name}" created`)
    showSmartModal.value = false
    smartEditingPlaylist.value = null
    await loadPlaylists()
    const found = smartPlaylists.value.find(p => p.id === saved.id)
    if (found) await selectPlaylist(found)
  } catch (err) {
    toast.error(editing ? 'Failed to update smart playlist' : 'Failed to create smart playlist', String(err))
  } finally {
    isSavingSmartPlaylist.value = false
  }
}

function serviceFromPlaylistUrl(rawUrl: string): string | null {
  try {
    const trimmed = rawUrl.trim()
    const withProto = /^https?:\/\//i.test(trimmed) ? trimmed : `https://${trimmed}`
    const host = new URL(withProto).hostname.toLowerCase().replace(/^www\./, '')
    if (host === 'open.spotify.com' || host.endsWith('.spotify.com')) return 'spotify'
    if (host === 'play.qobuz.com' || host.endsWith('.qobuz.com')) return 'qobuz'
    if (host === 'tidal.com' || host.endsWith('.tidal.com')) return 'tidal'
    if (host === 'deezer.com' || host.endsWith('.deezer.com')) return 'deezer'
  } catch {
    return null
  }
  return null
}

async function importMix(url: string) {
  isImporting.value = true
  try {
    const mix = await importTidalMix(url)
    const count = `${mix.track_count} track${mix.track_count === 1 ? '' : 's'}`
    if (mix.problems.length > 0) toast.error(`Some items in “${mix.name}” were not imported`, mix.problems.join('; '))
    else if (!mix.already_imported) toast.success(`Imported “${mix.name}” (${count})`)
    else if (mix.changed) toast.success(`Updated “${mix.name}” (${count})`)
    else toast.info('Mix already up to date', `“${mix.name}” has no changes.`)
    showImportModal.value = false
    importUrl.value = ''
    await loadPlaylists()
    const imported = playlists.value.find(playlist => playlist.id === mix.playlist_id)
    if (imported) await selectPlaylist(imported)
  } catch (error) {
    toast.error('Failed to import the Tidal mix', String(error))
  } finally {
    isImporting.value = false
  }
}

async function importPlaylist() {
  if (isTidalMixUrl(importUrl.value)) return importMix(importUrl.value.trim())
  const service = serviceFromPlaylistUrl(importUrl.value)
  if (!service) {
    toast.error('Unsupported playlist URL', 'Use a Spotify, Qobuz, Tidal, or Deezer URL.')
    return
  }

  isImporting.value = true
  try {
    const imported = await importPlaylistUrl(importUrl.value.trim(), importAccountId.value)
    const count = `${imported.track_count} track${imported.track_count === 1 ? '' : 's'}`
    const from = `${formatPlaylistServiceName(imported.service)} · ${imported.account_name}`
    if (imported.problems.length > 0) toast.error(`Some items in “${imported.name}” were not imported`, imported.problems.join('; '))
    else if (!imported.already_imported) toast.success(`Imported “${imported.name}” (${count})`, from)
    else if (imported.changed) toast.success(`Updated “${imported.name}” (${count})`, from)
    else toast.info('Playlist already up to date', `“${imported.name}” has no changes.`)
    showImportModal.value = false
    importUrl.value = ''
    await loadPlaylists()
    const row = playlists.value.find(playlist => playlist.id === imported.playlist_id)
    if (row) await selectPlaylist(row)
  } catch (error) {
    toast.error('Failed to import the playlist', String(error))
    // Un fallo tardío puede haber dejado la playlist ya importada o recuperada.
    await loadPlaylists()
  } finally {
    isImporting.value = false
  }
}

/** Cuentas activas del servicio de la URL, para elegir cuando hay varias. */
const importAccounts = ref<Account[]>([])
const importAccountId = ref<number | null>(null)
watch(() => serviceFromPlaylistUrl(importUrl.value), async service => {
  importAccounts.value = []
  importAccountId.value = null
  if (!service) return
  try {
    const accounts = (await accountsApi.getAccounts())
      .filter(account => account.is_active && account.service_name.toLowerCase() === service)
    if (serviceFromPlaylistUrl(importUrl.value) === service) importAccounts.value = accounts
  } catch (error) {
    // Sin la lista se prueban todas las cuentas del servicio.
    console.error('Failed to load accounts for import', error)
  }
})

const entityActions = useEntityActions()
const trackMenuAt = ref<{ x: number; y: number; track: any } | null>(null)
const playlistTrackMenu = computed<MenuItem[]>(() => {
  const row = trackMenuAt.value?.track
  if (!row) return []
  if (selectedTracks.value.length > 1 && selectedTracks.value.includes(row.id)) {
    const label = `${selectedTracks.value.length} tracks`
    const items: MenuItem[] = [
      { id: 'selection-play', label: `Play ${label}`, icon: 'play_arrow', run: () => playSelectedTracks() },
      { id: 'selection-queue', label: `Add ${label} to play queue`, icon: 'queue', run: () => queueSelectedTracks() },
      { id: 'selection-download', label: `Download ${label}`, icon: 'download', separatorBefore: true, run: () => downloadSelectedTracks() },
    ]
    if (canMutateSelectedPlaylist.value) {
      items.push({ id: 'selection-remove', label: `Remove ${label} from playlist`, icon: 'playlist_remove', danger: true, separatorBefore: true, run: () => removeSelectedTracks() })
    }
    return items
  }
  const subject = {
    id: row.id,
    title: row.title,
    artist: row.artist,
    album: row.album,
    albumId: row.albumId ?? null,
    artistId: row.artistId ?? null,
    durationMs: row.durationMs ?? null,
    quality: row.quality ?? null,
    explicit: row.explicit === true,
    coverUrl: row.albumArt || null,
    services: row.services ?? [],
    downloadStatus: row.download_status ?? row.downloadStatus ?? null,
  }
  return trackMenu(subject, {
    ...entityActions.trackHandlers(subject),
    playNow: () => playTrackNow(row),
    playFromHere: () => playFromTrack(row),
    // P-07: la descarga de la fila usa downloadTrack (elige Tidal si es la
    // única fuente), que antes no se llamaba desde ningún sitio.
    download: () => downloadTrack(row),
    trailing: [
      { id: 'remove-from-playlist', label: 'Remove from this playlist', icon: 'playlist_remove', danger: true, separatorBefore: true, disabled: !canMutateSelectedPlaylist.value, run: () => removeTrack(row) },
    ],
  })
})

/** C-42 / P-07: reproduce desde la fila elegida y deja el resto de la playlist en cola. */
async function playFromTrack(track: any) {
  if (isPlaylistPlaybackBusy.value) return
  const index = playlistTracks.value.findIndex(row => row.rowKey === track.rowKey || row.id === track.id)
  if (index < 0) {
    await playTrackNow(track)
    return
  }
  const seq = ++playlistPlaybackSeq
  isPlaylistPlaybackBusy.value = true
  try {
    const playlistId = selectedPlaylist.value?.id
    if (hasMoreTracks.value && typeof playlistId === 'number' && typeof player.playFrom === 'function') {
      const first = playlistTracks.value.slice(index, index + PLAY_FROM_HERE_FIRST_WINDOW).map(toPlayerTrack)
      // The queue keeps the order it started with, whatever the view does next.
      const sort = activeTrackSort.value
      const loadMore = createQueryFeeder({
        fetchPage: (offset, limit) => fetchPlaylistPage(playlistId, offset, limit, sort),
        startOffset: index + first.length,
        toPlayerTrack: item => toPlayerTrack(mapToTrack(item, 0)),
      })
      if (seq !== playlistPlaybackSeq) return
      await player.playFrom(first, { loadMore })
      return
    }
    const rows = hasMoreTracks.value ? await selectedPlaylistRows() : playlistTracks.value
    if (seq !== playlistPlaybackSeq || !rows.length) return
    const startAt = Math.max(0, rows.findIndex(row => row.rowKey === track.rowKey || row.id === track.id))
    const queueSlice = rows.slice(startAt).map(toPlayerTrack)
    await player.replaceQueueAndPlay(queueSlice)
  } catch (err) {
    if (seq === playlistPlaybackSeq) toast.error('Could not play track', String(err))
  } finally {
    if (seq === playlistPlaybackSeq) isPlaylistPlaybackBusy.value = false
  }
}

async function playTrackNow(track: any) {
  try {
    await player.play(toPlayerTrack(track))
  } catch (err) {
    toast.error('Could not play track', String(err))
  }
}

function toPlayerTrack(track: any) {
  return buildPlayerTrack(track)
}

async function selectedPlaylistRows(): Promise<any[]> {
  if (!hasMoreTracks.value) return playlistTracks.value
  const playlistId = selectedPlaylist.value?.id
  if (typeof playlistId !== 'number') return playlistTracks.value
  // The queue commands return the saved order; a view sort has to be paged.
  if (activeTrackSort.value) {
    const sorted: ReturnType<typeof mapToTrack>[] = []
    let page: LibraryPage
    do {
      page = await fetchPlaylistPage(playlistId, sorted.length, PLAYLIST_COMPARE_SIZE)
      sorted.push(...page.tracks.map((track, index) => mapToTrack(track, sorted.length + index)))
    } while (page.has_more && page.tracks.length)
    return sorted
  }
  const tracks = playlistId === FAVORITES_PLAYLIST_ID
    ? await getFavoriteQueueTracks()
    : await libraryApi.getPlaylistQueueTracks(playlistId)
  return tracks.map((track, index) => ({
    ...track,
    position: index,
    rowKey: `${track.id}:p${index}`,
  }))
}

async function runWithAllPlaylistTracks(
  action: (tracks: any[]) => Promise<void>,
  errorMessage: string,
) {
  if (isPlaylistPlaybackBusy.value || !playlistTracks.value.length) return

  const seq = ++playlistPlaybackSeq
  isPlaylistPlaybackBusy.value = true
  try {
    const tracks = await selectedPlaylistRows()
    if (seq !== playlistPlaybackSeq || !tracks.length) return
    await action(tracks)
  } catch (err) {
    if (seq === playlistPlaybackSeq) toast.error(errorMessage, String(err))
  } finally {
    if (seq === playlistPlaybackSeq) isPlaylistPlaybackBusy.value = false
  }
}

async function playAll() {
  // Phase 1 fix: the previous comment was wrong — playNext inserts at the
  // front, so chaining slice(1)+playNext reversed the playlist order.
  // replaceQueueAndPlay plays the first track and queues the rest in the
  // list's real order.
  await runWithAllPlaylistTracks(
    tracks => player.replaceQueueAndPlay(tracks.map(toPlayerTrack)),
    'Could not play playlist',
  )
}

// ==============================================
// S201: Download Playlist — Mode A (M3U) and Mode B (queue)
// ==============================================

function selectedNumericPlaylistId(): number | null {
  const id = selectedPlaylist.value?.id
  return typeof id === 'number' && id > 0 ? id : null
}

// #17: calidad elegida en el botón partido; sin elegir, la de siempre (hires).
const playlistDownloadQuality = ref<JobQuality | undefined>(undefined)

function openDownloadModal(quality?: JobQuality) {
  playlistDownloadQuality.value = quality
  if (!selectedPlaylist.value || selectedNumericPlaylistId() === null) {
    toast.warning('Select a playlist', 'Choose a real playlist to download (Favorites does not apply).')
    return
  }
  downloadResult.value = null
  showMissingDetails.value = false
  showDownloadModal.value = true
}

function closeDownloadModal() {
  if (isDownloadBusy.value) return
  showDownloadModal.value = false
}

function sanitizeFileBaseName(name: string): string {
  return displayPlaylistName(name).replace(/[\\/:*?"<>|]/g, '_').trim() || UNTITLED_PLAYLIST_NAME
}

/**
 * Mode A "Only the ones I already have": save-dialog + export_playlist_m3u.
 * The backend checks each file with a real stat() and writes the .m3u only
 * with verified tracks; the {total, verified, missing} counts are real.
 */
async function downloadExistingAsM3u() {
  const playlistId = selectedNumericPlaylistId()
  if (playlistId === null) return
  isExportingM3u.value = true
  try {
    const target = await toolsApi.pickSaveFilePath({
      title: 'Export Playlist (.m3u)',
      defaultPath: `${sanitizeFileBaseName(selectedPlaylist.value?.name ?? '')}.m3u`,
      filters: [{ name: 'Playlist M3U', extensions: ['m3u'] }],
    })
    if (!target) return // cancelled by the user
    const res = await exportPlaylistM3u(playlistId, target.path, target.grantToken)
    downloadResult.value = {
      mode: 'm3u',
      total: res.total_tracks,
      verified: res.verified_count,
      missing: res.missing_tracks,
      filePath: res.file_path,
    }
    if (res.verified_count === 0) toast.warning('M3U exported with no tracks', `None of the ${res.total_tracks} tracks has a downloaded file yet.`)
    else toast.success('M3U exported', `${res.verified_count}/${res.total_tracks} tracks verified`)
    showDownloadModal.value = false
  } catch (error: any) {
    toast.error('Could not export M3U', String(error?.message || error || ''))
  } finally {
    isExportingM3u.value = false
  }
}

function openExportModal(playlist: Playlist | null) {
  if (!playlist || typeof playlist.id !== 'number' || playlist.id <= 0) return
  exportTargetPlaylist.value = playlist
  showExportModal.value = true
}

function closeExportModal() {
  if (isExportingFile.value) return
  showExportModal.value = false
}

async function exportPlaylistAs(format: 'csv' | 'json' | 'txt') {
  const targetPlaylist = exportTargetPlaylist.value ?? selectedPlaylist.value
  const playlistId = typeof targetPlaylist?.id === 'number' && targetPlaylist.id > 0 ? targetPlaylist.id : null
  if (playlistId === null) return
  const filterLabels: Record<'csv' | 'json' | 'txt', string> = {
    csv: 'CSV Playlist',
    json: 'JSON Playlist',
    txt: 'Text Playlist',
  }
  isExportingFile.value = true
  try {
    const target = await toolsApi.pickSaveFilePath({
      title: `Export Playlist (.${format})`,
      defaultPath: `${sanitizeFileBaseName(targetPlaylist?.name ?? '')}.${format}`,
      filters: [{ name: filterLabels[format], extensions: [format] }],
    })
    if (!target) return
    const res = await exportPlaylistFile(playlistId, target.path, target.grantToken)
    toast.success(
      `${res.format.toUpperCase()} exported`,
      `${res.track_count} tracks saved to ${res.file_path}`,
    )
    showExportModal.value = false
  } catch (error: unknown) {
    toast.error(`Could not export ${format.toUpperCase()}`, formatActionError(error))
  } finally {
    isExportingFile.value = false
  }
}

/**
 * Mode B "Download missing tracks": resolves missing track IDs in a single
 * backend query and queues them through enqueueDownloads,
 * with the same priority/quality as manual queueing from Library.
 * The displayed counters come straight from the engine.
 */
async function downloadMissingTracks() {
  const playlistId = selectedNumericPlaylistId()
  if (playlistId === null) return
  isQueueingMissing.value = true
  try {
    const missingIds = await libraryApi.getPlaylistMissingDownloadTrackIds(playlistId)

    if (missingIds.length === 0) {
      // #874: no job will close for this playlist, so the .m3u8 is written
      // now with the same backend writer the job close uses.
      try {
        const filePath = await writePlaylistM3u8(playlistId)
        if (filePath) {
          toast.success('Playlist file updated', 'You already have all tracks in this playlist; its .m3u8 was rewritten.')
        } else {
          toast.info('Nothing to download', 'You already have all tracks in this playlist; no downloaded file was found to list.')
        }
      } catch (error: any) {
        toast.error('Could not write playlist file', String(error?.message || error || ''))
      }
      showDownloadModal.value = false
      return
    }

    // Same policy as manual queueing in Library: priority 50, the user's quality, fallback allowed.
    const res = await enqueueDownloads({
      target: 'tracks',
      trackIds: missingIds,
      priority: 50,
      // P-09: «Default» sigue tu límite de Settings; antes forzaba Hi-Res.
      qualityPreference: playlistDownloadQuality.value ?? await defaultDownloadQuality(),
      allowFallback: true,
      jobKind: 'playlist',
      playlistId,
    })

    const enqueued = res.enqueued
    downloadResult.value = {
      mode: 'queue',
      enqueued,
      deduplicated: res.deduplicated,
      skipped: res.skipped,
      skipReason: res.skipReasons[0],
    }
    // P-10: con 0 en cola no hay éxito que anunciar; se dice por qué.
    const refusal = enqueueRefusal(res)
    if (refusal) toast.warning('Nothing queued', refusal)
    else toast.success('Tracks queued', `${enqueued} of ${missingIds.length} in the download queue.`)
    showDownloadModal.value = false
  } catch (error: any) {
    const errStr = String(error?.message || error || '')
    if (errStr.includes('SourceIdentityMissing')) {
      toast.error('Source identity missing', 'Some tracks have no download provider available.')
    } else {
      toast.error(`Could not queue playlist: ${errStr}`)
    }
  } finally {
    isQueueingMissing.value = false
  }
}

function missingReasonLabel(reason: string): string {
  if (reason === 'sin_archivo_local') return 'No local file'
  if (reason === 'archivo_no_encontrado') return 'File not found'
  return reason
}

async function downloadTrack(track: any) {
  try {
    // Item 63: a track whose available source is Tidal (and not Qobuz) asks
    // for Tidal, so it downloads through the Tidal pipeline with the same
    // queue, states and progress as a Qobuz download.
    const availableServices = String(track.available_services || track.services || '')
      .split(',')
      .map(s => s.trim().toLowerCase())
      .filter(Boolean)
    const tidalOnly = availableServices.includes('tidal') && !availableServices.includes('qobuz')

    const res = await enqueueDownloads({
      target: 'tracks',
      trackIds: [track.id],
      ...(tidalOnly ? { serviceName: 'tidal' } : {}),
      qualityPreference: await defaultDownloadQuality(),
      allowFallback: true,
    })
    const refusal = enqueueRefusal(res)
    if (refusal) toast.warning('Not queued', `${track.title}: ${refusal}`)
    else toast.success('Queued for download', track.title)
  } catch (error: any) {
    const errStr = String(error?.message || error || '')
    if (errStr.includes('SourceIdentityMissing')) {
      toast.error('Source identity missing', `Track "${track.title}" has no available provider source.`)
    } else {
      toast.error(`Failed to enqueue: ${errStr}`)
    }
  }
}

/**
 * P-06: Shuffle pone en cola TODA la playlist en orden aleatorio y empieza
 * por la primera; antes sonaba una sola pista al azar y se acababa.
 */
async function shufflePlay() {
  await runWithAllPlaylistTracks(async (tracks) => {
    const shuffled = [...tracks]
    for (let i = shuffled.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1))
      ;[shuffled[i], shuffled[j]] = [shuffled[j], shuffled[i]]
    }
    await player.replaceQueueAndPlay(shuffled.map(toPlayerTrack))
  }, 'Could not shuffle playlist')
}

async function playPlaylist(playlist: any) {
  if (selectedPlaylist.value?.id !== playlist.id) {
    await selectPlaylist(playlist)
  }
  await playAll()
}

// Sidebar options menu: opening it never deletes anything on its own.
const playlistMenu = ref<{ playlist: any; x: number; y: number } | null>(null)

const playlistOptionsItems = computed<MenuItem[]>(() => {
  const playlist = playlistMenu.value?.playlist
  if (!playlist) return []
  return buildPlaylistMenu({
    play: () => menuPlayPlaylist(playlist),
    open: () => menuSelectPlaylist(playlist),
    editRules: playlist.is_smart ? () => menuEditSmartPlaylist(playlist) : undefined,
    rename: () => menuStartEditName(playlist),
    canRename: canRenameMenuPlaylist.value,
    clone: () => menuClonePlaylist(playlist),
    canClone: canDeleteMenuPlaylist.value,
    merge: () => menuMergePlaylist(playlist),
    canMerge: canDeleteMenuPlaylist.value,
    split: () => menuSplitPlaylist(playlist),
    canSplit: canDeleteMenuPlaylist.value && (playlist.track_count ?? 0) >= 2,
    exportList: () => menuExportPlaylist(playlist),
    canExportList: canDeleteMenuPlaylist.value,
    send: () => menuSendPlaylist(playlist),
    canSend: canDeleteMenuPlaylist.value,
    remove: () => menuDeletePlaylist(playlist),
    canRemove: canDeleteMenuPlaylist.value,
  })
})

const playlistToolsItems = computed<MenuItem[]>(() => {
  const playlist = selectedPlaylist.value
  if (!playlist || typeof playlist.id !== 'number' || playlist.id <= 0) return []
  const items: MenuItem[] = [
    {
      id: 'clone',
      label: 'Clone playlist',
      icon: 'content_copy',
      disabled: isCloningPlaylist.value,
      run: () => {
        closePlaylistToolsMenu()
        void cloneTargetPlaylist(playlist)
      },
    },
    {
      id: 'merge',
      label: 'Merge playlists…',
      icon: 'call_merge',
      run: () => {
        closePlaylistToolsMenu()
        openMergeModal(playlist)
      },
    },
    {
      id: 'split',
      label: 'Split playlist…',
      icon: 'call_split',
      disabled: Math.max(playlistTotal.value, playlist.track_count ?? 0) < 2,
      run: () => {
        closePlaylistToolsMenu()
        openSplitModal(playlist)
      },
    },
    {
      id: 'export',
      label: 'Export track list…',
      icon: 'download',
      separatorBefore: true,
      run: () => {
        closePlaylistToolsMenu()
        openExportModal(playlist)
      },
    },
  ]
  if (canMutateSelectedPlaylist.value) {
    items.push({
      id: 'shuffle-order',
      label: 'Shuffle track order',
      icon: 'shuffle',
      separatorBefore: true,
      disabled: isSortingPlaylist.value || playlistTotal.value < 2,
      run: () => {
        closePlaylistToolsMenu()
        void shuffleSelectedPlaylistTracks()
      },
    })
  }
  return items
})

function openPlaylistToolsMenu(event: MouseEvent) {
  event.stopPropagation()
  if (playlistToolsMenu.value) {
    closePlaylistToolsMenu()
    return
  }
  const target = event.currentTarget as HTMLElement | null
  const anchor = target?.getBoundingClientRect()
  playlistToolsMenu.value = {
    x: anchor ? anchor.left : event.clientX,
    y: anchor ? anchor.bottom + 4 : event.clientY,
  }
}

function closePlaylistToolsMenu() {
  playlistToolsMenu.value = null
}

const canAppendToMergeAnchor = computed(() => acceptsManualTracks(mergeAnchorPlaylist.value))

const mergeCandidatePlaylists = computed(() => {
  const anchorId = mergeAnchorPlaylist.value?.id ?? null
  return playlists.value.filter((pl) => {
    if (typeof pl.id !== 'number' || pl.id <= 0) return false
    if (mergeMode.value === 'append' && pl.id === anchorId) return false
    return true
  })
})

const canSubmitMerge = computed(() => {
  if (mergeMode.value === 'append') {
    return canAppendToMergeAnchor.value && mergeSourceIds.value.length >= 1
  }
  return mergeSourceIds.value.length >= 2
})

function setMergeMode(mode: MergePlaylistsMode) {
  if (mode === 'append' && !canAppendToMergeAnchor.value) return
  mergeMode.value = mode
  const anchorId = mergeAnchorPlaylist.value?.id
  if (mode === 'append') {
    mergeSourceIds.value = mergeSourceIds.value.filter((id) => id !== anchorId)
  } else if (typeof anchorId === 'number' && anchorId > 0 && !mergeSourceIds.value.includes(anchorId)) {
    mergeSourceIds.value = [anchorId, ...mergeSourceIds.value]
  }
}

function toggleMergeSource(playlistId: number) {
  if (mergeSourceIds.value.includes(playlistId)) {
    mergeSourceIds.value = mergeSourceIds.value.filter((id) => id !== playlistId)
  } else {
    mergeSourceIds.value = [...mergeSourceIds.value, playlistId]
  }
}

function openMergeModal(playlist: Playlist | null) {
  if (!playlist || typeof playlist.id !== 'number' || playlist.id <= 0) return
  mergeAnchorPlaylist.value = playlist
  const canAppend = acceptsManualTracks(playlist)
  mergeMode.value = canAppend ? 'append' : 'join'
  mergeSourceIds.value = canAppend ? [] : [playlist.id]
  mergeNewName.value = ''
  mergeDeduplicate.value = true
  showMergeModal.value = true
}

async function submitMergePlaylists() {
  const anchor = mergeAnchorPlaylist.value
  if (!anchor || isMergingPlaylists.value || !canSubmitMerge.value) return
  const mode = mergeMode.value
  const sourcePlaylistIds = [...mergeSourceIds.value]
  const newName = mergeNewName.value.trim() || null
  const deduplicate = mergeDeduplicate.value
  isMergingPlaylists.value = true
  try {
    if (mode === 'append') {
      const approved = await ensureConflictModeBeforeEdit(anchor)
      if (!approved || !showMergeModal.value || mergeAnchorPlaylist.value?.id !== anchor.id) return
    }
    const result = await playlistsApi.mergePlaylists({
      mode,
      sourcePlaylistIds,
      targetPlaylistId: mode === 'append' ? anchor.id : null,
      newName: mode === 'join' ? newName : null,
      deduplicate,
    })
    showMergeModal.value = false
    await loadPlaylists()
    const target = playlists.value.find((p) => p.id === result.playlistId)
    if (target) {
      await selectPlaylist(target)
    } else if (selectedPlaylist.value?.id === result.playlistId) {
      await selectPlaylist(selectedPlaylist.value)
    }
    const skippedNote = result.duplicatesSkipped > 0 ? ` (${result.duplicatesSkipped} duplicates skipped)` : ''
    toast.success(
      mode === 'append'
        ? `Added ${result.addedCount} tracks to “${result.name}”${skippedNote}`
        : `Created “${result.name}” with ${result.trackCount} tracks${skippedNote}`,
    )
  } catch (error) {
    toast.error('Failed to merge playlists', String(error))
  } finally {
    isMergingPlaylists.value = false
  }
}

const splitTargetTrackCount = computed(() => {
  const target = splitTargetPlaylist.value
  if (!target) return 0
  if (selectedPlaylist.value?.id === target.id && playlistTotal.value > 0) {
    return playlistTotal.value
  }
  return target.track_count ?? 0
})

const canSubmitSplit = computed(() => {
  const total = splitTargetTrackCount.value
  if (total < 2) return false
  const val = Number(splitValue.value)
  if (!Number.isInteger(val)) return false
  if (splitMode.value === 'by_part_count') {
    return val >= 2 && val <= total
  }
  return val >= 1 && val < total
})

const splitValueField = useFieldError({
  fieldId: 'split-value',
  error: () => !canSubmitSplit.value,
  describedBy: () => (canSubmitSplit.value ? 'split-value-hint' : undefined),
})

const splitPreviewText = computed(() => {
  const total = splitTargetTrackCount.value
  const val = Number(splitValue.value)
  if (total < 2) return 'This playlist needs at least 2 tracks to split.'
  if (!Number.isInteger(val) || val < 1) {
    return splitMode.value === 'by_part_count'
      ? `Enter a whole number between 2 and ${total}.`
      : `Enter a whole number between 1 and ${total - 1}.`
  }
  if (splitMode.value === 'by_part_count') {
    if (val < 2) return `Choose at least 2 parts (between 2 and ${total}).`
    if (val > total) return `Part count cannot exceed ${total} tracks. Enter a number up to ${total}.`
    const perPart = Math.ceil(total / val)
    return `Creates ${val} playlists of up to ${perPart} tracks each.`
  }
  if (val >= total) return `Enter fewer than ${total} tracks per part to create at least 2 parts.`
  const parts = Math.ceil(total / val)
  return `Creates ${parts} playlists of up to ${val} tracks each.`
})

function openSplitModal(playlist: Playlist | null) {
  if (!playlist || typeof playlist.id !== 'number' || playlist.id <= 0) return
  splitTargetPlaylist.value = playlist
  splitMode.value = 'by_part_count'
  splitValue.value = 2
  splitNamePrefix.value = playlist.name || ''
  showSplitModal.value = true
}

async function submitSplitPlaylist() {
  const target = splitTargetPlaylist.value
  if (!target || isSplittingPlaylist.value || !canSubmitSplit.value) return
  isSplittingPlaylist.value = true
  try {
    const result = await playlistsApi.splitPlaylist({
      playlistId: target.id,
      mode: splitMode.value,
      value: Number(splitValue.value),
      namePrefix: splitNamePrefix.value.trim() || null,
    })
    showSplitModal.value = false
    await loadPlaylists()
    const firstPartId = result.parts[0]?.playlistId
    const firstPart = firstPartId ? playlists.value.find((p) => p.id === firstPartId) : null
    if (firstPart) {
      await selectPlaylist(firstPart)
    }
    toast.success(`Split into ${result.parts.length} playlists`)
  } catch (error) {
    toast.error('Failed to split playlist', String(error))
  } finally {
    isSplittingPlaylist.value = false
  }
}

async function cloneTargetPlaylist(playlist: Playlist | null) {
  if (!playlist || typeof playlist.id !== 'number' || playlist.id <= 0 || isCloningPlaylist.value) return
  isCloningPlaylist.value = true
  try {
    const cloned = await playlistsApi.clonePlaylist(playlist.id)
    await loadPlaylists()
    const created = playlists.value.find((p) => p.id === cloned.playlistId)
    if (created) {
      await selectPlaylist(created)
    }
    toast.success(`Cloned as “${cloned.name}” (${cloned.trackCount} tracks)`)
  } catch (error) {
    toast.error('Failed to clone playlist', String(error))
  } finally {
    isCloningPlaylist.value = false
  }
}

function trackSortAriaLabel(by: Exclude<PlaylistTrackSortBy, 'shuffle'>, label: string): string {
  if (activeTrackSort.value?.by !== by) {
    return `Sort by ${label}`
  }
  const direction = activeTrackSort.value.direction === 'asc' ? 'ascending' : 'descending'
  return `Sort by ${label}, ${direction}`
}

async function toggleViewTrackSort(sortBy: ViewTrackSortBy) {
  const playlist = selectedPlaylist.value
  if (!playlist || isSortingPlaylist.value) return
  const current = activeTrackSort.value
  if (!current || current.by !== sortBy) {
    activeTrackSort.value = { by: sortBy, direction: 'asc' }
  } else if (current.direction === 'asc') {
    activeTrackSort.value = { by: sortBy, direction: 'desc' }
  } else {
    activeTrackSort.value = null
  }
  await selectPlaylist(playlist)
}

async function resetViewTrackSort() {
  const playlist = selectedPlaylist.value
  if (!playlist || !activeTrackSort.value || isSortingPlaylist.value) return
  activeTrackSort.value = null
  await selectPlaylist(playlist)
}

async function undoPlaylistOrder(
  playlistId: number,
  previousOrder: Array<{ trackId: number; newPosition: number }>,
) {
  if (!previousOrder.length) return
  try {
    await playlistsApi.reorderPlaylistTracks(playlistId, previousOrder)
    if (selectedPlaylist.value?.id === playlistId) {
      activeTrackSort.value = null
      await selectPlaylist(selectedPlaylist.value)
    }
    toast.success('Previous track order restored')
  } catch (error) {
    toast.error('Failed to restore previous track order', String(error))
  }
}

async function saveActiveTrackSort() {
  const playlist = selectedPlaylist.value
  const sort = activeTrackSort.value
  if (!playlist || !sort || !canMutateSelectedPlaylist.value || isSortingPlaylist.value) return
  isSortingPlaylist.value = true
  try {
    if (!(await ensureConflictModeBeforeEdit(playlist))) return
    if (selectedPlaylist.value?.id !== playlist.id) return
    const result = await playlistsApi.sortPlaylistTracks(playlist.id, sort.by, sort.direction)
    if (selectedPlaylist.value?.id === playlist.id) activeTrackSort.value = null
    await selectPlaylist(playlist)
    const actions = result.previousOrder.length > 0
      ? [{
          label: 'Undo',
          primary: true,
          kind: 'resolve' as const,
          handler: () => undoPlaylistOrder(playlist.id, result.previousOrder),
        }]
      : undefined
    toast.success(
      'Playlist order saved',
      'The current sort order is now saved.',
      actions,
      actions ? UNDO_TOAST_DURATION_MS : undefined,
    )
  } catch (error) {
    toast.error('Failed to save playlist order', String(error))
  } finally {
    isSortingPlaylist.value = false
  }
}

async function shuffleSelectedPlaylistTracks() {
  const playlist = selectedPlaylist.value
  if (!playlist || !canMutateSelectedPlaylist.value || isSortingPlaylist.value || playlistTotal.value < 2) return
  const confirmed = await toast.confirm(
    'This will permanently replace the saved track order with a random shuffle. You can undo right after.',
    {
      title: 'Shuffle track order?',
      variant: 'warning',
      confirmLabel: 'Shuffle order',
      cancelLabel: 'Cancel',
    },
  )
  if (!confirmed || selectedPlaylist.value?.id !== playlist.id) return
  isSortingPlaylist.value = true
  try {
    if (!(await ensureConflictModeBeforeEdit(playlist))) return
    if (selectedPlaylist.value?.id !== playlist.id) return
    const result = await playlistsApi.sortPlaylistTracks(playlist.id, 'shuffle', 'asc')
    activeTrackSort.value = null
    await selectPlaylist(playlist)
    const actions = result.previousOrder.length > 0
      ? [{
          label: 'Undo',
          primary: true,
          kind: 'resolve' as const,
          handler: () => undoPlaylistOrder(playlist.id, result.previousOrder),
        }]
      : undefined
    toast.success(
      'Playlist tracks shuffled',
      'Saved track order updated.',
      actions,
      actions ? UNDO_TOAST_DURATION_MS : undefined,
    )
  } catch (error) {
    toast.error('Failed to shuffle playlist tracks', String(error))
  } finally {
    isSortingPlaylist.value = false
  }
}

function openPlaylistMenu(event: MouseEvent, playlist: any) {
  event.preventDefault()
  event.stopPropagation()

  const target = event.currentTarget as HTMLElement | null
  const anchor = target?.getBoundingClientRect()
  const atCursor = event.type === 'contextmenu' || !anchor
  playlistMenu.value = {
    playlist,
    x: atCursor ? event.clientX : anchor.right - 224,
    y: atCursor ? event.clientY : anchor.bottom + 4,
  }
}

function closePlaylistMenu() {
  playlistMenu.value = null
}

/** The menu acts on its own entry, which may not be the selected one. */
const canRenameMenuPlaylist = computed(() => {
  const id = playlistMenu.value?.playlist?.id
  return typeof id === 'number' && id > 0
})

const canDeleteMenuPlaylist = computed(() => {
  const id = playlistMenu.value?.playlist?.id
  return typeof id === 'number' && id > 0
})

async function menuSelectPlaylist(playlist = playlistMenu.value?.playlist) {
  closePlaylistMenu()
  if (playlist) await selectPlaylist(playlist)
}

async function menuPlayPlaylist(playlist = playlistMenu.value?.playlist) {
  closePlaylistMenu()
  if (playlist) await playPlaylist(playlist)
}

async function menuStartEditName(playlist = playlistMenu.value?.playlist) {
  closePlaylistMenu()
  if (!playlist) return
  await selectPlaylist(playlist)
  startEditName()
}

async function menuEditSmartPlaylist(playlist = playlistMenu.value?.playlist) {
  closePlaylistMenu()
  if (!playlist) return
  await selectPlaylist(playlist)
  openSmartBuilder(playlist)
}

function menuSendPlaylist(playlist = playlistMenu.value?.playlist) {
  closePlaylistMenu()
  if (playlist) openSendDialog(playlist)
}

function menuClonePlaylist(playlist = playlistMenu.value?.playlist) {
  closePlaylistMenu()
  if (playlist) void cloneTargetPlaylist(playlist)
}

function menuMergePlaylist(playlist = playlistMenu.value?.playlist) {
  closePlaylistMenu()
  if (playlist) openMergeModal(playlist)
}

function menuSplitPlaylist(playlist = playlistMenu.value?.playlist) {
  closePlaylistMenu()
  if (playlist) openSplitModal(playlist)
}

function menuExportPlaylist(playlist = playlistMenu.value?.playlist) {
  closePlaylistMenu()
  if (playlist) openExportModal(playlist)
}

async function menuDeletePlaylist(playlist = playlistMenu.value?.playlist) {
  closePlaylistMenu()
  if (playlist) await deletePlaylistWithConfirm(playlist)
}

/** P-04: servicios enlazados de la playlist abierta (`playlist_sources`). */
const selectedLinkedServices = computed<string[]>(() =>
  String(selectedPlaylist.value?.linked_services ?? '')
    .split(',')
    .map(s => s.trim())
    .filter(Boolean))

/** P-04: duración total de la playlist, p. ej. «1 h 05 min» o «42 min». */
function formatPlaylistDuration(ms: number | null | undefined): string {
  const totalMin = Math.round((ms ?? 0) / 60000)
  if (totalMin < 60) return `${totalMin} min`
  const h = Math.floor(totalMin / 60)
  return `${h} h ${String(totalMin % 60).padStart(2, '0')} min`
}

/** P-04: lo que ocupan las pistas ya descargadas. */
function formatPlaylistSize(bytes: number | null | undefined): string {
  const b = bytes ?? 0
  if (b <= 0) return 'Nothing downloaded'
  if (b >= 1024 ** 3) return `${(b / 1024 ** 3).toFixed(1)} GB downloaded`
  return `${Math.max(1, Math.round(b / 1024 ** 2))} MB downloaded`
}

/** Fecha de SQLite (UTC) en la hora local; con hora si `withTime`. */
function formatSqliteDate(value: string, withTime: boolean): string {
  const date = parseSqliteUtc(value)
  if (!date) return value
  return withTime ? date.toLocaleString() : date.toLocaleDateString()
}

function getServiceColor(service: string) {
  const colors: Record<string, string> = {
    spotify: 'bg-ok',
    qobuz: 'bg-info',
    tidal: 'bg-elevated border border-line',
    deezer: 'bg-accent',
    apple_music: 'bg-heart',
    soundcloud: 'bg-warn',
  }
  return colors[service.toLowerCase()] || 'bg-ink-3'
}

// Drag and drop
function onDragStart(event: DragEvent, playlist: any) {
  event.dataTransfer?.setData('playlist', JSON.stringify(playlist))
}

function onTrackDragStart(event: DragEvent, track: any, index: number) {
  if (activeTrackSort.value) {
    event.preventDefault()
    return
  }
  event.dataTransfer?.setData('track', JSON.stringify({ track, index }))
}

function onSidebarDragOver(event: DragEvent) {
  if (event.dataTransfer?.types.includes('track')) event.preventDefault()
}

function warnIfStillAdding(): boolean {
  if (isAddingTracks.value) toast.info('Still adding the previous tracks', 'Drop the track again in a moment.')
  return isAddingTracks.value
}

/** Soltar una pista sobre otra playlist del sidebar la añade a esa. */
async function onSidebarDrop(event: DragEvent, playlist: any) {
  const data = event.dataTransfer?.getData('track')
  if (!data || playlist.id === selectedPlaylist.value?.id) return
  event.preventDefault()
  if (!acceptsManualTracks(playlist) || warnIfStillAdding()) return
  const { track } = JSON.parse(data)
  await selectPlaylist(playlist)
  // Otro drop pudo empezar a añadir mientras cargaba el destino.
  if (warnIfStillAdding()) return
  await addTracks([track.id], playlist)
}

const isReorderingTracks = ref(false)
const {
  statusMessage: playlistReorderStatus,
  announceMove: announcePlaylistTrackMove,
  restoreFocus: restorePlaylistTrackFocus,
} = useListReorder()

function scrollPlaylistRowIntoView(index: number) {
  const container = playlistTracksContainer.value
  if (!container) return
  const rowTop = index * playlistRowHeight.value
  const viewHeight = container.clientHeight || 600
  if (rowTop < container.scrollTop) {
    scrollPlaylistTracksToOffset(rowTop)
  } else if (rowTop + playlistRowHeight.value > container.scrollTop + viewHeight) {
    scrollPlaylistTracksToOffset(rowTop + playlistRowHeight.value - viewHeight)
  }
}

async function reorderPlaylistTrack(
  oldIndex: number,
  newIndex: number,
  focusMode?: 'row' | ReorderDirection,
) {
  if (!canMutateSelectedPlaylist.value || isReorderingTracks.value || activeTrackSort.value) return
  // The last loaded row can move into a page that is not loaded yet.
  if (newIndex === playlistTracks.value.length && hasMoreTracks.value) await loadMorePlaylistTracks()
  if (isLoadingMore.value || isReorderingTracks.value) return
  if (oldIndex < 0 || oldIndex >= playlistTracks.value.length) return
  if (newIndex < 0 || newIndex >= playlistTracks.value.length || oldIndex === newIndex) return
  if (!(await ensureConflictModeBeforeEdit())) return

  const previous = [...playlistTracks.value]
  const movedTrack = previous[oldIndex]
  if (!movedTrack) return
  const fromPosition = typeof movedTrack.position === 'number' ? movedTrack.position : oldIndex
  const targetTrack = previous[newIndex]
  const toPosition = typeof targetTrack?.position === 'number' ? targetTrack.position : newIndex
  const tracks = moveItemInList(previous, oldIndex, newIndex)
  playlistTracks.value = tracks
  const seq = playlistLoadSeq
  const playlistId = selectedPlaylist.value.id
  const stillShowing = () => seq === playlistLoadSeq && selectedPlaylist.value?.id === playlistId

  isReorderingTracks.value = true
  try {
    await playlistsApi.movePlaylistTrack(playlistId, fromPosition, toPosition)
    // P-11: el backend deja las posiciones en 0..n-1 en este orden; sin esto,
    // el siguiente Remove buscaba la posición vieja y fallaba (o quitaba otra
    // repetición). Si mientras tanto se abrió otra playlist, no se pisan sus filas.
    if (!stillShowing()) return
    playlistTracks.value = tracks.map((item, index) => ({
      ...item,
      position: index,
      rowKey: `${item.id}:p${index}`,
    }))
    updateLoadedPlaylistMosaic()
    const totalCount = Math.max(playlistTotal.value, playlistTracks.value.length)
    announcePlaylistTrackMove(movedTrack.title, newIndex, totalCount)
    isReorderingTracks.value = false
    if (focusMode) {
      const movedRowKey = `${movedTrack.id}:p${newIndex}`
      await restorePlaylistTrackFocus(
        () => {
          const rowEl = playlistTracksContainer.value?.querySelector<HTMLElement>(
            `[data-row-key="${movedRowKey}"]`,
          )
          return focusMode === 'row'
            ? rowEl
            : resolveReorderFocusTarget(rowEl, focusMode)
        },
        { scrollIntoView: () => scrollPlaylistRowIntoView(newIndex) },
      )
    }
  } catch (error) {
    if (stillShowing()) playlistTracks.value = previous
    toast.error('Failed to reorder playlist tracks', String(error))
  } finally {
    isReorderingTracks.value = false
  }
}

async function moveTrackByDelta(
  index: number,
  delta: -1 | 1,
  focusMode: 'row' | ReorderDirection = delta < 0 ? 'prev' : 'next',
) {
  const total = Math.max(playlistTotal.value, playlistTracks.value.length)
  const targetIndex = computeAdjacentIndex(index, total, delta)
  if (targetIndex === null) return
  await reorderPlaylistTrack(index, targetIndex, focusMode)
}

function onTrackRowKeydown(event: KeyboardEvent, index: number) {
  if (!canMutateSelectedPlaylist.value || activeTrackSort.value) return
  if (!event.altKey || event.ctrlKey || event.metaKey) return
  if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return
  event.preventDefault()
  const delta: -1 | 1 = event.key === 'ArrowUp' ? -1 : 1
  const fromButton = (event.target as HTMLElement | null)?.closest('button[data-reorder-control]')
  const focusMode: 'row' | ReorderDirection = fromButton
    ? (delta < 0 ? 'prev' : 'next')
    : 'row'
  void moveTrackByDelta(index, delta, focusMode)
}

async function onTrackDrop(event: DragEvent, newIndex: number) {
  const data = event.dataTransfer?.getData('track')
  if (!data || !canMutateSelectedPlaylist.value || activeTrackSort.value) return
  const { index: oldIndex } = JSON.parse(data)
  await reorderPlaylistTrack(oldIndex, newIndex)
}
</script>

<style scoped>
.accordion-enter-active,
.accordion-leave-active {
  transition: all 0.2s ease;
  overflow: hidden;
}

.accordion-enter-from,
.accordion-leave-to {
  opacity: 0;
  max-height: 0;
}

/* X-44: narrow-width master/detail flow and progressive column hiding. */
.playlist-mobile-back {
  display: none;
}

@container page-content (max-width: 940px) {
  .pl-col-added {
    display: none;
  }
}

@container page-content (min-width: 721px) and (max-width: 940px) {
  .playlist-sidebar {
    width: 15rem;
  }
}

@container page-content (max-width: 860px) {
  .pl-col-album {
    display: none;
  }
}

@container page-content (max-width: 720px) {
  .playlist-view {
    flex-direction: column;
  }

  .playlist-view[data-has-selection="false"] .playlist-sidebar {
    width: 100%;
    flex: 1 1 0%;
    min-height: 0;
  }

  .playlist-view[data-has-selection="false"] .playlist-contents {
    display: none;
  }

  .playlist-view[data-has-selection="true"] .playlist-sidebar {
    display: none;
  }

  .playlist-view[data-has-selection="true"] .playlist-contents {
    width: 100%;
    flex: 1 1 0%;
    min-height: 0;
  }

  .playlist-mobile-back {
    display: inline-flex;
  }
}

@container page-content (max-width: 560px) {
  .pl-col-dl,
  .pl-col-duration {
    display: none;
  }

  .pl-col-art {
    width: 2.75rem;
    padding-right: 0.5rem;
  }

  .pl-track-header,
  .track-row {
    padding-inline: var(--space-3);
    gap: var(--space-2);
  }

  .pl-row-index {
    display: none;
  }

  .pl-row-play {
    display: flex;
    align-items: center;
  }
}

@media (hover: none) {
  .pl-row-index {
    display: none;
  }

  .pl-row-play {
    display: flex;
    align-items: center;
  }
}
</style>
