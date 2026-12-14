# Archimede

Dashboard desktop (Windows e Linux, poi macOS) che riunisce i tuoi progetti git/GitHub/Docker,
li tratta come **sistemi a microservizi** e ti permette di agire su di essi per livello —
gruppo, progetto, servizio — con la gestione degli errori al centro e l'analisi dei fallimenti
affidata ad Antigravity CLI in modalità headless.

> Stato: **Fase 3 — Operation Engine, errori e git**. Discovery dei progetti, canvas a bolle e
> operazioni git (fetch, pull fast-forward, cambio branch multi-servizio con stash e rollback)
> con log in diretta, errori classificati e report; Docker e Antigravity arrivano con le fasi
> successive della [roadmap](docs/ARCHIMEDE.md#16-roadmap).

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

## Struttura

```
crates/archimede-core   dominio, persistenza, motore operazioni (senza Tauri)
crates/archimede-app    shell desktop Tauri 2 e comandi IPC
ui/                     interfaccia Svelte 5 + Vite
docs/ARCHIMEDE.md       specifica e roadmap
```

## Dati locali

Archimede salva configurazione e dati nelle cartelle standard del sistema operativo
(su Windows `%APPDATA%\Archimede\config` e `%LOCALAPPDATA%\Archimede\data`, su Linux
`~/.config/archimede` e `~/.local/share/archimede`). La variabile `ARCHIMEDE_HOME` permette di
spostare tutto in un'unica cartella. Nessuna telemetria.
