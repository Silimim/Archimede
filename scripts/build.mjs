// Build dei bundle installabili: `tauri build` con ripetizione del solo passo di bundle
// quando Windows rifiuta di scrivere sull'eseguibile.
//
// Prima di ogni installer la CLI di Tauri riscrive `target/release/archimede.exe` per
// annotarne il tipo di bundle. Se in quel momento un altro processo tiene il file mappato
// (antivirus o indicizzatore che scansionano l'exe appena scritto) Windows risponde
// `os error 1224`; se è aperto (es. l'app avviata da `target/`) `os error 32`, e lo
// stesso accade a cargo quando deve sostituire l'exe. Sono condizioni passeggere: si
// riprova `tauri bundle` (che non ricompila) se la compilazione era finita, altrimenti
// l'intera build.
//
// Uso: `npm run build [-- argomenti di tauri build]`.

import { spawn } from 'node:child_process';
import { createRequire } from 'node:module';
import { setTimeout as sleep } from 'node:timers/promises';

const TRANSIENT = /os error (1224|32)\b/;
const ATTEMPTS = 4;
const args = process.argv.slice(2);
// La CLI si avvia con node, senza shell: gli argomenti restano un array.
const cli = createRequire(import.meta.url).resolve('@tauri-apps/cli/tauri.js');

/** Esegue la CLI di Tauri mostrando l'output; restituisce codice di uscita e output. */
function tauri(command, extra) {
  return new Promise((resolve) => {
    const child = spawn(process.execPath, [cli, command, ...extra], {
      stdio: ['inherit', 'pipe', 'pipe'],
    });
    let output = '';
    child.stdout.on('data', (chunk) => {
      output += chunk;
      process.stdout.write(chunk);
    });
    child.stderr.on('data', (chunk) => {
      output += chunk;
      process.stderr.write(chunk);
    });
    child.on('close', (code) => resolve({ code: code ?? 1, output }));
  });
}

/** Argomenti validi anche per `tauri bundle` (gli altri riguardano la compilazione). */
function bundleArgs(all) {
  const keep = new Set(['--bundles', '-b', '--config', '-c', '--target', '-t', '--verbose', '-v']);
  const out = [];
  for (let i = 0; i < all.length; i++) {
    if (keep.has(all[i])) {
      out.push(all[i]);
      if (!all[i].startsWith('--v') && all[i] !== '-v' && i + 1 < all.length) {
        out.push(all[++i]);
      }
    }
  }
  return out;
}

let { code, output } = await tauri('build', args);
for (let attempt = 2; code !== 0 && TRANSIENT.test(output) && attempt <= ATTEMPTS; attempt++) {
  // Solo se la compilazione è finita si può ripetere il bundle da solo: se l'errore viene
  // da cargo (exe vecchio non sostituibile) `tauri bundle` impacchetterebbe l'exe vecchio.
  const bundleOnly = /failed to bundle project/.test(output);
  const wait = 3 * (attempt - 1);
  console.warn(
    `\n[build] eseguibile occupato da un altro processo: nuovo tentativo ${bundleOnly ? 'del bundle' : 'della build'} tra ${wait} s (${attempt}/${ATTEMPTS})\n`,
  );
  await sleep(wait * 1000);
  ({ code, output } = bundleOnly
    ? await tauri('bundle', bundleArgs(args))
    : await tauri('build', args));
}
process.exit(code);
