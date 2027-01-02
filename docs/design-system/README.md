# Design system

The oto visual language: what it is, where it lives now, and the durable rules
that outlived the original prototype.

## Source of truth

The design tokens are **Dart, in the app** - not a separate spec file:

| Concern | Canonical location |
| --- | --- |
| Spacing, radius, type scale, elevation | [`app/lib/src/theme/tokens.dart`](../../app/lib/src/theme/tokens.dart) |
| Colour roles (inks, fills, lines, status, accent) | [`app/lib/src/theme/oto_colors.dart`](../../app/lib/src/theme/oto_colors.dart) |
| `ThemeData` assembly (Material mapping) | [`app/lib/src/theme/oto_theme.dart`](../../app/lib/src/theme/oto_theme.dart) |
| Accent swatches (teal default + indigo/amber/slate) | [`app/lib/src/theme/accent.dart`](../../app/lib/src/theme/accent.dart) |

There is deliberately **no JSON token file and no codegen pipeline**: two themes
and one consumer don't warrant it (KISS/YAGNI). Change a token in the Dart above
and the app follows; nothing else to keep in sync.

Run the showcase from the repository root to preview screens without speakers.

```
just showcase
```

The showcase renders the app’s widgets with sample data and supports hot reload. Switch between phone, tablet, and desktop sizes, change the theme or accent, and compare the Cards and Stack layouts. The [README screenshots](../screenshots/) use the Ready, Now Playing (playing), and Group editor entries.

## Brand assets (`brand/`)

The only non-code design artefacts kept in this directory. Consumed live -
e.g. the README logo and the app icon derive from these.

- `oto-mark*.svg`, `oto-mark-512.png`, `oto-icon-512.png` - the mark.
- `oto-lockup-{black,white}.svg` - wordmark lockups. **Outline the Geist
  wordmark before sending to any external vendor** (the lockups reference the
  live font).
- `favicon-{16,32,48}.png`, `apple-touch-icon-180.png` - web/app icons.

## Durable rules (behaviour the pixels didn't convey)

These are product invariants, not styling preferences. Most are already enforced
in code; kept here as the rationale.

### The source model

The core abstraction is a **source**, not a speaker. A source is either a
**group of rooms playing in sync** or a **single room** on its own.

- **Transport (play / pause / skip) is per-source** -
  group-wide. To play something different in one room, ungroup it first.
- **Volume and mute** are available for individual rooms and for the whole group. Group commands go to the coordinator.
- Now-playing surfaces are **derived from room/group state**, never
  hand-authored - `sourcesFromHousehold` is the single guardrail (a screen
  can't claim a different source count than its rooms imply). See
  [`app/lib/src/state/model/source.dart`](../../app/lib/src/state/model/source.dart).
- A group becomes a source when `hasActiveStream` is true; reachability is presented separately.

### Colour & type

- The four inks (`ink` / `ink2` / `inkMute` / `inkFaint`) are **one base colour
  at descending alpha**, not four hand-picked hexes.
- **`inkFaint` is decorative only** - never load-bearing text. Meta/caption text
  uses `inkMute` (AA-passing).
- Two themes only: light + dark. Dark is a true dark (`#0e0e10`), not a tint.
- **Accent** is user-selectable; `accentSoft` is the accent at low alpha for
  badges/pills (pre-resolved - no runtime colour-mix).

### Accessibility

- **44 px minimum touch target** everywhere (transparent hit-slop around smaller
  glyphs is fine - keep it with `InkResponse` / min `Size`, don't shrink to the
  visible glyph).
