// `agy` finto per i test d'integrazione (Fase 5): risponde come la CLI reale usando le
// catture in questa cartella, senza rete e senza account.
//
// Uso: node fake-agy.mjs <argomenti di agy>
//
// Variabili d'ambiente:
// - FAKE_AGY_SCENARIO: analyze (predefinito) | analyze-dirty | stall | fix | fix-noop |
//   auth | hang | model (stall: come agy reale quando un permesso viene negato in
//   headless, nessuna risposta; ripresa con --conversation, risponde). Con lo schema del
//   messaggio di commit (`subject`/`body` in --json-schema) risponde sempre con un
//   messaggio, qualunque sia lo scenario.
// - FAKE_AGY_ARGS_LOG: file in cui aggiungere, una riga JSON per chiamata, gli argomenti
//   ricevuti e la cartella di lavoro
// - FAKE_AGY_LOGGED_IN: "0" per far fallire `login --status`
// - FAKE_AGY_EDIT_FILE / FAKE_AGY_EDIT_TEXT: file (relativo alla cartella di lavoro) e
//   contenuto scritti dallo scenario fix
// - FAKE_AGY_CONVERSATION: id della conversazione restituito (predefinito quello della
//   cattura)

import { appendFileSync, readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const env = process.env;

if (env.FAKE_AGY_ARGS_LOG) {
  appendFileSync(env.FAKE_AGY_ARGS_LOG, JSON.stringify({ args, cwd: process.cwd() }) + '\n');
}

const valueOf = (flag) => {
  const i = args.indexOf(flag);
  return i >= 0 ? args[i + 1] : undefined;
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const emit = (event) => process.stdout.write(JSON.stringify(event) + '\n');

if (args[0] === '--version') {
  console.log('1.5.30');
  process.exit(0);
}
if (args[0] === 'login' && args[1] === '--status') {
  if (env.FAKE_AGY_LOGGED_IN === '0') {
    console.log('Not signed in.');
    process.exit(1);
  }
  console.log('Signed in as utente@example.com (Google OAuth).');
  process.exit(0);
}
if (args[0] === 'models') {
  console.log('Fetching available models...');
  console.log('gemini-4-hydrogen-high\tGemini 4 Hydrogen (High)');
  console.log('gemini-4-hydrogen-low\tGemini 4 Hydrogen (Low)');
  console.log('claude-sonnet-finto\tClaude Sonnet (finto)');
  process.exit(0);
}
if (!args.includes('-p')) {
  console.error('fake-agy: comando non supportato: ' + args.join(' '));
  process.exit(2);
}

const scenario = env.FAKE_AGY_SCENARIO ?? 'analyze';
const conversation =
  valueOf('--conversation') ?? env.FAKE_AGY_CONVERSATION ?? 'ab38ec46-846f-4be9-a31f-84ca168495ed';
const mode = valueOf('--mode');
const structured = args.includes('--json-schema');

const init = () =>
  emit({
    event: 'init',
    conversation_id: conversation,
    init: {
      cwd: process.cwd(),
      tools: ['view_file', 'write_to_file', 'replace_file_content', 'run_command'],
      permission_mode: 'request-review',
    },
  });

const step = (index, extra) =>
  emit({
    event: 'step_update',
    step_update: { conversation_id: conversation, step_index: index, ...extra },
  });

const result = (response, structuredOutput) =>
  emit({
    event: 'result',
    result: {
      conversation_id: conversation,
      status: 'SUCCESS',
      response,
      duration_seconds: 1.5,
      num_turns: 1,
      ...(structured && structuredOutput ? { structured_output: structuredOutput } : {}),
      usage: {
        input_tokens: 1200,
        output_tokens: 300,
        thinking_tokens: 0,
        cache_read_tokens: 0,
        total_tokens: 1500,
      },
      finished_reason: 'stop',
    },
  });

const replay = (file) => {
  for (const line of readFileSync(join(here, file), 'utf8').split(/\r?\n/)) {
    if (line.trim()) process.stdout.write(line + '\n');
  }
};

if ((valueOf('--json-schema') ?? '').includes('"subject"')) {
  if (mode !== 'plan') {
    console.error(`fake-agy: il messaggio di commit deve usare --mode plan (ricevuto ${mode})`);
    process.exit(3);
  }
  init();
  step(0, { state: 'DONE', step_type: 'user_input' });
  const message = { subject: 'Aggiorna il README', body: 'Descrive meglio il servizio.' };
  step(1, { state: 'DONE', step_type: 'agent_response', text_delta: JSON.stringify(message) });
  result(JSON.stringify(message), message);
  process.exit(0);
}

switch (scenario) {
  case 'stall': {
    if (args.includes('--conversation')) {
      replay('analisi-plan.ndjson');
      break;
    }
    init();
    step(0, { state: 'DONE', step_type: 'user_input' });
    step(1, {
      state: 'ERROR',
      step_type: 'tool',
      tool_name: 'read_file',
      tool_info: {
        name: 'read_file',
        parameters: { Path: 'C:\\Windows\\win.ini' },
        error: {
          type: 'TOOL_ERROR',
          message: 'permission check failed for read_file: user denied permission',
        },
      },
    });
    result('', null);
    console.error(
      'jetski: no output produced — a tool required the "read_file" permission that headless mode cannot prompt for, so it was auto-denied.',
    );
    break;
  }
  case 'analyze':
  case 'analyze-dirty': {
    if (mode !== 'plan') {
      console.error(`fake-agy: l'analisi deve usare --mode plan (ricevuto ${mode})`);
      process.exit(3);
    }
    if (scenario === 'analyze-dirty') {
      // Un agente che non rispetta la sola lettura: Archimede deve accorgersene.
      writeFileSync(resolve('modificato-dall-agente.txt'), 'non dovrebbe esserci\n');
    }
    replay('analisi-plan.ndjson');
    break;
  }
  case 'fix':
  case 'fix-noop': {
    if (mode !== 'accept-edits') {
      console.error(`fake-agy: il fix deve usare --mode accept-edits (ricevuto ${mode})`);
      process.exit(3);
    }
    init();
    step(0, { state: 'DONE', step_type: 'user_input' });
    const file = env.FAKE_AGY_EDIT_FILE ?? 'src/main.txt';
    const path = resolve(file);
    step(1, {
      state: 'ACTIVE',
      step_type: 'tool',
      tool_name: 'write_file',
      tool_info: { name: 'write_file', parameters: { Path: path } },
    });
    if (scenario === 'fix') {
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, env.FAKE_AGY_EDIT_TEXT ?? 'corretto\n');
    }
    step(1, {
      state: 'DONE',
      step_type: 'tool',
      tool_name: 'write_file',
      tool_info: { name: 'write_file', parameters: { Path: path }, output: 'ok' },
    });
    step(2, { state: 'DONE', step_type: 'agent_response', text_delta: 'Ho corretto il file.\n' });
    result('Ho corretto il file.', {
      rootCause: 'Il file conteneva un errore di sintassi.',
      files: [file],
      proposedFix: 'Correggere la sintassi.',
      confidence: 'media',
    });
    break;
  }
  case 'auth': {
    process.stderr.write(readFileSync(join(here, 'non-autenticato.stderr.txt'), 'utf8'));
    await sleep(60_000);
    process.exit(1);
    break;
  }
  case 'hang': {
    init();
    step(0, { state: 'DONE', step_type: 'user_input' });
    // Ignora --print-timeout: Archimede deve terminarlo dopo il margine.
    await sleep(600_000);
    break;
  }
  case 'model': {
    replay('modello-inesistente.ndjson');
    console.error(
      'invalid model selection: model modello-inesistente is not recognized as a known model',
    );
    process.exit(1);
    break;
  }
  default:
    console.error('fake-agy: scenario sconosciuto ' + scenario);
    process.exit(2);
}
