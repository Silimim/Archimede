-- 0001 · init
-- Tabella chiave/valore per metadati dell'applicazione (es. versione che ha creato il DB,
-- flag di onboarding). Le tabelle di dominio arrivano con le fasi successive.
CREATE TABLE app_meta (
    key        TEXT PRIMARY KEY NOT NULL,
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;
