# Rilasciare una versione

Questa guida è per chi pubblica Archimede. Le chiavi e i certificati li genera e li custodisce
il proprietario del repository: non vanno mai committati né incollati in issue, PR o log.

## Cosa succede a ogni tag `v*`

Il workflow [`release.yml`](../.github/workflows/release.yml) parte a ogni tag `v*` (per
esempio `v1.0.0`):

1. **Bozza**: controlla che il tag corrisponda alla versione di `Cargo.toml` e `package.json`,
   genera le note dai commit (`scripts/changelog.mjs`: le PR unite con i loro commit) e crea
   una release **in bozza**. Una bozza non è visibile al pubblico e non crea il tag.
2. **Build**: su Windows (NSIS `.exe` e MSI) e Linux (AppImage, `.deb`, `.rpm`, compilati su
   Ubuntu 24.04) con `tauri-apps/tauri-action`. I pacchetti vengono caricati nella bozza.
   Se ci sono le chiavi dell'updater, vengono caricati anche le firme `.sig` e il manifest
   `latest.json`.
3. **Installazione**: ogni pacchetto viene scaricato dalla bozza, installato e avviato per
   30 secondi: `.deb` e AppImage su Ubuntu 24.04 LTS, `.rpm` sull'ultima Fedora (container
   `fedora:latest`), NSIS su Windows. Il job fallisce se l'app esce da sola o se nei suoi log
   non c'è il messaggio di avvio.

La release resta in bozza finché una persona non la pubblica da GitHub, dopo averla
controllata.

## Preparare una versione

1. Aggiorna la versione in `Cargo.toml` (`[workspace.package]`) e in `package.json`, poi
   `cargo check` e `npm install --package-lock-only` per aggiornare i lockfile.
2. Controlla le note: `node scripts/changelog.mjs --version 1.0.0`.
3. Unisci tutto su `main` con la CI verde (E2E compresi).
4. Crea e pubblica il tag da `main`:

   ```sh
   git tag -a v1.0.0 -m "Archimede 1.0.0"
   git push origin v1.0.0
   ```

5. Controlla la bozza su GitHub: i pacchetti (5 formati, più le `.sig` e `latest.json` se
   l'updater è attivo), le note e il job "Installazione" verde. Poi pubblicala.

Per ritirare una bozza sbagliata: eliminala da GitHub, elimina il tag
(`git push origin :refs/tags/v1.0.0` e `git tag -d v1.0.0`), correggi e ricomincia.

## Aggiornamenti automatici (tauri-plugin-updater)

L'app controlla gli aggiornamenti solo quando l'utente lo chiede (Impostazioni → Informazioni
→ Cerca aggiornamenti), su
`https://github.com/<owner>/<repo>/releases/latest/download/latest.json`. Per questo il
repository deve essere **pubblico**: `latest` indica l'ultima release pubblicata, non le
bozze. I pacchetti sono verificati con la chiave pubblica inclusa nell'app. Una build senza
chiave non registra il plugin e risponde "aggiornamenti non attivi".

Configurazione una tantum, sul tuo computer:

1. Genera la coppia di chiavi con la CLI di Tauri e proteggila con una password:

   ```sh
   npx tauri signer generate -w ~/.tauri/archimede.key
   ```

   Custodisci la chiave privata (`archimede.key`) e la password in un password manager. Se
   la perdi, le versioni già installate non potranno più aggiornarsi da sole.

2. Nel repository GitHub, in Settings → Secrets and variables → Actions:
   - **Secret** `TAURI_SIGNING_PRIVATE_KEY`: il contenuto di `archimede.key`;
   - **Secret** `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: la password;
   - **Variable** `TAURI_UPDATER_PUBKEY`: il contenuto di `archimede.key.pub` (è pubblica).

Senza questi valori la release si fa lo stesso, con un avviso nel log: i pacchetti non
contengono l'updater.

Dopo la prima release firmata, controlla la firma di un pacchetto: decodifica il file `.sig`
(base64) e verifica che il commento fidato contenga `version:`. Se c'è, si può attivare
`requireSignedVersion: true` in `scripts/release-config.mjs`: l'app rifiuta allora un
manifest che abbini una versione nuova al pacchetto firmato di una vecchia (downgrade).
Attivalo solo quando tutte le versioni installate da cui si aggiorna hanno firme con la
versione.

## Firma del codice su Windows (facoltativa)

Senza firma, SmartScreen avvisa al primo avvio dell'installer. Per firmare servono un
certificato di firma del codice in formato PFX e la sua password:

- **Secret** `WINDOWS_CERTIFICATE`: il PFX in base64. Su Windows:
  `[Convert]::ToBase64String([IO.File]::ReadAllBytes('certificato.pfx')) | Set-Clipboard`
- **Secret** `WINDOWS_CERTIFICATE_PASSWORD`: la password del PFX.

Il workflow importa il certificato nell'archivio dell'utente del runner, ne passa l'impronta
a Tauri (`bundle.windows.certificateThumbprint`, SHA-256, timestamp DigiCert) ed elimina il
file. I certificati su token hardware o i servizi di firma in cloud richiedono invece un
`signCommand` (vedi la documentazione di Tauri).

## Piattaforme supportate (D3)

| Sistema | Pacchetti | Verifica |
|---------|-----------|----------|
| Windows 10/11 x64 | NSIS `.exe` (consigliato), MSI | installazione e avvio nel workflow |
| Ubuntu 24.04 LTS x64 | `.deb`, AppImage | installazione e avvio nel workflow |
| Fedora (ultima versione) x64 | `.rpm` | installazione e avvio nel workflow |

Altre distribuzioni con WebKitGTK 4.1 e glibc ≥ 2.39 probabilmente funzionano con l'AppImage,
ma non vengono verificate.
