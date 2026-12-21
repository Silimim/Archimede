// Scarica msedgedriver della stessa versione del runtime WebView2 installato (Windows):
// tauri-driver lo usa per pilotare la webview dell'app negli E2E. Con versioni diverse la
// sessione WebDriver non si apre.
//
// Uso: node scripts/msedgedriver.mjs  → stampa il percorso di msedgedriver.exe
// Il driver finisce in target/e2e/msedgedriver-<versione>/ (ignorato da git) e viene
// riusato se c'è già. Fonte: l'endpoint ufficiale di Microsoft.

import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
// Chiavi del runtime WebView2 (Evergreen) per macchina e per utente.
const RUNTIME = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';
const KEYS = [
  `HKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\${RUNTIME}`,
  `HKLM\\SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\${RUNTIME}`,
  `HKCU\\Software\\Microsoft\\EdgeUpdate\\Clients\\${RUNTIME}`,
];

/** Versione del runtime WebView2 letta dal registro (programma + argomenti, senza shell). */
export function webview2Version() {
  for (const key of KEYS) {
    const out = spawnSync('reg', ['query', key, '/v', 'pv'], { encoding: 'utf8' });
    const match = out.status === 0 && /\bpv\s+REG_SZ\s+([\d.]+)/.exec(out.stdout);
    if (match && match[1] !== '0.0.0.0') {
      return match[1];
    }
  }
  throw new Error('runtime WebView2 non trovato nel registro');
}

/** Percorso di msedgedriver.exe per la versione indicata, scaricandolo se manca. */
export async function ensureMsedgedriver(version = webview2Version()) {
  const dir = join(ROOT, 'target', 'e2e', `msedgedriver-${version}`);
  const exe = join(dir, 'msedgedriver.exe');
  if (existsSync(exe)) {
    return exe;
  }
  mkdirSync(dir, { recursive: true });
  const url = `https://msedgedriver.microsoft.com/${version}/edgedriver_win64.zip`;
  const response = await fetch(url);
  if (!response.ok) {
    throw new Error(`download di msedgedriver ${version} fallito: HTTP ${response.status}`);
  }
  const zip = join(dir, 'edgedriver_win64.zip');
  writeFileSync(zip, Buffer.from(await response.arrayBuffer()));
  // tar di Windows (bsdtar) estrae anche gli zip. Percorso assoluto: da Git Bash il primo
  // `tar` nel PATH è GNU tar, che gli zip non li legge.
  const tar = join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'tar.exe');
  const extracted = spawnSync(existsSync(tar) ? tar : 'tar', ['-xf', zip, '-C', dir], {
    stdio: 'inherit',
  });
  if (extracted.status !== 0 || !existsSync(exe)) {
    throw new Error(`estrazione di ${zip} fallita`);
  }
  return exe;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.platform !== 'win32') {
    console.error('msedgedriver serve solo su Windows (su Linux: WebKitWebDriver).');
    process.exit(1);
  }
  console.log(await ensureMsedgedriver());
}
