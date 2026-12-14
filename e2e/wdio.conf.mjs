// E2E con WebDriver: tauri-driver fa da ponte verso il driver nativo della webview
// (msedgedriver su Windows, WebKitWebDriver su Linux) e avvia l'app di debug.
//
// Uso: npm run e2e  (E2E_SKIP_BUILD=1 per non ricompilare l'app)
// Su Linux senza display: xvfb-run npm run e2e
//
// Le specifiche girano in ordine in una sola home isolata: la prima completa
// l'introduzione, le altre ripartono dallo stato che lascia.

import { spawn, spawnSync } from 'node:child_process';
import { createConnection } from 'node:net';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { prepareFixture } from './fixture.mjs';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const WIN = process.platform === 'win32';
const APP = join(ROOT, 'target', 'debug', WIN ? 'archimede.exe' : 'archimede');
const PORT = 4444;

let driver;
let stopping = false;

/** Ambiente dell'app: quello corrente più il fixture (un solo PATH anche su Windows). */
function appEnv(extra) {
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^path$/i.test(k)));
  return { ...env, ...extra };
}

function waitForPort(port, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  return new Promise((resolvePort, reject) => {
    const attempt = () => {
      const socket = createConnection({ host: '127.0.0.1', port });
      socket.once('connect', () => {
        socket.end();
        resolvePort();
      });
      socket.once('error', () => {
        socket.destroy();
        if (Date.now() > deadline) reject(new Error(`tauri-driver non risponde su ${port}`));
        else setTimeout(attempt, 200);
      });
    };
    attempt();
  });
}

function stopDriver() {
  stopping = true;
  driver?.kill();
  driver = undefined;
}

export const config = {
  runner: 'local',
  hostname: '127.0.0.1',
  port: PORT,
  specs: [
    './specs/01-onboarding.e2e.mjs',
    './specs/02-context-menu.e2e.mjs',
    './specs/03-git-job.e2e.mjs',
    './specs/04-error-report-ai.e2e.mjs',
  ],
  maxInstances: 1,
  capabilities: [
    {
      maxInstances: 1,
      'tauri:options': { application: APP },
    },
  ],
  logLevel: 'warn',
  bail: 0,
  waitforTimeout: 15000,
  connectionRetryTimeout: 120000,
  connectionRetryCount: 1,
  framework: 'mocha',
  reporters: ['spec'],
  mochaOpts: { ui: 'bdd', timeout: 120000 },

  // Nel processo principale: build dell'app e fixture (le variabili arrivano ai worker).
  onPrepare() {
    if (!process.env.E2E_SKIP_BUILD) {
      const cli = join(ROOT, 'node_modules', '@tauri-apps', 'cli', 'tauri.js');
      const build = spawnSync(process.execPath, [cli, 'build', '--debug', '--no-bundle'], {
        cwd: ROOT,
        stdio: 'inherit',
      });
      if (build.status !== 0) {
        throw new Error('build di debug dell’app fallita');
      }
    }
    const fixture = prepareFixture();
    process.env.E2E_FIXTURE = JSON.stringify(fixture);
    console.log(`[e2e] fixture in ${fixture.base}`);
  },

  async beforeSession() {
    const fixture = JSON.parse(process.env.E2E_FIXTURE);
    const program =
      process.env.E2E_TAURI_DRIVER ??
      join(homedir(), '.cargo', 'bin', WIN ? 'tauri-driver.exe' : 'tauri-driver');
    const args = [];
    if (WIN) {
      // msedgedriver della stessa versione di WebView2 (scripts/msedgedriver.mjs).
      const { ensureMsedgedriver } = await import('../scripts/msedgedriver.mjs');
      args.push('--native-driver', process.env.E2E_MSEDGEDRIVER ?? (await ensureMsedgedriver()));
    }
    stopping = false;
    driver = spawn(program, args, {
      stdio: [null, process.stdout, process.stderr],
      env: appEnv(fixture.env),
    });
    driver.on('error', (error) => {
      console.error('tauri-driver non avviabile:', error);
      process.exit(1);
    });
    driver.on('exit', (code) => {
      if (!stopping) {
        console.error(`tauri-driver terminato (codice ${code})`);
        process.exit(1);
      }
    });
    await waitForPort(PORT, 15000);
  },

  afterSession() {
    stopDriver();
  },

  onComplete() {
    stopDriver();
  },
};

for (const signal of ['exit', 'SIGINT', 'SIGTERM', 'SIGHUP', 'SIGBREAK']) {
  process.on(signal, stopDriver);
}
