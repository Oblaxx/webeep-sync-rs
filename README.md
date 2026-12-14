# WeBeep Sync (Rust)

> **Versione modificata e non ufficiale.** Riscrittura in Rust di
> [WeBeep Sync](https://github.com/toto04/webeep-sync) di Tommaso Morganti,
> realizzata da Oblaxx a dicembre 2026. Non è affiliata all'autore originale,
> a PoliNetwork né al Politecnico di Milano. Licenza GPL-3.0.

A native Rust rewrite of [WeBeep Sync](https://github.com/toto04/webeep-sync): it keeps the
files of your WeBeep (Politecnico di Milano Moodle) courses synced in a local folder, with
autosync in background, notifications, a tray icon, and Italian/English UI.

- **Native:** Slint UI with the Material 3 style, OS web view for the PoliMi SSO login, no
  Electron. The macOS app is ~20 MB (11 MB `.dmg`).
- **Drop-in:** reads and writes the same `store.json` in the same place
  (`~/Library/Application Support/WeBeep Sync`, `%APPDATA%\WeBeep Sync`,
  `~/.config/WeBeep Sync`), and produces the same folder layout as the original.

## Layout

| Path | What |
|---|---|
| `crates/webeep-core` | Engine: Moodle client, sync, store, i18n. No UI or OS dependencies |
| `crates/webeep-sync` | Desktop app: Slint UI (`ui/`), login web view, tray, keychain, notifications |
| `packaging/` | macOS `.app`/`.dmg`, Windows installer (Inno Setup), Linux `.deb`/`.rpm`/desktop files |
| `.github/workflows` | CI on macOS/Windows/Linux, release builds |
| `PORTING.md` | Parity contract, divergences, verification |

## Build

```bash
cargo run -p webeep-sync -- --dev          # run from source, logs to the terminal
cargo test --workspace                     # unit, integration and parity tests
packaging/macos/build-app.sh               # target/macos/WeBeep Sync.app + .dmg
```

Windows: `pwsh packaging/windows/build.ps1` (Rust MSVC toolchain + Inno Setup 6).
Linux: see the dependency list at the top of `packaging/linux/build.sh`.

## Command line

- `--dev`: log to stderr, don't register a login item.
- `--log=NONE|WARN|INFO|DEBUG`: log level (default INFO).
- `--tray-only`: start in the tray without a window (used by launch at login).

## Test hooks (environment)

| Variable | Effect |
|---|---|
| `WEBEEP_SYNC_DATA_DIR` | Use another data folder |
| `WEBEEP_SYNC_BASE_URL` | Talk to another Moodle server (e.g. a mock) |
| `WEBEEP_SYNC_LOGIN_ENTRY` | Start the login window at another URL |
| `WEBEEP_SYNC_LOGIN_TRACE` | Print login-window navigations (host and path only) |
| `WEBEEP_SYNC_TOKEN_STORE=file` | Keep the token in the data folder instead of the OS keychain |
| `WEBEEP_SYNC_DEMO`, `WEBEEP_SYNC_SCREENSHOT` | Fill the UI with sample data / save a screenshot and quit |

## License

GPL-3.0, like the original. Material icons © Google, Apache-2.0.
