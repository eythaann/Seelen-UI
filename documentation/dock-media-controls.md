# Dock preview media controls

Click the dock media card to open the media popup. Its transport buttons remain independent click targets.

Dock window previews can control media independently of live/native thumbnails. Open an existing grouped preview, or
right-click any running dock item and choose **Window preview and media controls**, including single-window apps. The
dock's media item and the media popup use the same transport component and Windows command dispatch.

Automatic selection uses an exact, case-insensitive AppUserModelID match, then an executable filename match. It never
selects an unrelated system-default player or guesses from a window title. Windows identifies an app, not a particular
browser tab/window; use the source selector when identities are ambiguous. Previous/play-pause/next/seek availability
comes from Windows and updates with the session. Unsupported/missing sessions return errors. Pending controls block
repeat clicks; an eight-second timeout reports failure without retrying or claiming cancellation. Switching sources
discards feedback from an older source.

## Checks

```text
npm test
npm run type-check
npm run build:ui
cargo test -p seelen-core --features gen-binds --locked
cargo clippy --locked --all-targets -- -D warnings
```

Regenerate the core bindings and package after changing media types or commands. Automated tests cover source matching,
pending commands, timeouts, and replies from earlier sources without sending any playback commands. Manual scenarios
cover multiple players, ambiguous browser sources, unsupported controls, closing or switching sources during a pending
command, and opening a single-window preview from the context menu.

Media controls remain available with live DWM thumbnails or the performance mode's snapshot fallback. Hover and click
previews follow the shared widget dismissal/focus behavior; media buttons do not activate the source window.
