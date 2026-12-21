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
  docker, agy, gh nel PATH e stato del daemon Docker senza avviare processi).
  Fase 3: `errors` (tassonomia §8.3, parser git con fixture reali in `tests/fixtures/git`,
  ErrorReport Markdown §8.6), `process` (runner tokio + process-wrap: Job Object/process
  group, streaming a righe, timeout, terminazione dell'albero), `logs` (ring buffer + file
  per step in `<data>/runs/<jobId>/`, compressione, redazione dei segreti §8.5, retention),
  `adapters/git/cli.rs` (azioni via CLI `git` con ambiente non interattivo) e `engine`:
  modello Job/Step (`model`), configurazione `[engine]` di `config.toml` (`config`),
  journal SQLite scritto prima di ogni transizione (`journal`, migrazione `0003_jobs`),
  preflight e piano (`plan`), operazioni git (`git_ops`), scheduler DAG con semafori per
  risorsa, retry, politiche, rollback e isolamento dei panic (`runner`). `Engine` è la
  facciata: `plan`/`start`/`cancel`, log in diretta, report, errori aperti; i servizi li
  risolve il `Workspace` (`ServiceResolver`), che a sua volta colora le bolle con
  l'overlay delle operazioni (`set_operations`).
  Fase 4 (Docker): `adapters/docker` (bollard solo in lettura: daemon, immagini locali,
  spazio; CLI `docker`/buildx per le azioni; `reference` per nomi e tag D2, `credentials`
  controlla la presenza delle credenziali nel docker config senza leggerne i valori,
  `settings` precedenza UI > `archimede.toml` > automatico e segreti nel keyring via
  `SecretStore`, `dag` dipendenze tra immagini da compose e `FROM`), `errors/docker.rs`
  (parser BuildKit/registry con fixture reali in `tests/fixtures/docker`, rigenerabili con
  `genera.sh`), impostazioni per progetto nella migrazione `0004_docker`
  (`Workspace::docker_config`/`set_docker_settings`), `engine/docker_plan.rs` (preflight
  §8.2 e piano: build e push come step distinti, il push dipende dalla sua build, le build
  dalle immagini da cui partono) e `engine/docker_ops.rs` (argomenti di `buildx build` e
  `push`; i build arg segreti passano come variabili d'ambiente del processo, mai negli
  argomenti, e sono oscurati nei log). Lock del repository: git esclusivo, build condiviso.
  Commit e push (§7.2.1): `Operation::Push { commit }` aggiunge lo step `GitCommit` prima del
  push (`git_ops.rs`); il preflight legge i file da committare con gix
  (`inspect::working_changes`, anche i non tracciati) e li mette in `ServicePlan.commit`.
  Il messaggio generato dall'AI non è un job: `Engine::ai_commit_message`
  (`engine/commit_message.rs`) mette diff redatto e limitato nel prompt, vieta ogni azione
  ad agy e usa il modello scelto o il più leggero (`adapters::ai::light_model`).
  Fase 5 (AI, §9): `adapters/ai` (trait `AiProvider`; `AntigravityProvider` con argomenti di
  `agy`, regole di permesso in `--settings`, stato via `--version`/`login --status`/`models`;
  `stream.rs` parser dello stream JSON; `prompt.rs` template §9.3 e schema della diagnosi),
  sessioni salvate in `ai_sessions` (migrazione `0005_ai`, `engine/ai_session.rs`, id = id del
  job), `engine/ai_plan.rs` (richieste e preflight) ed `engine/ai_ops.rs` (analisi con
  verifica git prima/dopo, fix su `archimede/fix-<jobId>` con commit automatico, scarta senza
  residui). Le sessioni sono step con `Resource::Ai` (semaforo 1, mai ritentate, non aprono
  errori); i servizi coinvolti vanno in `analyzing`. Test con un `agy` finto
  (`tests/fixtures/ai/fake-agy.mjs`, eseguito con Node) in `tests/ai_engine.rs`.
  Fase 6 (GitHub, §10): `adapters/github` (`api.rs` client octocrab solo `GET` con cache ETag,
  redirect dello stesso host, classificazione degli errori e lettura dei limiti; `auth.rs`
  token da `gh auth token` o dal keyring; `model.rs` tipi API e stato per la UI;
  `monitor.rs` polling adattivo dei soli servizi a schermo con la finestra attiva, pausa su
  `GH_RATE_LIMIT`, eventi `CiFailed`/`CiRecovered`). Un run fallito diventa un job con uno
  step `GithubCi` (`engine/github_ops.rs`: log dei job falliti, errore `GH_CI_FAILED` nello
  slot `github_ci`), importato una volta sola (migrazione `0006_github`). Test con risposte
  registrate e anonimizzate (`tests/fixtures/github`, wiremock) in `tests/github.rs`; verifica
  in sola lettura su repository reali con `cargo run -p archimede-core --example
  github_probe -- <cartella>`.
- `crates/archimede-app` — shell Tauri 2: comandi IPC in `src/commands.rs` (tra cui job,
  log in streaming su `tauri::ipc::Channel` a lotti di ~50 ms, report), eventi verso la UI
  in `src/events.rs` (`tree_changed`, `node_health_changed`, `job_updated`,
  `job_finished`, `ai_session_changed`, `github_status_changed`, `github_auth_changed`),
  autenticazione GitHub e monitor in `src/github.rs`, stato e thread delle operazioni in
  `src/state.rs` (notifica di sistema a
  fine job se la finestra non ha il focus), updater in `src/updates.rs` (registrato solo se
  la build ha `plugins.updater.pubkey`, cioè nelle release), capability in
  `capabilities/`, configurazione in `tauri.conf.json`. La finestra principale ha
  `create: false` e si crea nel setup (`create_main_window`): con `ARCHIMEDE_HOME` anche i
  dati della webview vanno in `<home>/data/webview`. `tauri.windows.conf.json` è un merge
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
    dati demo), strumenti, UI, job (`jobs.svelte.ts`, aggiornato dagli eventi, senza
    polling), AI (`ai.svelte.ts`: stato di agy all'avvio e al focus, sessioni dall'evento,
    analisi automatica D6), GitHub (`github.svelte.ts`: stati e accesso dagli eventi; dice
    al core cosa è a schermo e se la finestra è attiva, il polling lo fa il core).
    `actions/` — catalogo del menu contestuale §6.2 e palette.
  - `github.ts` — logica pura di GitHub: servizi visibili/di sfondo per livello, badge della
    CI, testi, dati demo. `CiBadge` per bolle e inspector.
  - `ai.ts` — logica pura dell'AI: stato del provider, opzioni, diff per file, analisi
    automatica. `AiPanel` (diagnosi, diff, accetta/scarta/itera/riprova) e `DiffView`.
  - `jobs.ts` — logica pura dei job (ordinamento, progresso, stati) e `LogBuffer` del log
    viewer (deduplica storico/diretta, capacità limitata, filtro).
  - `components/` — finestra (§6.1): barra, inspector, dock delle operazioni con log
    virtualizzato (`OperationsDock`, `LogViewer`), dialog (organizzazione, operazioni git
    con anteprima del preflight, build/push Docker con immagini e tag prodotti
    `DockerOperationDialog`, configurazione Docker del progetto `DockerConfigDialog`,
    report degli errori), palette, onboarding.
  - `docker.ts` — richieste Docker, chiamate di configurazione e funzioni pure dei dialog.
  - `i18n/` — `it.ts` definisce le chiavi, `en.ts` è parziale (ricade sull'italiano).
  - `demo.ts` — dati di esempio per `npm run dev:ui` (senza IPC) e stress test a 300 bolle.
- `e2e/` — test end-to-end (WebdriverIO 10 + `tauri-driver` 2.2.0 sull'app di debug): fixture
  in una cartella temporanea (`fixture.mjs`: home isolata, repo git con remote locali, agy
  finto nel PATH), specifiche in `specs/` con selettori ARIA e testi italiani.
- `scripts/` — `build.mjs` (build con retry su `os error 1224/32` di Windows),
  `msedgedriver.mjs` (driver della versione di WebView2), `changelog.mjs` (note dai commit),
  `release-config.mjs` (updater e firma dai segreti del repository).
- `.github/workflows/` — `ci.yml` (lint, test, E2E, bundle su main) e `release.yml` (tag `v*`
  → bozza di release, pacchetti, installazione su Ubuntu 24.04/Fedora/Windows). Chiavi e
  certificati solo come segreti del repository, mai nel codice: vedi `docs/RELEASE.md`.
- `package.json` sta alla radice (così la CLI di Tauri trova sia `ui/` sia il crate app).

## Comandi di sviluppo

Prerequisiti: Rust (versione fissata in `rust-toolchain.toml`), Node ≥ 22; su Windows i
Build Tools MSVC e WebView2, su Linux WebKitGTK 4.1 (vedi `.github/workflows/ci.yml`).

```sh
npm install              # dipendenze UI e CLI di Tauri
npm run dev              # app in sviluppo (Vite + Tauri, hot reload)
npm run dev:ui           # solo UI nel browser (l'IPC non è disponibile)
npm run build            # bundle installabili in target/release/bundle/ (retry su file bloccati)
npm run e2e              # E2E con tauri-driver (E2E_SKIP_BUILD=1 per riusare l'app di debug)
npm run changelog        # note di release dai commit dal tag precedente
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
- Dati in `ARCHIMEDE_HOME` se impostata (sviluppo/test, compresi i dati della webview),
  altrimenti cartelle standard dell'OS; livello di log con `ARCHIMEDE_LOG` (es. `debug`).
- Watcher: ricorsione nativa solo su Windows/macOS; su Linux (`NATIVE_RECURSION = false`) si
  osserva cartella per cartella saltando `node_modules`, `target` e simili. Le modifiche a file
  ignorati da git (`adapters::git::all_ignored`) non rileggono lo stato del repository.
- Testi colorati per stato: `color-mix(... var(--c) var(--state-text-mix), var(--text))`, così
  il contrasto resta ≥ 4.5:1 anche nel tema chiaro (misure in `docs/AUDIT.md`).
- Engine: ogni transizione passa dal journal prima della memoria; all'avvio i job rimasti
  `running` diventano `interrupted` (mai "in corso" dopo un riavvio). Nuovi errori: codice
  stabile in `errors` (con fallback `*_UNKNOWN`), mai stringhe libere verso la UI. I processi
  si avviano solo tramite `process` (programma + argomenti, `--` prima di nomi forniti
  dall'utente); i test di scenario git usano repository temporanei (`tests/engine.rs`).
- Docker: i test con un daemon reale (`tests/docker_engine.rs`, `registry:2` locale su una
  porta fissa 5800–5999, perché Docker Desktop non raggiunge le porte effimere) girano solo
  con `ARCHIMEDE_DOCKER_TESTS=1` (attivo nella CI Linux). Mai build o push di progetti reali
  nei test: progetti temporanei e registry locale. Lo stato di Docker nella UI si rilegge
  all'avvio, al ritorno del focus (al massimo ogni 20 s) e a fine job Docker: niente polling.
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
