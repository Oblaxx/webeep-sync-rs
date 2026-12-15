# Porting notes: WeBeep Sync (Electron/TypeScript) → Rust

Source: <https://github.com/toto04/webeep-sync> v1.0.3 (Electron 29, React, got, lowdb).
Target: a native Rust desktop app. Slint (Material 3 style) for the UI, the OS web view
(WKWebView / WebView2 / WebKitGTK through `wry`) for the SSO login, no Electron and no
bundled browser.

## Parity contract

- **End state: A, full replacement.** One Rust binary replaces the Electron app; nothing
  from the JS code base remains. No bindings.
- **Unit of parity:** what a user can observe:
  - the files written to the download folder (paths, names, contents, mtimes)
  - `store.json` (same file, same location, same keys)
  - the Moodle web-service calls made
  - the UI states and texts (it/en)
  - notifications, tray and autosync behaviour
- **Acceptable differences:** visual design (Material 3 instead of the custom CSS), log
  wording, timing of UI refreshes (progress is polled every 100 ms instead of 20 ms), map
  key order inside `store.json`.
- **Measured by:** a differential corpus against the original TypeScript logic, mock-server
  integration tests, and end-to-end runs of the real app (see Verification).

## Item correspondence

| Original | Rust |
|---|---|
| `src/util.ts` (`sanitizePath`, `formatSize`, `breakableString`, enums) | `webeep-core/src/util.rs`, `events.rs` |
| `path.join/extname/basename` (Node) | `webeep-core/src/paths.rs`, a statement-level port of `path.posix` |
| `modules/moodle.ts` `getFileInfos` | `webeep-core/src/files.rs` (`build_file_infos`) |
| `modules/moodle.ts` (`MoodleClient`) | `webeep-core/src/moodle.rs` |
| `modules/download.ts` | `webeep-core/src/download.rs` |
| `modules/store.ts` (lowdb) | `webeep-core/src/store.rs` |
| `modules/login.ts` (token, window) | `webeep-core/src/login.rs` + `webeep-sync/src/login_window.rs` |
| `modules/i18next.ts` + `static/locales` | `webeep-core/src/i18n.rs` + `webeep-core/locales` (same JSON files) |
| notification logic in `index.ts` | `webeep-core/src/notify.rs` + `webeep-sync/src/ui.rs` |
| `modules/tray.ts` | `webeep-sync/src/tray.rs` |
| `modules/window.ts`, IPC handlers in `index.ts` | `webeep-sync/src/ui.rs` |
| `modules/logger.ts` | `webeep-sync/src/logging.rs` |
| React views (`client/`) | `webeep-sync/ui/app.slint`, `theme.slint`, view logic in `view.rs` |
| `SyncProgress.tsx` state machine | `view.rs` (`SyncView::panel`, fall-throughs kept) |
| `requestSingleInstanceLock` | `webeep-sync/src/instance.rs` |
| `safeStorage` token file | `webeep-sync/src/token_store.rs` (OS keychain) |
| `setLoginItemSettings` | `desktop.rs` (`auto-launch`) |
| `powerSaveBlocker` | `desktop.rs` (`keepawake`) |
| `forge.config.js` makers | `packaging/{macos,windows,linux}` + `.github/workflows/release.yml` |

## Quirks kept intact

- **`toFixed(1)` rounding:** exact ties round up (`1250 B` → `1.3kB`). Rust's formatter
  rounds to even, so `.25`/`.75` are handled by hand.
- **Folder layout:**
  - sections whose name contains "material" get no folder
  - single-file `resource` modules take the module name
  - duplicates are numbered ` (1)`, ` (2)` with the original's slicing
  - `..`/`.` segments are normalised like Node
- **Change detection** compares `mtime` in milliseconds/1000 against `timemodified`, and
  the size unless the server reports 0.
- **Download URLs:** `token` is merged into the existing query string (got 12
  `searchParams` semantics), so `?forcedownload=1` is kept.
- **Download order:** files are taken off the *end* of the list, N chains in parallel. A
  404 is skipped and its file removed. When a folder is in the way, it is removed and the
  file requeued, and that chain ends.
- **Stop:** a stop during an in-flight download ends with `Stopped` and no new-files list.
  A stop between files still emits the list.
- **Autosync** never runs before the first successful sync (`lastSynced` must exist).
- **Notification polling** only starts if a token existed at launch (a fresh login
  doesn't start it until restart, but opening the notification panel fetches).
- **i18next default escaping:** interpolated file and course names in OS notifications
  are HTML-escaped (`&` → `&amp;`), exactly as the original showed them.
- **Login:**
  - an expired token re-opens the login window and retries the call
  - closing the window logs out
  - concurrent callers share one window
- **New-files notification:** the title counts the last batch, the body describes
  everything accumulated in background.
- **Reopened window:** a window reopened after closing starts fresh and shows "N new files
  downloaded in background".

## Intended divergences

1. **No self-updater.** Electron's Squirrel/`update.electronjs.org` feed doesn't exist for a
   native binary. The `automaticUpdates` setting is kept in `store.json` but hidden in
   the UI. *Follow-up:* GitHub-releases update check.
2. **Token storage.** The token is in the OS credential store instead of a
   `safeStorage`-encrypted file. The old encrypted file can't be decrypted outside Electron,
   so users log in once after upgrading. Settings and course choices carry over (same
   `store.json`).
3. **Login entry URL** uses `https://` directly (the original started on `http://`). macOS
   ATS blocks plain-http loads in WKWebView, and the server redirects to https anyway.
4. **Corrupt `store.json`.** It is moved to `store.json.corrupt` and defaults are used. The
   original failed to start.
5. **Path traversal.** `..` segments coming from server data are dropped when building OS
   paths (`paths::to_os_relative`), so a file can never land outside the download folder.
6. **Notification body.** There is no HTML view, so the post is shown as Slint styled text
   and pictures (`post_text.rs`). What is kept from the original: only the forum post
   without the author picture and the links under the message, clickable links, bold,
   italic, underline, strikethrough, colours, lists and pictures. Tables become rows of
   text, headings become bold, and black, white and grey text colours follow the theme.
7. **Notification click.** A click on a message notification opens that message, as in the
   original. A click on the "new files" notification doesn't focus the app.
8. **Windows chrome.** Native window decorations replace the custom frameless headbar.
9. **Tray icon on Windows/Linux** is the original `tray@2x.png`, same as macOS.

## Follow-ups (not done, on purpose)

- Start notification polling after a fresh login (original bug, kept).
- Escape-free interpolation for notification text (original bug, kept).
- Self-updater (see divergence 1).
- Launch-at-login on Linux (the original made it a no-op; `auto-launch` supports it).
- Signed and notarized release pipeline (needs Apple Developer ID secrets).

## Verification

Run on macOS 27 (arm64), Rust 1.100.1:

- `cargo fmt --all --check`: clean.
- `cargo clippy --workspace --all-targets` at the workspace lint level: no warnings.
- `cargo test --workspace`: **49 passed, 1 ignored** (Keychain test, run separately below).
  - 30 core unit tests.
  - 11 mock-server integration tests (`tests/sync.rs`): full sync, re-sync, changed files,
    unsynced courses, expired token with relogin, aborted login, 503 server, stop
    mid-download, unwritable folder, notifications, rename.
  - 7 app unit tests.
  - 1 parity test.
- **Differential parity:** `tests/parity/reference.mjs` runs the original TypeScript logic
  (types stripped) on Node with the real `path` module over a generated corpus.
  **1,710 inputs compared (1,349 expected files), 0 differences.**
  - Inputs: `getFileInfos`, `sanitizePath`, `formatSize`, `getDefaultName`,
    `readableTime`, `path.join/extname/basename`.
  - The corpus includes the JS traps: `toFixed` ties, dot-files, `..`, UTF-8 names,
    duplicate names, Windows-invalid characters.
- `cargo test -p webeep-sync -- --ignored keyring`: Keychain round trip passed on the real
  macOS Keychain (test service name, cleaned up).
- **End to end on this Mac** with the release `.app`, against a local mock Moodle server:
  - autosync fired on schedule and downloaded 4 files into the original layout with server
    mtimes
  - `lastSynced`, courses and sent notifications were persisted
  - a second sync downloaded nothing
  - a second launch focused the first instance
  - an expired token opened exactly one login window (two concurrent callers); the
    WKWebView child captured the `moodlemobile://` token from a 302/303 chain and from a JS
    navigation, and the calls retried
- **Real clicks** (computer use):
  - Sync, View files, rename (valid, invalid with the original's message, cancel)
  - course tick and autosync switch, both persisted
  - Settings: language → English and theme → light, applied live
  - notifications popover → detail, which called `core_message_mark_notification_read`
  - window close → background (Dock icon hidden)
  - tray menu: toggle autosync, Open app, Quit
- **Real WeBeep SSO:** the login window follows `webeep.polimi.it → shibidp.polimi.it →
  aunicalogin.polimi.it`. A real PoliMi login wasn't performed (needs credentials).
- **Windows:** `cargo check -p webeep-sync --target x86_64-pc-windows-msvc` passes on a copy
  of the workspace with reqwest's `native-tls` (the default rustls backend needs an MSVC C
  toolchain for `aws-lc-sys`). Not built or run on Windows: covered by
  `.github/workflows/ci.yml` and `release.yml`, which haven't run yet.
- **Linux:** not compiled here (GTK/WebKitGTK system libraries are Linux-only). Covered by
  the CI workflow, which hasn't run yet.
