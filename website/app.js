(() => {
  "use strict";

  const I18N = {
    en: {
      pageTitle: "Syncify | Local-first music library for Windows and Linux",
      skip: "Skip to content",
      brandHomeAria: "Syncify home",
      navPrimaryAria: "Primary",
      navMobileAria: "Mobile navigation",
      navServices: "Services",
      navPipeline: "Pipeline",
      navLibrary: "Library",
      navPlayer: "Player",
      navThemes: "Themes",
      navInstall: "Install",
      navGaps: "Gaps",
      navFaq: "FAQ",
      navDownload: "Download",
      mobileDownload: "Download Syncify",
      menuOpen: "Open menu",
      menuClose: "Close menu",
      langSwitchAria: "Language",
      themeChooseSr: "Choose a theme",
      themeSelectAria: "Theme",
      themeGroupStandard: "Standard",
      themeGroupService: "Service",
      themeName_tinta: "Ink",
      themeName_camaleon: "Chameleon",
      themeName_consola: "Console",
      heroEyebrow: "Local-first desktop music library",
      heroTitle: "Keep your music library on disk.",
      heroLede: "Connect six streaming services, download verified lossless FLAC from Qobuz and Tidal, and keep plain folders of audio, covers, and syllable-synced lyrics on your machine.",
      heroCtaPrimary: "Download for free",
      heroCtaSecondary: "GitHub repository →",
      heroSpecsAria: "At a glance",
      specServices: "services unified",
      specFlac: "verified FLAC · Qobuz & Tidal",
      specLyrics: "karaoke lyric sources",
      specThemes: "runtime themes",
      overviewAria: "Application dashboard preview",
      overviewFrameAria: "Syncify dashboard layout rendered in HTML using the active site theme",
      uiDashboard: "Dashboard",
      uiGroupCollection: "Collection",
      uiLibrary: "Library",
      uiPlaylists: "Playlists",
      uiFavorites: "Favorites",
      uiReviews: "Reviews",
      uiGroupSync: "Sync",
      uiDownloads: "Downloads",
      uiMigrate: "Migrate",
      uiAccounts: "Accounts",
      uiGroupEnrich: "Enrichment",
      uiMetadata: "Metadata",
      uiLyrics: "Lyrics",
      uiGroupSystem: "System",
      uiLogs: "Logs",
      uiSettings: "Settings",
      uiOverview: "Overview",
      uiSearch: "Search library",
      statTracks: "Tracks",
      statTracksSub: "+214 this week",
      statLossless: "Lossless",
      statLosslessSub: "13,087 files",
      statQueue: "Queue",
      statQueueSub: "3 active",
      statReview: "Review",
      statReviewSub: "2 duplicates",
      panelActivity: "Recent activity",
      panelViewLogs: "View logs",
      act1: "Qobuz · FLAC 24-bit / 96 kHz verified",
      act2Title: "Spotify sync",
      act2: "38 tracks matched, 2 sent to Reviews",
      act3: "Locked on Tidal, retrying on Qobuz",
      act4: "Covers and credits filled for 11 tracks",
      panelHealth: "Library health",
      panelVerified: "verified sources",
      panelSourceShare: "Source share",
      frameCaption: "Interactive HTML preview. Switching the theme selector recolors the entire page and every preview frame.",
      svcIndex: "01 / Services",
      svcTitle: "Six connected services.",
      svcLead: "Syncify shows what each provider API actually permits instead of queuing downloads that cannot succeed.",
      svcLink: "Read the parity matrix →",
      colService: "Service",
      colDownload: "Lossless download",
      dlLabelShort: "Download",
      colImport: "Import",
      colPlaylists: "Playlists",
      colNotes: "Notes",
      valYes: "Yes",
      valNo: "No",
      valLikes: "Likes",
      valRouted: "Via match",
      valIsrcSync: "ISRC sync",
      noteQobuz: "Direct FLAC URLs + streaming",
      noteTidal: "Segmented streams + streaming",
      noteSpotify: "Requires your own API keys",
      noteDeezer: "Favorites, albums, artists, catalog",
      noteSoundcloud: "Albums derived from like metadata",
      noteApple: "ISRC-faithful importer + catalog",
      svcTableNote: "Downloads for Spotify, Deezer, SoundCloud, and Apple Music route matched tracks to Qobuz or Tidal (or an Amazon Music fallback via SongLink). Missing sources are reported explicitly.",
      pipeIndex: "02 / Pipeline",
      pipeTitle: "Verified lossless pipeline.",
      step1Title: "Resolve",
      step1Desc: "Matches canonical track identity (ISRC first) and selects an eligible account.",
      step2Title: "Download",
      step2Desc: "Native Qobuz and Tidal engines fetch the highest tier the account can deliver.",
      step3Title: "Verify",
      step3Desc: "Reads the delivered file on disk and records real format, bit depth, and sample rate.",
      step4Title: "Tag & deliver",
      step4Desc: "Embeds tags, cover art, and lyrics into plain folders. Rejects candidates under 320 kbps.",
      queueFrameAria: "Syncify download queue showing resolving, downloading, verifying, failed, and delivered jobs",
      queueTitle: "Download Queue",
      queueSub: "Best available · Hi-Res first",
      qStateVerify: "Verifying",
      qStateDown: "Downloading",
      qStateResolve: "Resolving",
      qBadgeLocked: "LOCKED",
      qStateLocked: "Source locked",
      qStateDone: "Delivered",
      libIndex: "03 / Library",
      libTitle: "Built for large libraries.",
      libLead: "Virtualized track, album, and artist browsing paired with an evidence inspector that keeps every source, membership, and edit auditable.",
      libLink: "Read the library spec →",
      libFrameAria: "Syncify track table beside the evidence detail inspector",
      libColTitle: "Title",
      libColQuality: "Quality",
      libColTime: "Time",
      libQuarantine: "Quarantine",
      inspLabel: "Track evidence",
      inspSource: "Source",
      inspFile: "File",
      inspVerified: "Verified",
      inspVerifiedVal: "Matches catalog",
      inspPlaylists: "Playlists",
      inspEdit: "Last edit",
      inspEditVal: "Cover replaced · 2d ago",
      rule1Title: "Reversible merges",
      rule1Desc: "Duplicate clusters keep a merge record so combining entries is never destructive.",
      rule2Title: "Protected batch tags",
      rule2Desc: "Edit metadata across hundreds of tracks while locking manual fields against overwrites.",
      rule3Title: "Honest quarantine",
      rule3Desc: "Missing or mismatched files stay isolated and only restore when evidence returns.",
      plyIndex: "04 / Player & Lyrics",
      plyTitle: "Native Rust playback and synced lyrics.",
      plyEngine: "Engine",
      plyEngineVal: "Native Rust playback next to your files (<code>crates/syncify-player</code>)",
      plyPlay: "Playback",
      plyPlayVal: "Gapless albums, crossfade, and 44.1 / 48 / 96 kHz sample-rate chaining",
      plyProc: "Processing",
      plyProcVal: "ReplayGain loudness normalization and parametric equalizer",
      plyLyrics: "Lyrics",
      plyLyricsVal: "Quality-first cascade: syllable &gt; word &gt; line &gt; plain across 12 sources, exported as <code>.lrc</code> (incl. Enhanced LRC)",
      plyDesktop: "Desktop",
      plyDesktopVal: "Full-screen stage, <code>.pdf</code> digital booklets, animated covers, tray, and MPRIS/D-Bus",
      plyFrameAria: "Interactive Syncify karaoke lyrics preview",
      plyNowPlaying: "Now playing · interactive preview",
      plyBadgeElrc: "Syllable · ELRC",
      karaokePlayAria: "Play lyrics preview",
      karaokePauseAria: "Pause lyrics preview",
      karaokeSeekAria: "Seek lyrics preview",
      karaokeHint: "Click play, drag the bar, or click any line to preview syllable timing (visual demo, no audio).",
      thmIndex: "05 / Themes",
      thmTitle: "Eleven runtime themes.",
      thmLead: "Five standard palettes (including warm-paper Riso) plus six service palettes, re-themed instantly with WCAG AA contrast checks.",
      thmNote: "Service names and marks belong to their owners. Syncify is not affiliated with them.",
      thmGroupAria: "Choose a site theme",
      thmActive: "Active theme",
      instIndex: "06 / Install",
      instTitle: "Install on Windows or Linux.",
      instLead: "Installers bundle <code>ffmpeg</code>, <code>ffprobe</code>, <code>fpcalc</code>, and the private Python runtime. Nothing extra to install.",
      instLatestLabel: "Latest release",
      instBuildLink: "Build from source →",
      instDocsLink: "Documentation →",
      osTag: "[YOUR OS]",
      instWinDesc: "Setup installer (.exe) and portable archive (.zip) · x64",
      instLinDesc: "AppImage, DEB package, and tarball · x86_64",
      instAction: "Download ↓",
      treeLabel: "Plain folders, no lock-in",
      treeNote: "Works directly with Symfonium, Plexamp, Roon, Navidrome, Jellyfin, and foobar2000.",
      gapsIndex: "07 / Known gaps",
      gapsTitle: "Known gaps.",
      gapsLead: "What Syncify does not do yet, stated before you install.",
      gap1Title: "Local stars and migration scope",
      gap1Desc: "Starring a track in Syncify is a local marker. Connected accounts are only written to by the migration tool, not by the library view. Cross-service migration transfers matched tracks as favorites and does not rebuild your playlists yet.",
      gap2Title: "Downloads require Qobuz or Tidal",
      gap2Desc: "Tracks from Spotify, Deezer, SoundCloud, or Apple Music download only when matched on Qobuz, Tidal, or the SongLink fallback.",
      gap3Title: "Desktop platforms and live verification",
      gap3Desc: "Windows (x64) and Linux (x86_64) only, with no macOS build. Deezer, SoundCloud, and Apple Music still need fresh live-account checks after the latest release, and Windows installers are not code-signed yet.",
      rmIndex: "08 / Roadmap",
      rmTitle: "Where it is headed.",
      rmLead: "Planned milestones after closing the beta-exit checklist.",
      rmLink: "Read the post-beta plan →",
      rm1Title: "v1.0.0 beta exit",
      rm1Desc: "Complete the manual desktop walkthrough, verify every migrated screen, and tag v1.0.0.",
      rm2Title: "More native download adapters",
      rm2Desc: "Live re-verification and native Rust download paths for Deezer, SoundCloud, and remaining providers.",
      rm3Title: "Playlist migration and triggers",
      rm3Desc: "Preserve playlist structure across services, auto-download new favorites, and watch playlists for changes.",
      rm4Title: "Localization",
      rm4Desc: "Full UI internationalization after v1.0.0.",
      faqIndex: "09 / Questions",
      faqTitle: "Questions and answers.",
      faq1Q: "Which services can actually download?",
      faq1A: "Native lossless downloads run on <strong>Qobuz</strong> and <strong>Tidal</strong>. Spotify, Deezer, SoundCloud, and Apple Music handle library imports (including Apple Music's ISRC-faithful importer) and catalog search; downloads for those tracks route to Qobuz or Tidal when a match exists, or report explicitly when no source is available.",
      faq2Q: "Where do my files and credentials live?",
      faq2A: "Audio files and sidecars sit in normal folders you choose, indexed in a local SQLite database with no Syncify cloud. Service credentials are encrypted inside SQLite; the key lives in your OS keyring when available, or falls back to a mode-<code>0600</code> <code>.crypto_key</code> file kept apart from the database.",
      faq3Q: "Does it work offline?",
      faq3A: "Your local library, playlists, lyrics, and native audio player work fully offline. Syncing, catalog search, and downloads require a connection to the provider.",
      faq4Q: "Is Syncify open source?",
      faq4A: "Yes. Syncify is free software under the <strong>GNU General Public License v3.0 or later</strong> (<code>GPL-3.0-or-later</code>). See <a href=\"https://github.com/MadManJohnSmith/Syncify/blob/main/LICENSE\" rel=\"noreferrer\">LICENSE</a>.",
      faq5Q: "Windows, Linux, macOS?",
      faq5A: "Windows (x64) and Linux (x86_64) are supported. macOS is not shipped.",
      faq6Q: "Is Syncify affiliated with the streaming services?",
      faq6A: "No. Qobuz, Tidal, Spotify, Deezer, SoundCloud, and Apple Music are trademarks of their respective owners. Syncify is an independent local-first client.",
      ctaEyebrow: "Open source · GPL-3.0-or-later",
      ctaTitle: "Own your collection.",
      ctaPrimary: "Download Syncify",
      ctaSecondary: "Star on GitHub",
      footerTagline: "Local-first music library for people who keep their files.",
      footReleases: "Releases",
      footDocs: "Documentation",
      footChangelog: "Changelog",
      footSecurity: "Security",
      footDiscussions: "Discussions",
      footBrand: "Brand assets",
      footerNote: "© <span id=\"year\"></span> Syncify · GPL-3.0-or-later · Service names belong to their respective owners."
    },
    es: {
      pageTitle: "Syncify | Biblioteca musical local-first para Windows y Linux",
      skip: "Saltar al contenido",
      brandHomeAria: "Inicio de Syncify",
      navPrimaryAria: "Principal",
      navMobileAria: "Navegación móvil",
      navServices: "Servicios",
      navPipeline: "Pipeline",
      navLibrary: "Biblioteca",
      navPlayer: "Reproductor",
      navThemes: "Temas",
      navInstall: "Instalar",
      navGaps: "Límites",
      navFaq: "FAQ",
      navDownload: "Descargar",
      mobileDownload: "Descargar Syncify",
      menuOpen: "Abrir menú",
      menuClose: "Cerrar menú",
      langSwitchAria: "Idioma",
      themeChooseSr: "Elegir un tema",
      themeSelectAria: "Tema",
      themeGroupStandard: "Estándar",
      themeGroupService: "Servicio",
      themeName_tinta: "Tinta",
      themeName_camaleon: "Camaleón",
      themeName_consola: "Consola",
      heroEyebrow: "Biblioteca musical local-first de escritorio",
      heroTitle: "Tu biblioteca de música en tu disco.",
      heroLede: "Conecta seis servicios de streaming, descarga FLAC sin pérdida verificado desde Qobuz y Tidal, y guarda carpetas normales con audio, portadas y letras por sílaba en tu equipo.",
      heroCtaPrimary: "Descargar gratis",
      heroCtaSecondary: "Repositorio en GitHub →",
      heroSpecsAria: "Resumen rápido",
      specServices: "servicios unificados",
      specFlac: "FLAC verificado · Qobuz y Tidal",
      specLyrics: "fuentes de letras karaoke",
      specThemes: "temas en runtime",
      overviewAria: "Vista previa del panel de la aplicación",
      overviewFrameAria: "Diseño del panel de Syncify renderizado en HTML con el tema activo del sitio",
      uiDashboard: "Panel",
      uiGroupCollection: "Colección",
      uiLibrary: "Biblioteca",
      uiPlaylists: "Playlists",
      uiFavorites: "Favoritos",
      uiReviews: "Revisiones",
      uiGroupSync: "Sincronización",
      uiDownloads: "Descargas",
      uiMigrate: "Migrar",
      uiAccounts: "Cuentas",
      uiGroupEnrich: "Enriquecimiento",
      uiMetadata: "Metadatos",
      uiLyrics: "Letras",
      uiGroupSystem: "Sistema",
      uiLogs: "Logs",
      uiSettings: "Ajustes",
      uiOverview: "Resumen",
      uiSearch: "Buscar biblioteca",
      statTracks: "Pistas",
      statTracksSub: "+214 esta semana",
      statLossless: "Sin pérdida",
      statLosslessSub: "13,087 archivos",
      statQueue: "Cola",
      statQueueSub: "3 activas",
      statReview: "Revisión",
      statReviewSub: "2 duplicados",
      panelActivity: "Actividad reciente",
      panelViewLogs: "Ver logs",
      act1: "Qobuz · FLAC 24-bit / 96 kHz verificado",
      act2Title: "Sync Spotify",
      act2: "38 pistas emparejadas, 2 en Revisiones",
      act3: "Bloqueado en Tidal, reintentando en Qobuz",
      act4: "Portadas y créditos listos para 11 pistas",
      panelHealth: "Salud de biblioteca",
      panelVerified: "fuentes verificadas",
      panelSourceShare: "Reparto por fuente",
      frameCaption: "Vista HTML interactiva. Cambiar el selector recolorea toda la página y cada marco de vista previa.",
      svcIndex: "01 / Servicios",
      svcTitle: "Seis servicios conectados.",
      svcLead: "Syncify muestra lo que permite realmente cada API en lugar de encolar descargas que no pueden funcionar.",
      svcLink: "Ver matriz de paridad →",
      colService: "Servicio",
      colDownload: "Descarga lossless",
      dlLabelShort: "Descarga",
      colImport: "Importación",
      colPlaylists: "Playlists",
      colNotes: "Notas",
      valYes: "Sí",
      valNo: "No",
      valLikes: "Likes",
      valRouted: "Por cruce",
      valIsrcSync: "Sync ISRC",
      noteQobuz: "URLs FLAC directas + streaming",
      noteTidal: "Flujos segmentados + streaming",
      noteSpotify: "Requiere tus propias claves API",
      noteDeezer: "Favoritos, álbumes, artistas y catálogo",
      noteSoundcloud: "Álbumes derivados de cada like",
      noteApple: "Importador fiel al ISRC + catálogo",
      svcTableNote: "Las descargas de Spotify, Deezer, SoundCloud y Apple Music enrutan las coincidencias a Qobuz o Tidal (o respaldo de Amazon Music vía SongLink). Las fuentes faltantes se reportan explícitamente.",
      pipeIndex: "02 / Pipeline",
      pipeTitle: "Pipeline sin pérdida verificado.",
      step1Title: "Resolver",
      step1Desc: "Empareja la identidad canónica (ISRC primero) y elige una cuenta con derechos.",
      step2Title: "Descargar",
      step2Desc: "Los motores nativos de Qobuz y Tidal obtienen el mayor nivel disponible para la cuenta.",
      step3Title: "Verificar",
      step3Desc: "Lee el archivo entregado en disco y registra formato, bits y frecuencia reales.",
      step4Title: "Etiquetar y entregar",
      step4Desc: "Incrusta tags, portada y letras en carpetas normales. Rechaza candidatos menores a 320 kbps.",
      queueFrameAria: "Cola de descargas de Syncify mostrando tareas resolviendo, descargando, verificando, fallidas y entregadas",
      queueTitle: "Cola de descargas",
      queueSub: "Mejor disponible · Hi-Res primero",
      qStateVerify: "Verificando",
      qStateDown: "Descargando",
      qStateResolve: "Resolviendo",
      qBadgeLocked: "BLOQ.",
      qStateLocked: "Fuente bloqueada",
      qStateDone: "Entregado",
      libIndex: "03 / Biblioteca",
      libTitle: "Hecha para bibliotecas grandes.",
      libLead: "Navegación virtualizada de pistas, álbumes y artistas junto con un inspector de evidencia para auditar cada fuente, membresía y cambio.",
      libLink: "Leer especificación de biblioteca →",
      libFrameAria: "Tabla de pistas de Syncify junto al inspector de evidencia",
      libColTitle: "Título",
      libColQuality: "Calidad",
      libColTime: "Duración",
      libQuarantine: "Cuarentena",
      inspLabel: "Evidencia de pista",
      inspSource: "Fuente",
      inspFile: "Archivo",
      inspVerified: "Verificado",
      inspVerifiedVal: "Coincide con catálogo",
      inspPlaylists: "Playlists",
      inspEdit: "Última edición",
      inspEditVal: "Portada reemplazada · hace 2d",
      rule1Title: "Fusiones reversibles",
      rule1Desc: "Los grupos de duplicados guardan un registro para que fusionar nunca sea destructivo.",
      rule2Title: "Etiquetas por lotes protegidas",
      rule2Desc: "Edita metadatos en cientos de pistas protegiendo los campos manuales contra sobrescrituras.",
      rule3Title: "Cuarentena honesta",
      rule3Desc: "Los archivos ausentes o alterados permanecen aislados y solo se restauran al volver la evidencia.",
      plyIndex: "04 / Reproductor y letras",
      plyTitle: "Reproducción nativa en Rust y letras sincronizadas.",
      plyEngine: "Motor",
      plyEngineVal: "Reproducción nativa en Rust junto a tus archivos (<code>crates/syncify-player</code>)",
      plyPlay: "Reproducción",
      plyPlayVal: "Álbumes gapless, crossfade y encadenado de frecuencia 44.1 / 48 / 96 kHz",
      plyProc: "Procesado",
      plyProcVal: "Normalización ReplayGain y ecualizador paramétrico",
      plyLyrics: "Letras",
      plyLyricsVal: "Cascada por calidad: sílabas &gt; palabra &gt; línea &gt; plano en 12 fuentes, exportadas en <code>.lrc</code> (incl. Enhanced LRC)",
      plyDesktop: "Escritorio",
      plyDesktopVal: "Pantalla completa, folletos digitales <code>.pdf</code>, portadas animadas, bandeja y MPRIS/D-Bus",
      plyFrameAria: "Vista previa interactiva de letras karaoke de Syncify",
      plyNowPlaying: "Reproduciendo · vista interactiva",
      plyBadgeElrc: "Sílaba · ELRC",
      karaokePlayAria: "Reproducir vista previa de letras",
      karaokePauseAria: "Pausar vista previa de letras",
      karaokeSeekAria: "Desplazar vista previa de letras",
      karaokeHint: "Pulsa play, mueve la barra o haz clic en una línea para probar la sincronización por sílaba (demo visual sin audio).",
      thmIndex: "05 / Temas",
      thmTitle: "Once temas en runtime.",
      thmLead: "Cinco paletas estándar (incluido Riso en papel cálido) más seis paletas de servicio, con contraste WCAG AA verificado.",
      thmNote: "Los nombres y marcas de servicio pertenecen a sus dueños. Syncify no está afiliado a ellos.",
      thmGroupAria: "Elegir un tema del sitio",
      thmActive: "Tema activo",
      instIndex: "06 / Instalación",
      instTitle: "Instala en Windows o Linux.",
      instLead: "Los instaladores incluyen <code>ffmpeg</code>, <code>ffprobe</code>, <code>fpcalc</code> y el runtime privado de Python. Nada extra que instalar.",
      instLatestLabel: "Última release",
      instBuildLink: "Compilar desde fuente →",
      instDocsLink: "Documentación →",
      osTag: "[TU SO]",
      instWinDesc: "Instalador (.exe) y versión portátil (.zip) · x64",
      instLinDesc: "AppImage, paquete DEB y tarball · x86_64",
      instAction: "Descargar ↓",
      treeLabel: "Carpetas normales, sin encierro",
      treeNote: "Funciona directo con Symfonium, Plexamp, Roon, Navidrome, Jellyfin y foobar2000.",
      gapsIndex: "07 / Límites conocidos",
      gapsTitle: "Límites conocidos.",
      gapsLead: "Lo que Syncify aún no hace, explicado antes de instalar.",
      gap1Title: "Favoritos locales y alcance de migración",
      gap1Desc: "Marcar una pista como favorita en Syncify es un marcador local. Tus cuentas conectadas solo se escriben desde la herramienta de migración, no desde la vista de biblioteca. La migración transfiere coincidencias como favoritos y no reconstruye tus playlists todavía.",
      gap2Title: "Las descargas requieren Qobuz o Tidal",
      gap2Desc: "Las pistas de Spotify, Deezer, SoundCloud o Apple Music solo se descargan si hay coincidencia en Qobuz, Tidal o respaldo de SongLink.",
      gap3Title: "Plataformas y verificación en vivo",
      gap3Desc: "Solo Windows (x64) y Linux (x86_64), sin versión para macOS. Deezer, SoundCloud y Apple Music requieren nueva verificación con cuentas reales tras la última release, y los instaladores de Windows aún no están firmados.",
      rmIndex: "08 / Hoja de ruta",
      rmTitle: "Hacia dónde va.",
      rmLead: "Hitos previstos al cerrar la lista de salida de beta.",
      rmLink: "Leer el plan post-beta →",
      rm1Title: "Salida de beta v1.0.0",
      rm1Desc: "Completar el recorrido manual de escritorio, verificar cada pantalla migrada y etiquetar v1.0.0.",
      rm2Title: "Más adaptadores de descarga nativos",
      rm2Desc: "Re-verificación en vivo y rutas nativas en Rust para Deezer, SoundCloud y proveedores pendientes.",
      rm3Title: "Migración de playlists y disparadores",
      rm3Desc: "Conservar estructura de playlists entre servicios, auto-descargar nuevos favoritos y vigilar playlists.",
      rm4Title: "Localización",
      rm4Desc: "Internacionalización completa de la UI después de v1.0.0.",
      faqIndex: "09 / Preguntas",
      faqTitle: "Preguntas y respuestas.",
      faq1Q: "¿Qué servicios descargan realmente?",
      faq1A: "Las descargas nativas sin pérdida corren en <strong>Qobuz</strong> y <strong>Tidal</strong>. Spotify, Deezer, SoundCloud y Apple Music gestionan importación de biblioteca (incluyendo el importador fiel al ISRC de Apple Music) y búsqueda; las descargas se enrutan a Qobuz o Tidal cuando existe coincidencia o se reporta explícitamente si no hay fuente.",
      faq2Q: "¿Dónde viven mis archivos y credenciales?",
      faq2A: "El audio y los sidecars quedan en carpetas normales elegidas por ti, indexados en SQLite local sin nube de Syncify. Las credenciales se cifran dentro de SQLite; la clave vive en el llavero del sistema cuando está disponible o cae en un archivo <code>.crypto_key</code> (permisos <code>0600</code>) separado de la base de datos.",
      faq3Q: "¿Funciona sin conexión?",
      faq3A: "Tu biblioteca local, playlists, letras y reproductor nativo funcionan por completo sin conexión. Sincronizar, buscar en catálogos y descargar requieren conexión con el proveedor.",
      faq4Q: "¿Es de código abierto?",
      faq4A: "Sí. Syncify es software libre bajo la <strong>GNU General Public License v3.0 o posterior</strong> (<code>GPL-3.0-or-later</code>). Consulta <a href=\"https://github.com/MadManJohnSmith/Syncify/blob/main/LICENSE\" rel=\"noreferrer\">LICENSE</a>.",
      faq5Q: "¿Windows, Linux, macOS?",
      faq5A: "Solo Windows (x64) y Linux (x86_64). No hay compilación para macOS.",
      faq6Q: "¿Está afiliado a los servicios de streaming?",
      faq6A: "No. Qobuz, Tidal, Spotify, Deezer, SoundCloud y Apple Music son marcas registradas de sus respectivos dueños. Syncify es un cliente independiente local-first.",
      ctaEyebrow: "Código abierto · GPL-3.0-or-later",
      ctaTitle: "Sé dueño de tu colección.",
      ctaPrimary: "Descargar Syncify",
      ctaSecondary: "Estrella en GitHub",
      footerTagline: "Biblioteca musical local-first para quienes conservan sus archivos.",
      footReleases: "Releases",
      footDocs: "Documentación",
      footChangelog: "Cambios",
      footSecurity: "Seguridad",
      footDiscussions: "Discusiones",
      footBrand: "Assets de marca",
      footerNote: "© <span id=\"year\"></span> Syncify · GPL-3.0-or-later · Los nombres de servicio pertenecen a sus respectivos dueños."
    }
  };

  const THEMES = {
    syncify: {
      en: { name: "Syncify", description: "Violet accent on slate: the default palette." },
      es: { name: "Syncify", description: "Acento violeta sobre pizarra: la paleta predeterminada." }
    },
    tinta: {
      en: { name: "Ink", description: "Monochrome graphite: only cover art adds color." },
      es: { name: "Tinta", description: "Grafito monocromo: solo las portadas aportan color." }
    },
    camaleon: {
      en: { name: "Chameleon", description: "Interface tint adapts to the playing album cover." },
      es: { name: "Camaleón", description: "El tinte de la interfaz se adapta a la portada actual." }
    },
    consola: {
      en: { name: "Console", description: "Amber accent on neutral charcoal." },
      es: { name: "Consola", description: "Acento ámbar sobre carbón neutro." }
    },
    riso: {
      en: { name: "Riso", description: "Warm paper with two inks: cobalt blue and pink." },
      es: { name: "Riso", description: "Papel cálido a dos tintas: azul cobalto y rosa." }
    },
    spotify: {
      en: { name: "Spotify", description: "Green accent on deep charcoal." },
      es: { name: "Spotify", description: "Acento verde sobre carbón profundo." }
    },
    apple_music: {
      en: { name: "Apple Music", description: "Crimson red on midnight gray." },
      es: { name: "Apple Music", description: "Rojo carmesí sobre gris medianoche." }
    },
    tidal: {
      en: { name: "Tidal", description: "High-resolution cyan on pure dark ground." },
      es: { name: "Tidal", description: "Cian de alta resolución sobre fondo oscuro puro." }
    },
    qobuz: {
      en: { name: "Qobuz", description: "Audiophile blue on deep sapphire." },
      es: { name: "Qobuz", description: "Azul audiófilo sobre zafiro profundo." }
    },
    deezer: {
      en: { name: "Deezer", description: "Purple accent on dark plum." },
      es: { name: "Deezer", description: "Acento morado sobre ciruela oscuro." }
    },
    soundcloud: {
      en: { name: "SoundCloud", description: "Warm orange on matte carbon." },
      es: { name: "SoundCloud", description: "Naranja cálido sobre carbón mate." }
    }
  };

  const THEME_STORAGE_KEY = "syncify.site.theme";
  const LANG_STORAGE_KEY = "syncify.site.lang";
  const DEFAULT_THEME = "syncify";
  const DEFAULT_LANG = "en";

  const root = document.documentElement;
  const select = document.getElementById("theme-select");
  const themeButtons = Array.from(document.querySelectorAll(".theme-btn"));
  const langButtons = Array.from(document.querySelectorAll(".lang-btn"));
  const themeNameEl = document.getElementById("active-theme-name");
  const themeDescEl = document.getElementById("active-theme-desc");
  const metaThemeColor = document.querySelector('meta[name="theme-color"]');
  const navToggle = document.getElementById("nav-toggle");
  const mobileNav = document.getElementById("mobile-nav");
  const karaokeToggle = document.getElementById("karaoke-toggle");

  let activeTheme = DEFAULT_THEME;
  let activeLang = DEFAULT_LANG;
  let isKaraokePlaying = false;

  function isValidTheme(id) {
    return Object.prototype.hasOwnProperty.call(THEMES, id);
  }

  function isValidLang(lang) {
    return lang === "en" || lang === "es";
  }

  function readStorage(key) {
    try {
      return localStorage.getItem(key);
    } catch (_err) {
      return null;
    }
  }

  function writeStorage(key, value) {
    try {
      localStorage.setItem(key, value);
    } catch (_err) {
      /* Private mode: preference still applies for this visit. */
    }
  }

  function t(key) {
    return (I18N[activeLang] && I18N[activeLang][key]) || I18N.en[key] || key;
  }

  function updateThemeReadout() {
    const info = THEMES[activeTheme][activeLang] || THEMES[activeTheme].en;
    if (themeNameEl) themeNameEl.textContent = info.name;
    if (themeDescEl) themeDescEl.textContent = info.description;
  }

  function updateMobileNavLabel() {
    if (!navToggle || !mobileNav) return;
    navToggle.setAttribute("aria-label", mobileNav.hidden ? t("menuOpen") : t("menuClose"));
  }

  function updateKaraokeAria() {
    if (!karaokeToggle) return;
    karaokeToggle.setAttribute("aria-label", isKaraokePlaying ? t("karaokePauseAria") : t("karaokePlayAria"));
  }

  function applyLang(lang, persist) {
    activeLang = isValidLang(lang) ? lang : DEFAULT_LANG;
    root.lang = activeLang;
    document.title = t("pageTitle");

    for (const el of document.querySelectorAll("[data-i18n]")) {
      const key = el.dataset.i18n;
      if (key) el.textContent = t(key);
    }
    for (const el of document.querySelectorAll("[data-i18n-html]")) {
      const key = el.dataset.i18nHtml;
      if (key) el.innerHTML = t(key);
    }
    for (const el of document.querySelectorAll("[data-i18n-attr]")) {
      const spec = el.dataset.i18nAttr;
      if (!spec) continue;
      for (const pair of spec.split(",")) {
        const idx = pair.indexOf(":");
        if (idx === -1) continue;
        const attr = pair.slice(0, idx).trim();
        const key = pair.slice(idx + 1).trim();
        if (attr && key) el.setAttribute(attr, t(key));
      }
    }

    for (const btn of langButtons) {
      const active = btn.dataset.lang === activeLang;
      btn.classList.toggle("is-active", active);
      btn.setAttribute("aria-pressed", String(active));
    }

    const yearEl = document.getElementById("year");
    if (yearEl) yearEl.textContent = String(new Date().getFullYear());

    updateThemeReadout();
    updateMobileNavLabel();
    updateKaraokeAria();

    if (persist) writeStorage(LANG_STORAGE_KEY, activeLang);
  }

  function applyTheme(id, persist) {
    activeTheme = isValidTheme(id) ? id : DEFAULT_THEME;
    root.dataset.theme = activeTheme;

    if (select) select.value = activeTheme;

    for (const btn of themeButtons) {
      const active = btn.dataset.theme === activeTheme;
      btn.classList.toggle("is-active", active);
      btn.setAttribute("aria-pressed", String(active));
    }

    updateThemeReadout();

    if (metaThemeColor) {
      const bg = getComputedStyle(root).getPropertyValue("--bg").trim();
      if (bg) metaThemeColor.setAttribute("content", bg);
    }

    if (persist) writeStorage(THEME_STORAGE_KEY, activeTheme);
  }

  const savedTheme = readStorage(THEME_STORAGE_KEY);
  const savedLang = readStorage(LANG_STORAGE_KEY);
  applyTheme(savedTheme && isValidTheme(savedTheme) ? savedTheme : DEFAULT_THEME, false);
  applyLang(savedLang && isValidLang(savedLang) ? savedLang : DEFAULT_LANG, false);

  if (select) {
    select.addEventListener("change", (event) => applyTheme(event.target.value, true));
  }
  for (const btn of themeButtons) {
    btn.addEventListener("click", () => applyTheme(btn.dataset.theme, true));
  }
  for (const btn of langButtons) {
    btn.addEventListener("click", () => applyLang(btn.dataset.lang, true));
  }

  /* ---------- Dual Hero Scroll Animation (ONLY scroll animation on the site) ----------
     1. Isotype facets start separated and join smoothly into the unified mark.
     2. Axis Pivot SYNCIFY letters start scattered and align onto #axis-line. */
  const heroAnimOn = root.classList.contains("hero-anim-on");
  const heroStage = document.querySelector(".hero-stage");
  const markA = document.querySelector(".hero-mark .mk-a");
  const markB = document.querySelector(".hero-mark .mk-b");
  const markSeam = document.querySelector(".hero-mark .mk-seam");
  const glyphs = Array.from(document.querySelectorAll(".glyph"));
  const axisLine = document.getElementById("axis-line");

  const SCATTER = [
    { dx: -4, dy: -14, deg: -18 },
    { dx: -4, dy: 20, deg: 20 },
    { dx: 6, dy: -26, deg: -22 },
    { dx: 0, dy: 30, deg: 24 },
    { dx: -6, dy: -32, deg: -24 },
    { dx: 6, dy: 34, deg: 26 },
    { dx: 8, dy: -28, deg: -22 }
  ];

  const clamp = (v) => Math.min(1, Math.max(0, v));
  let lastProgress = -1;

  function renderHeroProgress(raw) {
    const p = clamp(raw);
    if (Math.abs(p - lastProgress) < 0.001) return;
    lastProgress = p;

    const tVal = 1 - Math.pow(p, 1.35);

    if (markA) markA.style.transform = `translate(${(-10 * tVal).toFixed(2)}px, ${(-4 * tVal).toFixed(2)}px)`;
    if (markB) markB.style.transform = `translate(${(10 * tVal).toFixed(2)}px, ${(4 * tVal).toFixed(2)}px)`;
    if (markSeam) {
      markSeam.style.transform = `scale(${(0.55 + 0.45 * p).toFixed(3)})`;
      markSeam.style.opacity = (0.2 + 0.8 * p).toFixed(3);
    }

    if (axisLine) axisLine.style.opacity = (0.3 + 0.7 * p).toFixed(2);
    glyphs.forEach((glyph, i) => {
      const s = SCATTER[i];
      if (!s) return;
      glyph.style.transform = `translate(${(s.dx * tVal).toFixed(2)}px, ${(s.dy * tVal).toFixed(2)}px) rotate(${(s.deg * tVal).toFixed(2)}deg)`;
    });
  }

  function updateHeroFromScroll() {
    if (!heroStage) return;
    const rect = heroStage.getBoundingClientRect();
    const headerH = parseFloat(getComputedStyle(root).getPropertyValue("--header-h")) || 64;
    const travel = Math.max(1, rect.height - (window.innerHeight - headerH));
    const scrolled = clamp(-rect.top / travel);
    renderHeroProgress(scrolled / 0.72);
  }

  if (heroAnimOn && heroStage) {
    let rafQueued = false;
    const onScroll = () => {
      if (rafQueued) return;
      rafQueued = true;
      requestAnimationFrame(() => {
        rafQueued = false;
        updateHeroFromScroll();
      });
    };
    window.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("resize", onScroll, { passive: true });
    updateHeroFromScroll();
  }

  /* ---------- Interactive Karaoke Lyrics Preview ---------- */
  const karaokeSeek = document.getElementById("karaoke-seek");
  const karaokeElapsed = document.getElementById("karaoke-elapsed");
  const karaokeLines = Array.from(document.querySelectorAll("#karaoke-lyrics .k-line"));
  const karaokeSyls = Array.from(document.querySelectorAll("#karaoke-lyrics .k-syl"));
  const KARAOKE_BASE_SEC = 58;
  const KARAOKE_DURATION_MS = 24000;
  let karaokeMs = 7800;
  let karaokeLastTs = 0;
  let karaokeRaf = 0;

  function formatClock(ms) {
    const totalSec = KARAOKE_BASE_SEC + Math.floor(Math.max(0, Math.min(KARAOKE_DURATION_MS, ms)) / 1000);
    const min = Math.floor(totalSec / 60);
    const sec = totalSec % 60;
    return `${min}:${sec < 10 ? "0" : ""}${sec}`;
  }

  function renderKaraoke(ms) {
    karaokeMs = ((ms % KARAOKE_DURATION_MS) + KARAOKE_DURATION_MS) % KARAOKE_DURATION_MS;
    if (karaokeSeek && document.activeElement !== karaokeSeek) {
      karaokeSeek.value = String(Math.round(karaokeMs));
    } else if (karaokeSeek && !isKaraokePlaying) {
      karaokeSeek.value = String(Math.round(karaokeMs));
    }
    if (karaokeElapsed) karaokeElapsed.textContent = formatClock(karaokeMs);

    for (const line of karaokeLines) {
      const start = Number(line.dataset.start || 0);
      const end = Number(line.dataset.end || 0);
      line.classList.toggle("is-active", karaokeMs >= start && karaokeMs < end);
    }

    for (const syl of karaokeSyls) {
      const start = Number(syl.dataset.start || 0);
      const end = Number(syl.dataset.end || 0);
      syl.classList.toggle("is-sung", karaokeMs >= end);
      syl.classList.toggle("is-current", karaokeMs >= start && karaokeMs < end);
    }
  }

  function stopKaraoke() {
    isKaraokePlaying = false;
    if (karaokeRaf) {
      cancelAnimationFrame(karaokeRaf);
      karaokeRaf = 0;
    }
    if (karaokeToggle) karaokeToggle.setAttribute("aria-pressed", "false");
    updateKaraokeAria();
  }

  function tickKaraoke(now) {
    if (!isKaraokePlaying) return;
    if (karaokeLastTs === 0) karaokeLastTs = now;
    const dt = Math.min(120, Math.max(0, now - karaokeLastTs));
    karaokeLastTs = now;
    renderKaraoke(karaokeMs + dt);
    karaokeRaf = requestAnimationFrame(tickKaraoke);
  }

  function startKaraoke() {
    isKaraokePlaying = true;
    karaokeLastTs = 0;
    if (karaokeToggle) karaokeToggle.setAttribute("aria-pressed", "true");
    updateKaraokeAria();
    karaokeRaf = requestAnimationFrame(tickKaraoke);
  }

  renderKaraoke(karaokeMs);

  if (karaokeToggle) {
    karaokeToggle.addEventListener("click", () => {
      if (isKaraokePlaying) stopKaraoke();
      else startKaraoke();
    });
  }
  if (karaokeSeek) {
    karaokeSeek.addEventListener("input", (event) => {
      const next = Number(event.target.value);
      if (Number.isFinite(next)) renderKaraoke(next);
    });
  }
  for (const line of karaokeLines) {
    line.addEventListener("click", () => {
      const start = Number(line.dataset.start || 0);
      if (Number.isFinite(start)) renderKaraoke(start);
    });
  }

  /* ---------- Mobile Navigation Drawer ---------- */
  function setMobileNav(open, returnFocus = false) {
    if (!navToggle || !mobileNav) return;
    navToggle.setAttribute("aria-expanded", String(open));
    mobileNav.hidden = !open;
    updateMobileNavLabel();
    if (!open && returnFocus) navToggle.focus();
  }

  if (navToggle && mobileNav) {
    navToggle.addEventListener("click", () => {
      setMobileNav(mobileNav.hidden, false);
    });
    mobileNav.addEventListener("click", (event) => {
      if (event.target.closest("a")) setMobileNav(false, false);
    });
    document.addEventListener("keydown", (event) => {
      if (event.key === "Escape" && !mobileNav.hidden) {
        setMobileNav(false, true);
      }
    });
    document.addEventListener("click", (event) => {
      if (mobileNav.hidden) return;
      if (!mobileNav.contains(event.target) && !navToggle.contains(event.target)) {
        setMobileNav(false, false);
      }
    });
    const desktopMq = window.matchMedia("(min-width: 1025px)");
    const onDesktopChange = (event) => {
      if (event.matches && !mobileNav.hidden) setMobileNav(false, false);
    };
    if (desktopMq.addEventListener) desktopMq.addEventListener("change", onDesktopChange);
    else if (desktopMq.addListener) desktopMq.addListener(onDesktopChange);
  }

  /* ---------- OS Recommendation Highlight in Install ---------- */
  function detectDesktopOS() {
    const ua = (navigator.userAgent || "").toLowerCase();
    if ((navigator.userAgentData && navigator.userAgentData.mobile) || /android|iphone|ipad|ipod/.test(ua)) {
      return null;
    }
    const platform = (
      (navigator.userAgentData && navigator.userAgentData.platform) ||
      navigator.platform ||
      ua
    ).toLowerCase();
    if (/mac|android|iphone|ipad|ipod/.test(platform)) return null;
    if (platform.includes("win")) return "windows";
    if (platform.includes("linux")) return "linux";
    return null;
  }

  const detectedOS = detectDesktopOS();
  if (detectedOS) {
    const row = document.querySelector(`.install-row[data-os="${detectedOS}"]`);
    if (row) {
      row.classList.add("is-recommended");
      const tag = row.querySelector(".os-tag");
      if (tag) tag.hidden = false;
    }
  }

  /* ---------- Live GitHub Releases Lookup (silent fallback offline/rate-limited) ---------- */
  function safeHttpsUrl(raw) {
    try {
      const parsed = new URL(String(raw || ""));
      return parsed.protocol === "https:" ? parsed.href : null;
    } catch (_err) {
      return null;
    }
  }

  function formatBytes(bytes) {
    const n = Number(bytes);
    if (!Number.isFinite(n) || n <= 0) return "";
    const mb = n / (1024 * 1024);
    return mb >= 100 ? `${Math.round(mb)} MB` : `${mb.toFixed(1)} MB`;
  }

  function mountAssetChips(containerId, items) {
    const container = document.getElementById(containerId);
    if (!container || !items.length) return;
    container.textContent = "";
    for (const item of items) {
      const a = document.createElement("a");
      a.className = "asset-chip";
      a.href = item.url;
      a.rel = "noreferrer";
      a.textContent = item.size ? `${item.label} (${item.size})` : item.label;
      container.appendChild(a);
    }
    container.hidden = false;
  }

  async function hydrateLatestRelease() {
    if (typeof fetch !== "function") return;
    const wrap = document.getElementById("install-release-wrap");
    const tagEl = document.getElementById("install-release-tag");
    if (!wrap || !tagEl) return;

    const controller = typeof AbortController === "function" ? new AbortController() : null;
    const timer = controller ? window.setTimeout(() => controller.abort(), 4500) : 0;

    try {
      const response = await fetch("https://api.github.com/repos/MadManJohnSmith/Syncify/releases/latest", {
        headers: { Accept: "application/vnd.github+json" },
        signal: controller ? controller.signal : undefined
      });
      if (!response.ok) return;
      const data = await response.json();
      if (!data || typeof data.tag_name !== "string" || !data.tag_name.trim()) return;

      const releaseUrl = safeHttpsUrl(data.html_url) || "https://github.com/MadManJohnSmith/Syncify/releases/latest";
      tagEl.textContent = data.tag_name.trim();
      tagEl.href = releaseUrl;
      wrap.hidden = false;

      const assets = Array.isArray(data.assets) ? data.assets : [];
      const winItems = [];
      const linItems = [];

      for (const asset of assets) {
        const name = typeof asset.name === "string" ? asset.name : "";
        const url = safeHttpsUrl(asset.browser_download_url);
        if (!name || !url) continue;
        const lower = name.toLowerCase();
        const size = formatBytes(asset.size);
        if (lower.endsWith(".exe")) winItems.push({ label: ".exe", url, size });
        else if (lower.endsWith(".zip") && lower.includes("win")) winItems.push({ label: ".zip", url, size });
        else if (lower.endsWith(".appimage")) linItems.push({ label: ".AppImage", url, size });
        else if (lower.endsWith(".deb")) linItems.push({ label: ".deb", url, size });
        else if (lower.endsWith(".tar.gz") && lower.includes("linux")) linItems.push({ label: ".tar.gz", url, size });
      }

      if (winItems.length) {
        const winRow = document.querySelector('.install-row[data-os="windows"]');
        if (winRow) winRow.href = winItems[0].url;
        mountAssetChips("install-assets-windows", winItems);
      }
      if (linItems.length) {
        const linRow = document.querySelector('.install-row[data-os="linux"]');
        if (linRow) linRow.href = linItems[0].url;
        mountAssetChips("install-assets-linux", linItems);
      }

      /* Hero CTA: straight to the installer for the detected OS (.exe, .AppImage). */
      const cta = document.querySelector(".cta-row .btn-primary[data-i18n=\"heroCtaPrimary\"]");
      const preferred = detectedOS === "windows"
        ? winItems.find((i) => i.label === ".exe")
        : detectedOS === "linux"
          ? linItems.find((i) => i.label === ".AppImage")
          : null;
      if (cta && preferred) {
        cta.href = preferred.url;
        cta.rel = "noreferrer";
      }
    } catch (_err) {
      /* Offline, blocked, or rate-limited: fallback /releases/latest links stay intact. */
    } finally {
      if (timer) window.clearTimeout(timer);
    }
  }

  hydrateLatestRelease();
})();
