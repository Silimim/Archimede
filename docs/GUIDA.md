# Guida rapida

Archimede riunisce i tuoi repository git in una costellazione di bolle, li raggruppa in
progetti e servizi e ti permette di agire su più servizi insieme (branch, fetch/pull, Docker),
con gli errori al centro: ogni fallimento ha un codice, un report e, se vuoi, un'analisi di
Antigravity.

## Installazione

Scarica il pacchetto dalla pagina [Releases](https://github.com/Silimim/Archimede/releases):

- **Windows 10/11**: `Archimede_<versione>_x64-setup.exe` (consigliato, non servono permessi
  di amministratore) oppure il `.msi`. Senza firma del codice, SmartScreen può chiedere
  conferma: "Ulteriori informazioni" → "Esegui comunque".
- **Ubuntu 24.04 LTS**: `sudo apt install ./Archimede_<versione>_amd64.deb`
- **Fedora**: `sudo dnf install ./Archimede-<versione>-1.x86_64.rpm`
- **Altre distribuzioni**: l'AppImage (`chmod +x` e avvio), se c'è WebKitGTK 4.1.

Strumenti che Archimede usa se sono nel `PATH` (nessuno è obbligatorio tranne git):
`git`, `docker` (build e push), `agy` (Antigravity CLI, analisi AI), `gh` (accesso a GitHub).

## Primo avvio

L'introduzione ha tre passi:

1. **Cartelle radice**: scegli una o più cartelle che contengono i tuoi repository. Archimede
   le scansiona solo in lettura e ignora `node_modules`, `target` e simili.
2. **Progetti rilevati**: l'anteprima mostra come i repository sono stati raggruppati.
   Correggere è sempre possibile dopo, dal menu contestuale.
3. **Strumenti**: lo stato di git, Docker, agy e gh, con le istruzioni per quelli mancanti.
   Le azioni che richiedono uno strumento assente restano disabilitate, con il motivo.

## La costellazione

- Ogni **bolla** è un gruppo, un progetto o un servizio. L'anello attorno alla bolla mostra
  lo stato dei servizi: verde a riposo, azzurro in esecuzione, ambra per gli avvisi, rosso
  per gli errori, viola durante un'analisi AI. Lo stato è scritto anche nel testo e nelle
  icone, non solo nel colore.
- **Clic** su un progetto per entrarci, `Esc` per tornare su; la barra in alto mostra il
  percorso.
- L'**inspector** a destra mostra branch, modifiche locali, ahead/behind, CI di GitHub,
  ultimi job e ultimo errore del nodo selezionato.

## Agire sui servizi

**Tasto destro** su una bolla (o `Maiusc+F10`) apre il menu contestuale. L'azione vale per
tutti i servizi contenuti nel nodo:

- **Cambia branch…**: con stash automatico delle modifiche e rollback se qualcosa fallisce.
- **Fetch / Pull**: il pull è solo fast-forward, non crea mai merge.
- **Docker build / push / build & push**: con la configurazione per progetto (registry, tag).
- **Rinomina, sposta, unisci, dividi, escludi**: correzioni del raggruppamento che restano
  valide anche dopo nuove scansioni.

Le azioni su più servizi mostrano prima un'**anteprima** con i controlli preliminari: cosa
verrà eseguito, cosa verrà saltato e perché. Le stesse azioni sono nella palette dei comandi
(`Ctrl+K`).

## Operazioni ed errori

Il **pannello operazioni** in basso (`Ctrl+L`) mostra i job in corso e recenti, con
l'avanzamento per servizio e i log in diretta. `Ctrl+.` annulla il job attivo.

Quando uno step fallisce:

- l'errore ha un **codice stabile** (es. `GIT_AUTH_FAILED`) e un suggerimento;
- **Report** apre il report completo in Markdown, pronto da copiare in una issue (i segreti
  nei log sono oscurati);
- **Riprova solo i falliti** ripete gli step falliti senza rifare quelli riusciti.

## Analisi con Antigravity

Se `agy` è installato e hai effettuato l'accesso, **Analizza con Antigravity** (dal report,
dal dock o dal menu) invia il report all'agente e mostra diagnosi, causa e passi suggeriti.
Il fix automatico lavora su un branch dedicato: vedi il diff e scegli tu se accettarlo o
scartarlo. Modello e tempo massimo si impostano in Impostazioni.

## GitHub

Con `gh` autenticato, o un token salvato nel portachiavi del sistema dalle Impostazioni,
Archimede mostra lo stato della CI e delle pull request per i servizi con un remote GitHub.
Le richieste a GitHub si fermano quando la finestra è ridotta a icona o non è attiva.

## Impostazioni

Tema (scuro, chiaro, di sistema), lingua (italiano, inglese, di sistema), qualità degli effetti
di vetro (automatica in base al computer), movimento ridotto, cartelle radice ed esclusioni,
Antigravity, GitHub. In **Informazioni** trovi la versione, la cartella dei dati e il pulsante
**Cerca aggiornamenti**.

## Scorciatoie

| Tasto | Azione |
|-------|--------|
| `Ctrl+K` | palette dei comandi |
| `Invio` / `Esc` | entra nel nodo / torna su |
| frecce | spostati tra le bolle |
| `Maiusc+F10`, tasto menu | menu contestuale |
| `F2` | rinomina |
| `Ctrl+L` | pannello operazioni |
| `Ctrl+I` | mostra o nasconde l'inspector |
| `Ctrl+,` | impostazioni |
| `Ctrl+.` | annulla il job attivo |

## Dati e privacy

Configurazione, database, log e cronologia dei job restano sul tuo computer: su Windows in
`%APPDATA%\Archimede` e `%LOCALAPPDATA%\Archimede`, su Linux in `~/.config/archimede` e
`~/.local/share/archimede`. Nessuna telemetria. I log dell'app (utili per segnalare un
problema) sono nella sottocartella `logs` dei dati.

## Problemi comuni

- **"la cartella del repository supera il limite di 260 caratteri di Windows"**
  (`ENV_PATH_TOO_LONG`): sposta il repository in un percorso più corto, oppure abilita i
  percorsi lunghi di Windows (`LongPathsEnabled`) e `git config --system core.longpaths true`.
- **Docker non disponibile**: avvia Docker Desktop (o il daemon); le azioni Docker si
  riattivano da sole.
- **Le bolle sono lente su un computer datato**: Impostazioni → Qualità effetti →
  Prestazioni.
