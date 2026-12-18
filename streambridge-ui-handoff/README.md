# StreamBridge Arena UI Handoff

This directory contains the source assets needed to reproduce the StreamBridge reference UI in the existing native Jetpack Compose application.

## Source-of-truth rules

- The existing StreamBridge Android project is the functional source of truth.
- The reference HTML, CSS and JavaScript are visual/structural references only.
- Do not replace the current Jetpack Compose architecture with a WebView.
- Preserve add-on handling, catalogs, library, DLNA, SSDP, streaming, rolling buffer, background service, player behavior, database, app identity and existing action contracts.
- Use the supplied reference screenshots from the Arena conversation as visual golden masters.

## Files

- `streambridge-reference.css`: reference visual styles and dimensions.
- `reference-ui.js`: reference screen composition and hierarchy.
- `reference-original-app.html`: original HTML shell.
- `DESIGN-x.ai.md`: design tokens and component guidelines.
- `UI-PORTING-NOTES.md`: native Compose porting instructions.
- `ARENA-UPLOAD-GUIDE.md`: recommended handoff order and restrictions.

## Important

The reference implementation is HTML/CSS/JavaScript and calls a JavaScript bridge named `Phone`. It is not a drop-in replacement for Compose. Port its appearance and screen structure into the current Kotlin UI, binding all visible actions to the existing app state and callbacks.

This is a UI handoff, not a complete Android application. It contains no signing keys, credentials, backend binaries or full application source.
