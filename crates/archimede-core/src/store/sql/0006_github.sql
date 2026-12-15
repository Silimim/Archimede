-- 0006 · github
-- Run di GitHub Actions falliti già importati come errore GH_CI_FAILED (§10, Fase 6).
-- La chiave identifica servizio, run e tentativi (`<servizio>|<run>:<tentativo>,…`): lo
-- stesso fallimento non viene importato di nuovo, nemmeno dopo un riavvio o se l'utente
-- ha archiviato l'errore. Gli istanti sono millisecondi dall'epoca Unix.

CREATE TABLE github_ci_imports (
    key        TEXT    PRIMARY KEY NOT NULL,
    service_id TEXT    NOT NULL,
    job_id     TEXT    NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;

CREATE INDEX github_ci_imports_by_service ON github_ci_imports (service_id);
