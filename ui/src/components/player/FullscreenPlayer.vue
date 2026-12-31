<template>
  <!-- UI-CORR-1 (10-oct-2026): escape the stacking context of the
       `StatusBar` footer (z-[50]/z-[160]) and of `main` with overflow-hidden. A
       z-[200] child inside that footer could never cover the rest of the app;
       Teleport makes it a direct child of body and keeps the Close/Esc buttons
       and the usePlayer state without duplicating players. -->
  <Teleport to="body">
    <Transition name="fullscreen-fade" @enter="onOverlayEnter" @before-leave="onOverlayLeave">
      <div
        v-if="isFullscreenOpen"
        ref="overlayRef"
        role="dialog"
        aria-modal="true"
        aria-label="Now playing"
        data-playback-shortcuts="allow"
        data-testid="fullscreen-player"
        :data-docked="heroDocked"
        :data-hero-in-dock="heroInDock"
        class="now-playing fixed inset-0 z-[var(--z-player)] bg-base flex flex-col text-ink select-none overflow-hidden"
        tabindex="-1"
      >
        <!-- Immersive blurred album backdrop -->
        <div aria-hidden="true" class="fullscreen-backdrop">
          <img
            v-if="backdropArtUrl"
            :src="backdropArtUrl"
            alt=""
            :class="['fullscreen-backdrop__img', coverViewMode === 'animated' ? 'fullscreen-backdrop__img--animated' : '']"
          />
          <div class="fullscreen-backdrop__veil"></div>
        </div>

        <!-- Top player header bar -->
        <header class="now-playing-header fullscreen-enter-top relative z-20 min-h-14 py-2 px-4 bg-shell/85 backdrop-blur-md border-b border-line flex flex-wrap items-center justify-between gap-3 shrink-0">
          <button
            type="button"
            data-testid="close-fullscreen-player"
            class="btn btn--secondary btn--compact target-min"
            title="Close player (Esc)"
            aria-label="Close player"
            @click="closeFullscreen"
          >
            <AppIcon :name="ICONS.nav.collapse" size="sm" />
            <span class="now-playing-header__back-label">Back to Library</span>
          </button>

          <!-- #35 (pruebas v0.6.6): la siguiente pista de la cola junto a
               «Back to Library»; al pulsarla se abre la pestaña de la cola.
               Sin siguiente, un estado discreto en el mismo sitio (no salta). -->
          <button
            v-if="upNext"
            type="button"
            data-testid="fullscreen-up-next"
            class="now-playing-upnext now-playing-upnext-wrap mr-auto flex items-center gap-2 min-w-0 max-w-[18rem] rounded-lg px-2 py-1 hover:bg-elevated text-left"
            :title="`Up next: ${upNext.title}${upNext.artist ? ` · ${upNext.artist}` : ''}`"
            @click="activeTab = 'queue'"
          >
            <TrackCover :src="upNext.coverUrl" :item-id="upNext.id" :alt="upNext.title" size-class="w-8 h-8" rounded="rounded-md" />
            <span class="min-w-0">
              <span class="block text-label-sm uppercase tracking-wide text-ink-3">Up next</span>
              <span class="block text-xs text-ink truncate">{{ upNext.title }}<span v-if="upNext.artist" class="text-ink-2"> · {{ upNext.artist }}</span></span>
            </span>
          </button>
          <span v-else data-testid="fullscreen-up-next-empty" class="now-playing-upnext-wrap mr-auto text-xs text-ink-3 px-2">End of queue</span>

          <!-- Center view selector (Stitch 14 pill tablist) -->
          <div class="now-playing-header__tabs flex flex-wrap items-center gap-1 bg-surface border border-line rounded-full p-1" role="tablist" aria-label="Full screen player views" @keydown="playerTabs.onKeydown">
            <button
              type="button"
              data-testid="tab-lyrics"
              v-bind="playerTabs.getTabAttrs('lyrics')"
              aria-label="Lyrics Stage"
              title="Lyrics Stage"
              :class="[
                'px-3 py-1 rounded-full text-xs font-medium flex items-center gap-2 transition-colors target-min',
                activeTab === 'lyrics'
                  ? 'bg-accent-tint border border-accent/40 text-ink'
                  : 'border border-transparent text-ink-2 hover:text-ink hover:bg-elevated',
              ]"
              @click="activeTab = 'lyrics'"
            >
              <AppIcon :name="ICONS.nav.lyrics" size="xs" />
              <span class="now-playing-header__tab-label">Lyrics Stage</span>
            </button>

            <button
              type="button"
              data-testid="tab-metadata"
              v-bind="playerTabs.getTabAttrs('metadata')"
              aria-label="Track Metadata"
              title="Track Metadata"
              :class="[
                'px-3 py-1 rounded-full text-xs font-medium flex items-center gap-2 transition-colors target-min',
                activeTab === 'metadata'
                  ? 'bg-accent-tint border border-accent/40 text-ink'
                  : 'border border-transparent text-ink-2 hover:text-ink hover:bg-elevated',
              ]"
              @click="activeTab = 'metadata'"
            >
              <AppIcon :name="ICONS.status.info" size="xs" />
              <span class="now-playing-header__tab-label">Track Metadata</span>
            </button>

            <button
              type="button"
              data-testid="tab-queue"
              v-bind="playerTabs.getTabAttrs('queue')"
              :aria-label="`Playback Queue (${queue.length})`"
              :title="`Playback Queue (${queue.length})`"
              :class="[
                'px-3 py-1 rounded-full text-xs font-medium flex items-center gap-2 transition-colors target-min',
                activeTab === 'queue'
                  ? 'bg-accent-tint border border-accent/40 text-ink'
                  : 'border border-transparent text-ink-2 hover:text-ink hover:bg-elevated',
              ]"
              @click="activeTab = 'queue'"
            >
              <AppIcon :name="ICONS.nav.playlists" size="xs" />
              <span class="now-playing-header__tab-label">Playback Queue ({{ queue.length }})</span>
            </button>

            <button
              v-if="hasBooklet"
              type="button"
              data-testid="tab-booklet"
              v-bind="playerTabs.getTabAttrs('booklet')"
              aria-label="Booklet"
              :class="[
                'px-3 py-1 rounded-full text-xs font-medium flex items-center gap-2 transition-colors target-min',
                activeTab === 'booklet'
                  ? 'bg-accent-tint border border-accent/40 text-ink'
                  : 'border border-transparent text-ink-2 hover:text-ink hover:bg-elevated',
              ]"
              title="Booklet available"
              @click="activeTab = 'booklet'"
            >
              <AppIcon :name="ICONS.media.booklet" size="xs" />
              <span class="now-playing-header__tab-label">Booklet</span>
              <span class="w-2 h-2 rounded-full bg-accent inline-block" aria-hidden="true"></span>
            </button>
          </div>

          <div class="flex items-center gap-2 shrink-0">
            <button
              type="button"
              data-testid="toggle-cover-mode"
              class="btn btn--secondary btn--compact target-min"
              :aria-pressed="coverViewMode === 'animated'"
              :aria-label="coverToggle.name"
              :title="coverToggle.title"
              @click="toggleCoverMode"
            >
              <AppIcon :name="ICONS.library.animatedCover" size="xs" class="text-accent-ink" />
              <span class="now-playing-header__backdrop-label">{{ coverToggle.label }}</span>
            </button>
            <button
              type="button"
              class="btn btn--secondary btn--icon target-min"
              title="Window fullscreen"
              aria-label="Window fullscreen"
              @click="toggleNativeFullscreen"
            >
              <AppIcon :name="isNativeFullscreen ? ICONS.nav.fullscreenExit : ICONS.nav.fullscreen" size="md" />
            </button>
          </div>
        </header>

        <div
          v-if="hasPlaybackError"
          class="relative z-20 px-4 pt-3 shrink-0"
          data-testid="fullscreen-playback-error"
        >
          <ShellBanner
            tone="error"
            :icon="playbackStatus === 'unavailable' ? ICONS.sync.offline : ICONS.status.error"
            :title="playbackStatus === 'unavailable' ? 'Source unavailable' : 'Playback error'"
          >
            {{ playbackStatusDetail || toggleView.label }}
            <template #actions>
              <button
                type="button"
                class="btn btn--secondary btn--compact target-min text-xs"
                data-testid="fullscreen-playback-retry"
                @click="retryCurrent"
              >Retry</button>
              <button
                type="button"
                class="btn btn--ghost btn--compact target-min text-xs"
                data-testid="fullscreen-playback-skip"
                @click="next"
              >Skip</button>
            </template>
          </ShellBanner>
        </div>

        <!-- Main stage -->
        <div
          class="now-playing-stage relative z-10 flex-1 min-h-0"
          :class="{ 'now-playing-stage--booklet': activeTab === 'booklet' }"
        >
          <!-- What is playing: large beside the lyrics; docked at the bottom
               left, next to the controls, on the other views. -->
          <div
            v-if="!heroInDock"
            data-testid="fullscreen-hero"
            class="now-playing-hero"
          >
            <!-- Cover is ALWAYS the first sibling (#864) -->
            <div
              data-testid="fullscreen-cover-container"
              data-shared-element="now-playing-cover"
              data-glide
              class="now-playing-hero__cover relative aspect-square rounded-xl overflow-hidden shadow-pop border border-line bg-surface flex items-center justify-center group"
            >
              <img
                v-if="showsAnimatedCover && !animatedCoverIsVideo"
                :src="animatedCoverUrl!"
                alt="Animated cover"
                data-testid="animated-cover-img"
                class="w-full h-full object-cover transition-transform duration-500 group-hover:scale-105"
                @error="onAnimatedCoverError()"
              />
              <template v-else-if="showsAnimatedCover">
                <video
                  ref="animatedCoverVideoRef"
                  :src="animatedCoverUrl!"
                  data-testid="animated-cover-video"
                  class="w-full h-full object-cover transition-transform duration-500 group-hover:scale-105"
                  :autoplay="!reducedMotion"
                  loop
                  muted
                  playsinline
                  preload="metadata"
                  @play="animatedCoverPaused = false"
                  @pause="animatedCoverPaused = true"
                  @error="onAnimatedCoverError"
                ></video>
                <button
                  type="button"
                  data-testid="toggle-animated-cover-playback"
                  class="btn btn--secondary btn--icon target-min absolute bottom-2 right-2 z-10 rounded-full bg-shell/85 backdrop-blur-sm"
                  :aria-label="animatedCoverPaused ? 'Play animated cover' : 'Pause animated cover'"
                  :aria-pressed="animatedCoverPaused"
                  :title="animatedCoverPaused ? 'Play animated cover' : 'Pause animated cover'"
                  @click="toggleAnimatedCoverPlayback"
                >
                  <AppIcon :name="animatedCoverPaused ? ICONS.media.play : ICONS.media.pause" size="sm" />
                </button>
              </template>
              <template v-else>
                <img
                  v-if="hdCoverUrl"
                  :src="hdCoverUrl"
                  :alt="current?.title ?? 'HD cover'"
                  data-testid="hd-cover-img"
                  class="w-full h-full object-cover transition-transform duration-500 group-hover:scale-105"
                  @error="hdCoverUrl = null"
                />
                <TrackCover
                  v-else
                  :src="current?.coverUrl"
                  :item-id="current?.id"
                  :alt="current?.album ?? current?.title"
                  size-class="w-full h-full text-5xl"
                  rounded="rounded-lg"
                />
              </template>
            </div>

            <!-- Track Identity -->
            <div class="now-playing-hero__identity space-y-1 min-w-0">
              <div class="now-playing-hero__title-row flex items-center gap-2 min-w-0">
                <h2
                  data-testid="fullscreen-title"
                  class="text-headline text-ink min-w-0"
                  :title="current?.title"
                >
                  <span class="inline-block max-w-full truncate align-top" data-glide data-shared-element="now-playing-title">{{ current?.title ?? 'Nothing playing' }}</span>
                </h2>
                <FavoriteButton v-if="current" class="shrink-0" data-glide :id="current.id" :name="current.title" :initial="current.isFavorite" />
              </div>
              <div class="now-playing-hero__credit text-title-md font-medium">
                <p data-testid="fullscreen-artist" class="min-w-0 text-ink-2">
                  <button
                    v-if="metadata?.artist_id"
                    type="button"
                    data-testid="fullscreen-artist-link"
                    class="now-playing-link inline-block max-w-full truncate align-top"
                    data-glide
                    data-shared-element="now-playing-artist"
                    :title="`Go to ${current?.artist ?? 'artist'}`"
                    @click="goToArtist"
                  >{{ current?.artist ?? '—' }}</button>
                  <span v-else class="inline-block max-w-full truncate align-top" data-glide data-shared-element="now-playing-artist">{{ current?.artist ?? '—' }}</span>
                </p>
                <p v-if="current?.album" data-testid="fullscreen-album" class="min-w-0 text-ink-2">
                  <span class="inline-block max-w-full truncate align-top" data-glide>
                    <span aria-hidden="true">· </span><button v-if="metadata?.album_id" type="button" data-testid="fullscreen-album-link" class="now-playing-link font-semibold text-ink" :title="`Go to ${current.album}`" @click="goToAlbum">{{ current.album }}</button><span v-else class="font-semibold text-ink">{{ current.album }}</span><template v-if="metadata?.release_year"> · {{ metadata.release_year }}</template>
                  </span>
                </p>
              </div>
            </div>

            <!-- Quality, always below the artwork (#864); the cover mode is chosen in the header -->
            <div
              v-if="current"
              data-testid="fullscreen-cover-meta-row"
              class="now-playing-hero__quality flex flex-wrap items-center gap-2"
            >
              <AppBadge
                v-if="qualityBadge"
                :tone="isHiResQuality ? 'gold' : 'ok'"
                :icon="ICONS.settings.processing"
                data-testid="audio-quality-badge"
                data-glide
                :title="qualityBadgeTitle"
              >
                {{ qualityBadge }}
              </AppBadge>
              <span
                v-if="qualityBadge && qualitySource"
                data-testid="audio-quality-source"
                data-glide
                role="img"
                class="inline-flex shrink-0"
                :aria-label="qualitySource.label"
                :title="qualitySource.label"
              >
                <ServiceLogo :service="qualitySource.service" size="lg" />
              </span>
              <AppBadge
                v-if="qualityBadge && qualityMatchNote"
                tone="accent"
                data-testid="audio-quality-match"
                data-glide
                :title="qualityBadgeTitle"
              >
                {{ qualityMatchNote }}
              </AppBadge>
            </div>
          </div>

          <!-- Side Panel: Track Metadata -->
          <div
            v-if="activeTab === 'metadata'"
            v-bind="playerTabs.getPanelAttrs('metadata')"
            data-testid="panel-metadata"
            class="now-playing-panel rounded-xl bg-surface/85 backdrop-blur-md border border-line flex flex-col min-h-0 overflow-hidden shadow-pop"
          >
            <div class="px-4 py-3 bg-shell border-b border-line flex items-center justify-between gap-2 shrink-0">
              <div class="flex items-center gap-2 min-w-0">
                <AppIcon :name="ICONS.status.info" size="md" class="text-accent-ink shrink-0" />
                <h2 class="text-title-md text-ink truncate">Track Metadata</h2>
              </div>
              <button
                type="button"
                class="btn btn--ghost btn--icon target-min"
                title="Close panel"
                aria-label="Close metadata panel"
                @click="activeTab = 'lyrics'"
              >
                <AppIcon :name="ICONS.nav.close" size="md" />
              </button>
            </div>

            <div class="flex-1 overflow-y-auto p-4 space-y-4 min-h-0 text-xs">
              <!-- Release & Credits -->
              <div class="p-3 rounded-md bg-base border border-line space-y-2">
                <h3 class="text-label-sm uppercase text-accent-ink">Release &amp; Credits</h3>
                <div class="grid grid-cols-2 gap-x-3 gap-y-2">
                  <span class="text-ink-2">Title</span>
                  <span class="text-ink font-medium truncate select-text">{{ metadata?.title || current?.title || '—' }}</span>
                  <span class="text-ink-2">Artist</span>
                  <span class="text-ink font-medium truncate">{{ metadata?.artist_name || current?.artist || '—' }}</span>
                  <span class="text-ink-2">Album Artist</span>
                  <span class="text-ink truncate">{{ metadata?.album_artist || '—' }}</span>
                  <span class="text-ink-2">Album</span>
                  <span class="text-ink truncate">{{ metadata?.album_name || current?.album || '—' }}</span>
                  <span class="text-ink-2">Track / Disc</span>
                  <span class="text-ink tabular-nums">
                    {{ metadata?.track_number ? `#${metadata.track_number}` : '—' }}
                    <span v-if="metadata?.total_tracks" class="text-ink-2">/ {{ metadata.total_tracks }}</span>
                    {{ metadata?.disc_number ? `(Disc ${metadata.disc_number}${metadata?.total_discs ? `/${metadata.total_discs}` : ''})` : '' }}
                  </span>
                  <span class="text-ink-2">Release Date</span>
                  <span class="text-ink tabular-nums">{{ metadata?.release_date || metadata?.release_year || '—' }}</span>
                  <span class="text-ink-2">Genre</span>
                  <span class="text-ink truncate">{{ metadata?.genre || '—' }}</span>
                  <span class="text-ink-2">Label</span>
                  <span class="text-ink truncate">{{ metadata?.label || '—' }}</span>
                  <span class="text-ink-2">Duration</span>
                  <span class="text-ink font-mono tabular-nums">{{ formatTrackDuration(metadata?.duration_ms ?? durationSec * 1000, { rounding: 'round' }) }}</span>
                  <span class="text-ink-2">Explicit</span>
                  <span class="text-ink">{{ metadata?.explicit === null || metadata?.explicit === undefined ? '—' : (metadata.explicit ? 'Yes' : 'No') }}</span>
                  <span class="text-ink-2">Added from</span>
                  <span class="text-ink truncate">{{ metadata?.imported_from || metadata?.downloaded_from || '—' }}</span>
                  <span class="text-ink-2">Downloaded from</span>
                  <span class="text-ink truncate">{{ metadata?.downloaded_from || '—' }}</span>
                </div>
              </div>

              <!-- Identifiers & Audio -->
              <div class="p-3 rounded-md bg-base border border-line space-y-2">
                <h3 class="text-label-sm uppercase text-accent-ink">Identifiers &amp; Audio</h3>
                <div class="grid grid-cols-2 gap-x-3 gap-y-2">
                  <span class="text-ink-2">ISRC</span>
                  <span class="text-ink font-mono truncate select-all">{{ metadata?.isrc || '—' }}</span>
                  <span class="text-ink-2">UPC / EAN</span>
                  <span class="text-ink font-mono truncate select-all">{{ metadata?.upc || '—' }}</span>
                  <span class="text-ink-2">BPM</span>
                  <span class="text-ink font-mono">
                    {{ metadata?.bpm ?? '—' }}
                    <span v-if="metadata?.tempo_source" class="text-label-sm text-ink-3 ml-1">
                      {{ metadata.tempo_source }}<template v-if="metadata?.tempo_confidence"> · {{ Math.round(metadata.tempo_confidence * 100) }}%</template>
                    </span>
                  </span>
                  <span class="text-ink-2">Key</span>
                  <span class="text-ink font-mono">{{ metadata?.musical_key || '—' }}</span>
                  <span class="text-ink-2">Track MBID</span>
                  <span class="text-ink font-mono truncate select-all">{{ metadata?.musicbrainz_id || '—' }}</span>
                  <span class="text-ink-2">Album MBID</span>
                  <span class="text-ink font-mono truncate select-all">{{ metadata?.album_musicbrainz_id || '—' }}</span>
                  <span class="text-ink-2">Release MBID</span>
                  <span class="text-ink font-mono truncate select-all">{{ metadata?.musicbrainz_release_id || '—' }}</span>
                  <span class="text-ink-2">File disambiguator</span>
                  <span class="text-ink font-mono truncate">{{ metadata?.file_disambiguator || '—' }}</span>
                </div>
              </div>

              <!-- Local File -->
              <div v-if="metadata?.file_path || metadata?.file_format" class="p-3 rounded-md bg-base border border-line space-y-2">
                <h3 class="text-label-sm uppercase text-accent-ink">Local File</h3>
                <div class="grid grid-cols-2 gap-x-3 gap-y-2">
                  <span class="text-ink-2">Format</span>
                  <span class="text-ink font-mono">{{ metadata?.file_format || '—' }}</span>
                  <span class="text-ink-2">Bit depth</span>
                  <span :class="['font-mono', metadata?.bit_depth && metadata.bit_depth >= 24 ? 'text-quality-gold font-semibold' : 'text-ink']">{{ metadata?.bit_depth ? `${metadata.bit_depth}-bit` : '—' }}</span>
                  <span class="text-ink-2">Sample rate</span>
                  <span :class="['font-mono', metadata?.sample_rate && metadata.sample_rate > 48000 ? 'text-quality-gold font-semibold' : 'text-ink']">{{ metadata?.sample_rate ? `${(metadata.sample_rate / 1000).toFixed(1)} kHz` : '—' }}</span>
                  <span class="text-ink-2">File size</span>
                  <span class="text-ink font-mono">{{ formatBytes(metadata?.file_size_bytes, { empty: '—', minUnit: 'KB', maxUnit: 'MB', decimals: { KB: 0, MB: 1 } }) }}</span>
                  <span class="text-ink-2">Downloaded at</span>
                  <span class="text-ink font-mono">{{ metadata?.downloaded_at ? (parseSqliteUtc(metadata.downloaded_at)?.toLocaleString() ?? metadata.downloaded_at) : '—' }}</span>
                  <span class="text-ink-2">Cover type</span>
                  <span class="text-ink font-mono">{{ coverKindLabel }}</span>
                </div>
              </div>

              <!-- Tags in file -->
              <div v-if="fileTagEntries.length > 0" class="p-3 rounded-md bg-base border border-line space-y-2">
                <h3 class="text-label-sm uppercase text-accent-ink">Tags in file ({{ fileTagEntries.length }})</h3>
                <div class="space-y-1">
                  <div
                    v-for="tag in fileTagEntries"
                    :key="tag.key"
                    class="flex items-start justify-between gap-3 border-b border-line last:border-0 pb-1 last:pb-0"
                  >
                    <span class="font-mono text-label-md text-ink-2 shrink-0">{{ tag.key }}</span>
                    <span class="font-mono text-label-md text-ink text-right break-all select-all">{{ tag.value }}</span>
                  </div>
                </div>
              </div>

              <!-- Sources & Quality -->
              <div v-if="metadata?.sources && metadata.sources.length > 0" class="p-3 rounded-md bg-base border border-line space-y-2">
                <h3 class="text-label-sm uppercase text-accent-ink">Sources &amp; Quality</h3>
                <div class="space-y-2">
                  <div
                    v-for="source in metadata.sources"
                    :key="source.id"
                    class="flex items-center justify-between gap-2 p-2 rounded-md bg-lowest border border-line"
                  >
                    <div class="flex items-center gap-2 min-w-0">
                      <AppIcon :name="ICONS.media.album" size="sm" class="text-accent shrink-0" />
                      <span class="font-medium text-ink uppercase truncate">{{ source.serviceName || 'Local' }}</span>
                      <span class="text-ink-2 shrink-0">({{ source.format || 'Audio' }})</span>
                    </div>
                    <div class="flex items-center gap-2 font-mono text-label-md text-ink-2 shrink-0">
                      <span v-if="source.bitDepth" :class="source.bitDepth >= 24 ? 'text-quality-gold font-semibold' : ''">{{ source.bitDepth }}-bit</span>
                      <span v-if="source.sampleRate" :class="source.sampleRate > 48000 ? 'text-quality-gold font-semibold' : ''">{{ (source.sampleRate / 1000).toFixed(1) }} kHz</span>
                      <span v-if="source.qualityScore" class="text-ok">Score: {{ source.qualityScore }}</span>
                    </div>
                  </div>
                </div>
              </div>

              <!-- Local File Path -->
              <div v-if="metadata?.file_path" class="p-3 rounded-md bg-base border border-line space-y-1">
                <h3 class="text-label-sm uppercase text-accent-ink">Local File Location</h3>
                <p class="font-mono text-label-md text-ink-2 break-all select-all">{{ metadata.file_path }}</p>
              </div>
            </div>
          </div>

          <!-- Side Panel: Playback Queue (#614 virtualized) -->
          <div
            v-else-if="activeTab === 'queue'"
            v-bind="playerTabs.getPanelAttrs('queue')"
            data-testid="panel-queue"
            class="now-playing-panel rounded-xl bg-surface/85 backdrop-blur-md border border-line flex flex-col min-h-0 overflow-hidden shadow-pop"
          >
            <div class="px-4 py-3 bg-shell border-b border-line flex items-center justify-between gap-2 shrink-0">
              <div class="flex items-center gap-2 min-w-0">
                <AppIcon :name="ICONS.nav.playlists" size="md" class="text-accent-ink shrink-0" />
                <h2 class="text-title-md text-ink truncate">Playback Queue</h2>
                <AppBadge tone="neutral">{{ queue.length }} pending</AppBadge>
              </div>
              <div class="flex items-center gap-1 shrink-0">
                <button
                  type="button"
                  class="btn btn--compact target-min text-xs"
                  :class="autoplayOn ? 'btn--secondary' : 'btn--ghost'"
                  data-testid="queue-autoplay"
                  :aria-pressed="autoplayOn"
                  title="When the queue ends, keep playing similar tracks from your library"
                  @click="toggleAutoplay"
                >
                  Autoplay {{ autoplayOn ? 'on' : 'off' }}
                </button>
                <button
                  v-if="queue.length > 0"
                  type="button"
                  class="btn btn--ghost btn--compact target-min text-xs"
                  data-testid="queue-clear"
                  title="Remove every pending track (the current one keeps playing)"
                  @click="clearQueueAll"
                >
                  Clear queue
                </button>
                <button
                  type="button"
                  class="btn btn--ghost btn--icon target-min"
                  title="Close panel"
                  aria-label="Close queue panel"
                  @click="activeTab = 'lyrics'"
                >
                  <AppIcon :name="ICONS.nav.close" size="md" />
                </button>
              </div>
            </div>

            <!-- #57 / C-58: barra de selección compartida de la cola -->
            <SelectionBar
              :count="selectedQueueIds.size"
              testid="queue-selection-bar"
              clear-label="Clear selection"
              class="mx-4 my-2 shrink-0"
              @clear="selectedQueueIds = new Set()"
            >
              <template #actions>
                <button type="button" class="btn btn--secondary btn--compact target-min text-xs" data-testid="queue-selection-next" @click="moveSelectedToTop">Play next</button>
                <button type="button" class="btn btn--ghost btn--compact target-min text-xs" data-testid="queue-selection-remove" @click="removeSelected">Remove</button>
              </template>
            </SelectionBar>

            <div
              ref="queueContainerRef"
              data-testid="queue-scroll"
              :data-row-height="queueRowHeight"
              class="flex-1 overflow-y-auto py-2 min-h-0"
              @scroll="handleQueueScroll"
            >
              <template v-if="queue.length > 0">
                <div
                  role="listbox"
                  aria-label="Pending tracks"
                  aria-multiselectable="true"
                  data-testid="queue-spacer"
                  :style="{ height: `${queueTotalHeight}px`, position: 'relative', width: '100%' }"
                >
                  <div :style="{ transform: `translateY(${queueOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }">
                    <div
                      v-for="row in visibleQueueRows"
                      :key="row.entry.entryId"
                      data-testid="queue-row"
                      :data-absolute-index="row.absoluteIndex"
                      role="option"
                      tabindex="0"
                      :aria-selected="selectedQueueIds.has(row.entry.entryId)"
                      :title="'Click or Enter to play now · Ctrl/Cmd+click, Shift+click or Space to select · Ctrl+A to select all · drag or Alt+arrows to reorder · right-click for more'"
                      draggable="true"
                      :class="[
                        'queue-row px-3 flex items-center justify-between gap-3 rounded-md transition-colors cursor-pointer select-none box-border',
                        density === 'compact' ? 'py-0.5' : 'py-2',
                        selectedQueueIds.has(row.entry.entryId) ? 'bg-accent-soft' : 'hover:bg-elevated',
                        dragOverIndex === row.absoluteIndex ? 'queue-row--drop' : '',
                      ]"
                      @click="onQueueRowClick($event, row.entry.entryId, row.absoluteIndex)"
                      @keydown.self="onQueueRowKeydown($event, row.entry, row.absoluteIndex)"
                      @contextmenu.prevent="openQueueMenu($event, row.entry)"
                      @dragstart="onQueueDragStart($event, row.entry.entryId)"
                      @dragover.prevent="dragOverIndex = row.absoluteIndex"
                      @dragleave="dragOverIndex === row.absoluteIndex && (dragOverIndex = null)"
                      @drop.prevent="onQueueDrop(row.absoluteIndex)"
                      @dragend="dragOverIndex = null"
                      :style="{
                        height: `${queueRowHeight}px`,
                        boxShadow: row.absoluteIndex > 0
                          ? 'inset 0 1px 0 0 color-mix(in srgb, var(--border) 40%, transparent)'
                          : undefined,
                      }"
                    >
                      <div class="flex items-center gap-3 min-w-0 flex-1">
                        <span class="text-xs font-mono text-ink-3 w-5 tabular-nums shrink-0">{{ row.absoluteIndex + 1 }}</span>
                        <TrackCover
                          :src="row.track?.coverUrl"
                          :item-id="row.track?.id ?? row.entry.trackId"
                          :alt="row.track?.title"
                          :size-class="density === 'compact' ? 'w-7 h-7' : 'w-9 h-9'"
                        />
                        <div class="min-w-0 flex-1">
                          <div class="flex items-center gap-1 min-w-0">
                            <p class="text-xs font-medium text-ink truncate">{{ row.track?.title ?? `Track #${row.entry.trackId}` }}</p>
                            <ExplicitBadge :explicit="row.track?.explicit" />
                          </div>
                          <p
                            v-if="row.entry.promotionError"
                            data-testid="queue-row-error"
                            class="text-label-md text-error truncate"
                            :title="row.entry.promotionError"
                          >
                            <AppIcon :name="ICONS.status.error" size="xs" class="inline align-text-bottom mr-1" />{{ row.entry.promotionError }}
                          </p>
                          <p v-else class="text-label-md text-ink-2 truncate">
                            <span>{{ row.track?.artist || '—' }}</span>
                            <span v-if="row.track?.album" data-testid="queue-row-album"> · {{ row.track.album }}</span>
                          </p>
                        </div>
                      </div>

                      <div class="flex items-center gap-2 shrink-0">
                        <button
                          v-if="row.entry.promotionError"
                          type="button"
                          class="btn btn--secondary btn--compact target-min text-xs shrink-0"
                          data-testid="queue-row-retry"
                          title="Retry loading track"
                          :aria-label="formatActionLabel('Retry', row.track?.title)"
                          @click.stop="playEntryNow(row.entry.entryId)"
                        >
                          <AppIcon :name="ICONS.sync.retry" size="xs" />
                          <span>Retry</span>
                        </button>
                        <span
                          v-if="row.track?.quality"
                          data-testid="queue-row-quality"
                          class="hidden sm:inline-flex items-center rounded-sm border border-line bg-elevated px-2 text-label-sm font-medium text-ink-2 whitespace-nowrap"
                        >{{ row.track.quality }}</span>
                        <span
                          v-if="row.track?.durationMs"
                          data-testid="queue-row-duration"
                          class="text-label-md font-mono text-ink-3 tabular-nums"
                        >{{ formatTrackDuration(row.track.durationMs) }}</span>
                        <button
                          type="button"
                          class="btn btn--ghost btn--icon target-min shrink-0"
                          title="Remove from queue"
                          :aria-label="formatActionLabel('Remove from queue', row.track?.title)"
                          @click.stop="removeEntry(row.entry.entryId)"
                        >
                          <AppIcon :name="ICONS.nav.close" size="sm" />
                        </button>
                      </div>
                    </div>
                  </div>
                </div>
              </template>

              <EmptyState
                v-else
                :icon="ICONS.nav.playlists"
                title="No more tracks in the queue"
                hint="Add tracks from your library to keep the music going."
                action-label="Go to Library"
                @action="goToLibrary"
              />
            </div>

            <!-- #57 + #49: menú contextual central en cada fila de la cola, con
                 las acciones propias de la cola al principio y al final. -->
            <ContextMenu
              :open="!!queueMenu"
              :x="queueMenu?.x ?? 0"
              :y="queueMenu?.y ?? 0"
              :items="queueMenuItems"
              testid-prefix="queue-context"
              @close="queueMenu = null"
            />
          </div>

          <!-- Full-width Digital Booklet viewer (PL-05) -->
          <section
            v-else-if="activeTab === 'booklet'"
            v-bind="playerTabs.getPanelAttrs('booklet')"
            data-testid="panel-booklet"
            class="now-playing-booklet flex flex-col min-h-0 rounded-lg bg-surface border border-line shadow-card overflow-hidden"
          >
            <div class="px-4 py-3 bg-shell border-b border-line flex flex-wrap items-center justify-between gap-3 shrink-0">
              <div class="flex items-center gap-2 min-w-0">
                <AppIcon :name="ICONS.media.pdf" size="md" class="text-accent-ink shrink-0" />
                <h2 class="text-title-md text-ink truncate">Digital Booklet (.pdf)</h2>
                <AppBadge v-if="hasBooklet" tone="ok">Available</AppBadge>
              </div>
              <div class="flex items-center gap-2 shrink-0">
                <button
                  v-if="hasBooklet"
                  type="button"
                  data-testid="booklet-open-external"
                  class="btn btn--secondary btn--compact target-min"
                  title="Open in system viewer"
                  @click="openBookletExternal"
                >
                  <AppIcon :name="ICONS.nav.external" size="sm" />
                  <span>Open Externally</span>
                </button>
                <button
                  type="button"
                  class="btn btn--ghost btn--icon target-min"
                  title="Back to Lyrics Stage"
                  aria-label="Close booklet"
                  @click="activeTab = 'lyrics'"
                >
                  <AppIcon :name="ICONS.nav.close" size="md" />
                </button>
              </div>
            </div>

            <div class="flex-1 flex flex-col min-h-0 p-4 gap-3 overflow-hidden">
              <template v-if="hasBooklet && bookletUrl">
                <iframe
                  :src="bookletUrl"
                  data-testid="booklet-iframe"
                  class="w-full flex-1 rounded-md border border-line bg-base"
                  title="Digital Booklet viewer"
                  @load="bookletLoadFailed = false"
                  @error="bookletLoadFailed = true"
                ></iframe>
                <ShellBanner
                  v-if="bookletLoadFailed"
                  tone="warn"
                  data-testid="booklet-viewer-fallback"
                >
                  The embedded viewer could not render this PDF. Open it with the system viewer.
                  <template #actions>
                    <button
                      type="button"
                      class="btn btn--secondary btn--compact target-min"
                      @click="openBookletExternal"
                    >
                      Open Externally
                    </button>
                  </template>
                </ShellBanner>
              </template>
              <EmptyState
                v-else
                :icon="ICONS.media.booklet"
                title="No Digital Booklet"
                hint="This album has no downloaded digital booklet (booklet.pdf). Digital booklets are fetched automatically when enabled in Settings."
              >
                <p v-if="metadata?.file_path" class="mt-3 px-3 py-2 rounded-md bg-lowest border border-line text-xs font-mono text-ink-2 break-all">
                  Album directory: {{ getAlbumDirectory(metadata.file_path) }}
                </p>
              </EmptyState>
            </div>
          </section>

          <!-- Open Immersive Lyrics Stage: same place on every view but the booklet -->
          <section
            v-if="activeTab !== 'booklet'"
            v-bind="playerTabs.getPanelAttrs('lyrics')"
            data-testid="panel-lyrics"
            class="now-playing-lyrics fullscreen-enter-stage min-w-0 min-h-0 flex flex-col"
          >
            <!-- #37 (pruebas v0.6.6): sin título «Lyrics» ni tipo de
                 sincronización, que ya se ven; solo la fuente, discreta, el
                 pin si la versión está fijada y refrescar. -->
            <div class="pb-2 mb-1 flex items-center justify-end gap-2 shrink-0">
              <span
                v-if="lyricsSelection?.reason === 'pinned'"
                data-testid="lyrics-pinned-badge"
                class="inline-flex items-center text-accent"
                title="Pinned version: shown regardless of quality"
              >
                <AppIcon :name="ICONS.library.pin" size="sm" active />
              </span>
              <div class="flex items-center gap-2 shrink-0">
                <span v-if="lyrics?.source" data-testid="lyrics-source" class="text-label-md text-ink-3" :title="lyricsQualityTitle">
                  {{ lyrics.source }}
                </span>
                <button
                  type="button"
                  class="btn btn--ghost btn--icon target-min"
                  :disabled="lyricsLoading"
                  title="Refresh lyrics"
                  aria-label="Refresh lyrics"
                  @click="refreshLyrics"
                >
                  <AppIcon :name="ICONS.sync.retry" size="sm" :class="{ 'animate-spin': lyricsLoading }" />
                </button>
              </div>
            </div>

            <EmptyState
              v-if="!current"
              data-testid="fullscreen-nothing-playing"
              :icon="ICONS.media.musicOff"
              title="Nothing playing"
              hint="Pick a track from your library to start listening."
              action-label="Go to Library"
              @action="goToLibrary"
            />

            <LyricsPane
              v-else-if="lyricsDocument.quality !== 'none'"
              class="fullscreen-lyrics-stage"
              :lyrics-document="lyricsDocument"
              :position-source="playbackClockSource"
              :playing="isPlaying"
              :playback-rate="playbackRate"
              @seek="seek"
            />

            <EmptyState
              v-else-if="lyricsLoading"
              data-testid="lyrics-searching"
              role="status"
              :icon="ICONS.nav.lyrics"
              title="Searching for lyrics…"
              hint="Asking all your enabled sources at once."
            />

            <div
              v-else-if="lyricsError"
              class="m-auto w-full max-w-md px-4"
              data-testid="lyrics-error"
            >
              <ShellBanner
                tone="error"
                :icon="ICONS.status.error"
                title="Couldn't load lyrics"
              >
                {{ lyricsError }}
                <template #actions>
                  <button
                    type="button"
                    class="btn btn--secondary btn--compact target-min text-xs"
                    data-testid="lyrics-error-retry"
                    @click="refreshLyrics"
                  >Retry</button>
                </template>
              </ShellBanner>
            </div>

            <EmptyState
              v-else
              :icon="ICONS.nav.lyrics"
              title="No lyrics available for this track"
              hint="Lyrics are fetched automatically, or you can search your enabled sources."
              action-label="Search for lyrics now"
              @action="refreshLyrics"
            />
          </section>
        </div>

        <!-- Floating bottom playback dock -->
        <footer class="now-playing-dock fixed z-20 pointer-events-none flex">
          <div
            data-glide
            data-testid="fullscreen-dock"
            :class="[
              'now-playing-dock__pill fullscreen-enter-dock pointer-events-auto bg-surface/90 backdrop-blur-md border border-line shadow-pop flex items-center justify-between',
              heroInDock ? 'now-playing-dock__pill--with-track rounded-2xl px-4 py-3 flex-wrap gap-x-3 gap-y-2' : 'rounded-full px-6 py-2 gap-4',
            ]"
          >
            <!-- Narrow windows: what is playing rides in the dock instead of
                 covering the stage. Same shared-element names as the hero, so
                 the cover and title still fly from the sidebar mini player. -->
            <div
              v-if="heroInDock"
              data-testid="fullscreen-dock-track"
              class="now-playing-dock__track flex items-center gap-3 min-w-0 basis-full"
            >
              <div
                data-testid="fullscreen-cover-container"
                data-shared-element="now-playing-cover"
                class="w-12 h-12 shrink-0 rounded-lg overflow-hidden border border-line bg-surface"
              >
                <img
                  v-if="showsAnimatedCover && !animatedCoverIsVideo"
                  :src="animatedCoverUrl!"
                  alt="Animated cover"
                  data-testid="animated-cover-img"
                  class="w-full h-full object-cover"
                  @error="onAnimatedCoverError"
                />
                <video
                  v-else-if="showsAnimatedCover"
                  :src="animatedCoverUrl!"
                  data-testid="animated-cover-video"
                  class="w-full h-full object-cover"
                  :autoplay="!reducedMotion"
                  loop
                  muted
                  playsinline
                  preload="metadata"
                  @error="onAnimatedCoverError"
                ></video>
                <TrackCover
                  v-else
                  :src="hdCoverUrl || current?.coverUrl"
                  :item-id="current?.id"
                  :alt="current?.album ?? current?.title"
                  size-class="w-full h-full"
                  rounded="rounded-lg"
                />
              </div>
              <div class="min-w-0 flex-1">
                <h2 data-testid="fullscreen-title" class="text-title-md text-ink truncate" :title="current?.title">
                  <span data-shared-element="now-playing-title">{{ current?.title ?? 'Nothing playing' }}</span>
                </h2>
                <p data-testid="fullscreen-artist" class="text-xs text-ink-2 truncate">
                  <button v-if="metadata?.artist_id" type="button" class="now-playing-link" data-shared-element="now-playing-artist" @click="goToArtist">{{ current?.artist ?? '—' }}</button><span v-else data-shared-element="now-playing-artist">{{ current?.artist ?? '—' }}</span><template v-if="current?.album"><span aria-hidden="true"> · </span><button v-if="metadata?.album_id" type="button" data-testid="fullscreen-album" class="now-playing-link font-semibold text-ink" @click="goToAlbum">{{ current.album }}</button><span v-else data-testid="fullscreen-album" class="font-semibold text-ink">{{ current.album }}</span></template>
                </p>
              </div>
              <AppBadge
                v-if="qualityBadge"
                :tone="isHiResQuality ? 'gold' : 'ok'"
                data-testid="audio-quality-badge"
                class="shrink-0"
                :title="qualityBadgeTitle"
              >
                {{ qualityBadge }}
              </AppBadge>
              <FavoriteButton v-if="current" class="shrink-0" :id="current.id" :name="current.title" :initial="current.isFavorite" />
            </div>
            <!-- Left: Elapsed + Shuffle / Repeat -->
            <div class="flex items-center gap-2 shrink-0">
              <FullscreenPlaybackProgress variant="elapsed" :clock-source="playbackClockSource" />
              <button
                type="button"
                data-testid="fullscreen-shuffle"
                class="btn btn--ghost btn--icon target-min rounded-full"
                :class="{ 'bg-accent-tint text-accent-ink': shuffle }"
                title="Shuffle"
                aria-label="Shuffle"
                :aria-pressed="shuffle"
                @click="toggleShuffle"
              >
                <AppIcon :name="ICONS.media.shuffle" size="md" :active="shuffle" />
              </button>
              <button
                type="button"
                data-testid="fullscreen-repeat"
                class="btn btn--ghost btn--icon target-min rounded-full"
                :class="{ 'bg-accent-tint text-accent-ink': repeat !== 'off' }"
                :title="repeat === 'one' ? 'Repeat one' : repeat === 'all' ? 'Repeat all' : 'No repeat'"
                :aria-label="`Repeat mode: ${repeat === 'one' ? 'one track' : repeat === 'all' ? 'all' : 'off'}`"
                :aria-pressed="repeat !== 'off'"
                @click="cycleRepeat"
              >
                <AppIcon :name="repeat === 'one' ? ICONS.media.repeatOne : ICONS.media.repeat" size="md" :active="repeat !== 'off'" />
              </button>
            </div>

            <!-- Center: Transport Cluster + Scrubber -->
            <div class="flex-1 flex flex-col items-center gap-1 min-w-0">
              <div class="flex items-center gap-2">
                <button
                  type="button"
                  data-testid="fullscreen-prev"
                  class="btn btn--ghost btn--icon target-min rounded-full"
                  title="Previous track"
                  aria-label="Previous track"
                  :disabled="!current"
                  @click="previous"
                >
                  <AppIcon :name="ICONS.media.previous" size="lg" />
                </button>
                <button
                  type="button"
                  data-testid="fullscreen-toggle"
                  class="w-11 h-11 rounded-full bg-accent hover:bg-accent-hover text-on-accent flex items-center justify-center transition-transform active:scale-95 shadow-card shrink-0 disabled:opacity-50"
                  :title="toggleView.label"
                  :aria-label="toggleView.label"
                  :data-status="playbackStatus"
                  :disabled="!current"
                  @click="toggle"
                >
                  <span
                    v-if="toggleView.spinner"
                    class="block h-5 w-5 border-2 border-current border-t-transparent rounded-full animate-spin"
                    aria-hidden="true"
                  ></span>
                  <AppIcon v-else :name="toggleView.icon" size="xl" active />
                </button>
                <button
                  type="button"
                  data-testid="fullscreen-next"
                  class="btn btn--ghost btn--icon target-min rounded-full"
                  title="Next track"
                  aria-label="Next track"
                  :disabled="!current && queue.length === 0"
                  @click="next"
                >
                  <AppIcon :name="ICONS.media.next" size="lg" />
                </button>
              </div>
              <FullscreenPlaybackProgress
                variant="seekbar"
                :clock-source="playbackClockSource"
                @seek="seek"
              />
            </div>

            <!-- Right: Output device + Volume + Duration -->
            <div class="flex items-center gap-2 shrink-0">
              <AudioOutputDeviceSwitcher variant="fullscreen" test-id-prefix="fullscreen-output-device" />
              <button
                type="button"
                class="btn btn--ghost btn--icon target-min rounded-full"
                :title="muted ? 'Unmute' : 'Mute'"
                :aria-label="muted ? 'Unmute' : 'Mute'"
                :aria-pressed="muted"
                data-testid="fullscreen-mute"
                @click="setMuted(!muted)"
              >
                <AppIcon
                  :name="muted ? ICONS.media.volumeOff : volume === 0 ? ICONS.media.volumeMute : volume < 0.5 ? ICONS.media.volumeDown : ICONS.media.volume"
                  size="md"
                />
              </button>
              <input
                type="range"
                min="0"
                max="1"
                step="0.01"
                :value="muted ? 0 : volume"
                aria-label="Volume"
                :aria-valuetext="formatVolumeValuetext(volume, muted)"
                class="w-20 h-1 bg-elevated rounded-full cursor-pointer accent-accent"
                data-testid="fullscreen-volume"
                @input="onVolumeInput"
                @change="onVolumeChange"
              />
              <span class="text-xs font-mono text-ink-2 tabular-nums w-10 text-right">{{ formatClockTime(durationSec) }}</span>
            </div>
          </div>
        </footer>
      </div>
    </Transition>
  </Teleport>
</template>

<script setup lang="ts">
import { formatActionLabel } from '@/utils/actionLabel'
import { formatServiceName } from '@/utils/serviceMetadata'
import { ref, shallowRef, computed, watch, onMounted, onUnmounted, nextTick } from 'vue'
import { useRouter } from 'vue-router'
import { convertFileSrc } from '@tauri-apps/api/core'
import { usePlayer, projectMetadata, type PlayerTrack } from '../../composables/usePlayer'
import { formatTrackDuration } from '../../utils/playerTrack'
import { formatBytes } from '../../utils/downloadRow'
import { parseSqliteUtc } from '../../utils/statusTelemetry'
import { isSelectAllShortcut } from '../../utils/selectAllShortcut'
import { useDensity } from '../../composables/useDensity'
import { DENSITY_ROW_HEIGHTS } from '../../design/system'
import { ensureAnimatedCover, ensureLyrics, useTrackLyricsLookup } from '../../composables/useNowPlayingExtras'
import { getTrackMetadata, type TrackMetadataWithSources } from '../../api/library'
import { readTrackTags } from '../../api/metadata'
import { getLyricsVersions } from '../../api/lyrics'
import type { LyricsVersion } from '../../api/types'
import { invokeCommand } from '../../api/tauri'
import { buildLyricsDocument } from '../../utils/lyricsPresentation'
import { describeLyricsSelection } from '../../utils/lyricsVersionChoice'
import LyricsPane from './LyricsPane.vue'
import { describePlaybackStatus, type PlaybackStatus } from '../../composables/playerPlaybackStatus'
import { isTypingTarget } from '../../composables/useKeyboardShortcuts'
import { formatClock as formatClockTime } from '../../utils/clock'
import { formatVolumeValuetext } from '../../utils/sliderValuetext'
import ContextMenu from '../ui/ContextMenu.vue'
import { trackMenu, type MenuItem } from '../../actions/contextMenu'
import { useEntityActions } from '../../composables/useEntityActions'
import { useVirtualWindow } from '../../composables/useVirtualWindow'
import { useFocusTrap } from '../../composables/useFocusTrap'
import { useReducedMotion } from '../../composables/useReducedMotion'
import TrackCover from '../TrackCover.vue'
import FavoriteButton from '../FavoriteButton.vue'
import AudioOutputDeviceSwitcher from './AudioOutputDeviceSwitcher.vue'
import FullscreenPlaybackProgress from './FullscreenPlaybackProgress.vue'
import { AppBadge, AppIcon, EmptyState, ExplicitBadge, SelectionBar, ServiceLogo, ShellBanner } from '../ui'
import { useTablist } from '../../composables/useTablist'
import { ICONS } from '../../design/icons'
import { glideElements, morphSharedElements } from '../../design/motion'

const overlayRef = ref<HTMLElement | null>(null)
const player = usePlayer()

const current = player.current ?? ref(null)
const isPlaying = player.isPlaying ?? ref(false)
const durationSec = player.durationSec ?? ref(0)
const playbackClockSource = {
  positionSec: player.positionSec ?? ref(0),
  durationSec,
}
const playbackRate = player.playbackRate ?? ref(1)
const shuffle = player.shuffle ?? ref(false)
const repeat = player.repeat ?? ref('off')
const volume = player.volume ?? ref(1)
const muted = player.muted ?? ref(false)
const queue = player.queue ?? ref([])
const upNext = computed<PlayerTrack | null>(() => {
  const head = (queue.value as Array<{ track?: PlayerTrack }>)[0]
  return head?.track ?? null
})

// #614 / X-74: la cola sigue Cozy/Compact (56 px en Cozy, 38 px en Compact).
const { density } = useDensity()
const queueRowHeight = computed(() => DENSITY_ROW_HEIGHTS.queueTrack[density.value])
const QUEUE_OVERSCAN = 10
const QUEUE_VIEWPORT_HEIGHT = 480

const {
  containerRef: queueContainerRef,
  totalHeight: queueTotalHeight,
  startIndex: queueStartIndex,
  offsetY: queueOffsetY,
  visibleItems: visibleQueueEntries,
  handleScroll: handleQueueScroll,
  reset: resetQueueWindow,
} = useVirtualWindow(queue, {
  rowHeight: queueRowHeight,
  overscan: QUEUE_OVERSCAN,
  initialViewportHeight: QUEUE_VIEWPORT_HEIGHT,
  emptyViewportHeight: QUEUE_VIEWPORT_HEIGHT,
})

// C-67: hidrata metadatos (álbum, duración, calidad, explicit) de las filas visibles.
const queueTrackMeta = shallowRef<Record<number, PlayerTrack>>({})
const inFlightQueueMeta = new Set<number>()

function resolvedQueueTrack(entry: QueueEntryLike): PlayerTrack | undefined {
  const hydrated = queueTrackMeta.value[entry.trackId]
  if (entry.track && hydrated) {
    return {
      ...hydrated,
      ...entry.track,
      album: entry.track.album ?? hydrated.album,
      coverUrl: entry.track.coverUrl ?? hydrated.coverUrl,
      durationMs: entry.track.durationMs ?? hydrated.durationMs,
      quality: entry.track.quality ?? hydrated.quality,
      albumId: entry.track.albumId ?? hydrated.albumId,
      artistId: entry.track.artistId ?? hydrated.artistId,
      explicit: entry.track.explicit ?? hydrated.explicit,
      isFavorite: entry.track.isFavorite ?? hydrated.isFavorite,
    }
  }
  return entry.track ?? hydrated
}

const visibleQueueRows = computed(() => visibleQueueEntries.value.map((entry, index) => ({
  entry,
  track: resolvedQueueTrack(entry),
  absoluteIndex: queueStartIndex.value + index,
})))

const toggle = player.toggle ?? (() => {})
const retryCurrent = () => (player.retryCurrent ? player.retryCurrent() : toggle())
const next = player.next ?? (() => {})
const previous = player.previous ?? (() => {})
const seek = player.seek ?? (() => {})
const setVolume = player.setVolume ?? (() => {})
const setMuted = player.setMuted ?? (() => {})
const toggleShuffle = player.toggleShuffle ?? (() => {})
const cycleRepeat = player.cycleRepeat ?? (() => {})
const removeEntry = player.removeEntry ?? (() => {})
const moveEntry = player.moveEntry ?? (() => {})
const clearQueue = player.clearQueue ?? (() => {})
const playEntryNow = player.playEntryNow ?? (() => {})
const playbackStatus = computed<PlaybackStatus>(() =>
  player.playbackStatus?.value ?? (isPlaying.value ? 'playing' : 'paused'))
const playbackStatusDetail = computed<string | null>(() => player.playbackStatusDetail?.value ?? null)
const hasPlaybackError = computed(() =>
  playbackStatus.value === 'error' || playbackStatus.value === 'unavailable',
)
// PL-28: el botón principal dice lo mismo que el del mini reproductor.
const toggleView = computed(() => {
  const view = describePlaybackStatus(playbackStatus.value, playbackStatusDetail.value)
  return { ...view, icon: (view.icon ?? ICONS.media.play) as typeof ICONS.media.play | 'error' | 'cloud_off' }
})
const autoplayOn = computed(() => player.autoplay?.value === true)
const toggleAutoplay = () => player.setAutoplay?.(!autoplayOn.value)

// #57: cola interactiva. Cada cambio pasa por usePlayer (removeEntry,
// moveEntry, clearQueue), que también lo escribe en la copia del motor.
const selectedQueueIds = ref<Set<string>>(new Set())
let lastQueueClickIndex: number | null = null
const dragOverIndex = ref<number | null>(null)
let draggedEntryId: string | null = null

function onQueueRowClick(event: MouseEvent, entryId: string, index: number) {
  if (event.shiftKey && lastQueueClickIndex !== null) {
    const [from, to] = [Math.min(lastQueueClickIndex, index), Math.max(lastQueueClickIndex, index)]
    const ids = new Set(selectedQueueIds.value)
    queue.value.slice(from, to + 1).forEach(e => ids.add(e.entryId))
    selectedQueueIds.value = ids
    return
  }
  if (event.ctrlKey || event.metaKey) {
    toggleSelected(entryId, index)
    return
  }
  lastQueueClickIndex = index
  selectedQueueIds.value = new Set()
  playEntryNow(entryId)
}

function toggleSelected(entryId: string, index: number) {
  const ids = new Set(selectedQueueIds.value)
  if (ids.has(entryId)) ids.delete(entryId)
  else ids.add(entryId)
  selectedQueueIds.value = ids
  lastQueueClickIndex = index
}

function focusQueueRow(index: number) {
  void nextTick(() => {
    queueContainerRef.value?.querySelector<HTMLElement>(`[data-absolute-index="${index}"]`)?.focus()
  })
}

/** PL-56: la cola entera se maneja con el teclado. */
function onQueueRowKeydown(event: KeyboardEvent, entry: QueueEntryLike, index: number) {
  const step = event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0
  if (step) {
    event.preventDefault()
    const target = Math.max(0, Math.min(queue.value.length - 1, index + step))
    if (event.altKey) moveEntry(entry.entryId, target)
    focusQueueRow(target)
  } else if (event.key === 'Enter') {
    event.preventDefault()
    selectedQueueIds.value = new Set()
    playEntryNow(entry.entryId)
  } else if (event.key === ' ') {
    event.preventDefault()
    toggleSelected(entry.entryId, index)
  } else if (event.key === 'Delete') {
    event.preventDefault()
    removeEntry(entry.entryId)
    focusQueueRow(Math.max(0, Math.min(index, queue.value.length - 1)))
  } else if (event.key === 'ContextMenu' || (event.key === 'F10' && event.shiftKey)) {
    event.preventDefault()
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
    queueMenu.value = { x: rect.left + 16, y: rect.bottom, entry }
  }
}

function onQueueDragStart(event: DragEvent, entryId: string) {
  draggedEntryId = entryId
  event.dataTransfer?.setData('text/plain', entryId)
  if (event.dataTransfer) event.dataTransfer.effectAllowed = 'move'
}

function onQueueDrop(index: number) {
  dragOverIndex.value = null
  if (draggedEntryId) moveEntry(draggedEntryId, index)
  draggedEntryId = null
}

function moveSelectedToTop() {
  // De abajo arriba para conservar su orden relativo al subirlas.
  const ordered = queue.value.filter(e => selectedQueueIds.value.has(e.entryId))
  ordered.reverse().forEach(e => moveEntry(e.entryId, 0))
  selectedQueueIds.value = new Set()
}

function removeSelected() {
  for (const id of selectedQueueIds.value) removeEntry(id)
  selectedQueueIds.value = new Set()
}

function clearQueueAll() {
  clearQueue()
  selectedQueueIds.value = new Set()
}

watch(queue, (entries) => {
  // Lo que salió de la cola deja de estar seleccionado.
  const alive = new Set(entries.map(e => e.entryId))
  const kept = [...selectedQueueIds.value].filter(id => alive.has(id))
  if (kept.length !== selectedQueueIds.value.size) selectedQueueIds.value = new Set(kept)
})

type QueueEntryLike = { entryId: string; trackId: number; track?: PlayerTrack | null; promotionError?: string | null }
const queueMenu = ref<{ x: number; y: number; entry: QueueEntryLike } | null>(null)
const entityActions = useEntityActions()

function openQueueMenu(event: MouseEvent, entry: QueueEntryLike) {
  queueMenu.value = { x: event.clientX, y: event.clientY, entry }
}

const queueMenuItems = computed<MenuItem[]>(() => {
  const entry = queueMenu.value?.entry
  if (!entry) return []
  const track = entry.track ?? { id: entry.trackId, title: `Track #${entry.trackId}`, artist: '' }
  const fromLibrary = entry.trackId > 0
  const base = fromLibrary ? entityActions.trackHandlers(track, { before: () => closeFullscreen() }) : {}
  return trackMenu(track, {
    ...base,
    // En la cola «Play Now» salta a esa entrada sin duplicarla.
    playNow: () => playEntryNow(entry.entryId),
    playNext: () => moveEntry(entry.entryId, 0),
    addToPlayQueue: undefined,
    trailing: [
      { id: 'move-to-end', label: 'Move to end', icon: 'vertical_align_bottom', separatorBefore: true, run: () => moveEntry(entry.entryId, queue.value.length - 1) },
      { id: 'remove-from-queue', label: 'Remove from queue', icon: 'close', danger: true, run: () => removeEntry(entry.entryId) },
    ],
  })
})
const isFullscreenOpen = player.isFullscreenOpen ?? ref(false)
useFocusTrap(overlayRef, isFullscreenOpen)
const closeFullscreen = player.closeFullscreen ?? (() => {
  isFullscreenOpen.value = false
})

// La portada, el título y el artista viajan desde el reproductor de la barra
// lateral al abrir y vuelven a él al cerrar (un solo argumento: Vue no espera
// `done` y el fundido CSS de la capa sigue su curso).
function onOverlayEnter(el: Element) {
  void morphSharedElements(el as HTMLElement, 'enter')
}

function onOverlayLeave(el: Element) {
  void morphSharedElements(el as HTMLElement, 'leave')
}

if (typeof window !== 'undefined') {
  window.addEventListener('syncify:open-fullscreen-player', () => {
    isFullscreenOpen.value = true
  })
}

// Tabs
const activeTab = ref<'lyrics' | 'metadata' | 'booklet' | 'queue'>('lyrics')

// Fuera de la escena de letras, la portada y los datos bajan a la esquina
// inferior izquierda y los controles les hacen sitio; al volver, suben.
const heroDocked = computed(() => activeTab.value !== 'lyrics')

// #28 (pruebas v0.6.6): artista y álbum de lo que suena llevan a su vista.
// Se cierra el reproductor (con el vuelo de vuelta al mini reproductor) y se
// navega con el router de la app: el Teleport conserva el contexto.
const router = useRouter()
function goToLibrary() {
  closeFullscreen()
  void router.push({ name: 'Library' })
}
function goToArtist() {
  const id = metadata.value?.artist_id
  if (!id) return
  closeFullscreen()
  void router.push({ name: 'ArtistDetail', params: { id: String(id) } })
}
function goToAlbum() {
  const id = metadata.value?.album_id
  if (!id) return
  closeFullscreen()
  void router.push({ name: 'AlbumDetail', params: { id: String(id) } })
}

// Ventanas estrechas (< 64rem, el mismo corte que el CSS): la portada grande
// y los datos taparían casi todo el escenario, así que viajan dentro del dock
// de controles en todas las vistas.
const NARROW_QUERY = '(max-width: 63.999rem)'
const isNarrow = ref(false)
let narrowQuery: MediaQueryList | null = null
const onNarrowChange = (event: MediaQueryListEvent) => { isNarrow.value = event.matches }
onMounted(() => {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return
  narrowQuery = window.matchMedia(NARROW_QUERY)
  isNarrow.value = narrowQuery.matches
  narrowQuery.addEventListener?.('change', onNarrowChange)
})
onUnmounted(() => narrowQuery?.removeEventListener?.('change', onNarrowChange))
const heroInDock = computed(() => isNarrow.value)
watch(heroDocked, () => {
  const overlay = overlayRef.value
  if (!overlay) return
  void glideElements(Array.from(overlay.querySelectorAll<HTMLElement>('[data-glide]')), nextTick())
}, { flush: 'pre' })

// Un solo modo para la portada y el movimiento del fondo. Se recuerda lo que
// elige el usuario; con «reducir movimiento» se empieza siempre en estático.
type CoverViewMode = 'animated' | 'hd'
const COVER_MODE_KEY = 'syncify.player.coverMode'
function storedCoverMode(): CoverViewMode {
  try {
    return localStorage.getItem(COVER_MODE_KEY) === 'hd' ? 'hd' : 'animated'
  } catch {
    return 'animated' // localStorage unavailable
  }
}
const reducedMotion = useReducedMotion()
const coverViewMode = ref<CoverViewMode>(reducedMotion.value ? 'hd' : storedCoverMode())
const hasAnimatedCover = ref(false)
const showsAnimatedCover = computed(() => hasAnimatedCover.value && coverViewMode.value === 'animated')

function toggleCoverMode() {
  coverViewMode.value = coverViewMode.value === 'animated' ? 'hd' : 'animated'
  try {
    localStorage.setItem(COVER_MODE_KEY, coverViewMode.value)
  } catch {
    /* localStorage unavailable: the choice lasts for this session */
  }
}

/** Sin portada animada el botón solo mueve o para el fondo, y lo dice. */
const coverToggle = computed(() => {
  const animated = coverViewMode.value === 'animated'
  if (hasAnimatedCover.value) {
    const label = animated ? 'Animated' : 'Static HD'
    return { label, name: `Cover: ${label}`, title: animated ? 'Show the static cover' : 'Show the animated cover' }
  }
  const label = animated ? 'Motion on' : 'Motion off'
  return {
    label,
    name: `${label}: backdrop only, this track has no animated cover`,
    title: `This track has no animated cover. ${animated ? 'Stop' : 'Start'} the backdrop motion`,
  }
})
const animatedCoverUrl = ref<string | null>(null)
const animatedCoverIsVideo = ref(false)
const animatedCoverVideoRef = ref<HTMLVideoElement | null>(null)
const animatedCoverPaused = ref(reducedMotion.value)
const hdCoverUrl = ref<string | null>(null)
const backdropArtUrl = computed(() => hdCoverUrl.value || current.value?.coverUrl || null)

watch(reducedMotion, (reduced) => {
  if (reduced) {
    coverViewMode.value = 'hd'
    animatedCoverPaused.value = true
  }
})

watch(coverViewMode, (mode) => {
  if (mode === 'animated') {
    animatedCoverPaused.value = reducedMotion.value
  }
})

function toggleAnimatedCoverPlayback() {
  const video = animatedCoverVideoRef.value
  if (!video) return
  if (animatedCoverPaused.value || video.paused) {
    animatedCoverPaused.value = false
    void video.play()?.catch?.(() => {
      animatedCoverPaused.value = true
    })
  } else {
    video.pause()
    animatedCoverPaused.value = true
  }
}

// Booklet
const hasBooklet = ref(false)
const bookletUrl = ref<string | null>(null)
const bookletPath = ref<string | null>(null)
const bookletLoadFailed = ref(false)

const playerTabs = useTablist<'lyrics' | 'metadata' | 'queue' | 'booklet'>({
  tabs: () =>
    hasBooklet.value
      ? [{ value: 'lyrics' }, { value: 'metadata' }, { value: 'queue' }, { value: 'booklet' }]
      : [{ value: 'lyrics' }, { value: 'metadata' }, { value: 'queue' }],
  active: activeTab,
  idPrefix: 'fullscreen-player',
})

// Metadata & Lyrics
const metadata = ref<TrackMetadataWithSources | null>(null)
const fileTags = ref<Record<string, string[]>>({})
const { lyrics, searching: lyricsLoading, error: lyricsError } = useTrackLyricsLookup(current)
const isNativeFullscreen = ref(false)

// #793: what is shown is the active version `get_lyrics` serves (the pin first,
// then the finest sync level); the listing only tells whether the user pinned it.
const lyricsVersions = ref<LyricsVersion[]>([])
const lyricsSelection = computed(() => describeLyricsSelection(lyricsVersions.value))
const lyricsDocument = computed(() => buildLyricsDocument(lyrics.value))

/** PL-62: los mismos nombres que el resto de vistas. */
const LYRICS_SYNC_LABELS: Record<string, string> = {
  syllable: 'Syllable',
  word: 'Word',
  line: 'Line',
  plain: 'Plain',
}

const lyricsQualityTitle = computed(() => LYRICS_SYNC_LABELS[lyricsDocument.value.quality] ?? '')

// Audio Quality formatted badge.
// Streaming wins: the honest label reflects what the engine really decodes
// (the backend verifies the stream header and rejects 30 s previews), not what
// the library row promised. Falls back to the best available source row.
const streamQuality = player.streamQuality ?? ref(null)

/** C-12: 44.1 kHz no se redondea a «44kHz». */
function formatKhz(sampleRate: number): string {
  const khz = sampleRate / 1000
  return `${Number.isInteger(khz) ? khz.toFixed(0) : khz.toFixed(1)}kHz`
}

function formatSpec(format: string | null | undefined, bitDepth?: number | null, sampleRate?: number | null): string | null {
  const parts: string[] = []
  if (format) parts.push(format)
  if (bitDepth && sampleRate) parts.push(`${bitDepth}-bit / ${formatKhz(sampleRate)}`)
  return parts.length > 0 ? parts.join(' · ') : null
}

/** PL-27: sin stream, un archivo descargado manda sobre la mejor fuente. */
const playingLocalFile = computed<boolean>(() => !streamQuality.value && !!metadata.value?.file_format)

const qualityBadge = computed<string | null>(() => {
  const stream = streamQuality.value
  if (stream?.qualityLabel) return stream.qualityLabel

  if (metadata.value?.file_format) {
    return formatSpec(metadata.value.file_format, metadata.value.bit_depth, metadata.value.sample_rate)
  }

  // Sin archivo: la mejor fuente disponible.
  const src = metadata.value?.sources?.[0]
  return src ? formatSpec(src.format, src.bitDepth, src.sampleRate) : null
})

const isHiResQuality = computed<boolean>(() => {
  if (streamQuality.value?.qualityTier === 'hires') return true
  const label = qualityBadge.value ?? ''
  return /24-bit|24\/|96\s*khz|192\s*khz|hi-?res/i.test(label)
})

const qualityBadgeTitle = computed(() => {
  const stream = streamQuality.value
  if (!stream) return playingLocalFile.value ? 'Quality of the downloaded file' : 'Best available source quality for this track'
  const identity =
    stream.matchMethod === 'metadata'
      ? ' · same recording, matched by title, artist and length (edition with another ISRC)'
      : stream.matchMethod === 'isrc'
        ? ' · same recording, matched by ISRC across providers'
        : ''
  // C-35/PL-30: texto en inglés y nombre de servicio legible (no «APPLE_MUSIC»).
  return `Streaming from ${formatServiceName(stream.serviceName)} · quality received (verified stream)${identity}`
})

/** Chip honesto cuando la fuente no venía en la pista sino de la cascada. */
const qualityMatchNote = computed<string | null>(() => {
  const method = streamQuality.value?.matchMethod
  if (method === 'isrc') return 'ISRC'
  if (method === 'metadata') return 'by metadata'
  return null
})

const qualitySource = computed<{ service: string; label: string } | null>(() => {
  const stream = streamQuality.value
  if (stream) {
    const tier = stream.qualityTier
    const tierLabel = tier === 'hires' ? 'Hi-Res' : tier === 'lossless' ? 'Lossless' : 'Lossy'
    return { service: stream.serviceName, label: `${formatServiceName(stream.serviceName)} · ${tierLabel}` }
  }
  if (playingLocalFile.value) {
    const from = metadata.value?.downloaded_from
    return { service: from || 'local', label: from ? `Local file · from ${formatServiceName(from)}` : 'Local file' }
  }
  const service = metadata.value?.sources?.[0]?.serviceName || metadata.value?.downloaded_from
  return service ? { service, label: formatServiceName(service) } : null
})

const coverKindLabel = computed<string>(() => {
  if (animatedCoverUrl.value && hasAnimatedCover.value) {
    return animatedCoverIsVideo.value ? 'Animated (MP4)' : 'Animated (WebP)'
  }
  if (metadata.value?.hd_cover_path) return 'Static (sidecar)'
  if (metadata.value?.file_path) return 'Embedded (audio file)'
  return metadata.value?.cover_art_url ? 'Remote artwork' : '—'
})

const fileTagEntries = computed<Array<{ key: string; value: string }>>(() => {
  const entries: Array<{ key: string; value: string }> = []
  for (const key of Object.keys(fileTags.value).sort()) {
    const values = fileTags.value[key]
    if (!Array.isArray(values) || values.length === 0) continue
    entries.push({ key, value: values.join(' / ') })
  }
  return entries
})

function isVideoPath(path: string | null | undefined): boolean {
  return !!path && /\.(mp4|m4v|webm|mov)$/i.test(path)
}

function onVolumeInput(event: Event) {
  const value = Number((event.target as HTMLInputElement).value)
  setVolume(value, { persist: false })
  // PL-32: subir el volumen quita el silencio.
  if (muted.value && value > 0) setMuted(false)
}

function onVolumeChange(event: Event) {
  setVolume(Number((event.target as HTMLInputElement).value))
}

function onAnimatedCoverError() {
  hasAnimatedCover.value = false
}

function getAlbumDirectory(filePath: string): string {
  const sep = filePath.includes('\\') ? '\\' : '/'
  const lastIdx = filePath.lastIndexOf(sep)
  return lastIdx >= 0 ? filePath.substring(0, lastIdx) : ''
}

/**
 * Turns a backend filesystem path into a URL the webview actually PAINTS.
 *
 * Why not `convertFileSrc` directly: on Linux/WebKitGTK a custom scheme
 * (`asset://…`) answers `fetch()` with 200 and the right `Content-Type`, but the
 * same URL used as a subresource (`<img>`, `<iframe>`, `<video>`) fails — the
 * webview refuses to display custom-scheme resources loaded from an http(s)
 * page. Fetching the bytes and wrapping them in a `blob:` URL is portable
 * (WebKitGTK, WebView2, WKWebView) and keeps animation/PDF/video intact. The
 * `asset://` URL is still returned as a fallback when the fetch fails.
 *
 * Object URLs are cached per path and revoked when the track changes to keep
 * memory bounded (a booklet can be tens of MB).
 */
const sidecarObjectUrls = new Map<string, string>()

function revokeSidecarUrls(): void {
  for (const url of sidecarObjectUrls.values()) {
    try {
      URL.revokeObjectURL(url)
    } catch {
      /* not a blob URL: nothing to revoke */
    }
  }
  sidecarObjectUrls.clear()
}

async function displayableUrl(path: string | null | undefined): Promise<string | null> {
  if (!path) return null
  const cached = sidecarObjectUrls.get(path)
  if (cached) return cached

  const assetUrl = convertFileSrc(path)
  try {
    const response = await fetch(assetUrl)
    if (!response.ok) return assetUrl
    const blob = await response.blob()
    const objectUrl = URL.createObjectURL(blob)
    sidecarObjectUrls.set(path, objectUrl)
    return objectUrl
  } catch {
    // Environments without the asset protocol (unit tests, plain browser):
    // keep the original URL so callers can still decide what to do.
    return assetUrl
  }
}

let detailsFor: PlayerTrack | null = null

function clearTrackDetails(coverUrl: string | null) {
  metadata.value = null
  fileTags.value = {}
  hasBooklet.value = false
  bookletUrl.value = null
  bookletPath.value = null
  bookletLoadFailed.value = false
  hasAnimatedCover.value = false
  animatedCoverUrl.value = null
  animatedCoverIsVideo.value = false
  hdCoverUrl.value = coverUrl
  revokeSidecarUrls()
}

/** La letra se pinta en cuanto llega, sin esperar a la ficha ni a la portada. */
async function loadLyrics(force = false) {
  const track = current.value
  if (!track) return
  lyricsVersions.value = []
  await ensureLyrics(track, force)
  if (track.id <= 0) return
  const versions = await getLyricsVersions(track.id).catch((): LyricsVersion[] => [])
  if (current.value?.id === track.id) lyricsVersions.value = versions
}

// Metadata, sidecar paths and raw file tags for the current track.
//
// Sidecar discovery (booklet PDF, animated WebP/MP4, HD cover) happens in the
// backend (`fetch_track_metadata`) against the real filesystem: the webview
// only receives absolute paths that exist.
async function loadCurrentTrackDetails() {
  void loadLyrics()

  const track = current.value
  // Reabrir la misma pista conserva lo que ya se veía mientras se relee.
  if (track !== detailsFor) clearTrackDetails(track?.coverUrl ?? null)
  detailsFor = track
  if (!track) return

  // A slower response from a previous track must not overwrite this one.
  const isStale = () => current.value !== track
  try {
    const meta = track.id > 0 ? await getTrackMetadata(track.id).catch(() => null) : null
    if (isStale()) return
    metadata.value = meta

    await Promise.all([
      showBooklet(meta?.booklet_path, isStale),
      showAnimatedCover(meta?.animated_cover_path ?? ensureAnimatedCover(track), isStale),
      showHdCover(meta?.hd_cover_path, meta?.cover_art_url, isStale),
      meta?.file_path ? showFileTags(track.id, isStale) : undefined,
    ])
  } catch (err) {
    console.warn('[FullscreenPlayer] Error loading track details:', err)
  }
}

async function showBooklet(path: string | null | undefined, isStale: () => boolean) {
  if (!path) return
  const url = await displayableUrl(path)
  if (isStale()) return
  bookletPath.value = path
  bookletUrl.value = url
  hasBooklet.value = Boolean(url)
}

/** WebP o MP4: el sidecar del álbum o, sin descargar, el de la caché de la app. */
async function showAnimatedCover(source: string | Promise<string | null>, isStale: () => boolean) {
  const path = await source
  if (!path || isStale()) return
  const url = await displayableUrl(path)
  if (!url || isStale()) return
  animatedCoverUrl.value = url
  animatedCoverIsVideo.value = isVideoPath(path)
  hasAnimatedCover.value = true
  animatedCoverPaused.value = reducedMotion.value
}

/** Sidecar local primero; si no, la URL remota o la que ya traía la cola. */
async function showHdCover(path: string | null | undefined, remoteUrl: string | null | undefined, isStale: () => boolean) {
  const url = path ? await displayableUrl(path) : remoteUrl
  if (url && !isStale()) hdCoverUrl.value = url
}

/** Raw container tags (only for downloaded files; honest failure = empty). */
async function showFileTags(trackId: number, isStale: () => boolean) {
  const snapshot = await readTrackTags(trackId).catch(() => null)
  if (!isStale()) fileTags.value = snapshot?.all_tags ?? {}
}

async function refreshLyrics() {
  await loadLyrics(true)
}

/**
 * Opens the booklet with the system's default PDF viewer.
 *
 * `window.open` on an `asset:` URL is unreliable (the webview is expected to
 * navigate to a non-http scheme), so the native command is the primary route.
 * The `window.open` fallback keeps the button useful in environments where the
 * command is unavailable (dev web preview, tests).
 */
async function openBookletExternal() {
  const path = bookletPath.value
  if (!path) return
  try {
    await invokeCommand('open_local_sidecar', { path })
    return
  } catch (err) {
    console.warn('[FullscreenPlayer] open_local_sidecar failed, falling back:', err)
  }
  if (bookletUrl.value && typeof window !== 'undefined') {
    window.open(bookletUrl.value, '_blank')
  }
}

// #32/#33 (pruebas v0.6.6): el botón usaba la API de pantalla completa de HTML
// (`requestFullscreen`), que en WebKitGTK a veces no responde y en la prueba
// tumbó la app. Ahora pide la pantalla completa a la ventana de Tauri, lee el
// estado real después de cada cambio y no acepta un segundo clic mientras el
// primero está en curso. Fuera de Tauri (tests, navegador) cae a la API HTML.
let nativeFullscreenBusy = false

async function tauriWindow() {
  if (typeof window === 'undefined' || !('__TAURI_INTERNALS__' in window)) return null
  try {
    const { getCurrentWindow } = await import('@tauri-apps/api/window')
    return getCurrentWindow()
  } catch {
    return null
  }
}

async function syncNativeFullscreen() {
  const win = await tauriWindow()
  if (win) {
    try {
      isNativeFullscreen.value = await win.isFullscreen()
      return
    } catch {
      /* sin permiso de lectura: se queda el último estado conocido */
    }
  }
  if (typeof document !== 'undefined') isNativeFullscreen.value = !!document.fullscreenElement
}

/** El cambio de pantalla completa en curso; cerrar el reproductor lo espera. */
let nativeFullscreenOp: Promise<void> | null = null

function toggleNativeFullscreen(): Promise<void> {
  if (nativeFullscreenBusy) return nativeFullscreenOp ?? Promise.resolve()
  nativeFullscreenOp = runNativeFullscreenToggle().finally(() => {
    nativeFullscreenOp = null
  })
  return nativeFullscreenOp
}

async function runNativeFullscreenToggle() {
  nativeFullscreenBusy = true
  try {
    const win = await tauriWindow()
    if (win) {
      const current = await win.isFullscreen().catch(() => isNativeFullscreen.value)
      await win.setFullscreen(!current)
    } else if (typeof document !== 'undefined') {
      if (!document.fullscreenElement) await document.documentElement.requestFullscreen?.()
      else await document.exitFullscreen?.()
    }
  } catch (error) {
    console.warn('[FullscreenPlayer] window fullscreen toggle failed:', error)
  } finally {
    await syncNativeFullscreen()
    nativeFullscreenBusy = false
  }
}

/** Un menú montado pero oculto (`v-show`, `hidden`) no está encima de nada. */
function isShown(element: Element): boolean {
  for (let node: Element | null = element; node; node = node.parentElement) {
    if (node.hasAttribute('hidden')) return false
    const style = window.getComputedStyle(node)
    if (style.display === 'none' || style.visibility === 'hidden') return false
  }
  return true
}

/** X-22 / PL-31: Escape atiende primero a la capa que haya encima. */
function handleKeydown(e: KeyboardEvent) {
  if (!isFullscreenOpen.value) return
  if (activeTab.value === 'queue' && queue.value.length > 0 && isSelectAllShortcut(e, { allowInsideModal: true })) {
    e.preventDefault()
    selectedQueueIds.value = new Set(queue.value.map(entry => entry.entryId))
    return
  }
  if (e.key !== 'Escape' || e.defaultPrevented) return
  if (queueMenu.value) {
    queueMenu.value = null
    return
  }
  // Un modal o un menú encima: es suyo, lo cierre o no.
  const layers = document.querySelectorAll('[aria-modal="true"], [role="menu"]')
  if (Array.from(layers).some(layer => layer !== overlayRef.value && isShown(layer))) return
  const target = e.target
  if (target instanceof HTMLElement && isTypingTarget(target) && target.getAttribute('type') !== 'range') {
    target.blur()
    return
  }
  closeFullscreen()
}

// C-67: pide metadatos solo de las filas visibles que aún no traen duración ni calidad.
watch([() => activeTab.value, visibleQueueEntries], ([tab, entries]) => {
  if (tab !== 'queue') return
  for (const entry of entries as QueueEntryLike[]) {
    if (entry.trackId <= 0) continue
    const existing = entry.track
    if (existing && existing.durationMs != null && existing.quality != null) continue
    if (queueTrackMeta.value[entry.trackId] || inFlightQueueMeta.has(entry.trackId)) continue
    inFlightQueueMeta.add(entry.trackId)
    void getTrackMetadata(entry.trackId)
      .then((meta) => {
        if (!meta) return
        queueTrackMeta.value = {
          ...queueTrackMeta.value,
          [entry.trackId]: projectMetadata(meta),
        }
      })
      .catch(() => { /* fallback stays with the basic entry data */ })
      .finally(() => {
        inFlightQueueMeta.delete(entry.trackId)
      })
  }
}, { immediate: true })

// Watch track change or opening of player
watch(current, () => {
  if (isFullscreenOpen.value) {
    void loadCurrentTrackDetails()
  }
})

watch(isFullscreenOpen, (isOpen) => {
  if (isOpen) {
    void loadCurrentTrackDetails()
    void syncNativeFullscreen()
    nextTick(() => {
      window.addEventListener('keydown', handleKeydown)
    })
  } else {
    window.removeEventListener('keydown', handleKeydown)
    // PL-25: la pantalla completa de la ventana la pidió el reproductor; al
    // cerrarlo se sale de ella, para no dejar la app entera a pantalla completa.
    void exitNativeFullscreen()
  }
})

async function exitNativeFullscreen() {
  // Si al cerrar aún se estaba entrando en pantalla completa, se espera a que
  // termine y se mira el estado real de la ventana, no el último conocido.
  if (nativeFullscreenOp) {
    await nativeFullscreenOp
    await syncNativeFullscreen()
  }
  if (!isNativeFullscreen.value) return
  try {
    const win = await tauriWindow()
    if (win) {
      if (await win.isFullscreen().catch(() => true)) await win.setFullscreen(false)
    } else if (typeof document !== 'undefined' && document.fullscreenElement) {
      await document.exitFullscreen?.()
    }
  } catch (error) {
    console.warn('[FullscreenPlayer] leaving window fullscreen failed:', error)
  } finally {
    isNativeFullscreen.value = false
  }
}

// El contenedor de la cola se desmonta al cambiar de pestaña: al volver a
// montarlo el scroll empieza en 0 y la ventana debe seguir esa posición, no
// la que tenía antes (se pintarían filas de otra zona).
watch(activeTab, (tab) => {
  if (tab === 'queue') resetQueueWindow()
}, { flush: 'post' })

// #822: la pestaña Booklet solo existe mientras la pista tiene booklet. Si
// estaba abierta y la pista nueva no lo tiene, el panel se queda sin pestaña
// que lo sostenga: volver a Lyrics.
watch(hasBooklet, (available) => {
  if (!available && activeTab.value === 'booklet') activeTab.value = 'lyrics'
})

onMounted(() => {
  if (typeof window !== 'undefined') {
    window.addEventListener('keydown', handleKeydown)
  }
  if (isFullscreenOpen.value) {
    void loadCurrentTrackDetails()
  }
})

onUnmounted(() => {
  if (typeof window !== 'undefined') {
    window.removeEventListener('keydown', handleKeydown)
  }
  revokeSidecarUrls()
})
</script>

<style scoped>
/* #57: cola interactiva */
.queue-row--drop {
  box-shadow: inset 0 2px 0 0 var(--accent) !important;
}
/* Immersive blurred album backdrop */
.fullscreen-backdrop {
  position: fixed;
  inset: 0;
  z-index: 0;
  pointer-events: none;
  overflow: hidden;
}

.fullscreen-backdrop__img {
  width: 100%;
  height: 100%;
  object-fit: cover;
  opacity: 0.28;
  transform: scale(1.06);
  filter: blur(48px);
}

.fullscreen-backdrop__img--animated {
  animation: fullscreen-backdrop-drift 22s ease-in-out infinite alternate;
}

@keyframes fullscreen-backdrop-drift {
  from { transform: scale(1.06) translate3d(-1%, -1%, 0); }
  to { transform: scale(1.12) translate3d(1%, 1%, 0); }
}

.fullscreen-backdrop__veil {
  position: absolute;
  inset: 0;
  background: color-mix(in srgb, var(--bg-base) 82%, transparent);
}

.fullscreen-lyrics-stage :deep(.lyrics-scroll) {
  -webkit-mask-image: linear-gradient(
    to bottom,
    transparent 0%,
    rgba(0, 0, 0, 0.4) 8%,
    #000 20%,
    #000 72%,
    rgba(0, 0, 0, 0.35) 90%,
    transparent 100%
  );
  mask-image: linear-gradient(
    to bottom,
    transparent 0%,
    rgba(0, 0, 0, 0.4) 8%,
    #000 20%,
    #000 72%,
    rgba(0, 0, 0, 0.35) 90%,
    transparent 100%
  );
}

:global(.render-lite .fullscreen-backdrop__img) {
  filter: none;
  opacity: 0.14;
}

/* Geometría de Stitch «14 · Full Screen Player» (1920×1080): portada anclada de
   320 px a 24 del borde, panel de 420, letra en el mismo sitio en todas las
   vistas y controles de 780. En ventanas menores encoge todo a la vez. */
.now-playing {
  --np-edge: 1.5rem;
  --np-bottom: 1.25rem;
  --np-gap: 1.5rem;
  --np-cover: 5rem;
  --np-pill: min(48.75rem, 100vw - 2 * var(--np-edge));
}

.now-playing-stage {
  display: flex;
  flex-direction: column;
  gap: var(--np-gap);
  overflow-y: auto;
  padding: 1rem var(--np-edge) 7rem;
}

.now-playing[data-docked='true'] .now-playing-stage {
  padding-bottom: 13rem;
}

/* Ventana estrecha: la pista va dentro del dock (dos filas), no encima. */
.now-playing[data-hero-in-dock='true'] .now-playing-stage {
  padding-bottom: 11rem;
}

.now-playing-panel,
.now-playing-booklet,
.now-playing-hero {
  flex-shrink: 0;
}

.now-playing-lyrics,
.now-playing-booklet {
  flex: 1 0 24rem;
}

.now-playing-hero {
  display: flex;
  flex-direction: column;
  align-items: center;
  min-width: 0;
}

.now-playing-hero__cover {
  width: min(100%, 26.25rem, 100vh - 25rem);
}

.now-playing-hero__identity {
  width: 100%;
  max-width: 26.25rem;
  margin-top: 1.5rem;
  text-align: center;
}

.now-playing-hero__identity h2 {
  font-size: calc(var(--type-headline) * 1.2);
}

.now-playing-link {
  cursor: pointer;
  background: none;
  border: 0;
  padding: 0;
  color: inherit;
  font: inherit;
  text-align: inherit;
}
.now-playing-link:hover,
.now-playing-link:focus-visible {
  text-decoration: underline;
  text-underline-offset: 2px;
}
.now-playing-hero__title-row {
  justify-content: center;
}

.now-playing-hero__credit {
  display: flex;
  justify-content: center;
  gap: 0.35em;
}

/* La altura está reservada: la calidad llega después de abrir y no debe mover
   la portada que está aterrizando. */
.now-playing-hero__quality {
  justify-content: center;
  min-height: 2rem;
  margin-top: 0.75rem;
}

.now-playing[data-docked='true'] .now-playing-hero {
  position: fixed;
  left: var(--np-edge);
  bottom: calc(var(--np-bottom) + 6rem);
  display: grid;
  grid-template: 'cover identity' 1fr 'cover quality' auto / var(--np-cover) minmax(0, 1fr);
  align-items: end;
  column-gap: var(--np-gap);
  width: calc(100vw - 2 * var(--np-edge));
}

.now-playing[data-docked='true'] .now-playing-hero__cover {
  grid-area: cover;
  width: 100%;
}

.now-playing[data-docked='true'] .now-playing-hero__identity {
  grid-area: identity;
  max-width: none;
  margin-top: 0;
  text-align: left;
}

.now-playing[data-docked='true'] .now-playing-hero__identity h2 {
  font-size: var(--type-headline);
}

.now-playing[data-docked='true'] .now-playing-hero__title-row,
.now-playing[data-docked='true'] .now-playing-hero__credit,
.now-playing[data-docked='true'] .now-playing-hero__quality {
  justify-content: flex-start;
}

.now-playing[data-docked='true'] .now-playing-hero__quality {
  grid-area: quality;
}

.now-playing-dock {
  inset: auto var(--np-edge) var(--np-bottom);
  justify-content: center;
}

.now-playing-dock__pill {
  width: var(--np-pill);
}

/* X-53: keep the fullscreen player header compact (1-2 rows) on narrow screens. */
@media (max-width: 1023px) {
  .now-playing-upnext-wrap {
    display: none;
  }
}

@media (max-width: 767px) {
  .now-playing-header {
    min-height: 48px;
    padding: var(--space-1) var(--space-2);
    gap: var(--space-2);
  }

  .now-playing-header__back-label,
  .now-playing-header__tab-label,
  .now-playing-header__backdrop-label {
    display: none;
  }

  .now-playing-header__tabs {
    flex-wrap: nowrap;
  }

  .now-playing-header__tabs [role="tab"],
  .now-playing-header [data-testid="close-fullscreen-player"],
  .now-playing-header [data-testid="toggle-cover-mode"] {
    padding-inline: var(--space-2);
  }
}

@media (min-width: 64rem) {
  .now-playing {
    --np-cover: clamp(10rem, min(38vw - 10.5rem, 38vh), 20rem);
  }

  .now-playing[data-docked='true'] {
    --np-pill: clamp(30rem, 100vw - 2 * var(--np-edge) - var(--np-cover) - 2 * var(--np-gap) - 18rem, 48.75rem);
  }

  .now-playing-stage,
  .now-playing[data-docked='true'] .now-playing-stage {
    display: grid;
    grid-template: minmax(0, 1fr) / minmax(0, min(26.25rem, 42%)) minmax(0, 1fr);
    gap: 0 3rem;
    overflow: hidden;
    padding: clamp(1rem, 6.7vh, 4.5rem) 2.5rem 9rem calc(var(--np-cover) + 3rem + clamp(0rem, (100vw - 87.5rem) * 0.18, 5.8rem));
  }

  .now-playing[data-docked='true'] .now-playing-stage--booklet {
    padding-top: 1.5rem;
    padding-left: calc(var(--np-cover) + 3rem);
  }

  .now-playing-booklet {
    grid-column: 1 / -1;
  }

  .now-playing-hero {
    align-self: center;
    margin-top: clamp(0rem, 100vh - 56rem, 3rem);
  }

  .now-playing[data-docked='true'] .now-playing-hero {
    bottom: var(--np-bottom);
    width: calc(100vw - 2 * var(--np-edge) - var(--np-pill) - var(--np-gap));
    margin-top: 0;
  }

  .now-playing-panel {
    align-self: start;
    max-height: min(100%, 47.5rem);
  }

  .now-playing[data-docked='true'] .now-playing-dock {
    justify-content: flex-end;
  }
}

.now-playing-panel {
  animation: now-playing-panel-in var(--motion-panel) var(--motion-ease);
}

@keyframes now-playing-panel-in {
  from {
    opacity: 0;
    transform: translateY(calc(var(--view-rise) * 4));
  }
}

/* La capa solo cambia de opacidad: escalarla desplazaría los destinos mientras
   la portada y el título viajan hacia ellos. Cabecera, letra y controles, que
   no son destino de nadie, entran desde su borde. */
.fullscreen-fade-enter-active .fullscreen-enter-top,
.fullscreen-fade-enter-active .fullscreen-enter-stage,
.fullscreen-fade-enter-active .fullscreen-enter-dock,
.fullscreen-fade-leave-active .fullscreen-enter-top,
.fullscreen-fade-leave-active .fullscreen-enter-stage,
.fullscreen-fade-leave-active .fullscreen-enter-dock {
  transition: transform var(--motion-fade) var(--motion-ease);
}

.fullscreen-fade-enter-from .fullscreen-enter-top,
.fullscreen-fade-leave-to .fullscreen-enter-top {
  transform: translateY(calc(var(--view-rise) * -10));
}

.fullscreen-fade-enter-from .fullscreen-enter-stage,
.fullscreen-fade-leave-to .fullscreen-enter-stage,
.fullscreen-fade-enter-from .fullscreen-enter-dock,
.fullscreen-fade-leave-to .fullscreen-enter-dock {
  transform: translateY(calc(var(--view-rise) * 10));
}

.fullscreen-fade-enter-active,
.fullscreen-fade-leave-active {
  transition: opacity var(--motion-fade) var(--motion-ease);
}

.fullscreen-fade-enter-from,
.fullscreen-fade-leave-to {
  opacity: 0;
}

@media (prefers-reduced-motion: reduce) {
  .fullscreen-backdrop__img,
  .fullscreen-backdrop__img--animated {
    transform: none;
    animation: none;
  }
  .fullscreen-fade-enter-active,
  .fullscreen-fade-leave-active {
    transition: none;
  }
}
</style>
