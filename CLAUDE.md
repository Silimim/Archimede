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

## Struttura

- `crates/archimede-core` — libreria senza Tauri: percorsi (`paths`), logging (`logging`),
  SQLite + migrazioni (`store`, script in `store/sql/NNNN_nome.sql`), modello di dominio
  (`model`: albero, health, git, Docker, override), discovery (`discovery`: scansione,
  regole R1–R4, `archimede.toml`, watcher, `Workspace` che tiene stato e cache), adapter in
  lettura (`adapters/git` con gix, `adapters/github`), rilevamento strumenti (`tools`: git,
  docker, agy, gh nel PATH e stato del daemon Docker senza avviare processi); scheletri
  `engine`, `process`, `errors`.
- `crates/archimede-app` — shell Tauri 2: comandi IPC in `src/commands.rs`, eventi verso la
  UI in `src/events.rs` (`tree_changed`, `node_health_changed`), capability in
  `capabilities/`, configurazione in `tauri.conf.json`. `tauri.windows.conf.json` è un merge
  patch JSON: ripete **tutta** la finestra principale con `transparent: true` (serve a Mica,
  applicato da `src/window_effects.rs`); se cambi la finestra in `tauri.conf.json`, aggiornala
  anche lì.
- `ui/` — Svelte 5 + Vite + TS (SPA). `ui/src/lib/bindings.ts` è **generato** da tauri-specta.
  In `ui/src/lib/`:
  - `glass/` — design system: token e temi (`tokens.css`), font locali (`fonts.css`), aurora e
    texture del finto vetro (`aurora.ts`), tier (`tier.ts` logica pura, `runtime.svelte.ts`
    rilevamento + misura dei frame + Mica), azione `surface` (slot di blur live, max 4),
    componenti base (GlassPanel, Button, Dialog, Menu, tooltip, StateBadge, HealthRing).
  - `canvas/` — costellazione: `FrameLoop` (l'unico rAF, si ferma da solo), simulazione
    d3-force in un Web Worker (`sim.worker.ts`), scena e layout puri, `Constellation.svelte`.
  - `stores/` — stato con runes (`*.svelte.ts`): impostazioni, navigazione, workspace (IPC o
    dati demo), strumenti, UI. `actions/` — catalogo del menu contestuale §6.2 e palette.
  - `components/` — finestra (§6.1): barra, inspector, dock, palette, dialog, onboarding.
  - `i18n/` — `it.ts` definisce le chiavi, `en.ts` è parziale (ricade sull'italiano).
  - `demo.ts` — dati di esempio per `npm run dev:ui` (senza IPC) e stress test a 300 bolle.
- `package.json` sta alla radice (così la CLI di Tauri trova sia `ui/` sia il crate app).

## Comandi di sviluppo

Prerequisiti: Rust (versione fissata in `rust-toolchain.toml`), Node ≥ 22; su Windows i
Build Tools MSVC e WebView2, su Linux WebKitGTK 4.1 (vedi `.github/workflows/ci.yml`).

```sh
npm install              # dipendenze UI e CLI di Tauri
npm run dev              # app in sviluppo (Vite + Tauri, hot reload)
npm run dev:ui           # solo UI nel browser (l'IPC non è disponibile)
npm run build            # bundle installabili in target/release/bundle/
npm run lint             # ESLint + Prettier (check)
npm run check            # svelte-check (tipi TS/Svelte)
npm test                 # Vitest
npm run check:rust       # cargo fmt --check + clippy -D warnings
npm run test:rust        # cargo test --workspace
npm run verify           # tutto quanto sopra (tranne la build)
npm run bindings         # rigenera ui/src/lib/bindings.ts
cargo bench -p archimede-core --bench scan   # benchmark scansione (100 repo)
npm run format           # Prettier + cargo fmt
```

## Convenzioni

- Nuovo comando IPC: funzione `#[tauri::command]` in `commands.rs`, aggiunta a
  `collect_commands!` in `lib.rs`, al manifest in `build.rs` e al permesso
  `allow-<comando>` in `capabilities/default.json`; poi `npm run bindings` e commit del file
  generato (la CI fallisce se non è aggiornato).
- Tipi esposti alla UI: `#[derive(Serialize, specta::Type)]` con `#[serde(rename_all = "camelCase")]`.
- Errori verso la UI: `CommandError { code, message }` con codici stabili (§8.3).
- ID dei nodi: percorsi normalizzati (`discovery::pathkey`), stabili tra scansioni e riavvii;
  gli override sono indicizzati così e non vengono mai cancellati se orfani (§5).
- Migrazioni: mai modificare una migrazione già pubblicata, aggiungerne una nuova con
  versione successiva in `store/migrations.rs`.
- Dati in `ARCHIMEDE_HOME` se impostata (sviluppo/test), altrimenti cartelle standard
  dell'OS; livello di log con `ARCHIMEDE_LOG` (es. `debug`).
- UI: stili solo da CSS o direttive `style:` (la CSP di produzione vieta stili inline
  generati e URL `blob:`; le texture sono `data:`). Servizi nella UI con chiave
  `serviceKey(id)` (`svc:` + id): un progetto `auto_single` ha lo stesso id del suo servizio;
  verso l'IPC si usa sempre `coreId(ref)`.
- `Spring.set()` rifiuta la promessa quando un'animazione viene interrotta: avvolgerla in
  `settle()` (`glass/motion.ts`).
- Strumenti di sviluppo: playground del design system su `#/playground` (solo `npm run dev`,
  escluso dal bundle), overlay FPS con `Ctrl+Maiusc+P`, stress test e tier forzati dalla
  palette (`Ctrl+K`). Con Mica attivo WebView2 non applica `backdrop-filter`: i pannelli
  passano al finto vetro (Mica è quindi opzionale, spento di default).
- specta/tauri-specta sono in RC: versioni bloccate con `=` nel `Cargo.toml` del workspace.
