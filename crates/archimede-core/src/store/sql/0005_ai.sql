-- 0005 · ai
-- Sessioni AI (§4 AiSession, §9, Fase 5): un'esecuzione di Antigravity su uno o più
-- ErrorReport, in modalità analisi (sola lettura) o fix (branch dedicato). L'id coincide con
-- quello del job dell'Operation Engine che l'ha eseguita (log, stato, annullamento).
--
-- `data` è il JSON di `engine::ai_session::AiSession`: errori analizzati, opzioni (modello,
-- timeout), diagnosi strutturata, avvisi, stato del branch di fix. Il diff non è qui: si
-- legge da git finché il branch esiste, altrimenti dalla copia `fix.diff` nella cartella
-- del job. Gli istanti sono millisecondi dall'epoca Unix.

CREATE TABLE ai_sessions (
    id         TEXT    PRIMARY KEY NOT NULL,
    mode       TEXT    NOT NULL,
    status     TEXT    NOT NULL,
    parent_id  TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    data       TEXT    NOT NULL
) STRICT;

CREATE INDEX ai_sessions_by_created ON ai_sessions (created_at DESC);
CREATE INDEX ai_sessions_by_status ON ai_sessions (status);
