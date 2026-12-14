# Audit di prestazioni e accessibilità (1.0)

Misure della Fase 7 (14/12/2026) rispetto ai budget di §12.2 e ai requisiti di §6.3/§6.5.
Macchina: Windows 11 Pro (26300), WebView2 159.0.4402.55. Ogni riga dice come è stata
misurata; Linux è coperto solo dalla CI (non da misure su una macchina reale).

## Prestazioni

| Metrica (§12.2) | Budget | Misura | Come |
|-----------------|--------|--------|------|
| RAM del processo `archimede` (core Rust) | < 60 MB privati | **25,7–27,6 MB** tra 5 e 60 s dall'avvio | binario di release, dati reali (radice `C:\Projects`, 31 repository, sola lettura), `PrivateMemorySize64` |
| Heap JS della UI | < 40 MB | **12,3 MB** (dati demo), **25,3 MB** con 300 bolle | `performance.memory.usedJSHeapSize` nell'anteprima Chromium (`npm run dev:ui`) |
| Processi della webview | fuori budget | 272 MB privati in 6 processi | stessi dati reali; WebView2 con dati isolati in `ARCHIMEDE_HOME` |
| CPU a riposo | ~0% | **0,4–0,9% di un core** tra 30 e 60 s | `TotalProcessorTime` del processo; il residuo viene dal watcher su `C:\Projects`, dove nel frattempo altre build scrivevano in `target/` (eventi filtrati ma ricevuti dal sistema) |
| Loop di animazione a riposo | nessuno | **0 richieste di frame in 3 s** | `requestAnimationFrame` avvolto nell'anteprima: il `FrameLoop` si ferma da solo |
| Scansione | — | **612 ms** per 31 repository; 0,67 s per un repository con 3000 file tracciati e 10.500 commit (test `edge_cases`) | log `scansione completata` |
| Avvio a primo contenuto | < 1 s | non misurato direttamente | l'albero arriva dalla cache SQLite prima della scansione (§11.5). Nel log, 1,2 s da `avvio di Archimede` a scansione completata |
| 300 bolle nel tier Bilanciato | 60 fps | **60 fps**, frame p95 16,8 ms, peggiore 16,8 ms, sia a riposo sia durante lo scorrimento | stress test dalla palette, misura con `requestAnimationFrame` per 3–4 s, pannello visibile |

I numeri dell'anteprima vengono da Chromium (lo stesso motore di WebView2), non dall'app
impacchettata. Il tempo di frame misurato dall'app all'avvio è visibile in Impostazioni →
Qualità effetti.

## Accessibilità

Script di audit eseguito nella pagina (anteprima con dati demo). Verifica:

- contrasto WCAG di ogni testo visibile, sullo sfondo composto da pannelli traslucidi e colore
  base del tema (l'aurora può variare localmente);
- nome accessibile di pulsanti, voci di menu e campi;
- ID duplicati;
- `lang` del documento.

| Vista | Tema | Testi | Contrasto minimo | Sotto soglia | Senza nome | ID duplicati |
|-------|------|------:|-----------------:|-------------:|-----------:|-------------:|
| Workspace | scuro | 20 | 4,76:1 | 0 | 0 | 0 |
| Progetto + inspector + dock | scuro | 39 | 4,76:1 | 0 | 0 | 0 |
| Progetto + inspector + dock | chiaro | 39 | 4,55:1 | 0 | 0 | 0 |
| Menu contestuale aperto | chiaro | 77 | 3,86:1 → **4,53:1** dopo la correzione | 1 → **0** | 0 | 0 |
| Impostazioni (italiano e inglese) | chiaro | 107 | 4,53:1 | 0 | 0 | 0 |

Difetto trovato e corretto: nel tema chiaro i badge di stato (es. «Pulito») avevano il testo a
3,86:1 a 11 px. Il nuovo token `--state-text-mix` porta tutti gli stati tra **5,65:1 e 7,57:1**
in entrambi i temi (calcolato sul pannello denso dell'inspector).

Altri controlli:

- **Lingua**: con l'inglese `lang="en"` e nessuna etichetta italiana nelle impostazioni.
  Restano in italiano i messaggi che arrivano dal core (errori, titoli dei job) e i dati
  dell'utente.
- **Tastiera (§6.5)**: `Ctrl+K`, `Ctrl+L`, `Ctrl+I`, `Ctrl+,`, `Ctrl+.`, `Esc`, frecce, `F2`,
  `Maiusc+F10` e il tasto menu sono gestiti in `Shell.svelte` e `Constellation.svelte`.
  L'E2E `02-context-menu` controlla `Maiusc+F10`, le frecce nel menu e il ritorno del focus
  alla bolla.
- **Stato non solo nel colore (§6.3)**: ogni bolla ha un'etichetta con nome, tipo e stato a
  parole; le voci disabilitate del menu hanno `aria-disabled` e il motivo in
  `aria-describedby`.
- **Movimento ridotto**: preferenza di sistema rispettata, e impostazione esplicita in
  Impostazioni → Movimento.

## Cosa resta fuori

- Misure su Linux reale (WebKitGTK): solo CI.
- Uno screen reader reale (NVDA/Orca): non provato. I controlli sopra riguardano la
  semantica ARIA, non l'esperienza d'uso.
