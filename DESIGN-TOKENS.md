# StreamBridge Reference UI Design Tokens

Visual source: the supplied xAI-inspired `DESIGN-x.ai.md` and reference application screenshots.

## Colors

- Canvas: #0A0A0A
- Card: #191919
- Secondary surface: #1A1C20
- Medium surface: #363A3F
- Hairline: #212327
- Main text: #FAFAF7
- Body text: #DADBDF
- Muted text: #AAAEB6
- Muted navigation: #999DA6
- Primary active accent: #FFC285
- Rare orange accent: #FF7A17
- Primary button text: #101010

## Typography

- Inter Regular for main text and headings.
- Geist Mono for uppercase technical eyebrows, status labels and compact metrics.
- Use restrained font weights.
- Display headings use tight negative tracking.
- Body copy remains legible and compact.
- Do not redistribute proprietary Universal Sans.

## Shapes and spacing

- 4dp base spacing system.
- Common spacing: 4, 8, 12, 16, 24, 32dp.
- Pills: fully rounded.
- Standard cards: 8–12dp radius.
- Hero artwork: approximately 20–22dp radius.
- Bottom sheets: approximately 24dp top corners.
- Hairline borders only; avoid drop shadows.

## Application shell

- Near-black canvas edge to edge.
- Shared top header with StreamBridge mark, title, search and settings.
- Five bottom destinations: Home, Discover, Library, Add-ons, Server.
- Selected tab uses #FFC285 with a short horizontal indicator.
- Unselected navigation uses muted grey.

## Media presentation

- Poster cards use 2:3 artwork.
- Posters fill their image bounds without padded outer cards.
- Catalog rows are horizontal poster rails.
- Section headings align with content edges.
- Metadata is muted and visually secondary.
- Hero imagery uses a dark lower gradient for text contrast.
- Use stable poster dimensions before artwork loads.

## Interaction

- Buttons and filter chips use pill geometry.
- Selected pills use an off-white fill and near-black text.
- Standard controls use dark surfaces.
- Use subtle, short transitions only.
- Avoid heavy blur, shadows, saturated gradients and unnecessary animation.

## Layout

- Consistent horizontal content padding, approximately 18dp on narrow phones.
- Respect status/navigation/gesture insets.
- Long bottom sheets must have a capped height and independently scrolling content.
- Align icons, titles, labels, chevrons and divider edges consistently.
