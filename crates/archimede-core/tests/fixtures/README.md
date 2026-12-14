# Fixture dei parser di errori

Log reali di errori usati dai test dei parser (§8.3, §14). Ogni codice errore deve avere
almeno un log di esempio; un errore nuovo visto in uso diventa una nuova fixture.

- `git/` — output della CLI `git` con `LC_ALL=C` (Fase 3), generato da `git/genera.sh` su
  repository temporanei.
- `docker/` — output di `docker buildx build --progress=plain` e `docker push` (Fase 4),
  generato da `docker/genera.sh` con progetti di prova temporanei, un registry locale
  `registry:2` e `docker/finto-registry.py`: un piccolo server in un container Python che
  risponde ai caricamenti con 401/403/429/503/400, così la CLI docker produce i suoi
  messaggi reali di credenziali mancanti, permessi negati, rate limit, errori 5xx e casi
  non riconosciuti senza toccare registry pubblici. Due casi sono riprodotti in modo
  controllato: la memoria esaurita è un processo terminato con SIGKILL (exit 137, come fa
  l'OOM killer) e il disco pieno è un tmpfs da 1 MiB. I percorsi temporanei sono
  sostituiti da `<tmp>`.

Il nome di ogni file è `<CODICE>__<variante>.txt`: il test verifica che il parser assegni
proprio quel codice. `BUILD_OK__*` e `PUSH_OK__*` sono esecuzioni riuscite.
