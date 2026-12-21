// E2E con WebDriver: tauri-driver fa da ponte verso il driver nativo della webview
// (msedgedriver su Windows, WebKitWebDriver su Linux) e avvia l'app di debug.
//
// Uso: npm run e2e  (E2E_SKIP_BUILD=1 per non ricompilare l'app)
// Su Linux senza display: xvfb-run npm run e2e
//
// Le specifiche girano in ordine in una sola home isolata: la prima completa
// l'introduzione, le altre ripartono dallo stato che lascia.

import { spawn, spawnSync } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { createConnection } from 'node:net';
import { homedir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Agent, setGlobalDispatcher } from 'undici';
import { prepareFixture } from './fixture.mjs';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const WIN = process.platform === 'win32';
const APP = join(ROOT, 'target', 'debug', WIN ? 'archimede.exe' : 'archimede');
const PORT = 4444;
const CONNECTION_TIMEOUT = 120000;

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

/**
 * CI: msedgedriver con log dettagliato (tauri-driver non gli passa argomenti, quindi lo si
 * avvolge in uno script). Ogni sessione aggiunge al file indicato.
 */
function verboseDriver(native, logFile) {
  mkdirSync(dirname(logFile), { recursive: true });
  const wrapper = join(ROOT, 'target', 'e2e', 'msedgedriver-verbose.cmd');
  mkdirSync(dirname(wrapper), { recursive: true });
  writeFileSync(wrapper, `@"${native}" --verbose --append-log --log-path="${logFile}" %*\r\n`);
  return wrapper;
}

/**
 * Una richiesta WebDriver alla volta. In WebdriverIO `$()` parte subito: due elementi creati
 * di seguito (o un elemento creato prima di un clic) mandano comandi sovrapposti. msedgedriver
 * li accoda, WebKitWebDriver no: al secondo non risponde mai e la specifica resta appesa fino
 * al timeout (`ready()` dopo la prima specifica, su Linux). Una sola connessione per host e
 * niente pipelining li mette in fila. WebdriverIO usa il dispatcher globale di undici quando
 * non è il suo `Agent` predefinito, da qui la sottoclasse con un nome proprio.
 */
class SerialAgent extends Agent {}

function stopDriver() {
  stopping = true;
  driver?.kill();
  driver = undefined;
  // Lo script lascerebbe msedgedriver orfano sulla porta nativa: in CI lo si chiude.
  if (WIN && process.env.E2E_DRIVER_LOG) {
    spawnSync('taskkill', ['/F', '/T', '/IM', 'msedgedriver.exe'], { stdio: 'ignore' });
  }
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
    './specs/05-commit-push.e2e.mjs',
  ],
  maxInstances: 1,
  capabilities: [
    {
      maxInstances: 1,
      // tauri-driver parla solo WebDriver classico (niente BiDi/webSocketUrl).
      'wdio:enforceWebDriverClassic': true,
      'tauri:options': { application: APP },
    },
  ],
  logLevel: 'warn',
  bail: 0,
  waitforTimeout: 15000,
  connectionRetryTimeout: CONNECTION_TIMEOUT,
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

  async beforeSession(_config, capabilities, specs) {
    const fixture = JSON.parse(process.env.E2E_FIXTURE);
    setGlobalDispatcher(
      new SerialAgent({
        connections: 1,
        pipelining: 1,
        headersTimeout: CONNECTION_TIMEOUT,
        bodyTimeout: CONNECTION_TIMEOUT,
      }),
    );
    // Cartella dati di WebView2 nel fixture, nuova per ogni specifica (come quella temporanea
    // che sceglierebbe msedgedriver): sotto un account amministratore, come sui runner di
    // GitHub, msedgedriver la creerebbe in C:\Windows\SystemTemp.
    if (WIN) {
      const userDataFolder = join(fixture.base, 'webview', basename(specs[0], '.e2e.mjs'));
      mkdirSync(userDataFolder, { recursive: true });
      capabilities['tauri:options'].webviewOptions = { userDataFolder };
    }
    const program =
      process.env.E2E_TAURI_DRIVER ??
      join(homedir(), '.cargo', 'bin', WIN ? 'tauri-driver.exe' : 'tauri-driver');
    const args = [];
    if (WIN) {
      // msedgedriver della stessa versione di WebView2 (scripts/msedgedriver.mjs).
      const { ensureMsedgedriver } = await import('../scripts/msedgedriver.mjs');
      let native = process.env.E2E_MSEDGEDRIVER ?? (await ensureMsedgedriver());
      if (process.env.E2E_DRIVER_LOG) native = verboseDriver(native, process.env.E2E_DRIVER_LOG);
      args.push('--native-driver', native);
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

  // Schermata di ogni test fallito in <fixture>/screenshots (caricata dalla CI con i log).
  async afterTest(test, _context, { passed }) {
    if (passed) return;
    const fixture = JSON.parse(process.env.E2E_FIXTURE);
    const dir = join(fixture.base, 'screenshots');
    mkdirSync(dir, { recursive: true });
    const name = `${test.parent} - ${test.title}`.replace(/[^\w-]+/g, '_').slice(0, 120);
    try {
      await globalThis.browser.saveScreenshot(join(dir, `${name}.png`));
    } catch (error) {
      console.error('[e2e] schermata non salvata:', error.message);
    }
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
