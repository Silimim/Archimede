//! Tassonomia degli errori delle operazioni (§8.3), parser dell'output degli strumenti
//! e `ErrorReport` (§8.6).
//!
//! Ogni errore ha un **codice stabile**, una **categoria**, un flag **ritentabile**, un
//! **messaggio** e un **suggerimento** in italiano. I codici sono la base della colorazione,
//! dei retry automatici e del contesto passato all'AI: una volta pubblicati non cambiano.
//!
//! Da non confondere con [`crate::Error`], che descrive i guasti interni di Archimede.
//!
//! - [`git`]: classificazione dell'output della CLI `git` (stderr + exit code);
//! - [`docker`]: parser di BuildKit (`docker buildx build --progress=plain`) e degli errori
//!   dei registry (`docker push`);
//! - [`report`]: report Markdown di uno step fallito.

pub mod docker;
pub mod git;
pub mod report;

use serde::{Deserialize, Serialize};
use specta::Type;

/// Categoria di un errore (§8.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCategory {
    /// Ambiente (strumenti mancanti, disco pieno).
    Env,
    /// Repository e CLI git.
    Git,
    /// Build delle immagini Docker (Fase 4).
    DockerBuild,
    /// Push verso un registry (Fase 4).
    DockerPush,
    /// API di GitHub (Fase 6).
    Github,
    /// Analisi AI con Antigravity (Fase 5).
    Ai,
    /// Esecuzione dei processi esterni.
    Process,
    /// Azioni dell'utente (annullamento).
    User,
    /// Bug o guasti interni di Archimede.
    Internal,
}

/// Codici stabili. Le costanti evitano refusi nel codice che li produce.
pub mod codes {
    #![allow(missing_docs)]
    pub const ENV_GIT_MISSING: &str = "ENV_GIT_MISSING";
    pub const ENV_GIT_TOO_OLD: &str = "ENV_GIT_TOO_OLD";
    pub const ENV_DISK_LOW: &str = "ENV_DISK_LOW";
    pub const ENV_DOCKER_MISSING: &str = "ENV_DOCKER_MISSING";
    pub const ENV_PATH_TOO_LONG: &str = "ENV_PATH_TOO_LONG";
    pub const ENV_UNKNOWN: &str = "ENV_UNKNOWN";

    pub const GIT_REPO_INVALID: &str = "GIT_REPO_INVALID";
    pub const GIT_DIRTY_WORKTREE: &str = "GIT_DIRTY_WORKTREE";
    pub const GIT_OPERATION_IN_PROGRESS: &str = "GIT_OPERATION_IN_PROGRESS";
    pub const GIT_INDEX_LOCKED: &str = "GIT_INDEX_LOCKED";
    pub const GIT_BRANCH_NOT_FOUND: &str = "GIT_BRANCH_NOT_FOUND";
    pub const GIT_BRANCH_INVALID: &str = "GIT_BRANCH_INVALID";
    pub const GIT_BRANCH_IN_WORKTREE: &str = "GIT_BRANCH_IN_WORKTREE";
    pub const GIT_AUTH_FAILED: &str = "GIT_AUTH_FAILED";
    pub const GIT_NETWORK: &str = "GIT_NETWORK";
    pub const GIT_REMOTE_NOT_FOUND: &str = "GIT_REMOTE_NOT_FOUND";
    pub const GIT_NOT_FAST_FORWARD: &str = "GIT_NOT_FAST_FORWARD";
    pub const GIT_CHECKOUT_CONFLICT: &str = "GIT_CHECKOUT_CONFLICT";
    pub const GIT_NO_UPSTREAM: &str = "GIT_NO_UPSTREAM";
    pub const GIT_DETACHED_HEAD: &str = "GIT_DETACHED_HEAD";
    pub const GIT_STASH_CONFLICT: &str = "GIT_STASH_CONFLICT";
    pub const GIT_PUSH_REJECTED: &str = "GIT_PUSH_REJECTED";
    pub const GIT_PUSH_DECLINED: &str = "GIT_PUSH_DECLINED";
    pub const GIT_COMMIT_MESSAGE_MISSING: &str = "GIT_COMMIT_MESSAGE_MISSING";
    pub const GIT_IDENTITY_MISSING: &str = "GIT_IDENTITY_MISSING";
    pub const GIT_COMMIT_FAILED: &str = "GIT_COMMIT_FAILED";
    pub const GIT_UNKNOWN: &str = "GIT_UNKNOWN";

    pub const DOCKER_DAEMON_UNAVAILABLE: &str = "DOCKER_DAEMON_UNAVAILABLE";
    pub const DOCKER_BUILDX_MISSING: &str = "DOCKER_BUILDX_MISSING";
    pub const DOCKER_DOCKERFILE_NOT_FOUND: &str = "DOCKER_DOCKERFILE_NOT_FOUND";
    pub const DOCKER_DOCKERFILE_INVALID: &str = "DOCKER_DOCKERFILE_INVALID";
    pub const DOCKER_NAME_INVALID: &str = "DOCKER_NAME_INVALID";
    pub const DOCKER_BUILD_STEP_FAILED: &str = "DOCKER_BUILD_STEP_FAILED";
    pub const DOCKER_BUILD_BASE_IMAGE_PULL: &str = "DOCKER_BUILD_BASE_IMAGE_PULL";
    pub const DOCKER_BUILD_OOM: &str = "DOCKER_BUILD_OOM";
    pub const DOCKER_BUILD_UNKNOWN: &str = "DOCKER_BUILD_UNKNOWN";

    pub const DOCKER_PUSH_DENIED: &str = "DOCKER_PUSH_DENIED";
    pub const DOCKER_PUSH_NETWORK: &str = "DOCKER_PUSH_NETWORK";
    pub const DOCKER_REGISTRY_RATE_LIMIT: &str = "DOCKER_REGISTRY_RATE_LIMIT";
    pub const DOCKER_REGISTRY_5XX: &str = "DOCKER_REGISTRY_5XX";
    pub const DOCKER_REGISTRY_NOT_CONFIGURED: &str = "DOCKER_REGISTRY_NOT_CONFIGURED";
    pub const DOCKER_REGISTRY_NO_AUTH: &str = "DOCKER_REGISTRY_NO_AUTH";
    pub const DOCKER_IMAGE_NOT_FOUND: &str = "DOCKER_IMAGE_NOT_FOUND";
    pub const DOCKER_PUSH_UNKNOWN: &str = "DOCKER_PUSH_UNKNOWN";

    pub const GH_AUTH: &str = "GH_AUTH";
    pub const GH_RATE_LIMIT: &str = "GH_RATE_LIMIT";
    pub const GH_NOT_FOUND: &str = "GH_NOT_FOUND";
    pub const GH_NETWORK: &str = "GH_NETWORK";
    pub const GH_CI_FAILED: &str = "GH_CI_FAILED";
    pub const GH_UNKNOWN: &str = "GH_UNKNOWN";

    pub const AI_CLI_MISSING: &str = "AI_CLI_MISSING";
    pub const AI_NOT_AUTHENTICATED: &str = "AI_NOT_AUTHENTICATED";
    pub const AI_TIMEOUT: &str = "AI_TIMEOUT";
    pub const AI_MODEL_UNAVAILABLE: &str = "AI_MODEL_UNAVAILABLE";
    pub const AI_QUOTA_EXCEEDED: &str = "AI_QUOTA_EXCEEDED";
    pub const AI_FIX_INVALID: &str = "AI_FIX_INVALID";
    pub const AI_UNKNOWN: &str = "AI_UNKNOWN";

    pub const PROCESS_TIMEOUT: &str = "PROCESS_TIMEOUT";
    pub const PROCESS_KILLED: &str = "PROCESS_KILLED";
    pub const PROCESS_SPAWN_FAILED: &str = "PROCESS_SPAWN_FAILED";
    pub const PROCESS_UNKNOWN: &str = "PROCESS_UNKNOWN";

    pub const CANCELLED: &str = "CANCELLED";

    pub const INTERNAL_PANIC: &str = "INTERNAL_PANIC";
    pub const INTERNAL_DB: &str = "INTERNAL_DB";
    pub const INTERNAL_IO: &str = "INTERNAL_IO";
    pub const INTERNAL_UNKNOWN: &str = "INTERNAL_UNKNOWN";
}

/// Definizione di un codice nella tassonomia.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ErrorSpec {
    /// Codice stabile.
    pub code: &'static str,
    /// Categoria.
    pub category: ErrorCategory,
    /// L'errore è transitorio: il motore può ritentare in automatico (§8.4).
    pub retryable: bool,
    /// Messaggio leggibile.
    pub message: &'static str,
    /// Cosa può fare l'utente.
    pub suggestion: &'static str,
}

const fn spec(
    code: &'static str,
    category: ErrorCategory,
    retryable: bool,
    message: &'static str,
    suggestion: &'static str,
) -> ErrorSpec {
    ErrorSpec {
        code,
        category,
        retryable,
        message,
        suggestion,
    }
}

use ErrorCategory as C;
use codes::*;

/// La tassonomia completa (§8.3). Ogni categoria ha il suo `*_UNKNOWN`.
pub const TAXONOMY: &[ErrorSpec] = &[
    // ENV
    spec(
        ENV_GIT_MISSING,
        C::Env,
        false,
        "git non è installato o non è nel PATH",
        "Installa git (https://git-scm.com) e riavvia Archimede.",
    ),
    spec(
        ENV_GIT_TOO_OLD,
        C::Env,
        false,
        "la versione di git installata è troppo vecchia",
        "Aggiorna git almeno alla versione 2.23.",
    ),
    spec(
        ENV_PATH_TOO_LONG,
        C::Env,
        false,
        "la cartella del repository supera il limite di 260 caratteri di Windows",
        "Sposta il repository in un percorso più corto, oppure abilita i percorsi lunghi di Windows (LongPathsEnabled) ed esegui git config --system core.longpaths true.",
    ),
    spec(
        ENV_DISK_LOW,
        C::Env,
        false,
        "lo spazio libero su disco è insufficiente",
        "Libera spazio sul disco e riprova.",
    ),
    spec(
        ENV_DOCKER_MISSING,
        C::Env,
        false,
        "la CLI docker non è installata o non è nel PATH",
        "Installa Docker Desktop (o Docker Engine con il plugin buildx) e riavvia Archimede.",
    ),
    spec(
        ENV_UNKNOWN,
        C::Env,
        false,
        "problema dell'ambiente non riconosciuto",
        "Controlla il log dello step per i dettagli.",
    ),
    // GIT
    spec(
        GIT_REPO_INVALID,
        C::Git,
        false,
        "la cartella non è più un repository git valido",
        "Verifica che il repository esista ancora e riscansiona il workspace.",
    ),
    spec(
        GIT_DIRTY_WORKTREE,
        C::Git,
        false,
        "ci sono modifiche non committate",
        "Fai commit delle modifiche, oppure scegli la politica «stash automatico» o «salta servizio».",
    ),
    spec(
        GIT_OPERATION_IN_PROGRESS,
        C::Git,
        false,
        "c'è un'operazione git in corso (merge, rebase, cherry-pick…)",
        "Completa o annulla l'operazione in corso (es. `git merge --abort`) e riprova.",
    ),
    spec(
        GIT_INDEX_LOCKED,
        C::Git,
        false,
        "il repository è bloccato da un altro processo git (index.lock)",
        "Chiudi gli altri programmi che usano git sul repository (IDE, terminali). Se nessuno lo sta usando, elimina il file .git/index.lock.",
    ),
    spec(
        GIT_BRANCH_NOT_FOUND,
        C::Git,
        false,
        "il branch non esiste né in locale né sui remote",
        "Fai un fetch per aggiornare i branch remoti, oppure scegli la politica «crea da branch di default».",
    ),
    spec(
        GIT_BRANCH_IN_WORKTREE,
        C::Git,
        false,
        "il branch è già attivo in un altro worktree",
        "Un branch può essere attivo in un solo worktree alla volta: lavora in quel worktree oppure scegli un altro branch (`git worktree list`).",
    ),
    spec(
        GIT_BRANCH_INVALID,
        C::Git,
        false,
        "il nome del branch non è valido",
        "Usa un nome di branch valido (niente spazi, `..`, `~`, `^`, `:` e nessun `-` iniziale).",
    ),
    spec(
        GIT_AUTH_FAILED,
        C::Git,
        false,
        "autenticazione verso il remote fallita",
        "Verifica le credenziali (credential helper o chiave SSH): esegui un `git fetch` in un terminale per autenticarti, poi riprova.",
    ),
    spec(
        GIT_NETWORK,
        C::Git,
        true,
        "il remote non è raggiungibile (rete)",
        "Controlla la connessione di rete, la VPN o il proxy e riprova.",
    ),
    spec(
        GIT_REMOTE_NOT_FOUND,
        C::Git,
        false,
        "il remote o il repository remoto non esiste",
        "Controlla l'URL del remote (`git remote -v`) e i permessi sul repository.",
    ),
    spec(
        GIT_NOT_FAST_FORWARD,
        C::Git,
        false,
        "il branch locale e quello remoto sono divergenti: il fast-forward non è possibile",
        "Nessuna modifica è stata fatta. Integra le modifiche a mano (merge o rebase) e poi ripeti il pull.",
    ),
    spec(
        GIT_CHECKOUT_CONFLICT,
        C::Git,
        false,
        "il cambio di branch sovrascriverebbe file modificati o non tracciati",
        "Fai commit o stash dei file indicati, oppure scegli la politica «stash automatico».",
    ),
    spec(
        GIT_NO_UPSTREAM,
        C::Git,
        false,
        "il branch corrente non ha un upstream configurato",
        "Imposta l'upstream con `git branch --set-upstream-to=origin/<branch>`.",
    ),
    spec(
        GIT_DETACHED_HEAD,
        C::Git,
        false,
        "HEAD non è su un branch (detached HEAD)",
        "Passa a un branch prima di fare il pull.",
    ),
    spec(
        GIT_STASH_CONFLICT,
        C::Git,
        false,
        "lo stash non può essere riapplicato senza conflitti",
        "Lo stash è stato conservato: risolvi i conflitti a mano (`git stash list`, `git stash pop`).",
    ),
    spec(
        GIT_PUSH_REJECTED,
        C::Git,
        false,
        "il push è stato rifiutato: il remote ha commit che non hai in locale",
        "Il remote non è stato modificato; un commit appena creato resta in locale. Fai prima il pull (o integra a mano con merge o rebase), poi ripeti il push. Archimede non forza mai il push.",
    ),
    spec(
        GIT_PUSH_DECLINED,
        C::Git,
        false,
        "il server ha rifiutato il push (branch protetto o hook del server)",
        "Leggi il messaggio del server nel log: di solito serve una pull request o un permesso sul branch.",
    ),
    spec(
        GIT_COMMIT_MESSAGE_MISSING,
        C::Git,
        false,
        "manca il messaggio del commit",
        "Scrivi il messaggio (o generalo con l'AI) per ogni servizio con modifiche da committare.",
    ),
    spec(
        GIT_IDENTITY_MISSING,
        C::Git,
        false,
        "git non conosce il tuo nome e la tua email (identità dell'autore)",
        "Imposta l'identità con `git config --global user.name \"Nome\"` e `git config --global user.email \"tu@esempio.it\"`, poi riprova. Nessun commit è stato creato.",
    ),
    spec(
        GIT_COMMIT_FAILED,
        C::Git,
        false,
        "il commit non è stato creato (di solito un hook pre-commit o commit-msg l'ha rifiutato)",
        "Leggi l'output dell'hook nel log, correggi i file indicati e riprova. Le modifiche sono ancora nel working tree, pronte per il commit.",
    ),
    spec(
        GIT_UNKNOWN,
        C::Git,
        false,
        "git ha restituito un errore non riconosciuto",
        "Leggi l'estratto del log: il messaggio di git indica la causa.",
    ),
    // DOCKER_BUILD (Fase 4)
    spec(
        DOCKER_DAEMON_UNAVAILABLE,
        C::DockerBuild,
        false,
        "il daemon Docker non è raggiungibile",
        "Avvia Docker Desktop (o il servizio docker) e riprova.",
    ),
    spec(
        DOCKER_BUILDX_MISSING,
        C::DockerBuild,
        false,
        "docker buildx non è disponibile",
        "Installa il plugin buildx (incluso in Docker Desktop; su Linux il pacchetto docker-buildx-plugin).",
    ),
    spec(
        DOCKER_DOCKERFILE_NOT_FOUND,
        C::DockerBuild,
        false,
        "il Dockerfile o il contesto di build non esistono",
        "Controlla il percorso del Dockerfile e del contesto (impostazioni Docker del progetto o archimede.toml).",
    ),
    spec(
        DOCKER_DOCKERFILE_INVALID,
        C::DockerBuild,
        false,
        "il Dockerfile contiene un errore di sintassi",
        "Correggi l'istruzione alla riga indicata nel report e ripeti la build.",
    ),
    spec(
        DOCKER_NAME_INVALID,
        C::DockerBuild,
        false,
        "nome dell'immagine, tag o build arg non validi",
        "Correggi il nome in «Configura Docker…» o in archimede.toml: minuscole, cifre e separatori `._-/`, tag fino a 128 caratteri.",
    ),
    spec(
        DOCKER_BUILD_STEP_FAILED,
        C::DockerBuild,
        false,
        "uno step del Dockerfile è fallito",
        "Il report indica lo step e la riga del Dockerfile: correggi il comando (o i file che usa) e ripeti la build.",
    ),
    spec(
        DOCKER_BUILD_BASE_IMAGE_PULL,
        C::DockerBuild,
        true,
        "il download dell'immagine base è fallito",
        "Controlla il nome e il tag dell'immagine nella riga FROM indicata, la rete e l'accesso al registry dell'immagine base.",
    ),
    spec(
        DOCKER_BUILD_OOM,
        C::DockerBuild,
        false,
        "la build ha esaurito la memoria (processo terminato con SIGKILL, exit 137)",
        "Aumenta la memoria disponibile per Docker (Docker Desktop → Resources) o riduci le build contemporanee in [engine.concurrency] docker_build.",
    ),
    spec(
        DOCKER_BUILD_UNKNOWN,
        C::DockerBuild,
        false,
        "la build è fallita per un motivo non riconosciuto",
        "Leggi l'estratto del log: il messaggio di BuildKit indica la causa.",
    ),
    // DOCKER_PUSH (Fase 4)
    spec(
        DOCKER_PUSH_DENIED,
        C::DockerPush,
        false,
        "il registry ha rifiutato il push (permessi)",
        "Verifica di avere i permessi di scrittura sul repository del registry e che il nome dell'immagine sia corretto.",
    ),
    spec(
        DOCKER_PUSH_NETWORK,
        C::DockerPush,
        true,
        "il registry non è raggiungibile",
        "Controlla la rete, la VPN o il proxy e l'indirizzo del registry, poi riprova.",
    ),
    spec(
        DOCKER_REGISTRY_RATE_LIMIT,
        C::DockerPush,
        true,
        "il registry ha limitato le richieste (rate limit)",
        "Archimede ha già atteso e riprovato (rispettando Retry-After): attendi qualche minuto o autenticati per avere limiti più alti.",
    ),
    spec(
        DOCKER_REGISTRY_5XX,
        C::DockerPush,
        true,
        "errore temporaneo del registry (HTTP 5xx)",
        "Il problema è del registry: riprova tra poco o controlla la sua pagina di stato.",
    ),
    spec(
        DOCKER_REGISTRY_NOT_CONFIGURED,
        C::DockerPush,
        false,
        "nessun registry configurato per il progetto",
        "Imposta il registry in «Configura Docker…» del progetto o in archimede.toml ([project] registry).",
    ),
    spec(
        DOCKER_REGISTRY_NO_AUTH,
        C::DockerPush,
        false,
        "nessuna credenziale per il registry (o credenziali rifiutate)",
        "Esegui `docker login <registry>` in un terminale: Archimede usa le credenziali di Docker senza leggerle.",
    ),
    spec(
        DOCKER_IMAGE_NOT_FOUND,
        C::DockerPush,
        false,
        "l'immagine da pushare non esiste in locale",
        "Esegui prima la build (o «Build & push»): il tag dipende da branch e commit correnti.",
    ),
    spec(
        DOCKER_PUSH_UNKNOWN,
        C::DockerPush,
        false,
        "il push è fallito per un motivo non riconosciuto",
        "Leggi l'estratto del log: il messaggio del registry indica la causa.",
    ),
    // GITHUB (Fase 6)
    spec(
        GH_AUTH,
        C::Github,
        false,
        "autenticazione GitHub mancante, scaduta o senza i permessi necessari",
        "Esegui `gh auth login` oppure inserisci un token nelle impostazioni (serve l'accesso in lettura ad Actions e alle pull request).",
    ),
    spec(
        GH_RATE_LIMIT,
        C::Github,
        true,
        "limite di richieste GitHub raggiunto",
        "Archimede riprende da solo allo scadere della finestra indicata da GitHub.",
    ),
    spec(
        GH_NOT_FOUND,
        C::Github,
        false,
        "risorsa GitHub non trovata",
        "Controlla il remote del repository e che il token possa leggerlo (i repository privati senza accesso risultano inesistenti).",
    ),
    spec(
        GH_NETWORK,
        C::Github,
        true,
        "GitHub non è raggiungibile",
        "Controlla la connessione: Archimede riprova da solo.",
    ),
    spec(
        GH_CI_FAILED,
        C::Github,
        false,
        "la CI di GitHub Actions è fallita sul branch",
        "Leggi l'estratto del log del job fallito o analizzalo con Antigravity; il run si apre su GitHub dal link nel report.",
    ),
    spec(
        GH_UNKNOWN,
        C::Github,
        false,
        "errore GitHub non riconosciuto",
        "Leggi il log.",
    ),
    // AI (Fase 5)
    spec(
        AI_CLI_MISSING,
        C::Ai,
        false,
        "Antigravity CLI (agy) non è installata",
        "Installa Antigravity CLI (https://antigravity.google/docs/cli) e riavvia Archimede.",
    ),
    spec(
        AI_NOT_AUTHENTICATED,
        C::Ai,
        false,
        "Antigravity CLI non è autenticata",
        "Esegui `agy login` in un terminale (una volta sola), poi riprova.",
    ),
    spec(
        AI_TIMEOUT,
        C::Ai,
        true,
        "l'analisi AI ha superato il tempo massimo",
        "Riprova.",
    ),
    spec(
        AI_MODEL_UNAVAILABLE,
        C::Ai,
        false,
        "il modello AI scelto non è disponibile sul tuo piano",
        "Scegli un altro modello nelle impostazioni (l'elenco viene da `agy models`).",
    ),
    spec(
        AI_QUOTA_EXCEEDED,
        C::Ai,
        false,
        "la quota del piano Antigravity è esaurita",
        "Controlla la quota con `agy usage` e riprova dopo il ripristino, o scegli un modello più economico.",
    ),
    spec(
        AI_FIX_INVALID,
        C::Ai,
        false,
        "il fix dell'AI ha lasciato il repository in uno stato inatteso",
        "Controlla il branch di fix e il log della sessione; puoi scartare il fix.",
    ),
    spec(
        AI_UNKNOWN,
        C::Ai,
        false,
        "errore AI non riconosciuto",
        "Leggi il log.",
    ),
    // PROCESS
    spec(
        PROCESS_TIMEOUT,
        C::Process,
        true,
        "il comando ha superato il tempo massimo ed è stato interrotto",
        "Controlla la rete o aumenta il timeout nelle impostazioni.",
    ),
    spec(
        PROCESS_KILLED,
        C::Process,
        false,
        "il processo è stato terminato dall'esterno",
        "Riprova; se succede ancora controlla antivirus e risorse del sistema.",
    ),
    spec(
        PROCESS_SPAWN_FAILED,
        C::Process,
        false,
        "impossibile avviare il comando",
        "Verifica che lo strumento sia installato e nel PATH.",
    ),
    spec(
        PROCESS_UNKNOWN,
        C::Process,
        false,
        "errore del processo non riconosciuto",
        "Leggi il log.",
    ),
    // USER
    spec(
        CANCELLED,
        C::User,
        false,
        "operazione annullata",
        "Puoi riprendere i passi non completati dal report del job.",
    ),
    // INTERNAL
    spec(
        INTERNAL_PANIC,
        C::Internal,
        false,
        "errore interno di Archimede (panic): lo step è stato isolato",
        "È un bug di Archimede: il log interno contiene i dettagli. Lo stato dei repository non è stato toccato oltre lo step indicato.",
    ),
    spec(
        INTERNAL_DB,
        C::Internal,
        false,
        "errore interno del database di Archimede",
        "È un bug o un problema del disco: controlla il log interno.",
    ),
    spec(
        INTERNAL_IO,
        C::Internal,
        false,
        "errore interno di I/O di Archimede",
        "Controlla lo spazio e i permessi della cartella dati.",
    ),
    spec(
        INTERNAL_UNKNOWN,
        C::Internal,
        false,
        "errore interno non riconosciuto",
        "È un bug di Archimede: controlla il log interno.",
    ),
];

/// Definizione di un codice, se esiste.
pub fn lookup(code: &str) -> Option<&'static ErrorSpec> {
    TAXONOMY.iter().find(|s| s.code == code)
}

/// Errore di un'operazione su un progetto, con il contesto per la diagnosi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpError {
    /// Codice stabile (§8.3).
    pub code: String,
    /// Categoria.
    pub category: ErrorCategory,
    /// Ritentabile in automatico.
    pub retryable: bool,
    /// Messaggio leggibile.
    pub message: String,
    /// Suggerimento per l'utente.
    pub suggestion: String,
    /// Dettaglio dallo strumento (es. la riga `fatal:` di git), già redatto.
    pub detail: Option<String>,
    /// File coinvolti (conflitti, file che verrebbero sovrascritti).
    pub files: Vec<String>,
    /// Comando eseguito (solo per la lettura: mai rieseguito come stringa).
    pub command: Option<String>,
    /// Exit code del processo.
    pub exit_code: Option<i32>,
    /// Attesa suggerita prima di ritentare (es. `Retry-After`), in millisecondi.
    pub retry_after_ms: Option<u32>,
    /// Punto esatto del fallimento (step di BuildKit, file e riga), se noto.
    #[serde(default)]
    pub location: Option<ErrorLocation>,
}

/// Dove è fallita un'operazione (es. lo step di BuildKit e la riga del Dockerfile, §8.6).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ErrorLocation {
    /// Step fallito come lo mostra lo strumento (es. `#7 [4/5] RUN npm ci`).
    pub step: Option<String>,
    /// File coinvolto (es. `Dockerfile` o `docker/Dockerfile.prod`).
    pub file: Option<String>,
    /// Riga del file (da 1).
    pub line: Option<u32>,
}

impl ErrorLocation {
    /// `file:riga`, se noti.
    pub fn file_line(&self) -> Option<String> {
        match (&self.file, self.line) {
            (Some(file), Some(line)) => Some(format!("{file}:{line}")),
            (Some(file), None) => Some(file.clone()),
            (None, Some(line)) => Some(format!("riga {line}")),
            (None, None) => None,
        }
    }
}

impl OpError {
    /// Errore con i testi della tassonomia. Un codice sconosciuto diventa
    /// `INTERNAL_UNKNOWN` (con il codice originale nel dettaglio): non va mai perso.
    pub fn new(code: &str) -> Self {
        match lookup(code) {
            Some(spec) => Self {
                code: spec.code.to_owned(),
                category: spec.category,
                retryable: spec.retryable,
                message: spec.message.to_owned(),
                suggestion: spec.suggestion.to_owned(),
                detail: None,
                files: Vec::new(),
                command: None,
                exit_code: None,
                retry_after_ms: None,
                location: None,
            },
            None => {
                let mut err = Self::new(codes::INTERNAL_UNKNOWN);
                err.detail = Some(format!("codice non in tassonomia: {code}"));
                err
            }
        }
    }

    /// Aggiunge il dettaglio.
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        if !detail.trim().is_empty() {
            self.detail = Some(detail);
        }
        self
    }

    /// Sostituisce il messaggio (più specifico di quello della tassonomia).
    #[must_use]
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = message.into();
        self
    }

    /// Aggiunge i file coinvolti.
    #[must_use]
    pub fn with_files(mut self, files: Vec<String>) -> Self {
        self.files = files;
        self
    }

    /// Aggiunge il punto del fallimento.
    #[must_use]
    pub fn with_location(mut self, location: ErrorLocation) -> Self {
        self.location = Some(location);
        self
    }

    /// Errore dell'utente (annullamento): non apre un errore sul servizio.
    pub fn is_cancellation(&self) -> bool {
        self.code == codes::CANCELLED
    }

    /// Errore interno di Archimede (un bug, non un problema del progetto).
    pub fn is_internal(&self) -> bool {
        self.category == ErrorCategory::Internal
    }
}

impl std::fmt::Display for OpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)?;
        if let Some(detail) = &self.detail {
            write!(f, " ({detail})")?;
        }
        Ok(())
    }
}

/// Categoria attesa dal prefisso di un codice.
#[cfg(test)]
fn category_of_prefix(code: &str) -> Option<ErrorCategory> {
    [
        ("ENV_", C::Env),
        ("GIT_", C::Git),
        ("DOCKER_PUSH_", C::DockerPush),
        ("DOCKER_REGISTRY_", C::DockerPush),
        ("DOCKER_IMAGE_", C::DockerPush),
        ("DOCKER_", C::DockerBuild),
        ("GH_", C::Github),
        ("AI_", C::Ai),
        ("PROCESS_", C::Process),
        ("INTERNAL_", C::Internal),
    ]
    .into_iter()
    .find(|(prefix, _)| code.starts_with(prefix))
    .map(|(_, c)| c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique_and_well_formed() {
        for (i, spec) in TAXONOMY.iter().enumerate() {
            assert!(
                TAXONOMY[..i].iter().all(|o| o.code != spec.code),
                "codice duplicato {}",
                spec.code
            );
            assert!(
                spec.code
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'),
                "{} non è SCREAMING_SNAKE_CASE",
                spec.code
            );
            assert!(!spec.message.is_empty() && !spec.suggestion.is_empty());
            if let Some(expected) = category_of_prefix(spec.code) {
                assert_eq!(spec.category, expected, "categoria di {}", spec.code);
            }
        }
    }

    #[test]
    fn every_category_has_an_unknown_code() {
        for (category, code) in [
            (C::Env, ENV_UNKNOWN),
            (C::Git, GIT_UNKNOWN),
            (C::DockerBuild, DOCKER_BUILD_UNKNOWN),
            (C::DockerPush, DOCKER_PUSH_UNKNOWN),
            (C::Github, GH_UNKNOWN),
            (C::Ai, AI_UNKNOWN),
            (C::Process, PROCESS_UNKNOWN),
            (C::Internal, INTERNAL_UNKNOWN),
        ] {
            assert_eq!(lookup(code).map(|s| s.category), Some(category));
        }
    }

    #[test]
    fn retryable_codes_follow_the_spec() {
        let retryable: Vec<&str> = TAXONOMY
            .iter()
            .filter(|s| s.retryable)
            .map(|s| s.code)
            .collect();
        assert_eq!(
            retryable,
            vec![
                GIT_NETWORK,
                DOCKER_BUILD_BASE_IMAGE_PULL,
                DOCKER_PUSH_NETWORK,
                DOCKER_REGISTRY_RATE_LIMIT,
                DOCKER_REGISTRY_5XX,
                GH_RATE_LIMIT,
                GH_NETWORK,
                AI_TIMEOUT,
                PROCESS_TIMEOUT,
            ]
        );
    }

    #[test]
    fn unknown_code_is_never_lost() {
        let err = OpError::new("NOT_A_CODE");
        assert_eq!(err.code, INTERNAL_UNKNOWN);
        assert!(err.detail.unwrap().contains("NOT_A_CODE"));
        assert!(OpError::new(CANCELLED).is_cancellation());
        assert!(OpError::new(INTERNAL_PANIC).is_internal());
    }
}
