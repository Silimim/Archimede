import { describe, expect, it } from 'vitest';
import {
  aiOptions,
  aiStatus,
  autoAnalysisRequest,
  clampTimeout,
  commitMessageOptions,
  commitSubject,
  fixPending,
  isAiJob,
  latestSession,
  lightModel,
  parseDiff,
  pendingFix,
  upsertSession,
  type AiSession,
  type ProviderHealth,
} from './ai';
import type { OpError_Serialize } from './bindings';
import { job, step } from './jobs.fixtures';

const HEALTH: ProviderHealth = {
  provider: 'antigravity',
  installed: true,
  path: 'agy',
  version: '1.5.30',
  authenticated: true,
  models: null,
  error: null,
};

function error(code: string): OpError_Serialize {
  return {
    code,
    category: 'git',
    retryable: false,
    message: code,
    suggestion: '',
    detail: null,
    command: null,
    exitCode: null,
    files: [],
    line: null,
  } as unknown as OpError_Serialize;
}

function session(id: string, createdAt: number, patch: Partial<AiSession> = {}): AiSession {
  return {
    id,
    mode: 'analyze',
    status: 'succeeded',
    provider: 'antigravity',
    title: id,
    project: 'p',
    nodeId: null,
    services: [{ id: 'svc', name: 'svc', path: '/svc', project: 'p' }],
    sources: [],
    options: { model: null, timeoutSecs: 600, skipPermissions: false },
    parentId: null,
    feedback: null,
    conversationId: null,
    model: null,
    diagnosis: null,
    response: null,
    usage: null,
    error: null,
    warnings: [],
    fix: null,
    createdAt,
    finishedAt: createdAt + 10,
    ...patch,
  };
}

describe('stato di Antigravity CLI', () => {
  it('distingue mancante, senza accesso, pronto e sconosciuto', () => {
    expect(aiStatus(null)).toBe('unknown');
    expect(aiStatus({ ...HEALTH, installed: false })).toBe('missing');
    expect(aiStatus({ ...HEALTH, authenticated: false })).toBe('unauthenticated');
    expect(aiStatus({ ...HEALTH, authenticated: null })).toBe('unknown');
    expect(aiStatus(HEALTH)).toBe('ok');
  });
});

describe('opzioni delle sessioni', () => {
  it('modello vuoto = predefinito di agy, timeout nei limiti', () => {
    expect(aiOptions({ aiModel: '  ', aiTimeoutSecs: 600, aiSkipPermissions: false })).toEqual({
      model: null,
      timeoutSecs: 600,
      skipPermissions: false,
    });
    expect(
      aiOptions({ aiModel: 'gemini-4-hydrogen-low', aiTimeoutSecs: 10, aiSkipPermissions: true }),
    ).toEqual({ model: 'gemini-4-hydrogen-low', timeoutSecs: 30, skipPermissions: true });
    expect(clampTimeout(Number.NaN)).toBe(600);
    expect(clampTimeout(1200.4)).toBe(1200);
  });
});

describe('diff del fix', () => {
  const DIFF = [
    'diff --git a/src/main.txt b/src/main.txt',
    'index 1111111..2222222 100644',
    '--- a/src/main.txt',
    '+++ b/src/main.txt',
    '@@ -1,2 +1,2 @@',
    ' prima',
    '-rotto(',
    '+corretto()',
    '\\ No newline at end of file',
    'diff --git a/nuovo.txt b/nuovo.txt',
    'new file mode 100644',
    '--- /dev/null',
    '+++ b/nuovo.txt',
    '@@ -0,0 +1 @@',
    '+ciao',
    'diff --git a/img.png b/img.png',
    'Binary files a/img.png and b/img.png differ',
    '',
  ].join('\n');

  it('divide per file e conta aggiunte e rimozioni', () => {
    const files = parseDiff(DIFF);
    expect(files.map((f) => f.path)).toEqual(['src/main.txt', 'nuovo.txt', 'img.png']);
    const [main, added, binary] = files;
    expect(main?.additions).toBe(1);
    expect(main?.deletions).toBe(1);
    expect(main?.lines.map((l) => l.kind)).toEqual(['hunk', 'ctx', 'del', 'add', 'meta']);
    expect(added?.additions).toBe(1);
    expect(added?.deletions).toBe(0);
    expect(binary?.binary).toBe(true);
    expect(binary?.lines).toEqual([]);
  });

  it('le righe "---"/"+++" dentro un hunk sono modifiche, non intestazioni', () => {
    const files = parseDiff(
      ['diff --git a/x b/x', '--- a/x', '+++ b/x', '@@ -1 +1 @@', '--- vecchio', '+++ nuovo'].join(
        '\n',
      ),
    );
    expect(files[0]?.deletions).toBe(1);
    expect(files[0]?.additions).toBe(1);
  });

  it('diff vuoto: nessun file', () => {
    expect(parseDiff('')).toEqual([]);
  });
});

describe('sessioni', () => {
  it('upsert ordina dalla più recente e sostituisce', () => {
    let list = upsertSession([], session('a', 1));
    list = upsertSession(list, session('b', 2));
    list = upsertSession(list, session('a', 1, { status: 'failed' }));
    expect(list.map((s) => s.id)).toEqual(['b', 'a']);
    expect(list[1]?.status).toBe('failed');
  });

  it('fix da decidere e ultima sessione per servizio', () => {
    const fix = {
      service: { id: 'svc', name: 'svc', path: '/svc', project: 'p' },
      branch: 'archimede/fix-b',
      baseBranch: 'main',
      baseHead: 'abc',
      stash: null,
      stashJob: null,
      commit: 'def',
      files: [{ path: 'x', additions: 1, deletions: 0 }],
      state: 'proposed' as const,
    };
    const list = upsertSession(upsertSession([], session('a', 1)), {
      ...session('b', 2, { mode: 'fix' }),
      fix,
    });
    expect(latestSession(list, new Set(['svc']))?.id).toBe('b');
    expect(latestSession(list, new Set(['altro']))).toBeNull();
    expect(pendingFix(list, new Set(['svc']))?.id).toBe('b');
    expect(fixPending(list[0] as AiSession)).toBe(true);
    const accepted = { ...session('b', 2), fix: { ...fix, state: 'accepted' as const } };
    expect(fixPending(accepted)).toBe(false);
    expect(fixPending({ ...session('c', 3, { status: 'running' }), fix })).toBe(false);
  });
});

describe('analisi automatica (D6)', () => {
  const options = { model: null, timeoutSecs: 600, skipPermissions: false };

  it('un solo step fallito: analisi di quello step', () => {
    const failed = { ...step('s1', 'svc1', 'failed'), error: error('GIT_DIRTY_WORKTREE') };
    const j = job('j1', 1, 'partially_failed', [failed, step('s2', 'svc2', 'succeeded')]);
    expect(autoAnalysisRequest(j, options)).toEqual({
      kind: 'aiAnalyze',
      jobId: 'j1',
      stepId: 's1',
      options,
    });
  });

  it('più step falliti: una sessione sul nodo del job', () => {
    const steps = ['a', 'b'].map((s) => ({
      ...step(s, `svc-${s}`, 'failed'),
      error: error('DOCKER_BUILD_FAILED'),
    }));
    const j = { ...job('j2', 1, 'failed', steps), nodeId: 'progetto' };
    expect(autoAnalysisRequest(j, options)).toEqual({
      kind: 'aiAnalyzeNode',
      nodeId: 'progetto',
      options,
    });
  });

  it('mai per job riusciti, annullati o AI', () => {
    expect(
      autoAnalysisRequest(job('ok', 1, 'succeeded', [step('s', 'x', 'succeeded')]), options),
    ).toBeNull();
    const cancelled = { ...step('s', 'x', 'failed'), error: error('CANCELLED') };
    expect(autoAnalysisRequest(job('c', 1, 'failed', [cancelled]), options)).toBeNull();
    const aiFailed = { ...step('s', 'x', 'failed'), error: error('AI_TIMEOUT') };
    expect(
      autoAnalysisRequest({ ...job('a', 1, 'failed', [aiFailed]), kind: 'ai_analyze' }, options),
    ).toBeNull();
    expect(isAiJob('ai_fix')).toBe(true);
    expect(isAiJob('pull')).toBe(false);
  });
});

describe('messaggi di commit', () => {
  const models = (ids: string[]) =>
    ids.map((id) => ({ id, name: id, claude: id.includes('claude') }));

  it('sceglie il modello più leggero come il core', () => {
    expect(
      lightModel(
        models([
          'gemini-helium-high',
          'gemini-helium-low',
          'gemini-4-hydrogen-high',
          'gemini-4-hydrogen-low',
        ]),
      )?.id,
    ).toBe('gemini-helium-low');
    expect(lightModel(models(['gemini-4-hydrogen-low', 'claude-haiku-5-5']))?.id).toBe(
      'claude-haiku-5-5',
    );
    // «gemini» non è «mini».
    expect(lightModel(models(['gemini-4-hydrogen-high', 'claude-opus-5-5']))).toBeNull();
  });

  it('opzioni dalle preferenze e oggetto del messaggio', () => {
    expect(commitMessageOptions({ aiCommitModel: '  ' }, true)).toEqual({
      model: null,
      includeUntracked: true,
      timeoutSecs: null,
    });
    expect(commitMessageOptions({ aiCommitModel: 'gemini-helium-low' }, false).model).toBe(
      'gemini-helium-low',
    );
    expect(commitSubject('\n  Aggiorna il README \r\n\nCorpo')).toBe('Aggiorna il README');
    expect(commitSubject('')).toBe('');
  });
});
