# Changelog

All notable changes to Syncify are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and
this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.6.7] - 2026-12-29

### Added
- Lyrics show who sings: the second singer goes on the other side and backing vocals on their own smaller line. LyricsPlus and the new Unison source bring them, and at the same sync level they are preferred. The `.lrc` file and the tag stay standard.
- Lyrics, Quality Report: "Clean saved lyrics" removes headers, credits and stray symbols from lyrics you already have, offline and after you confirm. Lyrics you edited or pinned are left alone.
- Settings, Downloads: "Find trimmed songs" lists songs whose start or end earlier versions may have cut off, and downloads them again if you confirm.
- Settings, Downloads: choose how animated and static covers live together. By default the animated one goes inside the audio file and the static one in the album folder; you can also embed both.
- Scrobbling to Last.fm and ListenBrainz.
- Pick the audio output device from the player and the status bar.
- Keyboard media keys and system media controls on Windows (not yet confirmed on a real desktop).
- Playlists can be cloned, merged, split, sorted, and exported to CSV, JSON and TXT.
- Migration templates can run on a schedule, adding only what is missing. Migrate also finds albums and artists on Tidal and Spotify.
- Search inside Settings, and grouped results for your own library in Search.
- Your review choices are saved on this device so suggestions can improve; Settings > Advanced deletes that history. Suggestions you almost always dismiss go to the end of the Quality list.
- Paste a Tidal mix link in Playlists > Import to import that mix as a playlist. Importing it again, or refreshing it, updates the same playlist.
- Censored words in new lyrics are filled in when another source has the same line uncensored. Nothing is guessed (#852).
- Instrumental breaks of 5 seconds or more show as a pause in word- and syllable-synced lyrics (#852).
- Karaoke versions use the original song's lyrics, synced only when the length matches. Instrumentals no longer search for lyrics (#852).
- Settings, Folder Structure: "Rejected downloads" shows how many files failed verification, how much space they take and where they are, with limits by age and size and a button to delete them all. Both limits are off by default, and nothing is deleted without confirming the figures first (#891, #675).
- Send a playlist to your Spotify, Qobuz or Tidal account from its page or its menu. A preview shows what will be added, what is already there and which tracks the service doesn't have, and nothing is written until you confirm it. New playlists are created private, and tracks are never removed from the service. Spotify accounts connected before this version must be reconnected once to grant the permission (#888).
- Imported playlists that the service could not deliver whole show "Incomplete (N of M)" (#888).
- Settings, Lyrics shows how many tracks the background lyrics search has left (#190, #191).
- Downloads tells you when downloaded files are gone from disk and lets you download them again, remove their records, or leave them. Nothing changes until you choose, and an unplugged drive never counts as missing (#674).
- Reviews, Downloads: a download that failed verification only because it is another edition of the same track (different ISRC or length, same artist, title and album, full length) or because its details need checking now waits there with Keep anyway or Reject, instead of being thrown away. Other candidates are still tried first. Keep anyway puts the file in its place and completes the download; Reject deletes it from Rejected downloads (#939).
- MP3 downloads now carry genre, label, MusicBrainz IDs and credits by role (composer, lyricist, producer, engineers, performers), like FLAC and M4A. Enrichment also fills the gaps in existing MP3 files (#777).
- Reviews, "Quality" tab: points at messy titles, junk lyrics and explicit lyrics that are not marked explicit. Nothing changes until you accept or dismiss each one (#527, #529, #532).
- Genres are grouped into a fixed set of families, stored next to the provider's genre, which is left as it was. No screen shows them yet (#528).
- Text searches no longer pick a karaoke, tribute, sped-up or clean copy you did not ask for (#526).
- Accounts warns when a Qobuz account's last three downloads were 30-second previews instead of full songs. The notice goes away with the next full download (#585).
- SoundCloud tracks can be downloaded directly: originals the uploader made downloadable (when lossless is requested) and unprotected streams (AAC 160 or MP3 128). Go+ previews and protected streams are skipped. Settings shows whether the connected account can download (#124).

### Changed
- Downloaded audio is kept exactly as the service delivers it. Trimming silence is now an option, off by default, and only removes digital silence.
- "Copies in your accounts" takes one line, with the details one click away.
- The animated/static switch of the full-screen player is only in the top bar.
- Large libraries: favorites, search, logs, imports and the download queue load and save in batches.
- Downloads are faster: Qobuz and Tidal fetch the cover and lyrics while the audio is arriving instead of after it (#43).
- Smart playlists are worked out again every time you open one and after each sync, instead of only when their rules are saved.
- Lyrics are chosen by sync quality and how well they match the track, then uncensored text, then your source order. Lyrics of another song are rejected (#852).
- Title, artist, and credit lines are removed from new synced lyrics too, not only from plain ones (#852).
- "Push to provider" on imported playlists is now "Copies in your accounts": it lists each copy and flags the ones missing your latest changes. The old switch queued changes that were never sent (#888).

### Fixed
- Most failed Qobuz downloads: a signed-out second account hid that the song was no longer available under its saved id. Syncify now looks it up again and then tries another service, if you allow it.
- Tidal songs that are "not ready for playback" no longer blame your account, and another service is tried.
- Correct downloads were rejected over a typographic apostrophe, an edition suffix, or trimmed silence. The other candidates are now tried before sending a song to Reviews, and a very different length is no longer accepted.
- Silence trimming cut the end or fade-out of many songs.
- "No animated cover" was remembered after any temporary error. Those covers are now retried and added later.
- Tidal downloads were missing label, barcode, track total and genre. FLAC files now also carry their audio checksum and seek table.
- Albums that only share a title, such as "Greatest Hits" by different artists, are no longer merged.
- Lyrics no longer start with "Title - Artist", show credits or symbols like `&apos;`, or carry times beyond the end of the song.
- Line-synced lyrics were shown smaller than word-synced ones in the full-screen player.
- The Added column of playlists was always empty. The date now comes from Spotify, Tidal, Deezer or Apple Music, and existing playlists fill in on their next sync.
- Looking up MusicBrainz no longer keeps the processor busy while the service asks to wait, and downloads get their MusicBrainz IDs once it answers again.
- The account's email address is no longer written to the log by Tidal downloads.
- Pausing, stopping or changing the volume while a song was loading could be ignored.
- A locked or unreachable system keyring no longer makes Syncify create a new encryption key over the old one. If saved accounts depend on it, Syncify now stops and asks you to unlock it. The key file is never overwritten or deleted while it could be the only copy.
- Session tokens are removed from logs and error messages by the name of the field, including ones that were missed before.
- A sign-in that doesn't say which user it is can no longer replace another account, and signing in again no longer erases a saved email or user id.
- Reauthenticate updates only the account you chose.
- Apple Music sign-in from the app could never finish.
- SoundCloud accounts connected from the app couldn't be read. Reconnect existing ones once.
- Cancel can no longer report success while the account is being saved.
- Metadata, "Fix Selected" and "Auto-Fix All Issues" on a selection never worked and still reported success. They now save what they find and show how many tracks failed and why.
- After cancelling a metadata enrichment job, every later one stopped at once until the app was restarted.
- The metadata weights in Settings now change the score shown in the library. With the default weights the scores stay the same (#886).
- Spotify counted every saved album twice, and one incomplete collection marked the others as partial (#889).
- When accounts could not be read, Accounts said "No services connected yet". It now shows the error, with Retry and copy (#894).
- A download whose file fails the delivery check (wrong length, ISRC or tags) now tries the next candidate, another edition or another connected service, before failing, up to three in all. If none is left, the row fails with the check's verdict instead of a missing source (#939).
- Text searches prefer the copy with the track's ISRC over one that only matches the album name or track position, so a compilation track no longer resolves to another recording (#939).
- Plain lyrics from LRCLIB, Musixmatch, and Tekstowo were saved as synced, with an invented time every 3 seconds. Fetch them again to correct saved ones (#852).
- Apple Music word-synced lyrics kept only their first line in part of the engine (#852).
- The lyrics sources dialog offers "Test" on Spotify and Musixmatch; the button could never appear (#188).
- Cancelled or interrupted Tidal downloads no longer leave a copy in the system's temporary folder. Tidal now downloads inside the library's `.staging` folder, which cleans itself, and leftovers of earlier versions are removed on startup (#891).
- An animated cover left behind by one Qobuz download was reused for the next album. Each download now keeps its covers, lyrics and booklet in its own temporary folder (#891).
- A Tidal download that fails while it is being copied to another drive no longer truncates the file that was already in the library, and large files are no longer loaded whole into memory (#891).
- Downloading a track again no longer costs you the file you already had: if the new one is rejected or fails halfway, the previous file, its lyrics, and its library entry are put back (#891).
- Long tracks and slow connections no longer fail on Tidal after three minutes; a download now stops only when the server sends nothing for 30 seconds (#891).
- Downloads that failed because the service sent an unreadable answer now say so instead of "Unexpected error" (#891).
- Rejected downloads no longer leave covers, lyrics or empty album folders behind when the audio itself was already gone or the folder is on another drive (#891, #675).
- Finishing a download no longer freezes the player or the interface on a slow disk: tagging, checking the file and writing the manifest now run in the background (#586).
- Downloads that arrive without their lyrics, cover, or booklet now say so: the notice and the download's details name each missing file and why it could not be saved (#660).
- Retrying failed downloads no longer queues the same track twice, and a track is never downloaded by two rows at once (#891).
- A finished download that could not be added to the library showed as complete and never appeared. It now fails with the reason and can be retried (#891).
- When Tidal delivers a track in another format, the file it replaces is removed instead of staying in the library as a leftover (#891).
- Long download queues no longer slow down as they grow: manifest.json is written for several downloads at once instead of after each one (#891).
- A sign-in that crashes no longer blocks every other sign-in until the app is restarted (#660).
- A cover whose download crashed can be requested again (#660).
- The notice about a manifest.json that could not be written sent you to the failed downloads, although the downloads had finished. It now opens Downloads.
- When Qobuz's file server refused a song, the app asked you to reconnect an account that was working and could mark it as signed out. It now asks for a new link, then tries your other Qobuz accounts, and retries later. You are only asked to reconnect when Qobuz rejects the session itself.
- Featured artists, credits, favorites and cached streams that could not be saved are now logged instead of lost without a trace (#660).
- A download that crashed, or whose result the database could not read or save, stayed "downloading" for up to an hour. It now fails right away with the cause and can be retried (#660).
- Tagging a FLAC now fails instead of delivering a file whose audio signature could not be restored (#660).
- Adding tracks to an existing Tidal playlist sends the version tag that Tidal requires, which Migrate left out (#888).
- Songs whose file is gone from disk no longer show as downloaded, or with the lost file's quality, in search, playlists, Favorites and the dashboard (#674).
- Renaming or deleting a playlist no longer leaves its old `.m3u8` file in the library's `Playlists` folder. A file written by an earlier version is only recognized if its tracks have not changed since (#888).
- The notification that closes a download job is in English, like the rest of the app (#451).

### Removed
- The legacy Python lyrics bridge and its `syncedlyrics` dependency. Nothing in the app used them (#188).

## [0.6.6] - 2026-12-21

The redesigned interface plus the fixes from the first desktop test of it. Brings migrations `0152`–`0153`.
Full release notes live in [`docs/historico/RELEASE_NOTES_v0.6.6.md`](docs/historico/RELEASE_NOTES_v0.6.6.md).

### Added
- The welcome wizard opens on a first launch with no accounts. It signs in through the same in-app login as Accounts and can be skipped.
- Animated covers for whatever is playing, downloaded or not, kept in the app cache (last 200 albums) and only when dynamic covers are on.
- The next track is prepared while the current one plays: audio, lyrics, and animated cover.
- Downloading a playlist writes `Playlists/<name>.m3u8` in the library (#874).
- Migrate transfers favorites, playlists, albums, and artists, with a dry run per source (#873).
- GNU General Public License v3.0 or later (`LICENSE`), `SECURITY.md`, `CHANGELOG.md`, GitHub issue/PR templates, and `docs/RELEASE_NOTES_v1.0.0_DRAFT.md`.
- Centralized Stitch design system tokens (`ui/src/styles/tokens.css`, `ui/src/design/system.ts`), shared UI primitives (`ui/src/components/ui/`), and ESLint `syncify/design-scale` enforcement across all views and components.
- Eleven runtime-switchable themes (five standard: `syncify`, `tinta`, `camaleon`, `consola`, `riso`; six service palettes) with dynamic cover-art accents adjusted for WCAG AA contrast.
- Encrypted DB credential wiring and syllable-first lyrics maximization (`syllable > word > line > plain`) across LyricsPlus V2, Kugou KRC, NetEase YRC, Spotify Color Lyrics, QQ Music, Musixmatch, LRCLIB, and Tekstowo.pl.

### Changed
- Every screen shares one skeleton (header, tabs, filters, content), so switching screens changes the content and not the frame. Cozy/Compact now resizes that frame and the track rows on every screen.
- Full-screen player, as in the Stitch design: on Track Metadata, Playback Queue, and Booklet the cover and track details glide to the bottom left, the controls move to the right, and the lyrics stay where they were. The bars, lyrics, and controls slide in on open; the service shows as its logo.
- Favorites and Playlists use the shared filter bar, and drop-down lists follow the theme instead of the desktop colors.
- Playback lyrics ask all enabled sources at once instead of one after another, and appear without waiting for the rest of the track details.
- Signing in to a service imports the whole account, playlists included, not only favorites.
- Aligned documentation (`README.md`, `README.es.md`, `docs/README.md`, `docs/README.en.md`, `docs/design-system.md`, `docs/features/lyrics.md`) with current architecture, warm-paper Riso palette, and `GPL-3.0-or-later` licensing.
- Refined the product site (`website/`) with a single unified Split Pulse + Axis Pivot intro transition, clean background (no blueprint grid), and responsive layouts for phone, tablet, and desktop.
- Migrated all views off obsolete legacy CSS aliases and removed `@custom-variant dark` from `ui/src/styles/main.css`.

### Fixed
- The queue skipped a track when the finished one was streaming and the next was still loading.
- Lyrics never appeared for tracks without saved lyrics: the player did not search for them and discarded the answer when asked to.
- A lyrics source that was offline or rate-limiting was set aside for a week for that track; now for ten minutes.
- Valid downloads were rejected with `duration out of tolerance` when the library had another provider's duration for the same recording (same ISRC).
- Animated covers failed or arrived late because FFmpeg read every variant of the video.
- Deezer, SoundCloud, and Apple Music sign-in windows froze in the AppImage, which was missing GStreamer plugins.
- Copy buttons could fail with `NotAllowedError`; they now have a fallback and report a failed copy.
- Qobuz resumes a cut download instead of starting over (#808).
- Downloads of a compilation track pick the artist's original release more reliably (#860, #871, #881).
- Favorite albums and artists are stored per account (#887).
- Preserved WCAG AA text contrast across Settings, Logs, Lyrics, Metadata, and Accounts surfaces and prevented unread toast loss on eviction.
- Restored track-detail drawer scrolling and kept virtual-row touch targets within row bounds in Library.
- Improved WebKitGTK accelerated-composition startup recovery handling on Linux.

## [0.6.5] - 2026-12-11

Major stabilization release on the way out of beta, bringing migrations `0135`–`0151`.
Full release notes live in [`docs/historico/RELEASE_NOTES_v0.6.5.md`](docs/historico/RELEASE_NOTES_v0.6.5.md).

### Highlights
- **Downloads**: provider priority respected before fallback, original artist release preference over compilations, fairer delivery verification gate, continuous concurrency slot replenishment, and redesigned Downloads queue.
- **Player**: sample-rate-accurate playback chaining (44.1 / 48 / 96 kHz), accurate mini-player state, "Play from here" skipping unplayable tracks, and redesigned full-screen lyrics with word/syllable fill.
- **Lyrics**: quality-first cascade (`syllable > word > line > plain`), restored LyricsPlus V2 endpoint, and `original` default language preference.
- **Library**: reversible duplicate merge preview across tracks, albums, and artists; uppercase ISRC normalization; safer empty-album handling; and preserved selection across notifications.
- **Appearance & Settings**: dynamic cover colors across all themes, card-based Services & Priorities settings, compact Accounts view, and system-browser Tidal sign-in.
- **Security**: closed findings from the 2026-12-08 audit.
