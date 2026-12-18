# StreamBridge UI reference handoff

This handoff was extracted from the preferred reference build to provide reusable UI guidance without requiring the full reference ZIP.

## Source-of-truth rules

- The existing StreamBridge Android project is the functional source of truth.
- The reference HTML/CSS/JavaScript is for visual and screen-hierarchy reference only.
- Keep the current native Kotlin/Jetpack Compose architecture.
- Do not migrate the target app to WebView.
- Preserve add-on handling, catalogs, library, DLNA, SSDP, streaming, rolling buffer, background service, player behavior, database, app identity and existing action contracts.

## Recommended porting steps

1. Inspect the actual current project and baseline build.
2. Compare each reference screenshot with the matching current Compose screen.
3. Use the CSS for exact colors, poster dimensions, row spacing, card treatments, navigation and bottom-sheet styling.
4. Use the reference UI script for screen hierarchy, labels, grouping and control placement.
5. Rebuild the appearance as native Compose components.
6. Bind all controls to existing StreamBridge state and callbacks.
7. Keep the reference JavaScript bridge, storage model and WebView implementation out of the target app.
8. Run navigation, action, visual and build regression tests.

The reference source calls a JavaScript bridge named `Phone`; it is not a drop-in Compose implementation.
