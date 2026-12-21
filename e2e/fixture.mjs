// Ambiente degli E2E: tutto in una cartella temporanea, niente rete e niente dati reali.
//
// - home/      ARCHIMEDE_HOME (database, log e dati della webview dell'app sotto test)
// - ws/        workspace: negozio/{api,web} (progetto con due servizi, remote locali,
//              fetch funzionante) e blog (remote inesistente: il fetch fallisce)
// - remotes/   repository bare usati come origin
// - bin/       `agy` finto (crates/archimede-core/tests/fixtures/ai/fake-agy.mjs),
//              messo in testa al PATH dell'app; su Windows un .exe che avvia lo script
//              (crates/archimede-core/examples/fake_agy.rs)
//
// I comandi git sono programma + argomenti, con configurazione isolata da quella
// dell'utente.

import { spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
export const FAKE_AGY = join(
  ROOT,
  'crates',
  'archimede-core',
  'tests',
  'fixtures',
  'ai',
  'fake-agy.mjs',
);

/** Windows: compila crates/archimede-core/examples/fake_agy.rs e ne restituisce il percorso. */
function fakeAgyExe() {
  const build = spawnSync(
    'cargo',
    ['build', '--quiet', '-p', 'archimede-core', '--example', 'fake_agy'],
    { cwd: ROOT, stdio: 'inherit' },
  );
  if (build.status !== 0) {
    throw new Error('build di fake_agy fallita');
  }
  return join(ROOT, 'target', 'debug', 'examples', 'fake_agy.exe');
}

function git(cwd, args, env) {
  const out = spawnSync(
    'git',
    [
      '-c',
      'user.name=Archimede E2E',
      '-c',
      'user.email=e2e@archimede.invalid',
      '-c',
      'commit.gpgsign=false',
      '-c',
      'init.defaultBranch=main',
      '-c',
      'core.autocrlf=false',
      ...args,
    ],
    { cwd, env, encoding: 'utf8' },
  );
  if (out.status !== 0) {
    throw new Error(`git ${args.join(' ')} in ${cwd}: ${out.stderr}`);
  }
  return out.stdout.trim();
}

function repo(path, env, files) {
  mkdirSync(path, { recursive: true });
  git(path, ['init', '--quiet'], env);
  for (const [name, content] of Object.entries(files)) {
    const file = join(path, name);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, content);
  }
  git(path, ['add', '-A'], env);
  git(path, ['commit', '--quiet', '-m', 'primo commit'], env);
}

/** Crea l'ambiente e restituisce percorsi e variabili per l'app. */
export function prepareFixture() {
  // E2E_TMP: cartella scelta dalla CI (per caricare i log se qualcosa fallisce).
  const parent = process.env.E2E_TMP ?? tmpdir();
  mkdirSync(parent, { recursive: true });
  const base = mkdtempSync(join(parent, 'archimede-e2e-'));
  const gitConfig = join(base, 'gitconfig');
  // Identità per i commit fatti dall'app (Commit e push); nessun'altra configurazione.
  writeFileSync(gitConfig, '[user]\n\tname = Archimede E2E\n\temail = e2e@archimede.invalid\n');
  const gitEnv = {
    ...process.env,
    GIT_CONFIG_NOSYSTEM: '1',
    GIT_CONFIG_GLOBAL: gitConfig,
    GIT_TERMINAL_PROMPT: '0',
  };

  const ws = join(base, 'ws');
  const remotes = join(base, 'remotes');
  for (const name of ['api', 'web']) {
    const bare = join(remotes, `${name}.git`);
    mkdirSync(bare, { recursive: true });
    git(bare, ['init', '--bare', '--quiet'], gitEnv);
    const path = join(ws, 'negozio', name);
    repo(path, gitEnv, {
      'README.md': `# ${name}\n`,
      ...(name === 'api' ? { Dockerfile: 'FROM alpine:3\nCMD ["true"]\n' } : {}),
    });
    git(path, ['remote', 'add', 'origin', bare], gitEnv);
    git(path, ['push', '--quiet', '-u', 'origin', 'main'], gitEnv);
  }
  const blog = join(ws, 'blog');
  repo(blog, gitEnv, { 'index.md': '# blog\n' });
  git(blog, ['remote', 'add', 'origin', join(remotes, 'non-esiste.git')], gitEnv);

  const bin = join(base, 'bin');
  mkdirSync(bin, { recursive: true });
  if (process.platform === 'win32') {
    // Un .exe come l'agy reale: a uno script .cmd Rust non passa il JSON di --settings.
    copyFileSync(fakeAgyExe(), join(bin, 'agy.exe'));
  } else {
    const shim = join(bin, 'agy');
    writeFileSync(shim, `#!/bin/sh\nexec node "${FAKE_AGY}" "$@"\n`);
    chmodSync(shim, 0o755);
  }

  const home = join(base, 'home');
  mkdirSync(home, { recursive: true });
  return {
    base,
    home,
    workspace: ws,
    env: {
      ARCHIMEDE_HOME: home,
      ARCHIMEDE_LOG: 'info,archimede_app=debug',
      PATH: `${bin}${delimiter}${process.env.PATH ?? ''}`,
      // git dell'app con la stessa configurazione isolata del fixture.
      GIT_CONFIG_NOSYSTEM: '1',
      GIT_CONFIG_GLOBAL: gitConfig,
      FAKE_AGY_SCENARIO: 'analyze',
      // Il dialog nativo «Aggiungi cartella…» restituisce questa (solo build di debug).
      ARCHIMEDE_E2E_PICK_FOLDER: ws,
    },
  };
}
