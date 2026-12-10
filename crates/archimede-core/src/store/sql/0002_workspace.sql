-- 0002 · workspace
-- Radici del workspace, gruppi, progetti manuali, override dell'utente (§5.3) e cache
-- dell'ultima scansione per un avvio rapido (§12.2).
--
-- Gli override sono indicizzati per path normalizzato (vedi `discovery::pathkey`) e sono
-- indipendenti dal risultato della scansione: nessuna chiave esterna verso i repository,
-- così un override il cui path sparisce resta (orfano) invece di essere cancellato.

CREATE TABLE workspace_roots (
    id               INTEGER PRIMARY KEY,
    path             TEXT    NOT NULL,
    path_key         TEXT    NOT NULL UNIQUE,
    max_depth        INTEGER NOT NULL DEFAULT 4 CHECK (max_depth >= 0),
    exclude_patterns TEXT    NOT NULL DEFAULT '[]',           -- array JSON di glob
    nested_repos     INTEGER NOT NULL DEFAULT 0 CHECK (nested_repos IN (0, 1)),
    added_at         TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE TABLE groups (
    id         INTEGER PRIMARY KEY,
    name       TEXT    NOT NULL,
    color      TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE TABLE manual_projects (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

-- project_key: path normalizzato della cartella/repo di un progetto automatico, oppure
-- `manual:<id>` per un progetto manuale.
CREATE TABLE project_overrides (
    project_key TEXT PRIMARY KEY NOT NULL,
    name        TEXT,
    color       TEXT,
    icon        TEXT,
    group_id    INTEGER REFERENCES groups (id) ON DELETE SET NULL,
    merged_into TEXT,
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE TABLE service_overrides (
    repo_key    TEXT PRIMARY KEY NOT NULL,
    project_key TEXT,
    name        TEXT,
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE TABLE exclusions (
    path_key   TEXT PRIMARY KEY NOT NULL,
    path       TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

-- Ultima scansione di ogni radice (JSON di `discovery::scan::RootScan`). `format` permette
-- di ignorare una cache scritta da una versione con un formato diverso.
CREATE TABLE scan_cache (
    root_id          INTEGER PRIMARY KEY REFERENCES workspace_roots (id) ON DELETE CASCADE,
    format           INTEGER NOT NULL,
    scanned_at_ms    REAL    NOT NULL,
    scan_duration_ms REAL    NOT NULL,
    data             TEXT    NOT NULL
) STRICT;
