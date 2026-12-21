# Archimede — Documento di progetto

> Versione documento: 1.0 · Data: 10/12/2026 · Stato: approvato per lo sviluppo
> Stack confermato: **Tauri 2 (Rust) + Svelte 5 (TypeScript)**

---

## Indice

1. [Visione](#1-visione)
2. [Obiettivi e non-obiettivi](#2-obiettivi-e-non-obiettivi)
3. [Stack tecnologico e motivazioni](#3-stack-tecnologico-e-motivazioni)
4. [Modello di dominio](#4-modello-di-dominio)
5. [Discovery e raggruppamento intelligente](#5-discovery-e-raggruppamento-intelligente)
6. [Esperienza utente e interfaccia](#6-esperienza-utente-e-interfaccia)
7. [Operazioni: git, branch, Docker build & push](#7-operazioni-git-branch-docker-build--push)
8. [Gestione degli errori (funzione principale)](#8-gestione-degli-errori-funzione-principale)
9. [Integrazione AI con Antigravity CLI (headless)](#9-integrazione-ai-con-antigravity-cli-headless)
10. [Integrazione GitHub](#10-integrazione-github)
11. [Architettura software](#11-architettura-software)
12. [Design system: liquid glass ad alte prestazioni](#12-design-system-liquid-glass-ad-alte-prestazioni)
13. [Sicurezza e privacy](#13-sicurezza-e-privacy)
14. [Qualità, test e CI](#14-qualità-test-e-ci)
15. [Packaging e distribuzione](#15-packaging-e-distribuzione)
16. [Roadmap](#16-roadmap)
17. [Rischi e mitigazioni](#17-rischi-e-mitigazioni)
18. [Decisioni aperte](#18-decisioni-aperte)
19. [Fonti](#19-fonti)

---

## 1. Visione

Archimede è una dashboard desktop (Windows e Linux, poi macOS) che riunisce in un unico spazio
visivo tutti i progetti git dello sviluppatore, li interpreta come **sistemi a microservizi** e
permette di agire su di essi (cambio branch, build e push Docker) a qualsiasi livello di
aggregazione, con un clic destro.

Il suo valore distintivo è l'**affidabilità operativa**: ogni operazione è controllata prima di
partire, eseguita in modo tracciato, e se qualcosa fallisce Archimede cattura il log, classifica
l'errore, colora il servizio coinvolto e permette di passare il problema a un agente AI
(Claude tramite **Antigravity CLI in modalità headless**) che lo analizza e, se autorizzato,
propone una correzione.

In una frase: *una costellazione dei tuoi servizi, che sa quando qualcosa si rompe e sa a chi
chiedere aiuto.*

---

## 2. Obiettivi e non-obiettivi

### Obiettivi

| # | Obiettivo | Misura di successo |
|---|-----------|--------------------|
| O1 | Vedere tutti i progetti in un colpo d'occhio | Scansione di 100 repo in < 3 s; stato aggiornato in tempo reale |
| O2 | Trattare i repo nella stessa cartella come microservizi di un progetto | Raggruppamento automatico corretto senza configurazione nel caso standard |
| O3 | Lasciare all'utente il controllo dei raggruppamenti | Rinomina, unione, divisione, spostamento, esclusione, gruppi manuali; persistiti |
| O4 | Agire per livello con il tasto destro | Branch switch e build/push su gruppo, progetto o singolo servizio |
| O5 | Zero errori causati da Archimede, ogni errore esterno catturato | 100% delle operazioni con esito, log e classificazione; nessuna operazione "muta" |
| O6 | Passaggio immediato dell'errore all'AI | Da errore a analisi Antigravity in 1 clic, con contesto completo |
| O7 | Design fluido liquid glass senza sacrificare le prestazioni | 60 fps costanti, CPU ~0% a riposo, RAM < 150 MB a riposo |

### Non-obiettivi (almeno fino alla 1.0)

- Non è un client git completo (niente merge/rebase interattivi, niente staging granulare,
  niente commit): fa fetch, pull fast-forward, cambio branch e push dei commit già fatti.
- Non è un orchestratore (niente Kubernetes, niente deploy in produzione).
- Non sostituisce l'IDE: apre l'editor, non lo reimplementa.
- Non esegue AI direttamente via API: delega ad Antigravity CLI (con provider astratto per il futuro).

---

## 3. Stack tecnologico e motivazioni

### 3.1 Scelta finale

| Livello | Tecnologia | Perché |
|---------|------------|--------|
| Shell desktop | **Tauri 2.x** (stabile) | Binari piccoli (~10 MB), RAM bassa, webview di sistema, sicurezza a capability, bundler multi-OS, updater ufficiale |
| Backend | **Rust (edition 2024) + Tokio** | Processi concorrenti, I/O asincrono, gestione robusta degli errori con tipi (`Result`), nessun GC |
| Frontend | **Svelte 5 (runes) + TypeScript + Vite** | Niente virtual DOM, bundle minimo, reattività fine: ideale per un canvas animato con molti nodi |
| IPC tipizzato | **tauri-specta** | Genera i binding TypeScript dai comandi Rust: un solo contratto, niente drift |
| Persistenza | **SQLite** (`rusqlite`, migrazioni incluse nell'app) | Workspace, gruppi, override, storico operazioni, indice dei log |
| Log su disco | File per run, compressi a fine job | Il DB resta leggero; i log sono consultabili e allegabili |
| Git (lettura) | **gix** (gitoxide) | Scansione e status veloci senza processi esterni |
| Git (scrittura) | **CLI `git` di sistema** | Rispetta config, credential helper, SSH, hook dell'utente |
| Docker (stato) | **bollard** (Docker Engine API) | Ping daemon, info, immagini, eventi, senza parsing di testo |
| Docker (azioni) | **CLI `docker buildx` / `docker push`** | Rispetta contesti, builder, credential store e login dell'utente; log BuildKit `--progress=plain` analizzabile |
| GitHub | **octocrab** | API REST tipizzata; token da `gh auth token` o keyring di sistema |
| AI | **Antigravity CLI (`agy`) headless** | Richiesto; accesso a Claude Opus/Sonnet tramite il piano Antigravity dell'utente |
| Watcher file | **notify** | Rileva nuovi repo, cambi di branch, Dockerfile modificati |
| Processi | **tokio::process + process-wrap** | Gruppi di processi (Linux) e Job Object (Windows) per cancellare l'intero albero |
| Segreti | **keyring** | Windows Credential Manager, Secret Service (Linux), Keychain (macOS) |
| Layout canvas | **d3-force** (solo il modulo di simulazione) in un Web Worker | Disposizione organica delle bolle senza bloccare il thread UI |
| Log viewer | Lista virtualizzata custom | 100k+ righe senza jank |

**Principio guida: "API per leggere lo stato, CLI per agire".** Le letture devono essere veloci e
strutturate (gix, bollard); le azioni devono comportarsi esattamente come se l'utente le
lanciasse dal terminale (stessa autenticazione, stessa configurazione), così un'operazione
che funziona a mano funziona anche in Archimede, e viceversa.

### 3.2 Alternative valutate

| Opzione | Pro | Contro | Esito |
|---------|-----|--------|-------|
| **Tauri 2 + Rust** | Leggero, nativo, sicuro, ottime librerie per git/docker/processi | Su Linux usa WebKitGTK: il blur live è costoso/instabile | **Scelta** |
| Electron + Node | Chromium ovunque: glass identico su ogni OS | ~150 MB di app, 200–400 MB RAM, contrario al focus prestazioni | Scartata |
| Rust nativo (Slint, GPUI, egui) | Massime prestazioni | Effetti glass e UI fluida da scrivere a mano: tempi molto più lunghi | Scartata |
| Flutter desktop | Rendering proprio, coerente | Integrazione processi/git meno naturale, blur costoso, ecosistema desktop più povero | Scartata |
| Wails (Go) | Leggero come Tauri | Stessa webview di Tauri su Linux, ecosistema e plugin più piccoli | Scartata |

### 3.3 Il nodo Linux (WebKitGTK) e la strategia

Su Linux Tauri 2 renderizza con **WebKitGTK**. Problemi noti:
- `backdrop-filter: blur()` può essere lento, e su alcune configurazioni NVIDIA (con il
  workaround `WEBKIT_DISABLE_DMABUF_RENDERER=1`) smette proprio di funzionare.
- Il rendering in generale è meno performante di Chromium.

Strategia in tre punti:
1. **Glass a livelli** (vedi §12.3): l'effetto vetro è ottenuto anche *senza* blur live
   (texture di sfondo pre-sfocata), quindi l'estetica è garantita ovunque.
2. **Rilevamento automatico** della piattaforma e un breve probe del frame time all'avvio
   scelgono il livello; l'utente può forzarlo nelle impostazioni.
3. **Tauri 3 + runtime CEF (Chromium)**: oggi in alpha (`tauri-runtime-cef` 3.0.0-alpha.x).
   Il codice viene scritto senza dipendenze dirette dalla webview, così quando sarà stabile
   potremo adottarlo almeno su Linux. Valutazione prevista nella Fase 8.

---

## 4. Modello di dominio

```
Workspace (radice/i scansionate)
 └── Group            (opzionale, creato dall'utente: es. "Clienti", "Side projects")
      └── Project     (sistema a microservizi; di default = cartella che contiene più repo)
           └── Service (un repository git; può avere 0..n Dockerfile → 0..n immagini)
```

| Entità | Descrizione | Campi principali |
|--------|-------------|------------------|
| **WorkspaceRoot** | Cartella radice indicata dall'utente (es. `C:\Projects`) | path, profondità di scansione, pattern esclusi |
| **Group** | Contenitore manuale di progetti | id, nome, colore, ordine |
| **Project** | Insieme di servizi trattati come un sistema | id, nome, origine (`auto`/`manual`), groupId?, impostazioni registry |
| **Service** | Un repo git | id, path, nome, remote, branch corrente, stato git, dockerTargets[] |
| **DockerTarget** | Un'immagine costruibile dal servizio | dockerfile, context, nome immagine, build args, platform |
| **Job** | Un'operazione richiesta dall'utente su un nodo | id, tipo, scope (nodo + livello), policy, stato, timestamp |
| **Step** | Unità atomica di un job su un singolo servizio | id, jobId, serviceId, comando, tentativi, esito, exit code |
| **LogStream** | Output di uno step | righe con timestamp e canale (stdout/stderr/system) |
| **ErrorReport** | Diagnosi strutturata di uno step fallito | codice, categoria, riassunto, estratto log, contesto, suggerimenti |
| **AiSession** | Un'esecuzione di Antigravity su un ErrorReport | modalità (analisi/fix), stato, output, diff, branch di fix |

### Stato di salute (Health)

Ogni nodo ha uno stato calcolato e **propagato verso l'alto**:

| Stato | Significato | Esempio |
|-------|-------------|---------|
| `unknown` | Mai verificato | Appena scoperto |
| `idle` | Nessun problema noto | Working tree pulito, ultima operazione ok |
| `running` | Operazione in corso | Build in corso |
| `warning` | Attenzione, non bloccante | Modifiche non committate, branch dietro al remote, branch diversi tra servizi dello stesso progetto |
| `error` | Ultima operazione fallita | Build fallita, push rifiutato |
| `analyzing` | AI al lavoro sull'errore | Sessione Antigravity attiva |

Regola di aggregazione: un Project mostra il peggiore stato dei suoi servizi **e** la
proporzione (anello segmentato: 2 rossi su 7 = 2/7 dell'anello rosso).

---

## 5. Discovery e raggruppamento intelligente

### 5.1 Scansione

1. Per ogni WorkspaceRoot si visita l'albero fino a una profondità configurabile (default 4),
   saltando `node_modules`, `target`, `.venv`, `dist`, `build`, `vendor` e i pattern utente.
2. Una cartella con `.git` (directory o file, per i worktree/submodule) è un **Service**;
   non si scende oltre al suo interno, salvo opzione "rileva repository annidati".
3. Per ogni Service si leggono con gix: branch corrente, HEAD, remote, stato dirty,
   ahead/behind rispetto all'upstream (senza fetch).
4. Si rilevano i DockerTarget: `Dockerfile`, `*.Dockerfile`, `Dockerfile.*`, file referenziati
   da `docker-compose*.yml` / `compose*.yaml` con `build:`.
5. La scansione è incrementale: un watcher (`notify`) aggiorna solo i nodi toccati; una
   riscansione completa è sempre disponibile a mano. Il watcher non tiene cache degli ID
   dei file (avvio immediato anche su radici enormi), scarta gli eventi delle cartelle
   pesanti (`node_modules`, `target`, `.git/objects`, …), ignora fuori dai repository ciò
   che sta oltre la profondità di scansione o in cartelle escluse (es. i dati di un volume
   Docker) e, se il sistema operativo perde eventi, riscansiona tutto.

### 5.2 Regole di raggruppamento automatico

| Regola | Risultato |
|--------|-----------|
| R1 — Una cartella contiene **≥ 2 repo** come figli diretti | Diventa un **Project** (nome = nome cartella), i repo sono i suoi Service |
| R2 — Un repo è da solo nella sua cartella padre (o direttamente nella radice) | Diventa un **Project con un solo Service** |
| R3 — Un repo contiene più Dockerfile in sottocartelle (monorepo) | Un Service con più DockerTarget (in V2: opzione "tratta come progetto") |
| R4 — Un file `docker-compose` in una cartella che contiene più repo | Rafforza R1 e fornisce i nomi dei servizi e i path di build |

### 5.3 Override dell'utente (sempre vincenti)

L'utente può: rinominare un progetto; **unire** due progetti; **dividere** un progetto;
**spostare** un servizio in un altro progetto; **escludere** un servizio o una cartella;
creare **gruppi** di progetti; impostare un colore/icona.

Gli override sono salvati come regole indipendenti dal risultato della scansione
(chiave = path normalizzato del repo), e vengono riapplicati a ogni scansione. Se un path
sparisce, l'override resta "orfano" e viene mostrato in Impostazioni per la pulizia, mai
cancellato in silenzio.

### 5.4 File di progetto opzionale

Per configurazioni condivise con il team, un file opzionale `archimede.toml` nella cartella del
progetto o nel repo può definire nome, registry, tag e target Docker. Precedenza:
**override UI > archimede.toml > rilevamento automatico**.

```toml
# archimede.toml (esempio)
[project]
name = "Shop"
registry = "ghcr.io/acme"
tag_latest = true                  # oltre a <branch>-<sha7> (D2)
tags = ["stable"]                  # tag aggiuntivi
platforms = ["linux/amd64"]
secret_build_args = ["NPM_TOKEN"]  # valore dal keyring di sistema o dall'ambiente

[project.build_args]
NODE_ENV = "production"

[service.api]
dockerfile = "Dockerfile"
context = "."
image = "shop-api"
platforms = ["linux/amd64"]
```

Le stesse impostazioni Docker (registry, `latest`, tag, piattaforme, build arg, nome delle
immagini per target) si modificano da **Configura Docker…** nel menu del progetto; vengono
salvate nel DB (migrazione `0004_docker`) tranne i valori dei build arg segreti, che vanno
solo nel keyring di sistema (chiave `docker-build-arg:<progetto>:<NOME>`). Un campo lasciato
vuoto nella UI eredita da `archimede.toml` e poi dal rilevamento automatico.

---

## 6. Esperienza utente e interfaccia

### 6.1 Struttura della finestra

```
┌───────────────────────────────────────────────────────────────────────┐
│  ◎ Archimede   Workspace ▾   › Shop › api        ⌘K   ● Docker  ● agy  │  ← barra superiore (glass)
├───────────────────────────────────────────────────────────┬───────────┤
│                                                           │ INSPECTOR │
│        ( Shop )          ( Blog )                         │  api      │
│     ◯ ◯ ◯ ◯ ◯                (Tools)                       │  branch   │
│                 ( Clienti ▸ 3 progetti )                  │  stato    │
│                                                           │  ultimi   │
│              CANVAS "COSTELLAZIONE"                       │  job      │
│                                                           │  errore → │
│                                                           │  [Analizza│
├───────────────────────────────────────────────────────────┴───────────┤
│  OPERATIONS DOCK:  Build & Push · Shop  ▓▓▓▓▓░░ 5/7  ✕1   [log]        │  ← dock operazioni (glass)
└───────────────────────────────────────────────────────────────────────┘
```

- **Canvas "Costellazione"**: bolle di vetro fluttuanti, una per Project (o Group). La dimensione
  dipende dal numero di servizi; il bordo luminoso mostra lo stato di salute aggregato.
- **Clic su una bolla**: zoom morbido (transizione morph) dentro il progetto; i servizi appaiono
  come bolle satellite disposte attorno al centro. Breadcrumb in alto per risalire. `Esc` torna su.
- **Inspector** (pannello destro, a scomparsa): dettagli del nodo selezionato — branch, dirty,
  ahead/behind, Docker target, ultimi job, ultimo errore con pulsante "Analizza con Antigravity".
- **Operations Dock** (in basso): job attivi e recenti, avanzamento per servizio, accesso ai log.
- **Command Palette** (`Ctrl+K`): ogni azione del menu contestuale è anche un comando testuale.

### 6.2 Menu contestuale per livello (tasto destro)

L'azione si applica a **tutti i servizi discendenti** del nodo cliccato.

| Azione | Group | Project | Service |
|--------|:-----:|:-------:|:-------:|
| Cambia branch… | ✓ | ✓ | ✓ |
| Fetch / Pull (fast-forward only) | ✓ | ✓ | ✓ |
| Commit e push (mai forzato; messaggio scritto o generato dall'AI) | ✓ | ✓ | ✓ |
| Docker build | ✓ | ✓ | ✓ |
| Docker push | ✓ | ✓ | ✓ |
| Docker build & push | ✓ | ✓ | ✓ |
| Riprova solo i falliti | ✓ | ✓ | — |
| Analizza errore con Antigravity | — | ✓ (tutti gli errori) | ✓ |
| Apri nell'editor / nel terminale / nel file manager | — | ✓ | ✓ |
| Apri su GitHub | — | — | ✓ |
| Mostra log ultimo job | ✓ | ✓ | ✓ |
| Rinomina, sposta, unisci, dividi, escludi | ✓ | ✓ | ✓ |

Le azioni che toccano più servizi mostrano sempre un **dialog di anteprima** (vedi §7) con
l'elenco di cosa verrà fatto, i controlli preliminari già eseguiti e il pulsante di conferma.

### 6.3 Stati e colori

Il colore non è mai l'unico segnale: ogni stato ha anche un'icona e un testo (accessibilità).

| Stato | Colore (token) | Segnale visivo |
|-------|----------------|----------------|
| idle | `--state-ok` verde tenue | bordo statico |
| running | `--state-run` azzurro | shimmer che scorre sul bordo (solo `transform`/`opacity`) |
| warning | `--state-warn` ambra | punto ambra + icona |
| error | `--state-err` rosso | bordo rosso pieno + leggero glow, badge con numero errori |
| analyzing | `--state-ai` viola | pulsazione lenta |

### 6.4 Stati della prima esecuzione e di degradazione

- **Primo avvio**: onboarding in 3 passi — scegli le cartelle radice → anteprima dei progetti
  rilevati → verifica strumenti (git, docker, agy, gh) con stato e istruzioni.
- **Strumento mancante** (es. Docker non avviato): le azioni relative sono disabilitate con il
  motivo nel tooltip, l'indicatore in barra superiore è rosso, il resto dell'app funziona.
- **Nessun progetto trovato**: stato vuoto con suggerimenti (profondità, esclusioni).

### 6.5 Tastiera

`Ctrl+K` palette · `Invio` apri nodo · `Esc` risali · frecce per navigare tra bolle ·
`Shift+F10`/tasto menu per il menu contestuale · `Ctrl+L` dock log · `Ctrl+.` annulla job attivo.

---

## 7. Operazioni: git, branch, Docker build & push

Ogni operazione segue lo stesso ciclo, gestito dall'**Operation Engine** (§11.4):

```
Richiesta → Pianificazione → Preflight (tutti i servizi) → Anteprima/Conferma
         → Esecuzione (parallela, limitata) → Verifica → Report → Aggiornamento stato
```

### 7.1 Cambio branch

**Singolo servizio**: elenco branch locali e remoti con ricerca; checkout del branch scelto
(se esiste solo in remoto, crea il tracking branch).

**Progetto / gruppo** (più servizi):
1. Il dialog mostra l'**unione** dei branch di tutti i servizi con, per ciascuno, in quali
   servizi esiste (es. `develop` — 7/7, `feature/cart` — 3/7).
2. Politica per i servizi dove il branch **non esiste**: *salta* (default) · *crea da branch di
   default* · *annulla tutto*.
3. Politica per i servizi **con modifiche non committate**: *blocca* (default) · *stash
   automatico* (con messaggio `archimede:auto:<jobId>`, ripristinabile) · *salta servizio*.
4. **Transazionalità**: prima di iniziare si registra il branch di partenza di ogni servizio.
   Se uno o più checkout falliscono, il report offre "**Riporta tutti al branch precedente**"
   (rollback) oppure "Mantieni lo stato misto". Gli stash automatici sono elencati e
   ripristinabili con un clic.

### 7.2 Fetch / Pull

Fetch parallelo; pull **solo fast-forward** (`git pull --ff-only`). Se non è possibile
(divergenza), lo step fallisce con codice `GIT_NOT_FAST_FORWARD` e nessuna modifica: niente
merge automatici.

Politica per i servizi **con modifiche non committate** (il fetch non tocca i file e non ne
ha bisogno):

| Politica | Comportamento |
|----------|---------------|
| *Blocca* (default) | Il servizio non viene toccato (`GIT_DIRTY_WORKTREE` nel preflight) |
| *Stash, pull e ripristino* | Stash `archimede:auto:<jobId>` delle modifiche tracciate, pull, poi `git stash pop` subito, anche se il pull fallisce. Se lo stash non si riapplica senza conflitti resta conservato (`GIT_STASH_CONFLICT`) e si ripristina dal report |
| *Procedi comunque* | Il pull parte con le modifiche presenti: se dovesse sovrascrivere un file modificato git si ferma senza toccare nulla (`GIT_DIRTY_WORKTREE`) |
| *Salta il servizio* | Il servizio viene saltato |

### 7.2.1 Commit e push

Push dei commit locali del branch corrente di ogni servizio sul suo upstream:
`git push -- <remote> refs/heads/<locale>:refs/heads/<branch>`, **mai `--force`**. Si
pubblica il branch locale visto dal preflight, non HEAD: un cambio di branch che si infila
tra commit e push non cambia cosa viene pubblicato. Senza commit le modifiche non
committate non vengono pubblicate (avviso nel preflight).

- **Preflight**, con i soli dati locali (aggiornati all'ultimo fetch): nessun commit da
  pubblicare → niente da fare; il remote ha commit che non hai → `GIT_PUSH_REJECTED` prima di
  provarci; HEAD staccato o branch senza commit → servizio saltato.
- **Branch senza upstream**: saltato, a meno che l'utente scelga «imposta l'upstream»; allora
  il branch viene pubblicato su `origin` (o sull'unico remote) con `--set-upstream`. Se il
  branch di destinazione esiste già e ha commit che non hai → `GIT_PUSH_REJECTED` nel
  preflight.
- **Errori**: rifiuto perché il remote è avanti → `GIT_PUSH_REJECTED` (fai prima il pull);
  rifiuto del server (branch protetto, hook) → `GIT_PUSH_DECLINED`; autenticazione e rete come
  per il fetch (`GIT_NETWORK` ritentabile). In ogni caso il remote non cambia; un commit
  appena creato resta in locale.

**Commit prima del push** (facoltativo, attivo di default su un solo servizio): per ogni
servizio con modifiche il dialog chiede un messaggio, scritto a mano o **generato dall'AI**.
Il job ha due step per servizio, `Commit` e `Push`, e il push parte solo se il commit è
riuscito.

- **Commit**: `git add -A` (con «includi i file non tracciati», il default) o `git add -u`,
  poi `git commit -m <messaggio>`; gli hook del repository restano attivi. Il commit parte
  solo se HEAD è ancora sul branch del preflight, lo stesso che il push pubblica
  (altrimenti `GIT_COMMIT_FAILED`, nessun commit). «Niente da committare» si decide
  dall'indice dopo `git add` (`git diff --cached --quiet --ignore-submodules=none`), mai dal
  testo di `git commit`: un hook che fallisce resta un fallimento. Il preflight legge
  le modifiche con gix (file tracciati e non tracciati, senza processi; un file in stage e
  poi riportato com'era in HEAD non conta) e mostra i file che entreranno nel commit; un servizio con modifiche e senza messaggio è bloccato
  (`GIT_COMMIT_MESSAGE_MISSING`). Con il commit, il remote avanti blocca già nel preflight
  (`GIT_PUSH_REJECTED`): niente commit locale che poi non si potrebbe pubblicare.
- **Errori**: hook che rifiuta (pre-commit, commit-msg) → `GIT_COMMIT_FAILED`, identità git
  mancante → `GIT_IDENTITY_MISSING`; in entrambi i casi nessun commit, push saltato e
  modifiche intatte. «Riprova» ripianifica: se il commit era riuscito resta solo il push.
- **Messaggio generato dall'AI** (non è un job: una richiesta breve e in sola lettura dal
  dialog). Il core prende il diff rispetto a HEAD con due righe di contesto, l'elenco dei
  file nuovi con l'inizio del contenuto e gli oggetti degli ultimi commit (lingua e
  convenzioni del repository); il contenuto di `.env`, chiavi e certificati (nomi senza
  distinzione di maiuscole) e dei link simbolici non viene mai mandato, il resto passa dalla
  redazione dei segreti (§8.5) e il diff è tagliato a 14 000 caratteri. I comandi git di
  lettura girano con `--no-ext-diff --no-textconv` (niente driver di diff esterni né
  `textconv`; i filtri `clean` configurati nel repository restano attivi, come per ogni
  comando git). Il prompt intero ha un tetto sulla riga di comando (20 000, contando UTF-16
  ed escape; il limite di Windows è 32 767): oltre, si tolgono anteprime, metà del diff alla
  volta, file nuovi, riepilogo e commit recenti. Tutto è **nel prompt**: una sola risposta, `--mode plan`, *deny* su
  `read_file(*)`, `write_file(*)`, `command(*)`, rete e MCP, output `--json-schema`
  `{ subject, body }`. Il **modello** è quello scelto nelle impostazioni («Modello per i
  messaggi di commit») o, in automatico, il più leggero tra quelli di `agy models`: un Claude
  Haiku se il piano lo offre, poi i modelli lite/nano/mini, poi flash, poi la variante `low`
  (sul piano della verifica: `gemini-helium-low`). Prova reale (`tests/ai_real.rs`): ~19 s e
  ~13k token, quasi tutti del prompt di sistema di agy.

### 7.3 Docker build

- Per ogni DockerTarget dei servizi nello scope: `docker buildx build --progress=plain
  -f <dockerfile> -t <immagine>:<tag> [--platform ...] [--build-arg ...] <context>`.
- **Strategia di tag** (configurabile per progetto): default `<branch-normalizzato>-<sha7>`,
  più tag aggiuntivi opzionali (`latest`, versione da file/tag git).
- **Parallelismo**: limite configurabile (default 2 build contemporanee) per non saturare
  CPU/RAM; gli step in attesa sono visibili come "in coda".
- Se nel progetto esiste un compose con dipendenze di build (`depends_on` / immagini base
  costruite in locale), l'ordine viene rispettato (DAG); altrimenti tutto in parallelo.
- Implementazione (Fase 4): build con `--load` (l'immagine resta nel daemon per il push e
  per le build che ne dipendono); i build arg segreti arrivano a docker come variabili
  d'ambiente del processo (`--build-arg NOME` senza valore), mai negli argomenti, e sono
  oscurati nei log. Gli errori BuildKit indicano lo step (`[stage n/m] RUN …`) e la riga del
  Dockerfile; se il daemon non risponde o manca buildx l'operazione è bloccata dal preflight.

### 7.4 Docker push

- Preflight: l'immagine esiste localmente, il registry è configurato, le credenziali del
  registry sono presenti nel docker config/credential store (senza leggerne il valore).
- `docker push <immagine>:<tag>` per ogni tag.
- **Build & Push**: il push di un servizio parte appena la sua build termina con successo
  (pipeline per servizio), senza aspettare gli altri. I servizi con build fallita non vengono
  pushati e il report lo indica.
- Lo step di push saltato indica quale build non è riuscita; "Riprova solo i falliti"
  riesegue i build falliti e i push rimasti bloccati da loro.

### 7.5 Politiche di esecuzione multi-servizio

| Politica | Comportamento | Default per |
|----------|---------------|-------------|
| **Continua sugli errori** | Esegue tutto, raccoglie tutti i fallimenti | Build, push, fetch |
| **Fail fast** | Al primo errore annulla gli step non ancora partiti | Configurabile |
| **Tutto o niente** | Preflight rigoroso + rollback se qualcosa fallisce | Cambio branch |

---

## 8. Gestione degli errori (funzione principale)

### 8.1 Principi

1. **Nessuna operazione muta.** Ogni job termina sempre con un esito esplicito
   (`succeeded`, `failed`, `partially_failed`, `cancelled`, `interrupted`) e un report.
2. **Prevenire prima di curare.** I controlli preliminari girano su *tutti* i servizi prima
   di eseguire qualsiasi cosa: se un prerequisito manca, si ferma prima di toccare nulla.
3. **Errori esterni ≠ errori di Archimede.** Un Dockerfile rotto è un errore del progetto:
   va catturato, spiegato e passato all'AI. Un crash o un errore interno di Archimede è un bug:
   va registrato separatamente con codice `INTERNAL_*` e non deve mai corrompere lo stato.
4. **Tutto è ricostruibile.** Comandi, argomenti, ambiente rilevante, versioni degli strumenti,
   log completi: chiunque (umano o AI) deve poter capire cosa è successo senza rieseguire.
5. **Idempotenza.** Rieseguire un'operazione riuscita non deve produrre effetti indesiderati;
   "Riprova solo i falliti" deve essere sempre sicuro.

### 8.2 Preflight checks

| Check | Si applica a | Errore se fallisce |
|-------|--------------|--------------------|
| `git` presente e versione minima | tutte le op git | `ENV_GIT_MISSING` |
| Il path è ancora un repo valido | tutte | `GIT_REPO_INVALID` |
| Working tree pulito (secondo politica) | branch switch, pull | `GIT_DIRTY_WORKTREE` |
| Operazione git in corso (merge/rebase) | branch switch, pull | `GIT_OPERATION_IN_PROGRESS` |
| Branch esistente (locale/remoto) | branch switch | `GIT_BRANCH_NOT_FOUND` |
| Daemon Docker raggiungibile (bollard ping) | build, push | `DOCKER_DAEMON_UNAVAILABLE` |
| `buildx` disponibile | build | `DOCKER_BUILDX_MISSING` |
| Dockerfile e context esistono | build | `DOCKER_DOCKERFILE_NOT_FOUND` |
| Spazio disco minimo libero | build | `ENV_DISK_LOW` |
| Registry configurato e credenziali presenti | push | `DOCKER_REGISTRY_NOT_CONFIGURED` / `DOCKER_REGISTRY_NO_AUTH` |
| Immagine locale presente | push | `DOCKER_IMAGE_NOT_FOUND` |
| `agy` presente e autenticato | analisi AI | `AI_CLI_MISSING` / `AI_NOT_AUTHENTICATED` |

### 8.3 Tassonomia degli errori

Ogni errore ha **codice stabile**, **categoria**, **ritentabile sì/no**, **messaggio umano**,
**suggerimento**.

| Categoria | Esempi di codice | Ritentabile |
|-----------|------------------|:-----------:|
| `ENV` — ambiente | `ENV_GIT_MISSING`, `ENV_DISK_LOW`, `ENV_PATH_TOO_LONG` | no |
| `GIT` | `GIT_DIRTY_WORKTREE`, `GIT_BRANCH_NOT_FOUND`, `GIT_AUTH_FAILED`, `GIT_NOT_FAST_FORWARD`, `GIT_CHECKOUT_CONFLICT`, `GIT_BRANCH_IN_WORKTREE`, `GIT_STASH_CONFLICT`, `GIT_PUSH_REJECTED`, `GIT_PUSH_DECLINED`, `GIT_COMMIT_MESSAGE_MISSING`, `GIT_IDENTITY_MISSING`, `GIT_COMMIT_FAILED`, `GIT_NETWORK` | solo `GIT_NETWORK` |
| `DOCKER_BUILD` | `DOCKER_BUILD_STEP_FAILED`, `DOCKER_BUILD_BASE_IMAGE_PULL`, `DOCKER_BUILD_OOM` | solo pull base image |
| `DOCKER_PUSH` | `DOCKER_PUSH_DENIED`, `DOCKER_PUSH_NETWORK`, `DOCKER_REGISTRY_RATE_LIMIT`, `DOCKER_REGISTRY_5XX` | rete, rate limit, 5xx |
| `GITHUB` | `GH_AUTH`, `GH_RATE_LIMIT`, `GH_NOT_FOUND` | rate limit |
| `AI` | `AI_NOT_AUTHENTICATED`, `AI_TIMEOUT`, `AI_MODEL_UNAVAILABLE` | timeout |
| `PROCESS` | `PROCESS_TIMEOUT`, `PROCESS_KILLED`, `PROCESS_SPAWN_FAILED` | timeout (1 volta) |
| `USER` | `CANCELLED` | — |
| `INTERNAL` | `INTERNAL_PANIC`, `INTERNAL_DB` | no |

La classificazione avviene con **parser dedicati** sull'output (exit code + pattern su stderr,
es. `rejected (non-fast-forward)`, `denied: requested access`, `toomanyrequests`,
`Cannot connect to the Docker daemon`). Un errore non riconosciuto riceve
`*_UNKNOWN` della categoria: è comunque catturato e analizzabile, e i pattern mancanti
diventano nuovi parser.

### 8.4 Retry automatico

Solo per errori classificati come transitori: backoff esponenziale con jitter
(1 s, 2 s, 4 s; massimo 3 tentativi; configurabile). Ogni tentativo ha il proprio log; il
report mostra "riuscito al 2° tentativo" per trasparenza. Il rate limit rispetta
`Retry-After` quando presente.

### 8.5 Cattura dei log

- stdout e stderr letti **riga per riga** in streaming, con timestamp e canale.
- Doppia destinazione: **ring buffer** in memoria (ultime N righe per step, per la UI) e **file
  completo** su disco (`<data>/runs/<jobId>/<stepId>.log`, compresso a fine job).
- Verso la UI le righe sono inviate **a lotti** (ogni ~50 ms) tramite `tauri::ipc::Channel`,
  per non saturare l'IPC con build molto verbose.
- **Redazione dei segreti** prima di scrivere e mostrare: token GitHub (`ghp_`, `github_pat_`),
  header `Authorization`, valori di `--build-arg` marcati come segreti, URL con credenziali
  (`https://user:pass@`), pattern configurabili.
- Retention configurabile (default: 30 giorni o 2 GB).

### 8.6 ErrorReport (contesto per umani e AI)

Per ogni step fallito viene generato un report strutturato, salvato anche come Markdown
(`<data>/runs/<jobId>/<stepId>.report.md`) da passare ad Antigravity:

```markdown
# Errore: DOCKER_BUILD_STEP_FAILED — shop/api
- Job: Build & Push · Shop · 2026-12-10 14:32
- Comando: docker buildx build --progress=plain -f Dockerfile -t ghcr.io/acme/shop-api:develop-1a2b3c4 .
- Exit code: 1 · Durata: 48 s · Tentativi: 1
- Repo: C:\Projects\Shop\api · Branch: develop · HEAD: 1a2b3c4 · Dirty: no
- Strumenti: Docker 29.x, buildx 0.x, git 2.x, Windows 11

## Step fallito
#12 [build 5/7] RUN npm ci   (Dockerfile:14)

## Estratto del log (righe rilevanti)
...40 righe attorno all'errore...

## File coinvolti
- Dockerfile (riga 14)
- package-lock.json

## Log completo
<percorso del file>
```

Per BuildKit il parser identifica lo **step numerato** fallito (`#N ... ERROR`), l'istruzione
del Dockerfile e la riga; per git estrae il messaggio `error:`/`fatal:` e i file in conflitto.

### 8.7 Colorazione e notifiche

- Lo step fallito colora di rosso il Service; il colore si propaga a Project e Group (§4).
- Badge con il numero di errori aperti su ogni nodo.
- Notifica di sistema a fine job (se la finestra non è in primo piano), con esito sintetico.
- Un errore resta "aperto" finché l'operazione non riesce o l'utente lo archivia.

### 8.8 Robustezza del motore

- **Journal**: job e step sono scritti su SQLite *prima* di iniziare e aggiornati a ogni cambio
  di stato. Se l'app si chiude o va in crash, al riavvio i job in corso diventano `interrupted`
  con il log parziale disponibile e l'opzione "Riprendi i non completati".
- **Cancellazione**: uccide l'intero albero di processi (Job Object su Windows, process group su
  Linux), marca gli step `cancelled`, non lascia lock (`index.lock`) orfani: se un lock è nostro
  e il processo è morto, viene rimosso; se non è nostro, si segnala senza toccarlo.
- **Timeout** per tipo di step (default: git 2 min, build 30 min, push 15 min, AI 10 min).
- **Nessun comando costruito come stringa di shell**: sempre programma + array di argomenti.
- **Panic isolation**: un panic in un task Tokio diventa `INTERNAL_PANIC` sullo step, non
  abbatte l'app.

---

## 9. Integrazione AI con Antigravity CLI (headless)

### 9.1 Come funziona Antigravity headless

Antigravity CLI (`agy`) ha una **modalità headless/print**: `agy -p "<prompt>"` invia un singolo
prompt all'agente, ne mostra il lavoro ed esce. Quanto segue è **verificato all'inizio della
Fase 5** sulla reference ufficiale e su `agy` 1.5.28–1.5.30 installato (Windows 11), con prove
reali in una cartella temporanea isolata.

**Flag usati da Archimede** (sempre programma + array di argomenti, §8):

| Flag | Uso in Archimede | Note verificate |
|------|------------------|-----------------|
| `-p <prompt>` | prompt del template §9.3 | il prompt è l'argomento del flag |
| `--output-format stream-json` | output in diretta nel pannello AI | un oggetto JSON per riga, vedi sotto |
| `--json-schema <json>` | diagnosi strutturata (`rootCause`, `files[]`, `proposedFix`, `confidence`) | JSON inline o percorso; il risultato arriva in `result.structured_output` |
| `--mode plan` / `--mode accept-edits` | analisi / fix | **senza `--mode`, `-p` usa `auto`** (esegue comandi): Archimede lo passa sempre. Un valore sconosciuto dà solo un avviso e prosegue |
| `--settings <json>` | regole di permesso della sessione | JSON inline validato: una chiave sconosciuta fa uscire con codice 1 |
| `--print-timeout <durata>` | timeout della sessione (es. `600s`) | durata Go: un numero senza unità è rifiutato |
| `--model <id>` | modello scelto nelle impostazioni | id da `agy models`; un id sconosciuto esce con codice 1 e `status: "ERROR"` |
| `--conversation <id>` | iterazione del fix; ripresa di una sessione rimasta senza risposta | funziona con `-p` (verificato): riprende la conversazione salvata, più sicuro di `--continue` che prende l'ultima qualsiasi |
| `--add-dir <dir>` | cartella con report e log; altri repository nell'analisi di progetto | ripetibile |
| `--disable-slash-commands` | **non usato** | spegne `--mode plan` («--mode plan has no effect while slash command expansion is disabled»): la modalità piano è un comando `/plan` espanso. Il prompt di Archimede non inizia mai con `/` |
| `--dangerously-skip-permissions` | solo con l'opzione avanzata (§9.4) | le regole *deny* restano valide anche così |

Sottocomandi usati per lo stato (§6.4): `agy --version`; `agy login --status` (codice 0 con
accesso, 1 senza, ~1 s); `agy models` (righe `id<TAB>Nome` dopo «Fetching available models…»,
~4 s, solo all'apertura delle impostazioni). Esistono anche `login`, `logout`, `usage [--json]`
(quote settimanali e a 5 ore), `conversations`, `changelog`.

**Stream JSON**: eventi `init` (id della conversazione, cartella, tool disponibili, modalità dei
permessi), `step_update` (indice, stato `ACTIVE`/`DONE`/`ERROR`, tipo `user_input` /
`agent_response` / `tool` / `finish`, testo incrementale `text_delta`, tool con parametri, output
ed eventuale errore — anche i permessi negati) e un `result` finale (`status` `SUCCESS`/`ERROR`,
`response`, `error`, `duration_seconds`, `usage`, `structured_output`). Il parser
(`adapters/ai/stream.rs`) li trasforma in eventi tipizzati; le catture reali sono in
`crates/archimede-core/tests/fixtures/ai/`.

**Autenticazione**: headless riusa le credenziali salvate dal login interattivo (`agy login`,
OAuth Google). **Senza accesso `agy -p` non esce**: scrive su stderr «Authentication required.
Please visit the URL…» e aspetta 60 s un codice incollato. Archimede riconosce il messaggio,
termina subito il processo e mostra `AI_NOT_AUTHENTICATED` («esegui `agy login` in un
terminale»); prima di ogni sessione il preflight controlla `agy login --status`. Archimede non
inserisce mai credenziali né codici.

**Modelli**: dipendono dal piano dell'utente e si leggono con `agy models`. Sul piano usato per
la verifica la CLI elenca **solo modelli Gemini 4 Hydrogen** (`gemini-4-hydrogen-high`,
`-xhigh`, `-medium`, `-low`) e **nessun modello Claude**. Le impostazioni mostrano quindi i
modelli che `agy` elenca davvero (i Claude, se presenti, in un gruppo dedicato) con un avviso
quando non ce ne sono; il default è il modello predefinito della CLI.

**Modalità e permessi** (reference «Modes» e «Permissions»): le regole sono `azione(target)` con
azioni `read_file`, `write_file`, `read_url`, `execute_url`, `download_url`, `command`, `mcp`
(`command(regex:…)` per le espressioni regolari); precedenza *deny* > *ask* > *allow*; le *deny*
valgono in ogni modalità. Prova reale in `--mode plan` con
`{"permissions":{"deny":["write_file(*)","command(regex:git( .*)?)"]}}`: lettura riuscita,
scrittura negata (nessun file creato), risultato `SUCCESS` con `structured_output`. In plan mode
agy prova anche a salvare il proprio piano nella sua cartella (`~/.gemini/antigravity-cli/brain`):
la scrittura viene negata, senza effetti sull'analisi (Archimede non la mostra come avviso).

**Permessi in headless: nessuna richiesta deve restare aperta.** Un'azione senza regola (né
*allow* né *deny*) è una richiesta *ask*: in headless viene negata in automatico e **la
sessione termina con `status: "SUCCESS"` ma senza risposta**, con su stderr «jetski: no output
produced — a tool required the "read_file" permission that headless mode cannot prompt for».
Verificato con una lettura fuori dalle cartelle consentite e con una lettura in `.git/` (che agy
tratta come *ask* anche dentro un percorso consentito). Una regola *deny* esplicita invece nega
l'azione e l'agente prosegue. Per questo Archimede passa regole complete: *allow* `read_file` sui
repository e sulla cartella della sessione (nel fix anche `write_file` sui repository); *deny*
`read_file`/`write_file` su ogni `.git`, `command(*)` (nel fix con l'opzione avanzata solo i
comandi git), `write_file(*)` nell'analisi, `read_url(*)`, `execute_url(*)`, `download_url(*)`,
`mcp(*)`. Se agy si ferma comunque senza risposta (lettura fuori dai repository), Archimede
riprende **una volta** la stessa conversazione chiedendo di rispondere con quanto raccolto
(verificato: la ripresa risponde). Lo stream grezzo di ogni sessione è salvato in
`<runs>/<jobId>/ai/agy-stream.ndjson` per diagnosticare casi inattesi.

**Prova reale** (`tests/ai_real.rs`, solo con `ARCHIMEDE_REAL_AGY=1`): repository temporaneo con
una build Docker rotta di proposito (lo script cerca `config/versione.txt`, il file è
`config/version.txt`); dal job fallito, un'analisi: diagnosi strutturata corretta (riga 3 di
`build.sh`, confidenza alta) in ~70 s e ~45k token, repository invariato, due comandi tentati
dall'agente negati. Lo stream è la fixture `analisi-build-docker.ndjson`.

### 9.2 Flusso

```
ErrorReport ──► [Analizza] ──► agy -p (modalità ANALISI, sola lettura) ──► diagnosi in UI
                                         │
                                         └─► [Proponi fix] ──► agy -p (modalità FIX)
                                                  su branch dedicato archimede/fix-<jobId>
                                                         │
                                         diff in UI ◄────┘
                                              │
                    [Accetta] → resta sul branch / merge manuale   [Scarta] → torna al branch originale
                                              │
                                   [Riprova operazione fallita]
```

1. **Analisi** (default, sicura): Archimede lancia `agy` nella cartella del servizio con un
   prompt che include il percorso del report Markdown e chiede: causa radice, file coinvolti,
   fix proposto, livello di confidenza. Nessuna modifica ai file. Output via `stream-json`
   mostrato in tempo reale nel pannello AI; con `--json-schema` si ottiene anche un risultato
   strutturato (`{ rootCause, files[], proposedFix, confidence }`) da mostrare come card.
2. **Fix** (solo su richiesta esplicita): Archimede crea il branch `archimede/fix-<jobId>` dal
   branch corrente, lancia `agy` autorizzato a modificare i file, poi mostra il **diff**
   (`git diff`) nella UI. L'utente decide: accettare (resta sul branch di fix, può fare commit),
   scartare (torna al branch originale ed elimina il branch di fix), oppure chiedere una nuova
   iterazione (`--conversation <id>` della sessione, sullo stesso branch).
3. **Riprova**: con un clic si rilancia lo step fallito sul codice corretto.
4. **Analisi di progetto**: da un Project con più errori si può lanciare un'unica analisi che
   riceve tutti i report (utile quando la causa è comune, es. immagine base rotta).

### 9.3 Template del prompt (bozza)

```
Sei incaricato di analizzare un'operazione fallita nel servizio "{service}" del progetto "{project}".
Il report completo è in: {reportPath} (leggilo per primo). Il log completo è in: {logPath}.
Obiettivo: {ANALISI: individua la causa radice senza modificare file |
            FIX: correggi il problema con la modifica minima e spiega cosa hai cambiato}.
Rispondi con: causa radice, file coinvolti, correzione, confidenza (bassa/media/alta).
Non eseguire push, non modificare la configurazione git, non toccare file fuori dal repository.
```

### 9.4 Sicurezza dell'esecuzione AI

- Default: **niente auto-approvazione totale** dei tool dell'agente; `--dangerously-skip-permissions`
  è attivabile solo dalle impostazioni avanzate, con avviso, e le regole *deny* restano attive.
- **Analisi**: `--mode plan` con *deny* su `write_file(*)` e `command(*)`; il report e il log dello
  step fallito sono copiati in `<runs>/<jobId>/ai/` e letti da lì (`--add-dir`). Prima e dopo,
  Archimede confronta HEAD, stato e diff del repository: se qualcosa è cambiato lo segnala.
- **Fix**: `--mode accept-edits`, scritture consentite solo nei repository, *deny* su `.git/` e su
  ogni comando (con l'opzione avanzata solo sui comandi `git`); le modifiche avvengono **solo sul branch di fix** `archimede/fix-<jobId>`, creato dal branch
  corrente. A fine sessione Archimede le committa sul branch (`commit --no-verify`, autore
  «Archimede (AI)»): il diff mostrato è `base..branch` e scartare non lascia residui. Un fix senza
  modifiche si annulla da solo.
- Working tree pulito prima del fix (file non tracciati compresi); altrimenti stash automatico
  `archimede:ai:<jobId>` (con `--include-untracked`) dopo conferma, ripristinato quando si scarta.
- **Scarta**: ritorno al branch di partenza, `branch -D` del branch di fix, ripristino dello
  stash. **Accetta**: il repository resta sul branch di fix; merge e push restano all'utente.
- Le sessioni AI sono job dell'Operation Engine (semaforo AI = 1, timeout, annullamento, log
  redatti); non sono mai ritentate automaticamente (quota) e non aprono errori sul servizio.
  Durante una sessione le bolle coinvolte sono in stato `analyzing`.

### 9.5 Astrazione del provider

```rust
trait AiProvider: Send + Sync {
    fn name(&self) -> &'static str;
    fn health(&self, models: bool) -> BoxFuture<'_, ProviderHealth>; // installato, versione, accesso, modelli
    fn analyze(&self, req: AiRequest, run: AiRun) -> BoxFuture<'_, Result<AiOutcome, OpError>>;
    fn fix(&self, req: AiRequest, run: AiRun) -> BoxFuture<'_, Result<AiOutcome, OpError>>;
}
```

`AiRun` porta il sink del log dello step e il token di annullamento; git, branch, stash e diff
restano all'engine (`engine/ai_ops.rs`), così un altro provider deve solo eseguire l'agente.
Implementazione: `AntigravityProvider` (`adapters/ai/`). In futuro: Claude Code CLI
(`claude -p`) o altri, senza toccare il resto dell'app. Codici d'errore: `AI_CLI_MISSING`,
`AI_NOT_AUTHENTICATED`, `AI_MODEL_UNAVAILABLE`, `AI_TIMEOUT`, `AI_QUOTA_EXCEEDED`,
`AI_FIX_INVALID`, `AI_UNKNOWN`. Le sessioni sono salvate nella tabella `ai_sessions`
(migrazione 0005), con lo stesso id del job.

---

## 10. Integrazione GitHub

| Funzione | Fase | Dettagli |
|----------|------|----------|
| Riconoscere i remote GitHub | 1 | Dal remote `origin` (HTTPS/SSH) → owner/repo |
| Autenticazione | 6 | Token da `gh auth token` se `gh` è installato, altrimenti token inserito dall'utente nelle impostazioni e salvato nel keyring di sistema |
| Stato CI (GitHub Actions) per branch corrente | 6 | Badge sul servizio; un run fallito diventa un errore `GH_CI_FAILED` analizzabile con lo stesso flusso AI (log del job scaricati) |
| Pull request aperte del branch | 6 | Numero, stato, link |
| Apri su GitHub | 1 | Link diretto a repo/branch |
| Ahead/behind rispetto al remote | 1 | Senza fetch (dati locali); con fetch su richiesta |
| Rilevare repo non clonati di un'organizzazione | V2 | Suggerire servizi mancanti di un progetto |

Rate limit gestito con cache (ETag / richieste condizionali) e polling adattivo solo per i
nodi visibili.

### 10.1 Autenticazione

- All'avvio e su richiesta: se `gh` è nel `PATH` si usa `gh auth token --hostname github.com`
  (processo con argomenti, `GH_PROMPT_DISABLED`, timeout 15 s); altrimenti il token salvato
  nel keyring di sistema (chiave `github-token`), inserito dall'utente in Impostazioni →
  GitHub. Basta un token fine-grained in sola lettura (Actions, Contents, Pull request).
- Il token non viene mai scritto su file né nei log (`Debug` lo nasconde); la UI riceve solo
  origine, utente (`GET /user`), presenza nel keyring, errore e limite di richieste.
- Token rifiutato → `GH_AUTH`; rete assente → `GH_NETWORK` (il token resta, si riprova).

### 10.2 CI e pull request

- Client `octocrab` (rustls, senza redirect automatici) con `User-Agent`, versione dell'API
  `2022-11-28` e timeout (10 s connessione, 30 s lettura). Le richieste sono solo `GET`.
- Per ogni servizio con remote GitHub e un branch: `GET /repos/{o}/{r}/actions/runs?branch=…`
  → ultimo run di ogni workflow, stato sintetico (in coda, in corso, riuscita, fallita,
  annullata, saltata) e confronto del commit con HEAD locale; `GET /pulls?head=o:branch`
  → PR aperte (numero, titolo, bozza, link).
- Repository rinominati o trasferiti: l'API risponde `301` verso `/repositories/{id}/…`; il
  redirect si segue solo verso lo stesso host (token ed ETag inclusi) e i redirect permanenti
  vengono ricordati. Lo storage dei log (altro host) non riceve mai il token.
- Badge della CI sulle bolle dei servizi e nell'elenco del progetto; nell'inspector: stato,
  run con link, PR con link, "Controlla ora" e "Fetch" (job di fetch, aggiorna ahead/behind).

### 10.3 Polling e rate limit

- La UI comunica al core solo cosa è a schermo (`github_watch`): servizi **visibili** (bolle
  del progetto aperto e servizio selezionato) e **di sfondo** (servizi dentro le bolle di
  progetti e gruppi a schermo), più lo stato della finestra (visibile e attiva).
- Cadenza: 20 s con una CI in corso, 60 s nei 10 minuti dopo un cambiamento, 5 minuti a
  riposo; PR ogni 5 minuti e solo per i visibili; i servizi di sfondo leggono solo la CI, a
  cadenza di riposo. Sotto il 10% di richieste rimaste gli intervalli si moltiplicano per 4.
- Finestra senza focus o minimizzata (eventi nativi `Focused`/`Resized` + `is_minimized()`:
  in WebView2 `document.visibilityState` non cambia quando la finestra viene minimizzata) o
  pagina nascosta → nessuna richiesta: il ciclo aspetta un segnale senza timer. Al ritorno
  del focus i controlli scaduti partono subito. Cambio di branch o di HEAD → nuovo
  controllo immediato. Verificato con l'exe di release: minimizzata oltre la scadenza dei
  5 minuti nessuna richiesta, al ripristino un giro immediato di soli `304`.
- Ogni risposta con `ETag` va in cache (LRU, 2048 voci); le richieste successive sono
  condizionali e un `304` non consuma il limite. Verificato su 29 repository reali: il secondo
  giro completo è fatto solo di `304`.
- Limite primario (`x-ratelimit-remaining: 0`) o secondario (`Retry-After`, `403/429`) →
  `GH_RATE_LIMIT` con l'ora di ripresa: tutte le letture si sospendono fino ad allora e
  l'inspector mostra l'attesa. Altri errori: backoff per servizio da 30 s a 15 minuti.

### 10.4 Run falliti come errori

- Un run fallito sul branch corrente (ultimo run del workflow) diventa un job dell'Operation
  Engine con un solo step "CI GitHub": scarica i log dei job falliti (`filter=latest`, al
  massimo 5 job, ultimo MiB di ciascuno, senza timestamp, sequenze ANSI e righe `##[debug]`)
  e fallisce con `GH_CI_FAILED` (step e job nella posizione, file del workflow).
- L'errore apre lo slot `github_ci` del servizio: anello rosso, ErrorReport e analisi AI con
  lo stesso flusso della Fase 5. Ogni run (id + tentativo) si importa una volta sola, anche
  dopo un riavvio o un'archiviazione (tabella `github_ci_imports`).
- Quando la CI torna verde (o senza run) lo slot si chiude da solo.

---

## 11. Architettura software

### 11.1 Vista d'insieme

```
┌──────────────────────────── UI (Svelte 5, WebView) ─────────────────────────────┐
│  Canvas Costellazione · Inspector · Dock · Palette · Dialog · Log viewer · AI     │
│  Stores reattivi (runes) ◄── eventi di stato        comandi tipizzati ──►         │
└───────────────────────────────▲─────────────────────────────┬────────────────────┘
                                │ Channel/Events (batch)      │ invoke (tauri-specta)
┌───────────────────────────────┴──── Tauri 2 shell ──────────▼────────────────────┐
│                                archimede-app                                       │
│  comandi IPC · capability · tray/notifiche · finestra/effetti · updater             │
└───────────────────────────────▲─────────────────────────────┬────────────────────┘
                                │                             │
┌───────────────────────────────┴──── archimede-core (Rust, senza Tauri) ──────────┐
│ discovery │ model+store(SQLite) │ operation engine │ log store │ error analyzer     │
│ adapters: git (gix + CLI) · docker (bollard + CLI) · github (octocrab) · ai (agy)   │
│ process runner (tokio + process-wrap) · secrets (keyring) · settings                │
└─────────────────────────────────────────────────────────────────────────────────────┘
```

`archimede-core` non dipende da Tauri: è testabile con `cargo test`, riutilizzabile (es. una
futura CLI `archimede` o un runtime CEF) e mantiene la UI sottile.

### 11.2 Struttura delle cartelle

```
Archimede/
├── Cargo.toml                 # workspace
├── crates/
│   ├── archimede-core/        # dominio, engine, adapter, parser errori
│   │   ├── src/discovery/
│   │   ├── src/model/
│   │   ├── src/store/         # SQLite + migrazioni
│   │   ├── src/engine/        # job, step, scheduler, policy, retry, journal
│   │   ├── src/process/       # runner, cancellazione, timeout
│   │   ├── src/adapters/{git,docker,github,ai}/
│   │   ├── src/errors/        # tassonomia, parser, ErrorReport
│   │   └── tests/fixtures/    # log reali di errori per i test dei parser
│   └── archimede-app/         # Tauri 2 (src-tauri)
├── ui/                        # Svelte 5 + Vite + TS
│   ├── src/lib/canvas/        # costellazione, simulazione (worker), bolle
│   ├── src/lib/glass/         # design system, tier, token
│   ├── src/lib/components/
│   ├── src/lib/stores/
│   └── src/lib/bindings.ts    # generato da tauri-specta
├── docs/
│   └── ARCHIMEDE.md           # questo documento
└── .github/workflows/         # CI Windows + Linux
```

### 11.3 IPC

- **Comandi** (request/response) per query e avvio operazioni: `list_tree`, `get_service`,
  `plan_operation`, `start_job`, `cancel_job`, `get_job_log`, `start_ai_session`, ecc.
- **Channel** per gli stream ad alto volume (log, output AI), con invio a lotti.
- **Eventi** per i cambi di stato del modello (`node_health_changed`, `job_updated`,
  `tree_changed`) — la UI non fa polling.
- Tipi condivisi generati con tauri-specta: un errore di contratto è un errore di compilazione.

### 11.4 Operation Engine

- Coda di job con **semafori per risorsa** (git: 8, docker build: 2, docker push: 4, AI: 1;
  configurabili).
- Un job è un **DAG di step** (es. build → push per servizio; dipendenze compose tra servizi).
- Ogni step: preflight → esecuzione con timeout → classificazione esito → eventuale retry →
  report. Tutte le transizioni sono scritte nel journal.
- Le politiche (§7.5) sono parametri del job, non codice ad hoc per ogni operazione.

### 11.5 Configurazione e dati

Percorsi standard per OS (crate `directories`): config in `config.toml`, dati (SQLite, log,
report) nella cartella dati dell'utente. Nessun dato fuori da lì, a parte il branch di fix AI e
gli eventuali stash nei repo (sempre espliciti).

---

## 12. Design system: liquid glass ad alte prestazioni

### 12.1 Linguaggio visivo

- **Sfondo "aurora"**: gradiente morbido a più fuochi di colore, scuro di default (tema chiaro
  disponibile). È un'immagine/gradiente statico o animato molto lentamente via `transform`.
- **Superfici di vetro**: traslucenza, sfocatura dello sfondo, leggera saturazione, bordo
  interno da 1 px con gradiente (riflesso speculare in alto a sinistra), ombra morbida e
  ampia, rumore finissimo (noise) per evitare il banding.
- **Bolle dei progetti**: sfere di vetro con riflesso curvo, bordo che porta lo stato di salute,
  icona/monogramma e nome; leggero galleggiamento (fluttuazione lenta e indipendente).
- **Tipografia**: Inter (variabile) per l'interfaccia, JetBrains Mono per log e codice.
- **Movimento**: molle fisiche (classe `Spring` di Svelte) per zoom, apertura pannelli e
  morph bolla → vista progetto; durate brevi (150–350 ms), mai animazioni bloccanti.

### 12.2 Budget di prestazioni (requisiti, verificati in CI/manualmente)

| Metrica | Obiettivo |
|---------|-----------|
| Frame rate durante interazioni | 60 fps stabili (120 su schermi ad alta frequenza se il tier lo consente) |
| CPU a riposo (finestra aperta, nessun job) | ~0% — nessun loop di animazione attivo inutilmente |
| RAM a riposo | Processo Archimede (core Rust) < 60 MB privati; heap JS della UI < 40 MB. La webview si misura a parte (vedi sotto) |
| Avvio a primo contenuto | < 1 s; albero progetti da cache SQLite, scansione in background |
| Log streaming | 10.000 righe/s senza perdita di frame (lista virtualizzata, batch) |
| Nodi sul canvas | 300 bolle a 60 fps nel tier Bilanciato |

**Come si misura la RAM.** Il budget riguarda ciò che l'app controlla: la memoria privata
del solo processo `archimede` (core Rust, cache, watcher) e l'heap JavaScript della pagina.
I processi della webview (WebView2 su Windows: renderer, GPU, rete; WebKitGTK su Linux)
sono condivisi con il runtime del sistema e dipendono dal driver grafico: su Windows 11
valgono da soli ~250–300 MB privati (di cui il processo GPU 180–220 MB), uguali in tier
Alto e Prestazioni. Si riportano come riferimento ma non fanno parte del budget: il vecchio
obiettivo "< 150 MB app + webview" non era raggiungibile con nessuna webview di sistema.

Misure della 1.0 (Windows 11) e audit di accessibilità: [AUDIT.md](AUDIT.md).

### 12.3 Glass a livelli (tier)

| Tier | Dove | Tecnica |
|------|------|---------|
| **Alto** | Windows (WebView2/Chromium), macOS (WKWebView), Linux con runtime CEF in futuro | `backdrop-filter: blur() saturate()` sui pannelli; effetto finestra di sistema (Mica/Acrylic su Windows 11 via `window-vibrancy`, vibrancy su macOS) |
| **Bilanciato** | Default su Linux WebKitGTK o GPU deboli | **Finto vetro**: lo sfondo aurora viene renderizzato una volta in versione sfocata; pannelli e bolle mostrano quella texture allineata alla loro posizione + overlay traslucido + riflessi. Aspetto quasi identico, costo di blur nullo |
| **Prestazioni** | Scelto dall'utente o con frame time alto | Superfici semitrasparenti piatte, niente blur né glow, animazioni ridotte |

Selezione automatica: piattaforma + feature detection + probe del frame time nei primi secondi;
sovrascrivibile in Impostazioni → "Qualità effetti: Auto / Alto / Bilanciato / Prestazioni".

**Nota importante**: anche nel tier Alto le **bolle** usano la tecnica del finto vetro
(texture pre-sfocata). Il blur live è riservato a pochi pannelli grandi (barra, inspector, dock,
dialog: massimo ~4 superfici contemporanee). Decine di `backdrop-filter` animati sono la causa
principale di jank negli effetti glass.

### 12.4 Regole di performance per il frontend

1. Si animano **solo** `transform` e `opacity`; mai `width/height/top/left/filter` durante
   un'animazione.
2. **Un solo loop `requestAnimationFrame`** per tutto il canvas, che si **ferma** quando la
   simulazione è stabile, la finestra non è visibile (`visibilitychange`) o c'è
   `prefers-reduced-motion`.
3. La simulazione di layout (d3-force) gira in un **Web Worker**; il thread UI applica solo le
   posizioni.
4. `will-change` solo durante le animazioni, rimosso dopo.
5. `contain: layout paint` sui componenti isolati; liste lunghe sempre virtualizzate.
6. Aggiornamenti di stato dal backend a lotti; nessun polling dalla UI.
7. Font locali (nessuna rete), SVG per icone, niente librerie UI pesanti.
8. Ogni PR che tocca il canvas include una misura con il profiler (trace o FPS overlay di
   debug integrato, attivabile con `Ctrl+Shift+P`).

### 12.5 Token di design (bozza)

```css
:root {
  --glass-bg: rgb(255 255 255 / 0.06);
  --glass-border: linear-gradient(135deg, rgb(255 255 255 / .35), rgb(255 255 255 / .05));
  --glass-blur: 24px;
  --glass-saturate: 160%;
  --radius-panel: 20px;
  --radius-bubble: 50%;
  --state-ok:   oklch(0.78 0.12 155);
  --state-run:  oklch(0.75 0.13 230);
  --state-warn: oklch(0.82 0.14 80);
  --state-err:  oklch(0.68 0.20 25);
  --state-ai:   oklch(0.70 0.17 300);
  --ease-spring: cubic-bezier(.2, .9, .25, 1.1);
}
```

Da rifinire nella Fase 2 con una pagina "playground" del design system interna all'app.

---

## 13. Sicurezza e privacy

- **Tauri capabilities** minime: la UI non ha accesso diretto a filesystem o shell; tutto passa
  dai comandi Rust con validazione degli input (path dentro le radici del workspace).
- **CSP** restrittiva, nessun contenuto remoto caricato nella webview.
- **Nessuna shell**: comandi lanciati come programma + argomenti; nomi di branch/immagini
  validati (niente argomenti che iniziano con `-`, uso di `--` dove serve).
- **Segreti** solo nel keyring di sistema; mai nei log (redazione §8.5), mai nel DB in chiaro.
- **Credenziali Docker/git**: Archimede non le legge né le salva; si affida ai credential helper
  dell'utente.
- **AI**: modifiche solo su branch dedicato, niente push, niente auto-approvazione di default.
- **Nessuna telemetria**. I report di crash restano locali; l'utente può esportarli.

---

## 14. Qualità, test e CI

| Livello | Strumenti | Cosa copre |
|---------|-----------|------------|
| Unit (Rust) | `cargo test` | Raggruppamento, policy, retry, classificazione errori, redazione segreti |
| Parser errori | Fixture di **log reali** (`tests/fixtures/`) | Ogni codice errore ha almeno un log di esempio; un errore nuovo visto in uso = nuova fixture |
| Integrazione (Rust) | Repo git temporanei creati nei test; Docker in CI Linux | Branch switch multi-repo con rollback, stash, build/push verso registry locale (`registry:2`) |
| Unit (UI) | Vitest | Store, aggregazione stati, componenti logici |
| E2E | WebdriverIO + `tauri-driver` sull'app di debug (`e2e/`; Windows con msedgedriver, Linux con WebKitWebDriver e xvfb) | Introduzione, menu contestuale (mouse e tastiera), job git reale, report dell'errore, pannello AI con l'agy finto |
| Performance | Benchmark scansione (criterion), misure FPS manuali per tier | Budget §12.2 |
| Lint/format | `clippy -D warnings`, `rustfmt`, ESLint, Prettier, `svelte-check` | Sempre in CI |

CI su GitHub Actions con matrice **windows-latest + ubuntu-latest** (macOS dalla Fase 8): lint e
test su ogni PR; build dei bundle con artefatti scaricabili su `main` e a richiesta
("Run workflow" sul branch della PR), perché la build di release con LTO è la parte più lenta.

---

## 15. Packaging e distribuzione

| OS | Formati | Note |
|----|---------|------|
| Windows 10/11 | NSIS (`.exe`) e MSI | WebView2 incluso tramite bootstrapper; firma del codice consigliata (SmartScreen) |
| Linux | AppImage, `.deb`, `.rpm` | Dipendenza WebKitGTK 4.1; test su Ubuntu LTS e Fedora |
| macOS (Fase 8) | `.dmg` / `.app` | Firma e notarizzazione Apple |

Aggiornamenti automatici con `tauri-plugin-updater` (manifest `latest.json` su GitHub Releases,
pacchetti firmati; controllo su richiesta da Impostazioni → Informazioni). Versionamento SemVer,
note di release generate dai commit (`scripts/changelog.mjs`: PR unite con i loro commit).
Release in bozza a ogni tag `v*` con installazione e avvio verificati: vedi [RELEASE.md](RELEASE.md).

---

## 16. Roadmap

Stime indicative per una persona con supporto AI; ogni fase termina con una build installabile
e criteri di accettazione verificabili.

### Fase 0 — Fondamenta (≈ 1 settimana)
- Workspace Cargo (`archimede-core`, `archimede-app`) + UI Svelte 5/Vite/TS.
- tauri-specta configurato, primo comando tipizzato end-to-end.
- CI Windows + Linux con lint, test, build.
- Logging interno strutturato (`tracing`), percorsi config/dati, SQLite con migrazioni.
- **Accettazione**: l'app si installa ed avvia su Windows e Linux; la CI è verde.

### Fase 1 — Discovery e modello (≈ 1–2 settimane)
- Scelta radici del workspace, scansione, regole R1–R4, rilevamento Dockerfile/compose.
- Stato git in lettura (gix): branch, dirty, ahead/behind, remote GitHub.
- Override utente (rinomina, unisci, dividi, sposta, escludi, gruppi) persistiti.
- Watcher incrementale.
- **Accettazione**: su `C:\Projects` i progetti multi-repo sono raggruppati correttamente;
  100 repo scansionati in < 3 s; gli override sopravvivono a riscansioni e riavvii.

### Fase 2 — Interfaccia liquid glass e canvas (≈ 2 settimane)
- Design system (token, tier glass, playground interno).
- Canvas Costellazione: bolle, simulazione in worker, zoom/morph nel progetto, breadcrumb.
- Inspector, dock (vuoto), command palette, menu contestuale (azioni ancora non attive).
- Onboarding e stati di degradazione strumenti.
- **Accettazione**: budget §12.2 rispettati nei tier Alto (Windows) e Bilanciato (Linux);
  navigazione completa da tastiera.

### Fase 3 — Operation Engine, errori e git (≈ 2–3 settimane) — **cuore del prodotto**
- Job/Step/DAG, semafori, politiche, journal, cancellazione albero processi, timeout.
- Log store (ring buffer + file + compressione + redazione), log viewer virtualizzato.
- Tassonomia errori, parser git, retry con backoff, ErrorReport Markdown.
- Operazioni git: fetch, pull ff-only, branch switch singolo e multi-servizio con stash e rollback.
- Colorazione e propagazione stati, notifiche.
- **Accettazione**: suite di test con scenari di errore (dirty, branch mancante, lock, rete giù,
  crash simulato a metà job) tutti gestiti con esito e report corretti; nessun job rimane
  "in corso" dopo un riavvio.

### Fase 4 — Docker build & push (≈ 2 settimane)
- Adapter bollard (stato daemon) + CLI buildx/push.
- Configurazione registry e strategia di tag per progetto; `archimede.toml`.
- Build/push/build&push per servizio, progetto, gruppo; pipeline per servizio; DAG da compose.
- Parser BuildKit (step fallito, riga Dockerfile), errori registry (auth, rate limit, 5xx).
- "Riprova solo i falliti".
- **Accettazione**: build & push di un progetto di ≥ 5 servizi verso un registry locale con un
  servizio volutamente rotto → 4 pushati, 1 rosso con report che indica step e riga esatti.

### Fase 5 — Antigravity headless (≈ 1–2 settimane)
- Verifica flag/modelli sulla reference ufficiale di `agy`; `AiProvider` + `AntigravityProvider`.
- Health check (installato, autenticato), selezione modello Claude.
- Modalità Analisi (stream-json + output strutturato), pannello AI.
- Modalità Fix su branch dedicato, diff viewer, accetta/scarta, iterazione, riprova operazione.
- Analisi aggregata di progetto.
- **Accettazione**: da un build fallito a diagnosi visibile in 1 clic; un fix proposto può
  essere visto come diff, accettato o scartato senza lasciare residui nel repo.

### Fase 6 — GitHub (≈ 1 settimana)
- Autenticazione (`gh auth token` / keyring), stato GitHub Actions, PR del branch.
- Run CI falliti come errori analizzabili con lo stesso flusso AI.
- **Accettazione**: badge CI corretti e aggiornati senza superare il rate limit.

### Fase 7 — Hardening e release 1.0 Windows + Linux (≈ 2 settimane)
- Test E2E, audit prestazioni e accessibilità, gestione casi limite (path lunghi su Windows,
  CRLF, repo enormi, submodule, worktree).
- Installer, firma, updater, documentazione utente.
- **Accettazione**: 1.0 pubblicata su GitHub Releases; nessun bug bloccante aperto.

### Fase 8 — macOS e runtime CEF (post 1.0)
- Build, firma e notarizzazione macOS; vibrancy nativa.
- Valutazione di Tauri 3 + runtime CEF su Linux (tier Alto ovunque) quando stabile.

### Backlog (V2 e oltre)
- `docker compose up/down` locale e stato dei container per servizio.
- Grafo delle dipendenze tra servizi (da compose, env, import) visualizzato sul canvas.
- Provider AI alternativi (Claude Code CLI), analisi automatica opzionale a ogni errore.
- Monorepo come progetto multi-servizio (R3 esteso).
- Più registry per progetto, firma delle immagini, scansione vulnerabilità.
- Suggerimento di repo mancanti dall'organizzazione GitHub.
- Profili di operazione salvati ("Release Shop": pull → build → push di 5 servizi specifici).
- CLI `archimede` riusando `archimede-core`.

### Definizione di MVP
Fasi 0–5: discovery + canvas glass + engine con gestione errori + git + Docker + Antigravity.
È il minimo che realizza la promessa centrale: *vedo tutto, agisco per livello, ogni errore è
catturato, colorato e analizzabile con Claude*.

---

## 17. Rischi e mitigazioni

| Rischio | Impatto | Probabilità | Mitigazione |
|---------|---------|-------------|-------------|
| Blur lento/assente su Linux WebKitGTK | Estetica degradata | Alta | Tier Bilanciato (finto vetro) come default Linux; runtime CEF in futuro |
| CLI Antigravity cambia flag/output | Integrazione AI rotta | Media | Adapter isolato, health check con versione, test sull'output, provider alternativi |
| Modelli Claude non disponibili sul piano dell'utente | AI non utilizzabile | Media | Health check chiaro, fallback su modello disponibile scelto dall'utente |
| Output di Docker/git non riconosciuto | Errore classificato `*_UNKNOWN` | Media | Report comunque completo; fixture e parser aggiunti iterativamente |
| Operazioni multi-repo lasciano stato misto | Confusione | Media | Preflight, transazionalità, rollback, stash tracciati |
| Differenze Windows/Linux (path, processi, CRLF) | Bug specifici di OS | Media | CI su entrambi, astrazione process runner, test con path lunghi e spazi |
| Tauri 3 introduce breaking change | Lavoro di migrazione | Media | `archimede-core` indipendente da Tauri; migrazione solo nello strato app |
| Prestazioni del canvas con molti nodi | Jank | Bassa | Worker, transform-only, budget misurati, tier Prestazioni |

---

## 18. Decisioni aperte

Da chiudere all'inizio della fase indicata:

| # | Decisione | Fase | Proposta |
|---|-----------|------|----------|
| D1 | Registry di default | 4 | **Decisa**: nessun default globale, impostato per progetto (UI o `archimede.toml`) |
| D2 | Strategia di tag di default | 4 | **Decisa**: `<branch-normalizzato>-<sha7>` + `latest` opzionale (spento di default) |
| D3 | Distribuzioni Linux di riferimento | 7 | **Decisa**: Ubuntu 24.04 LTS (`.deb`, AppImage) e l'ultima Fedora (`.rpm`); installazione e avvio verificati dal workflow di release ([RELEASE.md](RELEASE.md)) |
| D4 | Licenza e repository (pubblico/privato) | 0 | **Decisa**: doppia licenza `MIT OR Apache-2.0`; repository pubblico per la 1.0 (serve anche all'updater: `latest.json` è letto senza autenticazione) |
| D5 | Lingua dell'interfaccia | 2 | Italiano + inglese con i18n fin dall'inizio |
| D6 | Analisi AI automatica a ogni errore | 5 | **Decisa**: disattivata di default (consumo di quota), attivabile nelle impostazioni; parte solo se agy è pronto, una sessione per job fallito |

---

## 19. Fonti

- Tauri — Linux graphics issues (WebKitGTK, DMABUF, NVIDIA): https://v2.tauri.app/develop/debug/linux-graphics/
- WebKit Bug 303811 — `backdrop-filter` non funzionante con il workaround DMABUF: https://bugs.webkit.org/show_bug.cgi?id=303811
- Tauri 3 — runtime Chromium Embedded Framework (alpha): https://v3.tauri.app/develop/cef/
- Release `tauri-runtime-cef` v3.0.0-alpha.6: https://github.com/tauri-apps/tauri/releases/tag/tauri-runtime-cef-v3.0.0-alpha.6
- Antigravity CLI — Headless mode: https://antigravity.google/docs/cli/headless/
- Antigravity CLI — Command reference: https://antigravity.google/docs/cli/reference/
- Antigravity — Scelta del modello: https://antigravity.google/docs/models
- Antigravity CLI — Modes: https://antigravity.google/docs/cli/modes/
- Antigravity — Permissions (CLI): https://antigravity.google/docs/permissions?tab=cli
- Antigravity — Sandbox (CLI): https://antigravity.google/docs/sandbox?tab=cli
- Antigravity — Settings (CLI): https://antigravity.google/docs/settings?tab=cli
