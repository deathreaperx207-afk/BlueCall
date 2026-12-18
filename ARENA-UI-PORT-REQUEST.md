# Arena AI task: Port the StreamBridge reference UI into native Compose

## Inputs and authority

- Target application: the existing StreamBridge Kotlin/Jetpack Compose project.
- This folder: visual reference handoff only.
- Previously attached reference screenshots in the Arena conversation are the golden-master images for Home, Discover, Library, Add-ons and Server, plus secondary screens where available.
- The current Android app is the functional source of truth. The reference app is the visual source of truth.

## Hard scope restriction

This is a UI-only port and polish task. Do not replace the app with the reference WebView/HTML implementation. Do not migrate to JavaScript, React or WebView. Recreate the reference in native Jetpack Compose.

Preserve:
- package/application identity and signing compatibility
- navigation routes and existing state/action contracts
- database schema and user data
- Nuvio/Stremio add-ons and CNCVerse integration
- catalog, metadata, search, library, collections and folder layout
- DLNA/UPnP/SSDP server, media delivery, stream resolver, HLS pipeline, rolling buffer and background service
- current player and all existing settings/actions

Do not reset data, remove features, stub working actions or add decorative non-functional controls.

## Reference screen composition

### Shared shell
- Near-black canvas (#0A0A0A).
- Shared top header: gold double-chevron brand mark, StreamBridge wordmark, search and settings controls.
- Fixed five-item bottom navigation: Home, Discover, Library, Add-ons, Server.
- Active destination uses #FFC285 and a short top indicator. Inactive icons/labels are muted grey.
- Respect system status, gesture and navigation insets.

### Home
- DLNA server status row.
- Quick pills for Movies, Series and My library.
- Featured artwork hero with dark lower gradient, uppercase gold provider eyebrow, title, year and white View details pill.
- Horizontal poster rails with section title and gold See all action.
- Poster ratio 2:3; show title and muted year/type below.

### Discover
- Discover heading.
- Search, Movies, Series and Genres filter pills.
- Dynamic catalog sections from installed add-ons.
- Provider/catalog subtitle, See all action and horizontal poster rail.
- Preserve existing search/filter/pagination behavior.

### Library
- My library heading and Edit library action.
- + Folder, All titles and Publish/TV layout controls.
- Compact rows for Movies, Series, Recently added, Favorites, Watchlist, By add-on and By genre.
- Collections section with + New.
- Preserve all current library persistence, collection and TV visibility actions.

### Add-ons
- Add-ons heading and + Add.
- CNCVerse Bridge shortcut and Manage catalogs row.
- INSTALLED · PRIORITY ORDER eyebrow.
- Compact provider cards with logo, title, version/status, description, supported media/resources and last check.
- Preserve all install, refresh, enable/disable, remove, configure, priority and catalog actions.

### Server
- DLNA / server eyebrow and Media server heading.
- Rounded status panel with dot, current state and large Start server/Stop server pill.
- Playback card with live metrics and Playback details & export.
- Published videos, Publish a link and streaming settings rows.
- Preserve server, playback, buffer, diagnostics and network controls.

### Detail/player/settings/secondary screens
Apply the same design language throughout. Do not leave old styling on secondary screens, dialogs, sheets, provider details, editors, diagnostics or settings.

## Visual tokens

Use:
- Canvas #0A0A0A
- Card #191919
- Secondary surface #1A1C20
- Hairline #212327
- Main text #FAFAF7
- Body #DADBDF
- Muted #AAAEB6
- Inactive nav #999DA6
- Main accent #FFC285
- Rare orange accent #FF7A17

Typography: Inter for primary UI, Geist Mono for uppercase technical labels/eyebrows. Do not redistribute proprietary fonts. Use restrained weights, tight display tracking and compact typography.

Shapes:
- Pill controls fully rounded.
- Posters 2:3 with about 10–12dp radius.
- Hero about 20–22dp radius.
- Cards about 16–20dp radius.
- Bottom sheets about 24dp top corners.
- Hairline borders; no heavy shadows.

Spacing should use a consistent 4dp scale. Typical narrow-phone horizontal content padding is about 18dp.

## Implementation rules

1. Inspect the actual current app and baseline build first.
2. Inspect existing Compose components, screen functions, models, navigation and callbacks.
3. Port reference styles into existing Compose components, themes and screens.
4. Bind all visible controls to actual existing callbacks/state.
5. Keep screen scroll positions and state during bottom-tab switching.
6. Use stable lazy-list keys and appropriate content types.
7. Use bounded asynchronous poster loading, correctly sized image requests, memory/disk caching and lightweight placeholders.
8. Avoid network work, parsing and bitmap decoding in Composable bodies or on the main thread.
9. Fix alignment, clipping, text wrapping, overflow and touch targets on every screen.
10. Make every bottom sheet respect system/IME insets, cap its height to available space and provide an independently scrollable content area.
11. Use short, restrained transitions only. Optimize measured causes of jank rather than merely adding/removing animations.
12. Compare screenshots at a consistent 360x780dp viewport where possible.

## Regression and delivery

Verify all existing navigation and actions, add-on management, catalog browsing, library operations, server start/stop, DLNA controls, playback and settings.

Run the build and existing tests. Produce a debug APK and release APK only where signing is configured. Provide a changed-file list, test/build results and clearly mark any physical-device tests not performed.

Do not claim on-device smoothness or Sony playback was tested unless it actually was.

## Final instruction

The current app remains the functional source of truth. This handoff is the visual source of truth. Port the look, spacing, proportions, screen hierarchy and interactions into the existing native Compose project without disturbing its backend or data.
