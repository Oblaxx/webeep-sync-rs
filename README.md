<div align="center">
    <img src="./.github/resources/title.svg" width="512" alt="WeBeep Sync (Rust)" />
</div>

<br />

<div align="center">
    <a href="https://github.com/Oblaxx/webeep-sync-rs/releases/latest/download/WeBeep.Sync.macOS-x64.dmg">
        <img src="./.github/resources/dflogos/macOS-intel.svg" alt="Download per macOS Intel" />
    </a>
    <a href="https://github.com/Oblaxx/webeep-sync-rs/releases/latest/download/WeBeep.Sync.macOS-arm64.dmg">
        <img src="./.github/resources/dflogos/macOS-m1.svg" alt="Download per macOS Apple Silicon" />
    </a>
    <a href="https://github.com/Oblaxx/webeep-sync-rs/releases/latest/download/WeBeep.Sync.Windows.Setup.zip">
        <img src="./.github/resources/dflogos/windows.svg" alt="Download per Windows" />
    </a>
    <a href="https://github.com/Oblaxx/webeep-sync-rs/releases/latest/download/webeep-sync-debian.deb">
        <img src="./.github/resources/dflogos/debian.svg" alt="Download per Debian / Ubuntu" />
    </a>
    <a href="https://github.com/Oblaxx/webeep-sync-rs/releases/latest/download/webeep-sync-redhat.rpm">
        <img src="./.github/resources/dflogos/redhat.svg" alt="Download per Fedora / RHEL" />
    </a>
</div>

<p align="center">
    <a href="https://github.com/Oblaxx/webeep-sync-rs/releases/latest/download/WeBeep-Sync-Windows-x86_64-portable.zip">Windows Portable (.zip)</a> ·
    <a href="https://github.com/Oblaxx/webeep-sync-rs/releases/latest/download/webeep-sync-linux-x86_64.tar.gz">Linux (.tar.gz)</a> ·
    <a href="https://github.com/Oblaxx/webeep-sync-rs/releases/latest">Tutte le release</a>
</p>

### Italiano

Mantiene sincronizzati in una cartella locale i file dei tuoi corsi su **WeBeep** (il Moodle del Politecnico di Milano), con sincronizzazione automatica in background, notifiche, icona nella barra di sistema e interfaccia in italiano/inglese.

- **Nativa e leggera:** scritta in Rust con interfaccia Slint Material 3 e web view di sistema per il login SSO PoliMi — niente Electron e consumi ridotti in background.
- **Compatibile (drop-in):** usa lo stesso `store.json` e la stessa struttura di cartelle dell'app originale.
- **Multipiattaforma:** macOS (Apple Silicon e Intel), Windows 10+ e Linux (`.deb`, `.rpm`, `.tar.gz`).

### English

Keeps the files of your **WeBeep** (Politecnico di Milano Moodle) courses synced in a local folder, with background autosync, notifications, a system tray icon, and an Italian/English UI.

- **Native and lightweight:** written in Rust with a Slint Material 3 UI and the OS web view for PoliMi SSO login — no Electron and low background memory usage.
- **Drop-in compatible:** uses the same `store.json` and folder layout as the original app.
- **Cross-platform:** macOS (Apple Silicon and Intel), Windows 10+, and Linux (`.deb`, `.rpm`, `.tar.gz`).

<div align="center">
    <img src="./.github/resources/screen.png" width="760" alt="WeBeep Sync screenshot" />
</div>

## Compilazione

```bash
cargo run -p webeep-sync -- --dev    # avvia dai sorgenti con log sul terminale
cargo test --workspace               # esegue tutti i test
```

Pacchetti di rilascio:
- **macOS:** `packaging/macos/build-app.sh` (`--target aarch64-apple-darwin` / `--target x86_64-apple-darwin`)
- **Windows:** `pwsh packaging/windows/build.ps1` (Rust MSVC + Inno Setup 6)
- **Linux:** `packaging/linux/build.sh` (dipendenze indicate nell'intestazione dello script)

<details>
<summary>Dettagli per sviluppatori (struttura, CLI, variabili d'ambiente)</summary>

### Struttura

| Percorso | Contenuto |
|---|---|
| `crates/webeep-core` | Motore: client Moodle, sincronizzazione, `store.json`, i18n |
| `crates/webeep-sync` | App desktop: UI Slint (`ui/`), web view di login, tray, portachiavi, notifiche |
| `packaging/` | Script di pacchettizzazione per macOS, Windows e Linux |
| `.github/workflows` | CI e workflow di rilascio per tutte le piattaforme |
| `PORTING.md` | Contratto di parità, divergenze e verifiche |

### Riga di comando

- `--dev`: log su `stderr`, non modifica l'avvio automatico al login.
- `--log=NONE|WARN|INFO|DEBUG`: livello di log (predefinito `INFO`).
- `--tray-only`: avvia nella barra di sistema senza mostrare la finestra.

### Variabili d'ambiente di test

| Variabile | Effetto |
|---|---|
| `WEBEEP_SYNC_DATA_DIR` | Cartella dati alternativa |
| `WEBEEP_SYNC_BASE_URL` | Server Moodle alternativo (es. mock) |
| `WEBEEP_SYNC_LOGIN_ENTRY` | URL iniziale della finestra di login |
| `WEBEEP_SYNC_LOGIN_TRACE` | Stampa le navigazioni di login (solo host e percorso) |
| `WEBEEP_SYNC_TOKEN_STORE=file` | Salva il token nella cartella dati invece del portachiavi |
| `WEBEEP_SYNC_DEMO`, `WEBEEP_SYNC_SCREENSHOT` | Popola la UI con dati di esempio / salva uno screenshot ed esce |

</details>

## Crediti

- Sviluppato in Rust da **Oblaxx** & **SuleMareVientu**.
- Idea e progetto originale di **Tommaso Morganti**: [toto04/webeep-sync](https://github.com/toto04/webeep-sync).

## Licenza

[GPL-3.0](LICENSE), Icone Material © Google (Apache-2.0).
