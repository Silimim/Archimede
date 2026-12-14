// Configurazione aggiuntiva di Tauri per le build di release (passata con `--config`).
//
// Legge dall'ambiente (segreti e variabili del repository, vedi docs/RELEASE.md):
// - TAURI_UPDATER_PUBKEY       chiave pubblica dell'updater (variabile del repository)
// - TAURI_SIGNING_PRIVATE_KEY  chiave privata: qui se ne controlla solo la presenza, la
//                              usa la CLI di Tauri per firmare i pacchetti di aggiornamento
// - WINDOWS_CERTIFICATE_THUMBPRINT  impronta del certificato di firma del codice già
//                              importato nell'archivio dell'utente (opzionale)
// - GITHUB_REPOSITORY          owner/nome, per l'endpoint del manifest `latest.json`
//
// Senza chiavi l'updater resta spento: la release si fa lo stesso, senza aggiornamenti
// automatici. Nessuna chiave viene scritta nel repository.
//
//   node scripts/release-config.mjs <file di uscita>

import { writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

/** Configurazione per l'ambiente dato e avvisi da mostrare nel log. */
export function releaseConfig(env) {
  const config = { bundle: {}, plugins: {} };
  const warnings = [];
  const pubkey = env.TAURI_UPDATER_PUBKEY?.trim();
  const privateKey = env.TAURI_SIGNING_PRIVATE_KEY?.trim();
  const repo = env.GITHUB_REPOSITORY?.trim();

  if (pubkey && privateKey && repo) {
    config.bundle.createUpdaterArtifacts = true;
    config.plugins.updater = {
      pubkey,
      endpoints: [`https://github.com/${repo}/releases/latest/download/latest.json`],
      windows: { installMode: 'passive' },
    };
  } else {
    const missing = [
      !pubkey && 'TAURI_UPDATER_PUBKEY',
      !privateKey && 'TAURI_SIGNING_PRIVATE_KEY',
      !repo && 'GITHUB_REPOSITORY',
    ].filter(Boolean);
    warnings.push(`updater non attivo in questa release: mancano ${missing.join(', ')}`);
  }

  const thumbprint = env.WINDOWS_CERTIFICATE_THUMBPRINT?.trim();
  if (thumbprint) {
    config.bundle.windows = {
      certificateThumbprint: thumbprint,
      digestAlgorithm: 'sha256',
      timestampUrl: env.WINDOWS_TIMESTAMP_URL?.trim() || 'http://timestamp.digicert.com',
    };
  }
  return { config, warnings };
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const out = process.argv[2];
  if (!out) {
    console.error('uso: node scripts/release-config.mjs <file di uscita>');
    process.exit(2);
  }
  const { config, warnings } = releaseConfig(process.env);
  for (const warning of warnings) {
    // Annotazione visibile nel riepilogo di GitHub Actions.
    console.log(`::warning::${warning}`);
  }
  writeFileSync(out, `${JSON.stringify(config, null, 2)}\n`);
  console.log(
    `configurazione di release in ${out} (updater ${config.plugins.updater ? 'attivo' : 'spento'}, firma Windows ${config.bundle.windows ? 'attiva' : 'spenta'})`,
  );
}
