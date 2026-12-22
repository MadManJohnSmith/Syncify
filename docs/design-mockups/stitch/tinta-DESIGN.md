---
name: 'Syncify Default'
description: 'Unified Syncify desktop design system (Tinta): near-black monochrome surfaces, one slate-indigo accent, fluid type and spacing, aligned with the 00 · Master Skeleton and the Unified Iconography Manual.'
title: 'Syncify Default'
generated: false
colors:
  primary: '#9cb0cc'
  on-primary: '#111318'
  primary-container: '#24272d'
  on-primary-container: '#f2f2f5'
  secondary: '#b8b8c0'
  on-secondary: '#232328'
  secondary-container: '#26262b'
  on-secondary-container: '#e4e4e8'
  tertiary: '#9b9ba4'
  on-tertiary: '#111113'
  tertiary-container: '#303036'
  on-tertiary-container: '#e4e4e8'
  neutral: '#111113'
  accent: '#9cb0cc'
  on-accent: '#111318'
  background: '#111113'
  on-background: '#e4e4e8'
  surface: '#111113'
  surface-dim: '#111113'
  surface-container-lowest: '#0c0c0e'
  surface-container-low: '#17171a'
  surface-container: '#1d1d21'
  surface-container-high: '#26262b'
  surface-container-highest: '#303036'
  surface-bright: '#38383f'
  surface-variant: '#26262b'
  surface-tint: '#9cb0cc'
  on-surface: '#e4e4e8'
  on-surface-variant: '#9b9ba4'
  inverse-surface: '#e4e4e8'
  inverse-on-surface: '#1d1d21'
  inverse-primary: '#3f5a80'
  text-primary: '#f2f2f5'
  on-text-primary: '#141417'
  text-secondary: '#e4e4e8'
  text-muted: '#9b9ba4'
  border: '#2c2c33'
  outline-variant: '#2c2c33'
  outline: '#6e6e78'
  outline-strong: '#7d7d87'
  error: '#ffb4ab'
  on-error: '#111113'
  success: '#10b981'
  warning: '#f0c674'
  dark:
    background: '#111113'
    surface: '#111113'
    surface-container-lowest: '#0c0c0e'
    surface-container-low: '#17171a'
    surface-container: '#1d1d21'
    surface-container-high: '#26262b'
    surface-container-highest: '#303036'
    on-surface: '#e4e4e8'
    on-surface-variant: '#9b9ba4'
typography:
  display-lg:
    fontFamily: 'Inter'
    fontSize: 48px
    fontWeight: 700
    lineHeight: 1.2
  headline-md:
    fontFamily: 'Inter'
    fontSize: 24px
    fontWeight: 700
    lineHeight: 32px
    letterSpacing: '-0.015em'
  title-lg:
    fontFamily: 'Inter'
    fontSize: 18px
    fontWeight: 600
    lineHeight: 26px
  title-md:
    fontFamily: 'Inter'
    fontSize: 14px
    fontWeight: 600
    lineHeight: 20px
  body-md:
    fontFamily: 'Inter'
    fontSize: 14px
    fontWeight: 400
    lineHeight: 20px
  body-sm:
    fontFamily: 'Inter'
    fontSize: 12px
    fontWeight: 400
    lineHeight: 16px
  label-md:
    fontFamily: 'Inter'
    fontSize: 11px
    fontWeight: 500
    lineHeight: 16px
    letterSpacing: '0.04em'
  label-sm:
    fontFamily: 'Inter'
    fontSize: 10px
    fontWeight: 500
    lineHeight: 14px
    letterSpacing: '0.05em'
rounded:
  sm: 4px
  DEFAULT: 8px
  md: 8px
  lg: 12px
  xl: 12px
  full: 9999px
spacing:
  unit: 4px
  xs: 4px
  sm: 8px
  md: 16px
  lg: 24px
  xl: 32px
motion:
  press:
    duration: 80ms
    timingFunction: cubic-bezier(0.22, 1, 0.36, 1)
  fast:
    duration: 150ms
    timingFunction: cubic-bezier(0.22, 1, 0.36, 1)
  drawer:
    duration: 180ms
    timingFunction: cubic-bezier(0.22, 1, 0.36, 1)
  density:
    duration: 200ms
    timingFunction: cubic-bezier(0.22, 1, 0.36, 1)
  standard:
    duration: 220ms
    timingFunction: cubic-bezier(0.22, 1, 0.36, 1)
  stage:
    duration: 240ms
    timingFunction: cubic-bezier(0.22, 1, 0.36, 1)
  fade:
    duration: 300ms
    timingFunction: cubic-bezier(0.22, 1, 0.36, 1)
  panel:
    duration: 320ms
    timingFunction: cubic-bezier(0.22, 1, 0.36, 1)
  progress:
    duration: 500ms
    timingFunction: cubic-bezier(0.22, 1, 0.36, 1)
  accent:
    duration: 600ms
    timingFunction: ease
---

# Design System Specification

## Overview
Dark-first desktop architecture (with a light theme and service themes, see Themes) anchored by `00 · Master Skeleton` and the `Unified Iconography Manual`. All modules share identical surface elevations, fluid `clamp()` typography and spacing scales, semantic iconography, and unified interactive states.

**Applies to every screen.** Every screen generated or redesigned in this project uses `00 · Master Skeleton` as its shell, the tokens in this file and the `Unified Iconography Manual`, even when a prompt does not mention them. Only the page content changes between screens. Splash, Onboarding and the Fullscreen Player are the only screens that hide the shell chrome. Every screen also follows the Responsive Layout rules below, with no horizontal page scroll from 360px wide up.

**The skeleton decides the layout.** On distribution, `00 · Master Skeleton` wins over every other rule in this file and over whatever Stitch draws: layout and structure, where each region and control sits, the sizes of shell regions, spacing, paddings, gaps and row heights. Colors, typography, icons, radii and component styling follow the rules in this file.

## Colors
- **Color mode**: dark only. Every screen is drawn on the near-black Tinta surfaces; never a white or light background (Tinta Light is a separate theme in the app, see Themes).
- **Primary**: #9cb0cc, the slate-indigo accent (`surface-tint`, `--ink-accent`), with #111318 on it
- **Secondary**: #b8b8c0, a light neutral grey
- **Tertiary**: #9b9ba4, a muted neutral grey; no other hue
- **Neutral**: #111113, the near-black canvas
- **Text**: #f2f2f5 titles (`text-primary`), #e4e4e8 body, #9b9ba4 muted
- **Status**: success #10b981, warning #f0c674, error #ffb4ab

Tinta is monochromatic: near-black neutral surfaces in six elevation steps, light neutral text, and one slate-indigo accent. Primary buttons are filled with `primary`, the accent. There is no gold, blue or other hue beyond the accent, the service brand colors and the status colors.

### Color Palette
| Role | Token | Hex | Swatch | Luminance | Usage |
| :--- | :--- | :--- | :---: | :---: | :--- |
| Primary (Accent) | `colors.primary` | #9cb0cc | ■ | 0.42 | Primary button fill, active accent borders, focus rings, eyebrow labels, progress indicators |
| On-Primary | `colors.on-primary` | #111318 | ■ | 0.01 | Text and icons on an accent fill |
| Primary Container | `colors.primary-container` | #24272d | ■ | 0.02 | Selected and active fill (accent at 14% over the canvas) |
| On-Primary Container | `colors.on-primary-container` | #f2f2f5 | ■ | 0.89 | Text of the selected item |
| Secondary | `colors.secondary` | #b8b8c0 | ■ | 0.48 | Second chart category, secondary highlights |
| On-Secondary | `colors.on-secondary` | #232328 | ■ | 0.02 | Text on a `secondary` fill |
| Secondary Container | `colors.secondary-container` | #26262b | ■ | 0.02 | Neutral chips and secondary controls |
| Tertiary | `colors.tertiary` | #9b9ba4 | ■ | 0.33 | Muted neutral for tertiary accents; never a separate hue |
| Tertiary Container | `colors.tertiary-container` | #303036 | ■ | 0.03 | Skeletons, tooltips |
| Inverse Primary | `colors.inverse-primary` | #3f5a80 | ■ | 0.10 | The accent on a light surface (Tinta Light accent) |
| Neutral / Base Canvas | `colors.neutral` | #111113 | ■ | 0.01 | Top header bar (64px), main viewport background |
| Page Background | `colors.background` | #111113 | ■ | 0.01 | Main viewport canvas background |
| Surface | `colors.surface` | #111113 | ■ | 0.01 | Same as the base canvas; inner focus ring color |
| Elevation 0 (Lowest) | `colors.surface-container-lowest` | #0c0c0e | ■ | 0.00 | Fixed bottom status bar, recessed progress tracks, focus backdrop |
| Elevation 1 (Low) | `colors.surface-container-low` | #17171a | ■ | 0.01 | Collapsible left sidebar (256px / 72px), primary canvas and inspector panels |
| Elevation 2 (Base) | `colors.surface-container` | #1d1d21 | ■ | 0.01 | Standard cards, table rows, secondary buttons, metadata blocks |
| Elevation 3 (High) | `colors.surface-container-high` | #26262b | ■ | 0.02 | Search input, inputs and selects, density toggle, popovers |
| Elevation 4 (Highest) | `colors.surface-container-highest` | #303036 | ■ | 0.03 | Skeleton bars, tooltips, scrollbar thumbs |
| Surface Bright | `colors.surface-bright` | #38383f | ■ | 0.04 | Brightest surface step; never for graphics on panels (about 1.5:1) |
| Primary Text | `colors.text-primary` | #f2f2f5 | ■ | 0.89 | Headings, titles, the current item, brand tile fill |
| On-Primary Text | `colors.on-text-primary` | #141417 | ■ | 0.01 | Glyph on a `text-primary` fill (brand tile) |
| Body Text | `colors.text-secondary` | #e4e4e8 | ■ | 0.78 | Standard body copy and interactive labels (`on-surface`) |
| Muted Text | `colors.text-muted` | #9b9ba4 | ■ | 0.33 | Subtitles, metadata keys, placeholders, inactive navigation items, always at full opacity (`on-surface-variant`) |
| Border | `colors.border` | #2c2c33 | ■ | 0.03 | Hairline 1px dividers and borders of non-interactive containers (`outline-variant`) |
| Hover Border | `colors.outline` | #6e6e78 | ■ | 0.16 | Hover border state, chart third category |
| Control Border | `colors.outline-strong` | #7d7d87 | ■ | 0.21 | Borders of inputs, selects, checkboxes, radios and switches (3:1 or more on every surface) |
| Success | `colors.success` | #10b981 | ■ | 0.36 | Synced state only |
| Warning | `colors.warning` | #f0c674 | ■ | 0.60 | Needs attention: pending reviews, conflicts, issues that are not failures |
| Error | `colors.error` | #ffb4ab | ■ | 0.57 | Failed or offline states, destructive actions |
| On-Error | `colors.on-error` | #111113 | ■ | 0.01 | Text on a destructive (`error`) button, 11.1:1 |

### Color Rules
- `outline-variant` is only for dividers and borders of non-interactive containers; it is too faint (about 1.3:1) to mark a control.
- `success`, `warning` and `error` mean status only. Never use them for a data category or decoration. Green (`success`) is reserved for the synced state.
- Favorite / liked uses `text-primary` with the filled icon (`.icon-active`), not `error`.
- Streaming services (Spotify, Tidal, Qobuz, Deezer, Apple Music, SoundCloud) appear in their own brand colors, the colors of each service's logo, with `aria-label` and a tooltip naming the service. In Stitch mockups a service badge uses that service's accent from the Service themes table as its brand color; in the app it uses the service's official logo as is, never redrawn or recolored. A brand color is never a status: connection state is a separate status dot, and a "Connected" chip is neutral (`surface-container` fill, `outline-variant` border, `on-surface` text). A local library uses a neutral badge.
- Charts use at most three colored categories, in order `surface-tint`, `secondary`, `outline`, always with a text legend. A fourth and later category merge into "Other", or get a direct text label and a 45° hatch pattern in `outline` (`surface-bright` is only 1.5:1 on panels, too faint for graphics).
- Muted text and placeholders use `on-surface-variant` at full opacity, never faded with opacity.
- Opacity is used only for: disabled (0.4), the paused progress fill (0.45), the sidebar dividers (50%), focus mode's idle controls (25%), accent alpha fills and fade transitions. Focus mode's dimmed controls return to full opacity the moment one gets keyboard focus, and screen readers are unaffected.
- Status colors fill only destructive buttons (see Shared Components); everywhere else they color only text, icons and dots on neutral surfaces.
- Provider status dots: synced `success`; syncing accent; connected and idle `outline`; needs attention (expired sign-in, rate limit, conflicts) `warning`; offline or failed `error`. A dot is never the only sign: each state also has its icon or word.

### Accent Family
- `--ink-accent` is `surface-tint`; `--ink-accent-rgb` is `156, 176, 204`; `--ink-accent-on` is #111318, the text and icon color on an accent fill.
- `ink-accent-soft`: accent at 12% as a fill. `ink-accent-border`: accent at 34% as a border. Both are only for accent badges and chips that are not a selection; selection uses the Active / Selected values.
- Selected state glow: `0 0 0 1px` accent at 14% plus `0 0 12px` accent at 12%.
- Every element that uses the accent animates color changes over 600ms ease.
- Shadow tokens: `shadow-elev-1` 0 1px 2px rgba(0,0,0,0.28); `shadow-elev-2` 0 8px 20px rgba(0,0,0,0.36); `shadow-elev-3` 0 12px 28px rgba(0,0,0,0.48). Tooltips use 0 10px 24px rgba(0,0,0,0.45).

### Themes
**Syncify** (dark, `data-theme="syncify"`) is the default theme in the app, from the final Stitch screens (project "Syncify"): a violet accent on slate. Tinta stays as a selectable theme beside Chameleon, Console, Riso and the service themes, and the Tinta tables in this file remain its reference. Every theme changes only color tokens; type, spacing, radius, icons, layout and states stay the same. Themes are set on the root with `data-theme` and chosen in Settings › Appearance.

**Syncify** (`data-theme="syncify"`, default), same roles as the Tinta table. Stitch drew it with primary #8069bf, secondary #cdc0e8, accent #371e72 and slate surfaces; two values move so every pair passes the contrast gate:
| Role | Code token | Hex | Note |
| :--- | :--- | :--- | :--- |
| Base canvas | `--bg-base` | #0f172a | Stitch `background` |
| Shell / lowest | `--bg-shell`, `--surface-lowest` | #141318 | Stitch `neutral`: header, sidebar, status bar, sunken fields |
| Surface 1 | `--surface-1` | #1e293b | Stitch `surface`: cards, rows |
| Surface 2 | `--surface-2` | #2a3649 | Stitch drew #334155; darkened so muted text #94a3b8 reaches 4.76:1 |
| Highest / border | `--surface-highest`, `--border` | #334155 | Stitch `surface-container` / `border` |
| Hover / strong border | `--border-hover`, `--border-strong` | #64748b / #7d8ba1 | Control borders 3:1 or more |
| Text | `--text-1`, `--text-2`, `--text-3` | #f8fafc / #94a3b8 / #7d8ba1 | Muted text 4.5:1 or more on canvas, surface 1 and surface 2 |
| Accent | `--accent`, `--accent-hover` | #8b74cf / #9a83e0 | Stitch #8069bf was 2.3:1 on #334155; lifted to 3:1 or more on every surface |
| On accent | `--on-accent` | #000000 | 4.5:1 or more on the accent |
| Accent ink / tint | `--accent-ink`, `--accent-tint` | #cdc0e8 / #371e72 at 60% | Stitch `secondary` (eyebrows, icon tints, favorite) and `accent` (icon tiles, selected rows) |
| Status | `--ok`, `--warn`, `--error`, `--info` | #10b981 / #fbbf24 / #f87171 / #38bdf8 | Text-safe on every surface |
| Progress | `--aura` | #8069bf → #cdc0e8 | Global progress bar gradient |
- The shell keeps the Master Skeleton geometry (64px header, 256/72px sidebar, 48px status bar), not the 48/208/44px that the Stitch screens drew.
- Syncify is the one dark theme where the accent family has a second ink (`accent-ink`); themes without one fall back to the accent and its soft wash.

**Tinta Light** (`data-theme="tinta-light"`), same roles as the dark table:
| Role | Token | Hex | Contrast note |
| :--- | :--- | :--- | :--- |
| Elevation 0 | `surface-container-lowest` | #e6e6eb | Status bar, progress tracks |
| Base canvas | `background` / `surface` | #f3f3f5 | Header, viewport |
| Elevation 1 | `surface-container-low` | #fafafb | Sidebar, panels |
| Elevation 2 | `surface-container` | #ffffff | Cards, rows |
| Elevation 3 | `surface-container-high` | #ececf0 | Inputs, popovers |
| Elevation 4 | `surface-container-highest` | #dedee4 | Skeletons, scrollbar thumbs |
| Primary foreground | `text-primary` | #141417 | 13.7:1 or more on every surface |
| Body text | `on-surface` | #2a2a30 | 10.6:1 or more |
| Muted text | `on-surface-variant` | #5c5c66 | 4.9:1 or more |
| Accent | `surface-tint` | #3f5a80 | 5.2:1 or more; primary buttons use it as fill with #ffffff text |
| Hairlines | `outline-variant` | #d9d9df | Dividers only |
| Control borders | `outline-strong` | #7a7a85 | 3.1:1 or more |
| Hover borders | `outline` | #9a9aa4 | Hover only |
| Status | `success` / `warning` / `error` | #046c4e / #8a5a00 / #b3261e | Text-safe on every surface |
- Selected and active fills use the accent at 14% with an 85% accent border, as in dark.
- Tooltips stay dark (#26262b with #f2f2f5 text) in both themes.
- Popovers and modals add a soft shadow (0 8px 24px rgba(20,20,23,0.12)) because light surfaces separate less.

**Service themes** (dark, from the app): each tints the surfaces toward the service color and swaps the accent. All other rules hold, and they keep Tinta's status colors (4.7:1 or more on every service surface). In the Spotify theme the accent (#1ed760) sits close to `success`, so the synced state there always shows its `check_circle` icon or the word "Synced"; the two greens are never the only difference.
| Theme | Canvas / shell | Surface 1 / 2 | Border / strong | Accent / on-accent |
| :--- | :--- | :--- | :--- | :--- |
| Spotify | #101713 / #0b110e | #19241c / #263b2b | #395440 / #598466 | #1ed760 / #06120a |
| Apple Music | #171014 / #110d11 | #261a22 / #382632 | #593b4c / #80546d | #ff5574 / #23070d |
| Tidal | #071619 / #061012 | #10272b / #1a3b40 | #30575e / #457b83 | #4bdbe6 / #042124 |
| Qobuz | #0c1427 / #090f20 | #172542 / #22365d | #3c5582 / #5774a9 | #79a7ff / #081736 |
| Deezer | #181022 / #120c1b | #271a38 / #392650 | #59406f / #80609a | #c488f7 / #220d32 |
| SoundCloud | #20140e / #180f0b | #302017 / #493022 | #694832 / #936447 | #ff8a3d / #2c1105 |

**App themes** (from the app, kept beside the service themes):
- **Chameleon** (dark): surfaces, borders, text and accent take several hues from the playing album's cover; same lightness steps as Tinta, with the cover hues at low chroma on surfaces and full chroma on the accent. Tinta itself is fully monochromatic.
- **Console** (dark): canvas #0c0c0f, surfaces white at 4.5% and 9%, borders white at 9% and 16%, text #f2f2f4 / #9c9ca7, accent amber #ffb224 with #221503 on it.
- **Riso** (light): paper canvas #f1f2f0, surfaces #ffffff / #e7e9e5, border #d5d8d3, text #14161a / #5c625e, blue ink accent #2b3ff2 with #ffffff on it, plus a pink second ink. Riso uses Tinta Light's status colors (#046c4e, #8a5a00, #b3261e, 4.8:1 or more on its surfaces); Console and Chameleon keep Tinta's.

**Dynamic color** (accent from the album art): a switch, "Dynamic color", in Settings › Appearance that turns on or off in every theme, service themes included. When it is on, the accent family (`--ink-accent`, its RGB and on-accent color) follows the playing track's cover, as built in `00 · Master Skeleton`, and changes over 600ms ease. Samples: Slate Indigo #9cb0cc on #111318, Seafoam Mist #7ec4b6 on #0f1716, Warm Terracotta #d8a48f on #1a1210.
- **Tinta and Tinta Light**: off by default, so Tinta stays monochromatic with its own accent. When on, the cover color replaces the accent everywhere the accent is used.
- **Service themes, Console and Riso**: keep their main identity. Their own accent and tinted surfaces stay on primary buttons, the current nav item, selected states and service badges; the cover color only tints secondary accents: eyebrows, the ambient glow, the playback ring and progress fills.
- **Chameleon**: when on, takes several hues from the cover as described above; when off, it uses Tinta's monochromatic tokens.
- The on-accent color always keeps 4.5:1 or more on the accent; when a cover color can't reach it, the theme's own accent is used for that track.
- Accent as small text: when the cover accent falls under 4.5:1 as text on `surface-container-low`, eyebrows and other accent text use `text-primary` for that track, while fills, rings and glows still follow the cover (they need 3:1).

## Typography
- **Display Font**: Inter
- **Body Font**: Inter, with `tabular-nums` for metrics, timestamps, durations and grid specs
- **Base Size**: 14px (`body-md` at 1440px)
- **Scale**: fluid `clamp()` roles, calibrated so a 1440px window shows exactly the front matter sizes

### Typography Scale
| Level | Font Family | Size | Weight | Line Height | Tailwind Class | Usage |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Display | Inter | 48px | 700 (Bold) | 1.2 | `text-5xl font-bold` | Hero moments only (Fullscreen Player, Onboarding), never a page title |
| Headline | Inter | clamp(22px, 1.667vw, 28px); 24px at 1440px | 700 (Bold) | 32px, letter-spacing -0.015em | `text-headline` | The one `h1` per screen |
| Title Large | Inter | clamp(16px, 1.25vw, 19px); 18px at 1440px | 600 (Semibold) | 26px | `text-title-lg` | Panel titles |
| Title Medium | Inter | clamp(13px, 0.972vw, 15px); 14px at 1440px | 600 (Semibold) | 20px | `text-title-md` | Card and row titles |
| Body | Inter | clamp(13px, 0.972vw, 14px) | 400 (Regular) | 20px | `text-body-md` | Main body text, list items |
| Body Small | Inter | 12px (fixed in both densities) | 400 (Regular) | 16px | `text-body-sm` | Names, tabs, buttons and every clickable label; page subtitles |
| Label Medium | Inter | 11px | 500 (Medium) | 16px, letter-spacing 0.04em | `text-label-md` | Metadata only: badges, kbd hints, timestamps |
| Label Small | Inter | clamp(10px, 0.65vw, 11px) | 500 (Medium) | 14px, letter-spacing 0.05em | `text-label-sm` | Metadata only: eyebrows, group headings |

### Fluid Type
- **Fluid Typography (`clamp`)**:
  - One token name per role: `headline` is the front matter's `headline-md`. Preferred values are calibrated so a 1440px window shows exactly the front matter sizes (24, 18, 14 and 14px).
  - `headline`: `clamp(22px, 1.667vw, 28px)` (compact: `clamp(19px, 1.3vw, 21px)`)
  - `title-lg`: `clamp(16px, 1.25vw, 19px)` (compact: `clamp(14px, 0.95vw, 15px)`)
  - `title-md`: `clamp(13px, 0.972vw, 15px)` (compact: `clamp(12px, 0.8vw, 13px)`)
  - `body-md`: `clamp(13px, 0.972vw, 14px)`
  - `body-sm`: fixed 12px / 16px in both densities, because it carries clickable labels
  - `label-md`: 11px / 16px, weight 500, letter-spacing 0.04em
  - `label-sm`: `clamp(10px, 0.65vw, 11px)`

### Typography Usage
- One `h1` per screen, in `headline`. `display-lg` is for hero moments only (Fullscreen Player, Onboarding), never for a page title.
- Panel titles use `title-lg`; card and row titles use `title-md`.
- Names of tracks, albums, artists and accounts, tabs, buttons and every clickable label use at least `body-sm`. `label-md` (11px) and `label-sm` (10px) are for metadata only: eyebrows, group headings, badges, kbd hints and timestamps. Nothing clickable ever uses those two.

## Layout & Spacing
- **Base Grid**: 4px, plus the skeleton's 10px and 14px; steps 4, 8, 10, 12, 14, 16, 20, 24 and 32px only
- **Columns**: 12 on desktop, 8 on tablet, 4 on phone
- **Content Container**: `max-width: 1440px`, centered, padded by `margin`
- **Shell**: 64px header, 4px global progress bar, 256px / 72px sidebar, 48px status bar

### Spacing & Geometry
- **Fluid Spacing (`clamp`)**:
  - `margin`: `clamp(16px, 1.8vw, 32px)` (compact: `clamp(12px, 1vw, 16px)`)
  - `gutter`: `clamp(16px, 1.35vw, 24px)` (compact: `clamp(8px, 0.8vw, 12px)`)
  - `panel-pad`: `clamp(16px, 1.35vw, 24px)` (compact: `clamp(12px, 0.9vw, 16px)`)
  - `card-pad`: `clamp(12px, 1vw, 16px)` (compact: `clamp(8px, 0.75vw, 12px)`)
  - `row-height` (tables and lists): `clamp(44px, 3vw, 52px)` (compact: `38px`)
- **Grid**: spacing steps are 4, 8, 10, 12, 14, 16, 20, 24 and 32px (Tailwind `2.5` and `3.5` are allowed), as in `00 · Master Skeleton`: sidebar side padding 14px, button side padding 14px, card gaps 10 to 14px, and compact paddings of 10px and 5px where the skeleton uses them. 2px only inside micro controls.
- **One source of tokens**: every screen uses these values through the classes and variables of `00 · Master Skeleton` (`.fluid-panel-pad`, `.fluid-card-pad`, `.fluid-gap`, `--density-*`). A screen never redefines them with its own `clamp()` values, and panels never use fixed padding, so the Comfortable / Compact toggle changes every screen the same way.
- **Density**: the toggle sets `density-compact` on the body, which swaps the `--density-*` and compact type values above; every layout change animates over 200ms. Both modes use only the spacing steps above; every `clamp()` starts and ends on a step. See Density Modes.
- **Content container**: `max-width: 1440px`, centered in the main workspace, padded by `margin`.

### Density Modes
The app has two densities, chosen in the header's density control (in Settings on phone). Comfortable is the default; Compact fits more rows on screen. The choice applies to every screen at once and never changes colors, radii, icon sizes or the shell's fixed heights (header 64px, progress bar 4px, status bar 48px).
- **Comfortable**: `margin` 16 to 32px, `gutter` 16 to 24px, `panel-pad` 16 to 24px, `card-pad` 12 to 16px, `row-height` 44 to 52px; sidebar nav items 8px × 12px.
- **Compact**: `margin` 12 to 16px, `gutter` 8 to 12px, `panel-pad` 12 to 16px, `card-pad` 8 to 12px, `row-height` 38px; sidebar nav items 4px × 12px; page header padding 12px × 16px; KPI cards 12px padding with 8px inner gap; gaps between list rows and between secondary modules 8px; inspector cards 12px padding. On touch input (`pointer: coarse`), Compact shrinks paddings only; rows and targets stay at 44px.
- **Compact type**: `headline`, `title-lg` and `title-md` take their compact values above; the page subtitle sits at 12px; `body-sm` stays at 12px; `label-sm` holds at 10px for metadata only; anything clickable stays at 12px or more in both modes.
- **Control**: a segmented pair, "Comfortable" (`density_medium`) and "Compact" (`density_small`), each with `aria-pressed`; the global progress bar ignores density.

### Responsive Layout
Breakpoints: phone `< 768px`, tablet `768px – 1023px`, desktop `>= 1024px` (wide `>= 1440px`).
- **Header**: desktop as in the Master Skeleton; tablet keeps the last two breadcrumb levels and turns search into an icon that opens a search sheet; phone uses a 56px header with brand mark, page title, search icon and notifications, and moves the density toggle to Settings.
- **Sidebar**: desktop 256px, collapsible to the 72px rail; tablet starts as the 72px rail and expands as an overlay drawer; phone hides it and uses a 64px bottom navigation (Dashboard, Library, Playlists, Downloads, More).
- **Now playing**: dock in the sidebar on desktop, artwork-only in the rail on tablet, a 56px mini-player above the bottom navigation on phone.
- **Status bar**: full on desktop; tablet hides the playback quality chip; phone hides the bar and moves its items to the progress popover and More.
- **Grid**: 12 columns on desktop, 8 on tablet, 4 on phone. KPI strips go 6 or 3 across on desktop, 3 on tablet, 2 on phone. Canvas and inspector panels stack on tablet and phone.
- **Tables**: all columns on desktop; tablet moves low-priority columns into the row menu; phone turns rows into list items (artwork, title, artist, one status badge, menu), with checkboxes only in selection mode.
- **Modals**: centered on desktop and tablet; full-screen sheets with sticky actions on phone.

## Elevation & Depth
Depth comes from tonal surface steps, not from shadows: each level up is one step lighter (see the Color Palette, Elevation 0 to 4), with 1px `border` hairlines between regions.
- **Flat (no shadow)**: page canvas, sidebar, panels, cards and rows.
- **Raised (`shadow-elev-1`, 0 1px 2px rgba(0,0,0,0.28))**: small floating controls.
- **Floating (`shadow-elev-2`, 0 8px 20px rgba(0,0,0,0.36))**: search results, menus.
- **Overlay (`shadow-elev-3`, 0 12px 28px rgba(0,0,0,0.48))**: status bar popovers, modals, sheets.
- **Tooltips**: 0 10px 24px rgba(0,0,0,0.45).
- **Layering**: header, status bar and progress bar at z-40; sidebar at z-30; popovers, search results and the focus stage at z-50; sidebar tooltips at z-60.

## Shapes
- `sm` 4px: badges, kbd, checkboxes, small tags.
- `DEFAULT` / `md` 8px: buttons, inputs, selects, tabs, segmented controls, nav items, thumbnails up to 48px.
- `lg` / `xl` 12px: panels, cards, page header icon tile, popovers, modals, media tiles and artwork over 48px.
- `full`: chips, filter pills, status bar buttons, avatars, status dots, progress fills.
- No other radius (no 6px, no 16px). The Tailwind config of every screen maps the utilities to these tokens so `rounded-md` never falls back to 6px:
  `borderRadius: { sm: '4px', DEFAULT: '8px', md: '8px', lg: '12px', xl: '12px', '2xl': '12px', full: '9999px' }`

## Motion & Micro-interaction
- **Motion tokens**: every transition uses one of these, all with the standard easing `cubic-bezier(0.22, 1, 0.36, 1)` except accent shifts (`ease`): `motion-press` 80ms (tactile press), `motion-fast` 150ms (hover, view veil, tooltips, image fade-in), `motion-drawer` 180ms (lyrics drawer), `motion-density` 200ms (density change), `motion-standard` 220ms (sidebar, popovers, chrome fade), `motion-stage` 240ms (focus stage), `motion-fade` 300ms (progress bar opacity), `motion-panel` 320ms (focus lyrics panel), `motion-progress` 500ms (progress widths), `motion-accent` 600ms (accent color shifts).
- **Reduce motion**: see Edge-Case Rules, part B.

## Voice & Content Strategy
- **Language**: every label, title, button, message and sample text is in English; layouts are ready for longer languages and right-to-left (see Edge-Case Rules, part J).
- **Same words everywhere**: a screen's `h1` is the same word as its sidebar or status bar label, and its breadcrumb uses the sidebar group (see Shell Details › Header).
- **Plain words**: error messages say what happened and what to do next; codes and technical detail sit behind "Details" and also go to Logs (see part L). The full message, details included, can always be selected and copied.
- **Destructive actions**: the confirmation names the item, the count and the result, and the button names the act ("Delete 12 files").
- **Numbers**: exact counts with grouping in headers ("30,084"), "999+" in badges and tabs, "—" for unknown values, plural forms instead of "track(s)" (see parts D and J).
- **User content**: titles and names are never changed to uppercase; uppercase is only for the app's own eyebrows and group headings.

## Do's and Don'ts
- **Do**: use the tokens in this file through the `00 · Master Skeleton` classes and variables, on every screen, even when a prompt does not mention them.
- **Do**: keep status colors for status only, and green only for the synced state.
- **Do**: show each service in its own brand color, with its name in the tooltip and accessible name.
- **Do**: give every screen its loading, empty, no results and error states.
- **Don't**: use radii other than 4, 8, 12 and full, or spacing steps other than 4, 8, 10, 12, 14, 16, 20, 24 and 32px.
- **Don't**: fade muted text with opacity, or use 10 to 11px text for anything clickable.
- **Don't**: use slate or blue-tinted surfaces; Tinta's surfaces are neutral near-black (#0c0c0e to #303036).
- **Don't**: introduce hardcoded hex values or off-grid spacing when a token exists.

## Component Guidelines
- **Buttons**: one recipe in `styles/buttons.css` (`btn` plus `btn--primary`, `btn--secondary`, `btn--danger`, `btn--danger-solid`, `btn--ghost`; `btn--compact` for 32px, `btn--icon` for a 32px square). Default 40px tall, 16px sides, radius 8px, 12px semibold, icon `icon-sm` before the label. Primary with accent fill and `on-accent` text, one per region; secondary on `surface-2` with a 1px border; destructive as an error tint, and solid red with white text only inside a destructive confirmation. Header and toolbar buttons are compact. An icon-only button has an `aria-label` and a tooltip.
- **Inputs & selects**: `surface-container-high`, `outline-strong` border, accent border and focus ring on focus.
- **Tables**: sortable headers show `icon-xs` arrows and `aria-sort`; rows use `row-height`; large collections paginate or virtualize with a visible count; checking any row shows a sticky selection bar with the count, bulk actions and clear.
- **Provider rows**: an unconnected provider shows a real Connect button.

### Page Header (every screen)
Every screen opens with the header card of `06 · Downloads`, rendered by `PageHeader`; no screen keeps a header of its own:
- **Card**: `surface-1`, 1px border, radius 12px, at least 84px tall, 14px × 20px padding; wraps on narrow widths.
- **Lead**: a 40px icon tile (accent tint, accent border at 40%, filled icon `icon-lg`), then the eyebrow, the title with its badges, and one line of description.
- **Eyebrow**: the sidebar group the screen lives in (Collection, Sync & Transfer, Enrichment, Library for its sub-views); Logs uses System and Settings uses Workspace. 10px, semibold, uppercase, accent text.
- **Title**: the sidebar label, 20px bold, the page's only `h1`; content titles below it (a playlist's name, a track in an inspector) are `h2`.
- **Badges** (`AppBadge`): fully rounded, 11px semibold, tabular figures; tones neutral, accent, ok, warn, error and info; `live` adds a pulsing dot that stays still under reduced motion. The accent badge carries the screen's total ("30,084 tracks", "46 playlists").
- **Actions**: on the right, compact buttons from the buttons recipe; the screen's main action is the one primary. Screen-wide tools that used to be bare icons in a toolbar (Quality Report, Analyze Quality, Animated Covers, Export, Clear logs) move here with a label.
- **Sub-views**: Library's Tracks, Albums, Artists and Duplicates, and the Favorites tabs, sit in the header's actions as `view-tabs` (in `styles/filters.css`): a 4px-padded `surface-2` band, 32px tabs; the current one is `surface-1` with an accent border at 40% and a 6px accent dot.
- **Where it is used**: Downloads, Library (all four sub-views), Playlists, Favorites, Reviews, Accounts, Migrate, Metadata, Lyrics, Logs and Settings.

### Filters (app-wide standard)
The filter card of `06 · Downloads` is the one filter style in the app. Every view with filters uses it, never its own pills or search box. In code the recipe lives once in `styles/filters.css` (`filter-card`, `filter-tray`, `filter-pill`, `filter-chip`, `filter-field`, `filter-search`); `FilterBar` renders it, and toolbars with extra controls (Library) use the same classes:
- **Card**: `surface-1` fill, 1px `border`, radius 12px, 8px × 12px padding, items spaced 8px, wrapping on narrow widths; pills on the left, the filter field and selects on the right.
- **Pill tray**: a fully rounded group on `surface-lowest` with a 1px border and 4px inner padding. One choice: a tablist, moved with ← and →. Several at once (Library quick filters): toggle pills with `aria-pressed`.
- **Pill**: fully rounded, 32px tall, 4px × 14px, 12px bold, icon `icon-xs` before the label, count inside the label ("All Queue (30,016)", en-US grouping). Selected: accent fill and border, `on-accent` text, filled icon, `shadow-elev-1`. Not selected: transparent, 1px border, muted text; hover brings full text and an accent border at 40%.
- **Filter field**: 32px tall, radius 8px, `surface-lowest`, `filter_list` icon at the left, a clear button once there is text; 192px wide by default, wider only when the placeholder needs it.
- **Selects**: same 32px field style, beside the filter field.
- **Chips** (for example "Hide history", or Library's status counters "Downloaded 14"): the unselected pill style at 600 weight; a toggle chip turns on like a pill. Counters are tabular figures.
- **Where it is used**: Downloads, Library (tracks, albums, artists), Playlists (All, Local, Smart, Imported), Favorites (services), Logs (levels with counts, module and date range), Lyrics, Metadata.
- Stitch drew 11px text and 28px controls; the app uses 12px and 32px for the minimum target and clickable-text rules.

### Shared States and Overlays (one component each)
- **Empty** (`EmptyState`): icon tile 44px, 13px title, one 12px sentence, up to two actions; `kind="filtered"` uses `filter_list_off` and offers to clear the filters, `kind="empty"` offers to create or connect.
- **Error** (`ErrorMessage`): error tile, selectable title and message, raw detail behind "Show details", "Copy full message" (title, message and detail together), optional Retry; `block` for a whole view, `card` inside a page, `inline` in forms and modals.
- **Loading** (`SkeletonRows`): rows at the density row height, cover grid or avatars, pulsing `surface-2`, still under reduced motion, with a screen-reader label ("Loading system logs…").
- **Modal** (`BaseModal`): 420 / 520 / 640px, 896px for side-by-side reviews; radius 12px, 16px padding, title 14px semibold with a 12px subtitle, close button 32px; focus trapped and returned to the opener; Esc and the backdrop close it unless it is destructive or holds unsaved work.
- **Confirmation** (`ConfirmDialog`): 420px, a 36px tile (accent, warning or error), 12px message, optional "Don't ask again", Cancel and the action; a destructive one uses a solid red button (#dc2626, white text) and can't be closed from the backdrop.
- **Toasts**: flat `surface-1` cards with a 1px border tinted by type, 360px wide, bottom-right above the status bar, at most three on screen (the rest stay in the notification history). Success 3s, info 4s, warning 5s; errors stay until closed. Text is selectable; text longer than three lines starts clamped with "Show details"; errors add "Copy full message". Hover or keyboard focus pauses the timer, and a click on the body never closes a toast.
- **Layers**: popovers 40, modals 60, toasts 100 (above modals, so an error raised inside a modal is read), the confirm queue 300.

### Component States
- **Focus (`:focus-visible`)**: Dual-ring `0 0 0 2px var(--surface), 0 0 0 4px rgba(var(--ink-accent-rgb), 0.72)`: the inner ring is the `surface` of the theme in use (#111113 in Tinta), so it never shows as a black ring on light or tinted canvases; the outer ring is the accent at 72% (4.6:1 or more in Tinta, 3.4:1 or more in Tinta Light). Inputs, selects and textareas also switch their border to the accent on focus.
- **Hover (`:hover`)**: the element moves one elevation step up from its resting level and shows the `outline` border, over `motion-fast`. Elements already on `surface-container-highest` (tooltips, skeletons) have no hover.
- **Active / Selected (`.active-accent-border`)**, in every theme: `rgba(var(--ink-accent-rgb), 0.14)` fill, `1px solid rgba(var(--ink-accent-rgb), 0.85)` border, and subtle accent glow; tactile press `scale(0.98)` over `80ms`.
- **Disabled (`:disabled`, `[aria-disabled="true"]`)**: `opacity: 0.4`, `cursor: not-allowed`, `pointer-events: none`, `grayscale(0.2)`.
- **Loading**: skeleton blocks in `surface-container-highest` with the same shape as the content.
- **Empty**: centered in its container, `icon-xl` muted icon, `title-md` title, one `body-sm` sentence and one action.
- **No results** (after search or filters): same as Empty, with a "Clear filters" action.
- **Error**: `error` icon, short message and a Retry action; an offline provider shows an `error` status dot and "Reconnect".
- **Copyable errors**: every error message (toast, notification, inline error, dialog, Logs row, provider or push error) shows its full text as selectable text and has a "Copy full message" action (content_copy icon and label) that copies the whole message with its details and code. A message that is cut has a "Show details" disclosure that expands it in place. Error toasts stay until closed (no auto-dismiss) and pause on hover or focus; the copy confirms with "Copied" for 2 seconds.
- Every screen shows or specifies its loading, empty and error states.
- **Targets & labels**: interactive targets at least 32px (44px on touch), including header icon buttons, status bar pills, popover close buttons and mini-player controls; clickable text at least 12px; icon-only buttons have `aria-label` and a tooltip; toggles and filter pills use `aria-pressed`; buttons that open popovers use `aria-controls` and `aria-expanded`.
- **Tooltips**: appear 500ms after the pointer rests, at once on keyboard focus, and at once when the pointer moves to a neighbour while one is already open; they hide on pointer leave, blur or Esc.
- **Modals**: one at a time. A confirmation opened from inside a modal sits on top of it with the modal behind its backdrop; there are never more than two levels, and closing the confirmation returns to the modal.

### Iconography
- **Library**: `Material Symbols Outlined`
- **5-Step Size Scale**: `icon-xs` (14px), `icon-sm` (16px), `icon-md` (18px), `icon-lg` (20px), `icon-xl` (28px).
- **Optical & State Rules**: Default `FILL 0, wght 300`; Active/Selected `.icon-active` `FILL 1, wght 400`.
- **Semantic Color Roles**: `text-primary`, `text-on-surface-variant`, `ink-accent-text`, `text-success`, `text-error`.
- **Where each size goes**: `icon-xs` breadcrumbs, density toggle, chip and kbd glyphs, sort arrows, micro close; `icon-sm` icons inside buttons, toolbar and table row actions, filter toggles, in-panel search, KPI cards; `icon-md` sidebar navigation, header search, back / forward, brand mark; `icon-lg` page header tile, notifications, alerts, mini-player transport (skip and play); `icon-xl` Focus Stage transport, empty-state icon.
- **Fill**: `.icon-active` only for a real on-state (current nav item, selected view, playing, favorited, pressed toggle). Decorative and page-header icons stay outlined.
- **Status color**: `text-warning` joins `text-success` and `text-error`, for status only.
- **Core shell inventory**: `dashboard`, `library_music`, `queue_music`, `favorite`, `rate_review`, `download`, `swap_horiz`, `manage_accounts`, `sell`, `lyrics`, `terminal`, `settings`, `notifications`, `sync`.
- **Shell icons**: brand `graphic_eq`; back / forward `chevron_left` / `chevron_right`; workspace `workspaces`; breadcrumb `home` and `chevron_right` separators; density `density_medium` / `density_small`; search `search`; clear and close `close`; sidebar collapse `left_panel_close`; lyrics tab `lyrics` with `expand_less`; transport `skip_previous`, `play_arrow` / `pause`, `skip_next`; exit focus `close_fullscreen`.
- **Icon box**: every icon renders in a 1em square box, `line-height: 1`, vertically centered, antialiased.
- **One registry in code**: `ui/src/design/icons.ts` gives every semantic use its symbol (`ICONS.status.error`, `ICONS.nav.migrate`), taken from the Unified Iconography Manual, and `ICON_SIZES` maps the 5 steps to `--icon-size-*`. Screens render icons through `AppIcon` (`name`, `size`, `active`, `label`), never with a hard-coded glyph, so changing an icon is one line. Navigation follows the manual: Migrate `swap_horiz`, Metadata `sell`.

## App Shell (00 · Master Skeleton)
- **Header** (64px, `surface`): brand mark and name; back, forward and workspace buttons; breadcrumb; density toggle; global predictive search (`⌘F`); notifications. The global search is on every screen.
- **Global Progress Bar**: as specified below, on every screen.
- **Sidebar** (`surface-container-low`, 256px / 72px rail): Dashboard; Collection (Library, Playlists, Favorites, Reviews); Sync & Transfer (Downloads, Migrate, Accounts); Enrichment (Metadata, Lyrics); now-playing dock at the bottom. Current item uses `.active-accent-border` and `aria-current="page"`.
- **Main workspace**: scrolls between header and status bar; content container as above.
- **Status bar** (48px, `surface-container-lowest`): background tasks, providers, playback quality, Logs, Settings and storage, each opening its popover.
- **Page header** (same on every screen): 44px icon tile (`lg` radius, `surface-container-low`, `icon-lg` accent, outlined), eyebrow in `label-sm` uppercase accent, `h1` in `headline`, one-line subtitle in `body-sm` muted, actions on the right (secondary first, one primary). No gradient bands and no display-size titles.

## Shell Details (from 00 · Master Skeleton)
**Header**
- Left: brand tile 28px (`md` radius, `text-primary` fill, `graphic_eq` in `on-text-primary`) and "Syncify" in `title-lg` bold `text-primary`; a 20px tall `outline-variant` divider; back, forward and workspace icon buttons (workspace icon in `text-primary`); a second divider; breadcrumb "Workspace" (`home`) › section › current page. Separators are `chevron_right` in `outline`; the current page is `text-primary` semibold with `aria-current="page"`. Back and forward follow the destination history and disable at either end; opening a new destination after going back drops the forward history.
- Workspace button ("Return to Master Workspace", `workspaces`): opens the Dashboard and shows `.active-accent-border` with `text-primary` text while the Dashboard is open.
- Breadcrumb: "Workspace" opens the Dashboard; the section opens that section's first page; the current page is plain text. The section is the destination's sidebar group and the page is its sidebar label, so the breadcrumb, the sidebar and the page `h1` always use the same words: Collection › Library, Collection › Playlists, Collection › Favorites, Collection › Reviews, Sync & Transfer › Downloads, Sync & Transfer › Migrate, Sync & Transfer › Accounts, Enrichment › Metadata, Enrichment › Lyrics. Destinations outside a group sit right after "Workspace": Workspace › Dashboard, Workspace › Logs, Workspace › Settings. A tab or sub-view inside a screen does not add a level.
- Right: density segmented control, global search, notifications. Header side padding 24px, gap 16px between the two groups.
- Density control: pill on `surface-container-high` with `outline-variant` border; options "Comfortable" (`density_medium`) and "Compact" (`density_small`); the selected option uses `.active-accent-border` and `text-primary` text, the other is muted; each sets `aria-pressed`.
- Notifications: icon button with a 6px accent dot at its top right when there is something new. The button's accessible name carries the count ("Notifications, 3 new"), and the dot also shows in forced colors.

**Predictive search**
- Field 256px wide on `surface-container-high` with `outline-strong` border: `search` icon on the left, placeholder "Search tracks, artists, or jump to...", a clear button (`close`) that shows when there is text, and a `⌘F` kbd hint on the right (`surface-container-lowest`, `outline-variant` border, `label-sm`).
- Results open under the field at the field's width (`role="listbox"`, `surface-container`, `outline-variant` border, `lg` radius, `shadow-elev-2`): a top row with "Predictive Results" and the match count in `label-sm`, the result rows, and a bottom row on `surface-container-low` with "↵ Select · ↑↓ Navigate" and "ESC Close".
- Focusing the field opens the list with four suggestions; typing filters across title, subtitle and type, and the count reads "1 match" or "N matches". With no match the list shows "No matching tracks or views".
- Result row: `icon-md` accent icon, title in `body-md` `text-primary`, subtitle in `body-sm` muted, and a type tag at the right (Track, Album, View, Settings). The highlighted row uses `surface-container-high`. Results cover library items, screens and settings, and choosing one opens its destination.
- ↑ and ↓ move through results, Enter opens one, Esc closes the list and leaves the field, a click outside closes the list. The field sets `aria-expanded` and `aria-controls` on its list.

**Sidebar**
- Top row: "Navigation" in `label-sm` uppercase semibold muted, and a collapse button (`left_panel_close`) with `aria-controls` on the sidebar and `aria-expanded`.
- Dashboard stands alone at the top. Collection, Sync & Transfer and Enrichment each start with a divider (`outline-variant` at 50%) and an uppercase `label-sm` semibold heading.
- Nav item: `icon-md` icon and label, 8px × 12px padding, 12px gap, `md` radius, muted medium text; the current item is `text-primary` semibold with `.active-accent-border`, a filled icon and `aria-current="page"`.
- Collapsed rail (72px): labels, headings and the "Navigation" title hide; each item becomes a 44 × 40px centered icon button with a tooltip to its right (12px away, `surface-container-highest` fill, `outline-variant` border, `md` radius, 11px medium `text-primary` text, tooltip shadow) that fades in and slides 4px over 150ms on hover or focus.
- The sidebar width and the main workspace's left edge animate together over 220ms with the standard easing.
- Synced lyrics drawer: opens inside the sidebar above the now-playing dock, with a divider on top, the current line highlighted, and a "Fullscreen" chip and a close button at its foot. It fades over 180ms. "Fullscreen" closes the drawer and opens the Fullscreen Player.
- Lyric lines (drawer and Fullscreen Player): every line in the drawer is 12px (`body-sm`), and weight and color mark the current one: the current line is `text-primary` semibold with a 2px accent left border; upcoming lines are `on-surface`; lines already sung are dimmed to `on-surface-variant` at full opacity, never faded with opacity. Each line is a button that jumps playback to it.

**Now-playing dock** (bottom of the sidebar)
- Lyrics tab above the card: `lyrics` icon, the current lyric line in 12px medium `text-primary`, and an `expand_less` chevron; `surface-container-high` with `outline-variant` border and rounded top corners. It opens the lyrics drawer.
- Card: a 1.5px outer ring that shows playback progress as a conic gradient (accent for the played part, `outline-variant` for the rest); inside, `surface-container` with artwork, title (12px semibold `text-primary`), artist (11px muted), previous / play-pause / next, and the time "01:42 / 02:56" in `label-sm` tabular figures. The card opens the Fullscreen Player; the title area opens the synced lyrics.
- Previous, play / pause and next each have a 32px target, in the dock and in the rail card.
- In the 72px rail the card narrows to 52px: 38px artwork, then play, previous and next stacked under it, text and time hidden.
- One playback state drives the dock, the rail card, the lyrics tab and drawer, and the Fullscreen Player: the same track, artwork, play / pause icon, progress ring and current lyric line everywhere. The lyrics tab and the title area open with Enter or Space as well as a click, and the tab sets `aria-expanded`.

**Main workspace**
- Fixed between header and status bar, starting at the sidebar's edge; content container as above.
- Ambient layer behind the content: two very soft radial accent glows, 5% at the top left and 3.5% at the bottom right, following the accent (the cover color when Dynamic color is on).
- Changing destination closes any open status bar popover, lays a 150ms veil (rgba(17,17,19,0.35)) over the workspace, then swaps the view. Sub-views and tabs change inside the same screen with the same transition.
- The page header changes with the destination: its icon, eyebrow, title, subtitle and an optional status pill at the right (for example "3 / 6 Online" or "24-bit / 96kHz").
- Default layout on the 12-column grid: page header across all 12 columns; primary canvas 8 columns with an inspector 4 columns at its right; KPI slots in a 2 × 2 group; secondary modules 4 columns each.

**Panels, sections and rows**
- Panel: `surface-container-low`, `outline-variant` border, `lg` radius, `panel-pad`.
- Section heading inside a panel: a numbered eyebrow such as "01 · Central Canvas" in `label-sm` accent, `h2` in `title-lg` semibold `text-primary`, one muted `body-sm` description line, an optional pill at the right, and a divider under it.
- Inner cards: `surface-container`, `outline-variant` border, `md` radius.
- List rows: `row-height`, `surface-container`, `md` radius, 16px side padding, a 28px leading thumbnail, the title, then secondary columns.
- KPI card: `label-sm` muted name, a large `text-primary` semibold value, one `body-sm` line below it.
- Pills and tags: `full` radius, `surface-container` fill, `outline-variant` border, `label-sm` text.
- Settings row: a 13px semibold `text-primary` title, one 11px muted line under it, and a value chip or action at the right.
- Inspector: entity summary card (56px artwork, title, subtitle, tags), a properties card of key and value lines, a technical card, and two stacked actions at the foot (secondary, then primary).
- Logs: 12px monospaced lines on `surface-container` rows in the form "[hh:mm:ss] source · message", each with its status word at the right (such as OK or INFO); the panel shows a "Live Tail" pill while new lines stream in.

**Status bar** (48px)
- Left: background tasks button (status dot and the active job name) and providers button (status dot and "3 / 6 Providers", connected of total; the dot is green only when every connected service is synced, `error` when one is offline), with a short divider between them.
- Center: playback quality chip (the source service's badge in its brand color, or its official logo in the app, a divider, "FLAC 24-bit · 96kHz") on `surface-container-low`.
- Right: Logs and Settings buttons on `surface-container`, and the storage chip ("42.8 / 100 GB") on `surface-container-low`.
- All items are pill buttons, 32px tall with 12px text; the bar has 24px side padding. Background tasks, providers, playback quality and storage open their popovers; Logs and Settings open those screens. Each item has a tooltip naming what it opens, for example "View Playback Quality · Source: Spotify · FLAC 24-bit · 96kHz".

**Status bar popovers**
- `role="dialog"`, fixed 56px above the bottom edge and aligned under the item that opened it, 296px wide, `surface-container-high`, `outline-variant` border, `shadow-elev-3`.
- A 13px semibold `text-primary` title with a 32px close button; content rows; one full-width 36px pill action at the foot: "Manage Sync in Downloads", "Manage Services", "Audio Quality Settings" or "Change Location".
- Background Processes: the task count, then one row per job with its name, "done / total · %" and a 6px progress track (`surface-container-lowest`) with an accent fill, then the ETA.
- Network Status: download speed, then one row per service with its brand badge and status: a neutral "Connected" chip (green dot only when synced), or an `error` dot, "Offline" and a "Reconnect" action.
- Playback Quality: key and value rows for Source, Stream Format, Output Mode and Loudness, then a Gapless Playback row with its state.
- Storage Details: Library Size and Available Space, a usage bar (6px track, accent fill at the used share), then "Location" with the library folder path in monospace.
- Each foot action opens the matching place: Downloads, Settings › Services & Priorities, Settings › Playback Quality, Settings › Storage & Location. Each popover has a labelled close button ("Close Network Status" and so on) and `aria-hidden` while closed.
- Opening: fades in and rises from 18px below at 98% scale over `motion-standard` (220ms). Only one is open at a time; Esc, a click outside or opening another closes it; its trigger carries `aria-expanded`.

**Focus mode (Fullscreen Player)**
- `F` toggles it when no text field has focus; Esc or "Exit Focus" (top right, with an ESC hint) leaves it.
- The shell chrome (header, sidebar, status bar, progress bar) fades out over 220ms while the stage fades in over 240ms on `surface-container-lowest` at 90%.
- Center: artwork with a soft accent halo and the playback ring around it; title 24px semibold `text-primary`; artist `body-md` muted; previous and next as 40px round `surface-container` buttons and play / pause as a 56px accent button; a quality chip and the current accent palette name.
- Synced lyrics panel at the right on `surface-container-low`, shown or hidden by tapping the track info (a button with `aria-pressed` and the hint "Tap to toggle Synced Lyrics", also Enter or Space); it slides 24px and fades over 320ms.
- While music plays, the controls dim to 25% after 2.8 seconds without input and return on any pointer movement or key press.

**Keyboard**
- `⌘F` / `Ctrl+F`: focus the global search, from anywhere.
- `F`: toggle focus mode (not while typing).
- `Esc`: each press closes one layer, in this order: tooltip or menu, search results, modal or sheet, status bar popover, focus mode, lyrics drawer, then the list selection.

**Layout diagnostics** (Settings › Advanced): two switches, both off by default, for checking alignment on any screen.
- "Diagnostic overlay": hovering a layout region draws dashed accent hairlines at its four edges, marks the columns it spans on the guides, and shows a small readout above it on `surface` with an accent border: a dot, "COLS 1–8", its size "W × H px" and "pad 24px · gap 24px" in 12px tabular figures. Each region's border turns solid while the overlay is on.
- "12-column guides": twelve dashed columns (accent at 34% border, accent at 12% fill, `md` radius) behind the content, inset by `margin` with `gutter` gaps, each numbered at its top in `label-sm` accent; the columns a hovered region spans show accent at 14% fill and 54% border.
- Both are `aria-hidden`, ignore the pointer, follow density and hide in focus mode.

**Scrollbars**: 6px, transparent track, `surface-container-highest` thumb, `full` radius.

**Settings sections reached from the shell**
Settings opens on Appearance & Shell, with rows that lead to its other sections; the status bar popovers open the same sections directly. Each is a sub-view inside Settings, not a separate screen.
- Services & Priorities: three KPI cards (Connected Providers "3 / 6", Primary Source, Network Throughput), then one row per provider with its brand badge, status dot, name, session line and status chip (an offline provider shows an `error` dot and "Reconnect"), in fallback order, and "Test All Connections" in the side panel.
- Playback Quality: KPI cards for Active Stream, Output Mode and Loudness Normalization, then settings rows (preferred streaming quality, bit-perfect output, loudness, offline cache format), and "Reset Audio Defaults" in the side panel.
- Storage & Location: the music folder path, a usage bar with "used / total GB", and "Browse New Location" in the side panel.
- Logs: as in Panels above.

## Global Progress Bar
Edge-to-edge indicator for active background processes (library synchronization, metadata enrichment, and active downloads).

- **Placement & Geometry**:
  - Fixed directly underneath the `64px` top header (`top: 64px`, `left: 0`, `right: 0`), `4px` height (`h-1`, aligned to the 4px spacing grid).
  - True full-bleed element layered at `z-40` above the left navigation sidebar (`z-30`) so it spans continuously from the absolute left edge to the absolute right edge without being clipped or offset by the sidebar.
  - Exposes `role="progressbar"` (`aria-valuemin="0"`, `aria-valuemax="100"`, live `aria-valuenow`) and acts as an interactive trigger (`cursor: pointer`) that toggles the Background Processes popover on click. It keeps its 4px look, but its click area extends 8px below it; it is not a tab stop, and the status bar's background tasks button (on phone, the progress popover entry in More) is the keyboard and touch route to the same popover.
- **Behavior Across Breakpoints**:
  - **Desktop (`>= 1024px`) & Tablet (`768px – 1023px`)**: Spans `left-0 right-0` continuously across both the `256px` expanded sidebar and `72px` collapsed icon rail, unaffected by `Comfortable` / `Compact` density toggles.
  - **Mobile (`< 768px`)**: Remains full-bleed (`100vw`) directly beneath the compact top header without horizontal overflow.
  - **Focus / Fullscreen Mode**: Fades out (`opacity: 0`, `pointer-events: none`) alongside `.app-shell-chrome` over `220ms`.
- **Styling Tokens**:
  - **Track**: `surface-container-lowest` (`#0c0c0e`, Elevation 0) with `overflow: hidden`.
  - **Active Fill**: Linear gradient from `rgba(var(--ink-accent-rgb), 0.55)` to `surface-tint` (`#9cb0cc` / `--ink-accent`), `rounded-r-full` leading cap, and subtle glow (`0 0 10px rgba(var(--ink-accent-rgb), 0.45)`).
  - **Motion**: Width transitions over `500ms cubic-bezier(0.22, 1, 0.36, 1)`; opacity over `300ms`; accent shifts over `600ms ease`.
- **Process States**:
  - **Idle / Complete**: `opacity: 0` when no tasks are active; on completion, briefly reaches `100%` in `success` (`#10b981`) before fading out.
  - **Syncing (Library & Metadata)**: Determinate `--ink-accent` gradient fill representing aggregate completion across active provider workers (Qobuz, Tidal, Spotify, MusicBrainz).
  - **Downloading (Active Queue)**: Determinate `--ink-accent` fill with active glow; clicking opens the Background Processes popover to inspect per-job progress and ETA.
  - **Paused**: Fill dims to `opacity: 0.45` using `outline` (`#6e6e78`) while retaining current width.
  - **Error / Interrupted**: Switches fill to `error` (`#ffb4ab`) to surface a failed sync or download worker.

## Consistency Across Screens
- Shared figures (active tasks, providers, accounts, library totals, storage, now playing) show the same values on every screen; take them from `00 · Master Skeleton`.
- Providers: 3 of 6 connected (Qobuz, Tidal, Spotify) everywhere: "3 / 6 Providers" in the status bar, "3 / 6 Online" in page header pills, "3 / 6" in Services & Priorities.
- Download speed: 48.2 MB/s while a download runs, and "—" when nothing is in progress, in Network Status and in Services & Priorities alike.
- Each figure appears once per screen; the status bar is the only place that repeats a summary.

## Player, Language and Tray Decisions
Settled by the user.
1. **Volume control**: a volume slider in the Fullscreen Player and a Volume row in the Playback Quality popover. `Ctrl` / `⌘` + `↑` / `↓` changes it by 5%.
2. **Queue, shuffle and repeat**: an "Up next" tab beside Lyrics in the Fullscreen Player (icon `playlist_play`) shows the queue. Shuffle and repeat toggles (`shuffle`, `repeat`, `repeat_one`) sit beside the transport controls and expose their state with `aria-pressed`.
3. **Languages**: English ships first. Every layout is built for right-to-left languages from the start: logical properties (start/end, not left/right), mirrored directional icons, and no text baked into images.
4. **Tray or menu bar icon**: keep the system tray icon the app already has, working as it does today. It is always present; a left click shows or hides the main window; its tooltip reads "Syncify - Ready", "Syncify - Downloading", "Syncify - Syncing", "Syncify - Downloads paused" or "Syncify - Error occurred"; its menu has Open Syncify, Show or Hide, a Status submenu ("Syncing {service}...", "Downloading {n} tracks" or "All caught up"), Pause All Downloads or Resume Downloads, Sync All Services, a Notifications switch, Settings and Quit Syncify. The tray icon is the way back to the app after closing the window (see Edge-Case Rules, part I).

## Edge-Case Rules
Settled by the user in the edge-case review. Parts keep their letters so references between parts still work.

### B. Motion and sensory safety
- **Reduce motion**: Settings › Appearance has "Reduce motion" with System (default), On and Off; System follows `prefers-reduced-motion`. When it is on:
  - Nothing moves, scales or slides; changes are instant or a crossfade of at most 150ms.
  - View changes swap with no veil; density, sidebar width and the shell's layout change instantly.
  - Accent changes crossfade over 150ms instead of 600ms; progress bar widths step without easing and lose the glow; the completion flash shows as a static fill for 1 second.
  - Tooltips appear without the 4px slide; popovers fade in over 150ms without the rise or scale; the tactile press scale is off.
  - The focus stage crossfades with no halo motion; focus mode still dims idle controls, but with no fade.
  - Lyrics jump to the current line instead of scrolling smoothly; the Fullscreen lyrics panel fades instead of sliding.
  - Skeletons are static blocks with no shimmer; spinners turn into a static ring with the word "Loading".
  - The playback ring keeps updating (it is information) without tweening between steps.
- **Flashing**: nothing flashes more than three times in any second, and no area larger than 25% of the window changes from dark to light and back within one second. When tracks are skipped quickly, Dynamic color waits until a track has played for 1 second before changing the accent.
- **Autoplay and sound**: the app never starts audio by itself; "Resume playback on launch" in Settings › Playback Quality is off by default. The interface makes no sounds. Animated cover art plays only in the Fullscreen Player and stays still when Reduce motion is on.

### C. Zoom, reflow and text size
- **Zoom**: at 200% zoom (a 1280px window then measures 640 CSS px) the phone layout applies with nothing cut off, overlapping or needing horizontal page scroll. Content reflows down to 320 CSS px (400% zoom); only data tables may scroll sideways, inside their own container. This extends the "360px and up" rule above down to 320px.
- **Zoom shortcuts**: `Ctrl` / `⌘` with `+`, `−` and `0` zoom from 50% up to 200% and back to 100%; the level is saved. In a window narrower than 640px the highest level is the one that keeps the page at least 320 CSS px wide.
- **Text-only size**: type tokens are set in `rem` (for example `body-sm` 0.75rem), so the operating system's text size setting scales text without zooming the layout. Up to 200% text size, rows and cards grow in height (`row-height` is a minimum, rows can hold two lines), and labels wrap instead of clipping.
- **Fixed bars**: the header (64px) and status bar (48px) keep their heights; above 150% text size the status bar shows only icons and status dots, with names in tooltips and accessible names, and the header breadcrumb keeps only the current page.
- **Text spacing**: text stays whole when a user style sets line height 1.5, letter spacing 0.12em, word spacing 0.16em and paragraph spacing 2em.

### D. Content overflow and data extremes
- **Long names**: titles, artists, albums and playlist names are one line with an ellipsis at the end; the full name is always in the accessible name.
  - **Scrolling on hover**: when the pointer rests 500ms on a name that is actually cut, or the name gets keyboard focus, the ellipsis goes away and the text scrolls left at an even, readable speed (about 30 px/s), pauses about 1 second at the end, then returns to the start. It stops and the ellipsis comes back on pointer leave or blur. Only text that is cut scrolls, and a scrolling name shows no tooltip on top.
  - **Reduce motion**: nothing scrolls; the full name shows in a tooltip instead (timing as in Component State Specification › Tooltips).
  - **Touch**: a long press opens the row's menu with the full title at its top.
  - Album and playlist tiles and the Fullscreen title allow two lines, then an ellipsis. File paths shorten in the middle so the file name stays visible. Numbers, durations, quality, counts and status words never truncate: in a row the title gives up space first, then the artist, then the album.
- **Many artists**: two names read "Artist A & Artist B"; more read "Artist A, Artist B +3"; the tooltip lists everyone in source order, and "feat." credits keep their source wording.
- **Durations**: "m:ss" under one hour, "h:mm:ss" from one hour; totals read "12 h 4 min", and from 100 hours "4 days 6 h". All in tabular figures, with room for the longest value in the column.
- **Counts**: a list with no items shows its empty state, while a KPI or count that is zero shows "0"; one uses the singular; badges and tab counts cap at "999+"; page headers and KPI values show the exact number with locale grouping ("12,480"), and from one million a short form ("1.2M") with the exact value in a tooltip.
- **Sizes and speeds**: 1000-based units (KB, MB, GB, TB), one decimal under 100 and none from 100 ("42.8 GB", "120 GB"); speeds in MB/s; an empty value is always "—", never a blank cell or "0" for unknown.
- **Missing metadata**: "Unknown artist", "Unknown album", year "—"; the row stays sortable, with unknown values sorted last.
- **Missing artwork**: a placeholder tile on `surface-container-high` with the artwork's radius and a muted centered icon at 40% of the tile (`album` for tracks and albums, `person` for artists, `queue_music` for playlists); never a broken-image icon. Artwork that is still loading shows a skeleton, then fades in over 150ms. With no artwork, Dynamic color keeps the theme's accent. Artwork is requested at twice its display size for sharp high-density screens.
- **Duplicates across providers**: one row per track with stacked service badges (up to three, then "+N"), the preferred source first by the order in Services & Priorities; true identity conflicts go to Reviews, never merged silently.
- **Huge libraries**: lists over 200 rows virtualize; the count stays visible ("12,480 tracks"); the sticky header and selection bar stay in place; "Select all" first selects the visible page and then offers "Select all 12,480"; returning to a list restores its scroll position and selection.
- **Badges**: "Explicit" is an `E` tag (`sm` radius, `surface-container-highest`, `label-sm`, accessible name "Explicit"); "Hi-Res" marks lossless sources at 24-bit or above 48kHz, "Lossless" marks other FLAC, ALAC or WAV sources, and lossy sources show their bitrate ("320 kbps"). Quality badges are neutral, never status colors.

### E. Playback states
- **Buffering**: the play / pause button shows a 2px accent ring spinning around it and the time holds its last value; the button's accessible name becomes "Buffering". After 10 seconds a toast offers "Play from another source" when the track exists elsewhere.
- **Can't play**: a track whose format can't play here, or that is not available in the user's region, shows a `block` icon and the reason in a tooltip ("Not available in your region", "Format not supported"), keeps full-opacity text, and is skipped by the queue. Such tracks can still be selected for Migrate and Metadata.
- **Removed mid-queue**: a track that disappears from its service is skipped with a toast naming it.
- **Sample-rate changes**: with bit-perfect output, a change of sample rate between tracks can leave a short gap; the quality chip changes at the track boundary without animation, and Playback Quality shows "Output: 96kHz (follows source)".
- **Gapless across sources**: gapless playback holds between tracks from the same source; when the next track comes from another service a short gap can occur, and the Gapless Playback row reads "On (same source only)".
- **End of queue**: playback stops on the last track at its end, the ring shows full, and play starts the queue again from the top.
- **System media controls**: media keys, the Windows media overlay, macOS Now Playing and Linux media controls show the title, artist and artwork and control play / pause, next, previous and seeking exactly like the dock.

### F. Input methods
Part of this already exists in the app: the redesign keeps the current behavior where it matches these rules and only fills the gaps.
- **Shortcuts**: `Space` plays or pauses when focus is not in a text field, button, checkbox or list; `Ctrl` / `⌘` + `→` / `←` skips to the next or previous track; `Ctrl` / `⌘` + `,` opens Settings; `?` opens a sheet listing every shortcut. Hints show the platform's key (`⌘` on macOS, `Ctrl` elsewhere). No shortcut takes a key the operating system reserves (quit, close window, hide, switch app).
- **Track and text keys**: `Ctrl` / `⌘` + arrow shortcuts never fire inside text fields, where they keep their usual text meaning.
- **Selecting**: in lists and tables, click selects one row, `Ctrl` / `⌘` + click adds or removes a row, `Shift` + click selects a range, `Ctrl` / `⌘` + `A` selects all visible rows, and Esc clears the selection when no other layer is open.
- **Dropping files**: dropping audio files or folders on the window shows a full-window overlay "Drop to add to Library"; "Add a local folder" in Library does the same without dragging.
- **Single-letter shortcuts** (`F`, and `?`) never fire while typing, and a new Settings › Accessibility section has a switch to turn them off.
- **Focus order and skip link**: Tab goes header, sidebar, main content, status bar; the first Tab stop is a "Skip to content" link that appears when focused.
- **Focus return and traps**: closing a popover, menu, modal, sheet or drawer returns focus to the control that opened it, or to the page `h1` when that control is gone. Modals keep Tab inside until closed; status bar popovers move focus to their close button when opened from the keyboard, and tabbing past their last item closes them and moves on. There are no other keyboard traps.
- **Hover-only information**: anything shown on hover also shows on keyboard focus, on touch it shows on long press (for elements that have no menu), and it is in the accessible description. A tooltip never holds the only copy of information or an action. Row actions that appear on hover also appear on focus within the row and are always visible on touch.
- **Context menus**: right-click, the Menu key and `Shift+F10` open the same menu as the row's `more_vert` button.
- **Reordering**: dragging to reorder (playlists, queue, provider priority) also works with "Move up" and "Move down" in the row menu and with `Alt` + `↑` / `↓`.
- **Pointer and touch**: sliders don't take the mouse wheel while the page scrolls past them; horizontal shelves have previous and next buttons and scroll with `Shift` + wheel; on phone, swiping up on the mini-player opens the Fullscreen Player and swiping down closes it, and each gesture also has a button. No gesture needs more than one finger.
- **Gamepads**: not supported.

### G. Announcements, color independence and forced colors
- **Status without color**: every status dot sits next to a status word, or in tight places (the rail, the status bar above 150% text size) carries the word in its tooltip and accessible name. Popovers and lists pair status with icons: `check_circle` synced, `sync` syncing, `schedule` idle or waiting, `warning` needs attention, `error` failed or offline.
- **Live announcements**: one polite live region carries toasts and background task milestones: started, each 25%, finished and failed, at most once every 10 seconds per task. Only a failure of the user's own action is announced assertively. Progress bars keep `aria-valuenow` current without announcing every change.
- **Toasts**: bottom right, 16px above the status bar (on phone, above the mini-player); at most three stacked; each has a close button; they stay 6 seconds (8 seconds when they carry Undo) and pause while hovered or focused; errors stay until closed. While a status bar popover is open, toasts stack above it instead of covering it. Anything in a toast is also kept in Notifications.
- **Forced colors** (Windows contrast themes): the app uses system colors; every border and divider stays visible as a 1px line; the focus ring becomes a 2px solid `Highlight` outline; the selected state adds a 2px border; status dots, the notification dot and the progress fill keep their shape in system colors; icons use the text color.
- **Screen reader names**: a track row reads as "Title, Artist, Album, 3:42, Hi-Res, Explicit"; artwork next to its title has an empty alt; icon-only buttons name the action and its object ("Play Midnight City").
- **Lyrics language**: lyrics in a known language other than the interface's carry that language tag so screen readers pronounce them correctly.

### H. Window sizes and resizing
These rules apply to every screen, with no exceptions.
- **Smallest window**: 360 × 560 px; below 640px tall the Fullscreen lyrics panel stacks under the artwork; popovers, menus and modals cap their height at the window height minus 32px and scroll inside, while the header and status bar stay visible.
- **Very large windows** (4K, ultrawide): the content container stays at 1440px and centered with the ambient glow filling the sides; album and artist grids add columns instead of stretching tiles (tiles 160 to 240px); type stops at its maximum; Fullscreen artwork is at most 640px.
- **Resizing during playback**: playback never stops; the current view, scroll position, selection and focused element are kept; crossing a breakpoint closes open popovers and menus; the dock, rail card and mini-player show the same playback state throughout.
- **Phone selection mode**: while rows are selected on phone, the selection bar takes the bottom navigation's place and the mini-player hides; clearing the selection brings both back.
- **Window memory**: the window reopens at its last size and position, and moves back onto a visible screen if that screen is gone.

### I. Operating system integration
- **System theme**: Settings › Appearance adds "System", which follows the operating system between Tinta and Tinta Light; Tinta stays the default. The operating system's accent color is ignored.
- **System notifications**: only for a finished download batch, a failed sync and a provider that needs signing in again; never one per track. Each kind has its own switch; the app's existing notification switches (Settings › General: Enable notifications, Download completion, Sync completion, Errors, Updates, and the tray menu's Notifications switch) stay and cover these. While the window is focused, they show as in-app toasts instead.
- **Closing the window**: the existing "Close to tray instead of exit" setting (Settings › General, on by default) stays. When it is on, closing hides the window to the tray as today. When it is off and downloads or syncs are running, closing asks "Keep running in the background?" with Quit and Keep running, and remembers the answer if "Don't ask again" is ticked. In both cases the tray icon brings the app back.
- **Window title**: "Syncify · {current page}".

### J. Languages and formats
- **Longer text**: every label, button and nav item fits text 35% longer than English (German, Finnish, Portuguese); buttons and chips grow with their text instead of having fixed widths; only the collapsed rail truncates, with the full name in its tooltip.
- **Formats**: dates, times and numbers follow the locale; 12 or 24-hour time follows the operating system; times under 24 hours old read as relative ("2 min ago"), older ones as dates.
- **Plurals**: plural forms follow each language's rules ("1 track", "2 tracks", "No tracks"); never "track(s)".
- **Sorting**: lists sort by the locale's rules, ignoring case and accents; artists sort by their sort name when the metadata has one (so "The Beatles" files under B).
- **Case**: user content (titles, names) is never changed to uppercase; uppercase applies only to the app's own eyebrows and group headings, with the interface language set so the change is correct.
- **Scripts**: Inter falls back to system fonts for scripts it doesn't cover (Chinese, Japanese, Korean, Arabic, Hebrew, Thai), and body text in those scripts uses a line height of at least 1.5.
- **Right-to-left**: layouts use start and end sides rather than left and right, so a right-to-left language mirrors the layout and directional icons (chevrons, back and forward); playback icons, timestamps and numbers do not mirror.

### K. Account, provider and session states
- **First run**: after Onboarding, an empty library offers two actions, "Connect a service" and "Add a local folder"; the Dashboard shows a three-item setup checklist (Connect a service, Add a local folder, Choose a download location) instead of KPI cards full of zeros.
- **Provider states**: offline (no connection to the service): `error` dot and "Reconnect"; signed out or expired sign-in: `warning` dot and "Sign in again"; rate limited: `warning` dot and "Paused · resumes 14:32"; service outage: `error` dot and "Service unavailable". Only "Reconnect" and "Sign in again" are actions.
- **No connection at all**: a 40px strip across the top of the main workspace (not over the sidebar) on `surface-container-high` with a `cloud_off` icon: "You're offline. Local files still play."; streaming-only rows show a `cloud_off` icon (text stays at full opacity); downloads pause with "Waiting for connection" and resume by themselves. When the network works but every connected service is offline or unavailable, the same strip reads "Your services can't be reached. Local files still play."
- **After sleep or a lost connection**: when the computer wakes or the network returns, providers reconnect on their own and their status updates within 10 seconds; playback stays paused until the user resumes it.
- **Storage running out**: the storage chip shows a `warning` dot from 90% used and an `error` dot from 98%, with the word in its tooltip; downloads stop before the disk fills and say why (see N, Downloads).
- **Conflicting edits**: a playlist or tag changed both in Syncify and on a service becomes a Reviews item that shows both versions side by side with "Keep Syncify's", "Keep the service's" and "Merge"; nothing is overwritten silently.
- **Partial sync** (adds a state to the Global Progress Bar): when some items fail, the progress bar completes in `warning` instead of `success`, and a toast reads "Synced 1,240 of 1,248 · 8 need review" with a link to Reviews.

### L. Bulk actions, errors and destructive actions
- **Bulk progress and partial failure**: the selection bar shows progress while a bulk action runs, then a summary such as "Moved 48 of 50 · 2 failed" with "Show failed" (filters the list to the failures) and "Retry failed".
- **Confirmations**: actions that delete files, remove something from a service, disconnect a provider or clear history open a dialog that names the item and count and the result ("This deletes 12 files from your disk"); the destructive button names the act ("Delete 12 files") and Cancel has focus by default.
- **Undo instead of confirm**: actions that are easy to reverse (remove from queue, unfavorite, remove from a Syncify-only playlist) happen at once with an 8-second "Undo" toast.
- **Unsaved changes**: leaving Settings or the metadata editor with unsaved edits asks Save, Discard or Cancel.
- **Form errors**: shown under the field in `error` with an `error` icon, linked to the field for screen readers, checked when the field loses focus and on submit, not on every keystroke.
- **Error messages**: say what happened and what to do next in plain words; error codes and technical detail go to Logs, with "Open logs" as a secondary action.

### M. Loading and slow connections
- **Timing**: nothing loading-related shows for the first 300ms; after that, skeletons for content whose shape is known, and a 16px spinner inside the button for an action (the button keeps its width and label). After 10 seconds a "Still working…" line appears, with Cancel where the action can stop. After first launch there is never a full-window blocking spinner.
- **Optimistic changes**: favoriting and adding to a playlist show at once and revert with an error toast if they fail.
- **Splash**: shows while the app starts; after 5 seconds it adds what it is doing ("Loading library · 40%"); if start-up fails it shows the error with "Retry" and "Open logs".

### N. Per-screen states
Each destination's empty, loading, error and partial or overflow state, on top of the general rules above:
| Screen | Empty | Loading | Error | Partial / overflow |
| :--- | :--- | :--- | :--- | :--- |
| Dashboard | Setup checklist (see K) | KPI and module skeletons | Each module fails alone with its own Retry | A module with no data shows "—" and one line why |
| Library (Tracks, Albums, Artists) | "Connect a service" and "Add a local folder" | Row or tile skeletons, as many as fit, up to 12 | Error state with Retry; cached items stay visible | Virtualized lists, sticky count, "999+" tab counts |
| Playlists | "No playlists yet" with "Import from a service"; an empty playlist shows the placeholder tile and "0 tracks" | Tile skeletons | Per-playlist sync error badge | Long names truncate; playlists over 200 tracks virtualize (see D) |
| Favorites (Albums, Artists) | "No favorite albums yet" (favorite tracks live in Library) | Tile skeletons | Retry | Favorites from services that are offline stay listed with `cloud_off` |
| Reviews | "All caught up" | Card skeletons | Retry | Tab counts cap at "999+"; bulk accept or skip with a partial-failure summary |
| Downloads | "No downloads" with a link to Library | Row skeletons | Failed items stay with Retry; a full disk shows "Not enough space · 1.2 GB needed" with "Change location" | Pause all and Resume all; paused items show the reason |
| Migrate | Source and target pickers; the same service can't be both | Matching progress with counts | Retry | Results read "1,180 matched · 68 not found", with the unmatched list |
| Accounts | "No services connected" with Connect buttons | Row skeletons | Per-provider states from K | Six providers fit with no scroll on desktop |
| Metadata | "Nothing needs tags" | Skeletons | "No matches found" with manual search | Conflicting tag values shown side by side |
| Lyrics | "No synced lyrics for this track" with "Search lyrics"; instrumental tracks say "Instrumental" | Line skeletons | Retry | Plain unsynced lyrics shown without highlighting and labelled "Not synced" |
| Settings | Not applicable | Section skeletons | Save errors under the field (see L) | Unsaved changes guard (see L) |
| Logs | "No log entries yet" | Skeleton lines | Retry | Virtualized; Live Tail pauses when scrolled up and shows "Jump to latest" |
| Search | "No matching tracks or views" | "Searching…" in the count row | "Search is unavailable" with Retry | Results capped at 50 with "Show all in Library" |
| Notifications | "No notifications" | Not applicable | Not applicable | Grouped by day; older than 30 days removed |
| Fullscreen Player | Last played track, paused; with no history, "Nothing playing" with "Open Library" | Artwork skeleton, buffering ring (see E) | Can't play states (see E) | Long titles take two lines, then an ellipsis (see D) |
| Onboarding | Not applicable | Provider connect buttons show spinners | Connection failed, with Retry and "Skip for now" | Can be left at any step and resumed from Accounts |

**Print and export**: no print layout; Logs and Reviews export as files from their screen's menu.

### O. Data and sample consistency
- Edge states are drawn with the same sample library and figures as the main screens (3 / 6 providers, the same tracks), changing only what the state needs, so a reviewer can compare a state with its normal screen.

## Open Conflicts with 00 · Master Skeleton
Where the skeleton and the rules above disagree on layout or spacing, the skeleton applies (see Overview); on everything else, the rules above apply.

All items are settled and their outcome is written into the rules above.

1. **Radius** (settled: Tinta): the skeleton uses 6px on small header buttons, 16px on status bar popovers and the focus lyrics panel, and 10.5px inside the now-playing ring; the rules allow only 4, 8, 12 and full.
2. **Spacing steps** (settled: skeleton, density kept): the skeleton uses 10px and 14px (sidebar side padding 14px, card gaps 10 to 14px, button side padding 14px, compact paddings of 10px and 5px); the rules now add 10 and 14 to 4, 8, 12, 16, 20, 24 and 32.
3. **Compact row height** (settled: skeleton, 38px): the skeleton uses 38px, and the rules now do too.
4. **Page title** (settled: Tinta): the skeleton's `h1` is weight 600 with a `body-md` subtitle; the `headline-md` token is weight 700 and the page header rule asks for a `body-sm` subtitle.
5. **Small clickable text** (settled: Tinta, 12px minimum): status bar buttons, the density toggle and chips use 10 to 11px text; the rules ask at least `body-sm` (12px) for anything clickable.
6. **Target size** (settled: Tinta, 32px minimum): header icon buttons and status bar pills are 28px, mini-player previous / next 20px and play 24px; the rules ask at least 32px.
7. **Faded text** (settled: Tinta, `on-surface-variant` at full opacity): panel descriptions use muted text at 80% opacity; the rules forbid fading muted text.
8. **Service colors** (settled: each service in its brand colors, official logos in the app, green only for synced): the status bar shows the source letter "S" and "Spotify · Qobuz · Tidal online" in `success` green, and providers carry green "Connected" chips; the rules give each service its brand colors and keep green for the synced state.
9. **Offline providers** (settled: Tinta, `error` dot and "Reconnect"): the skeleton shows a grey dot and an "Offline" chip; the rules ask for an `error` dot and a "Reconnect" action.
10. **Tooltip fill** (settled: Tinta, `surface-container-highest`): the skeleton's tooltips use `surface-container-high` with a `surface-container-highest` border; the color table puts tooltips on `surface-container-highest`.
11. **Adaptive accent** (settled: a Dynamic color switch in every theme, off in Tinta, service themes keep their identity): in the skeleton the default theme's accent follows the album art. Tinta is fully monochromatic, and Chameleon is a separate theme that takes several hues from the cover, so the skeleton's single cover accent matches neither.
12. **Skeleton-only tools** (settled: the diagnostic overlay and 12-column guides are kept as switches in Settings › Advanced; the Template Spec strip and the "Master Skeleton" back button stay out of product screens): the skeleton shows them on its own page.
13. **Lyric text sizes** (settled: Tinta's scale, 12px for every line): the sidebar lyrics use 12.5px for the current line and 11.5px for the others, which are not on the type scale; the rules would use `body-sm` (12px) and `label-md` (11px), or one size with weight marking the current line.
14. **Past lyric lines** (settled: dimmed with `on-surface-variant`, no opacity): the skeleton fades lines already sung to 35 to 40% opacity; the rules forbid fading muted text.
15. **Provider counts** (settled: 3 of 6 everywhere; 48.2 MB/s while downloading, "—" when idle): the status bar says "2 Providers" while Network Status and Services show 3 connected of 6 (Spotify, Qobuz, Tidal); Network Status shows the download speed as "—" while Services shows 48.2 MB/s. Shared figures must match, so the figures need one value each.
