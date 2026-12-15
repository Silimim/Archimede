# Archimede

Dashboard desktop (Windows e Linux, poi macOS) che riunisce i tuoi progetti git/GitHub/Docker,
li tratta come **sistemi a microservizi** e ti permette di agire su di essi per livello —
gruppo, progetto, servizio — con la gestione degli errori al centro e l'analisi dei fallimenti
affidata ad Antigravity CLI in modalità headless.

> Versione **1.0** per Windows e Linux: discovery dei progetti, canvas a bolle, operazioni git
> (fetch, pull fast-forward, cambio branch multi-servizio con stash e rollback) e Docker
> (build e push) con log in diretta, errori classificati e report, analisi e fix con
> Antigravity, CI e pull request di GitHub. macOS arriva con la
> [Fase 8](docs/ARCHIMEDE.md#16-roadmap).

- **Usare Archimede**: [guida rapida](docs/GUIDA.md) (installazione, primo avvio, scorciatoie).
- **Scaricare**: pagina [Releases](https://github.com/Silimim/Archimede/releases) — Windows
  (NSIS, MSI), Ubuntu 24.04 (`.deb`, AppImage), Fedora (`.rpm`).
- **Pubblicare una versione**: [docs/RELEASE.md](docs/RELEASE.md).

## Stack

Tauri 2 · Rust (edition 2024) · Svelte 5 (runes) · TypeScript · Vite · SQLite · tauri-specta.
Dettagli e motivazioni nel [documento di progetto](docs/ARCHIMEDE.md).

## Requisiti

- [Rust](https://rustup.rs) (la versione viene installata automaticamente da `rust-toolchain.toml`)
- Node.js 22 o superiore
- **Windows**: Visual Studio Build Tools con il carico di lavoro "Sviluppo di applicazioni
  desktop con C++", WebView2 (già presente su Windows 10/11 aggiornati)
- **Linux**: WebKitGTK 4.1 e dipendenze di Tauri, ad esempio su Ubuntu/Debian:

  ```sh
  sudo apt install build-essential file patchelf libwebkit2gtk-4.1-dev \
    libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev
  ```

## Avvio rapido

```sh
npm install
npm run dev      # avvia l'app in sviluppo
npm run build    # crea gli installer in target/release/bundle/
```

Verifica completa (lint, tipi, test UI e Rust): `npm run verify`.

Test end-to-end dell'app vera con WebDriver (`tauri-driver`):

```sh
cargo install tauri-driver --version 2.2.0 --locked
npm run e2e                  # Windows: scarica msedgedriver della versione di WebView2
xvfb-run npm run e2e         # Linux senza display (serve webkit2gtk-driver)
```

## Struttura

```
crates/archimede-core   dominio, persistenza, motore operazioni (senza Tauri)
crates/archimede-app    shell desktop Tauri 2 e comandi IPC
ui/                     interfaccia Svelte 5 + Vite
e2e/                    test end-to-end (WebdriverIO + tauri-driver)
scripts/                build con retry, changelog, configurazione di release, msedgedriver
docs/ARCHIMEDE.md       specifica e roadmap
```

## Dati locali

Archimede salva configurazione e dati nelle cartelle standard del sistema operativo
(su Windows `%APPDATA%\Archimede\config` e `%LOCALAPPDATA%\Archimede\data`, su Linux
`~/.config/archimede` e `~/.local/share/archimede`). La variabile `ARCHIMEDE_HOME` permette di
spostare tutto in un'unica cartella (anche i dati della webview). Nessuna telemetria.

## Licenza

A scelta, [MIT](LICENSE-MIT) oppure [Apache 2.0](LICENSE-APACHE).
Salvo diversa indicazione, ogni contributo inviato per l'inclusione in Archimede è concesso
con la stessa doppia licenza, senza termini o condizioni aggiuntivi.
