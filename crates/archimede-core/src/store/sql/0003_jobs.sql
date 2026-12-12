-- 0003 · jobs
-- Journal dell'Operation Engine (§8.8): job e step sono scritti qui *prima* di iniziare e
-- aggiornati a ogni cambio di stato. Al riavvio i job rimasti in corso diventano
-- `interrupted`. Gli errori aperti (§8.7) colorano i servizi finché l'operazione non
-- riesce o l'utente li archivia.
--
-- Gli istanti sono millisecondi dall'epoca Unix. I campi JSON sono serializzati dal core
-- (`engine::model`): `operation` (l'operazione con i suoi parametri), `action` (cosa fa lo
-- step), `error` (errore classificato), `data` (branch di partenza, stash creati…).

CREATE TABLE jobs (
    id          TEXT    PRIMARY KEY NOT NULL,
    kind        TEXT    NOT NULL,
    title       TEXT    NOT NULL,
    node_id     TEXT,
    operation   TEXT    NOT NULL,
    policy      TEXT    NOT NULL,
    status      TEXT    NOT NULL,
    parent_id   TEXT,
    followups   TEXT    NOT NULL DEFAULT '{}',
    created_at  INTEGER NOT NULL,
    started_at  INTEGER,
    finished_at INTEGER,
    logs_purged INTEGER NOT NULL DEFAULT 0 CHECK (logs_purged IN (0, 1))
) STRICT;

CREATE INDEX jobs_by_created ON jobs (created_at DESC);
CREATE INDEX jobs_by_status ON jobs (status);

CREATE TABLE job_steps (
    job_id       TEXT    NOT NULL REFERENCES jobs (id) ON DELETE CASCADE,
    id           TEXT    NOT NULL,
    seq          INTEGER NOT NULL,
    service_id   TEXT    NOT NULL,
    service_name TEXT    NOT NULL,
    service_path TEXT    NOT NULL,
    project_name TEXT    NOT NULL,
    label        TEXT    NOT NULL,
    action       TEXT    NOT NULL,
    resource     TEXT    NOT NULL,
    depends_on   TEXT    NOT NULL DEFAULT '[]',
    status       TEXT    NOT NULL,
    attempts     INTEGER NOT NULL DEFAULT 0,
    note         TEXT,
    error        TEXT,
    data         TEXT    NOT NULL DEFAULT '{}',
    started_at   INTEGER,
    finished_at  INTEGER,
    PRIMARY KEY (job_id, id)
) STRICT;

CREATE INDEX job_steps_by_service ON job_steps (service_id);

-- Un errore aperto per servizio e per tipo di operazione (`slot`): un nuovo fallimento
-- dello stesso tipo lo sostituisce, un successo lo chiude.
CREATE TABLE open_errors (
    service_id TEXT    NOT NULL,
    slot       TEXT    NOT NULL,
    job_id     TEXT    NOT NULL,
    step_id    TEXT    NOT NULL,
    code       TEXT    NOT NULL,
    message    TEXT    NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (service_id, slot)
) STRICT;
