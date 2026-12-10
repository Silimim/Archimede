# Archimede

Dashboard desktop (Windows + Linux, poi macOS) per progetti git/GitHub/Docker trattati come
microservizi, con gestione errori al centro e analisi AI tramite Antigravity CLI headless.

- Specifica completa e roadmap: [docs/ARCHIMEDE.md](docs/ARCHIMEDE.md) — leggerla prima di iniziare qualsiasi lavoro.
- Stack confermato: Tauri 2 + Rust (Tokio) + Svelte 5 (runes) + TypeScript + Vite.
- `archimede-core` non deve dipendere da Tauri.
- Principio: "API per leggere lo stato, CLI per agire" (gix/bollard in lettura, `git`/`docker` CLI per le azioni).
- Mai comandi costruiti come stringhe di shell: sempre programma + array di argomenti.
- Frontend: animare solo `transform`/`opacity`; blur live solo su pochi pannelli grandi (vedi §12).
- Lingua: documentazione e UI in italiano (i18n predisposto per l'inglese).
