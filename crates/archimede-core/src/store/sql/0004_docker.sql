-- 0004 · docker
-- Impostazioni Docker scelte nella UI per progetto (§5.4, Fase 4): registry, tag, piattaforme,
-- build arg e nomi delle immagini. Precedenza: override UI > archimede.toml > rilevamento.
-- `settings` è il JSON di `model::DockerSettings`; i valori dei build arg segreti non sono mai
-- qui (stanno nel keyring di sistema, §13). La chiave è l'id del progetto (path normalizzato o
-- `manual:<n>`): come gli altri override non viene cancellata se il progetto sparisce.

CREATE TABLE docker_settings (
    project_id TEXT    PRIMARY KEY NOT NULL,
    settings   TEXT    NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;
