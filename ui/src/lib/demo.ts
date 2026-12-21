/**
 * Dati di esempio per l'anteprima nel browser (`npm run dev:ui`, IPC assente), per il
 * playground e per lo stress test del canvas (300 bolle, §12.2). Mai usati nell'app
 * quando il core risponde.
 */
import type { AiSession } from './ai';
import type { Health, HealthCounts, HealthReason, HealthSummary } from './bindings';
import type { Group, Project, Service, Tree } from './workspace';

const EMPTY: HealthCounts = { unknown: 0, idle: 0, running: 0, warning: 0, error: 0, analyzing: 0 };

/** `archimede.toml` senza impostazioni Docker. */
export const EMPTY_DOCKER_DEFAULTS = {
  tagLatest: null,
  tags: [],
  platforms: [],
  buildArgs: [],
  secretBuildArgs: [],
};

const ORDER: Health[] = ['error', 'analyzing', 'running', 'warning', 'unknown', 'idle'];

export function summary(
  counts: Partial<HealthCounts>,
  reasons: HealthReason[] = [],
): HealthSummary {
  const full = { ...EMPTY, ...counts };
  const state = ORDER.find((s) => full[s] > 0) ?? 'unknown';
  // In demo ogni servizio in errore ha un errore aperto.
  return { state, counts: full, reasons, openErrors: full.error };
}

function service(
  project: string,
  name: string,
  health: Health,
  branch = 'main',
  docker = 1,
): Service {
  const id = `demo:/${project}/${name}`;
  const reasons: HealthReason[] = health === 'warning' ? [{ kind: 'dirty' }] : [];
  return {
    id,
    path: `C:\\Projects\\${project}\\${name}`,
    name,
    nameSource: 'folder',
    rootId: 1,
    autoProjectId: `demo:/${project}`,
    relocated: false,
    git: {
      branch,
      head: '4f2c9a1e0b7d3c5a8e6f1b2d4c6a8e0f1a3b5c7d',
      detached: false,
      unborn: false,
      dirty: health === 'warning',
      upstream: `origin/${branch}`,
      ahead: health === 'warning' ? 2 : 0,
      behind: 0,
      remoteUrl: `https://github.com/esempio/${name}.git`,
      github: {
        owner: 'esempio',
        repo: name,
        url: `https://github.com/esempio/${name}`,
        branchUrl: `https://github.com/esempio/${name}/tree/${branch}`,
      },
      linkedWorktree: false,
      warnings: [],
    },
    gitError: null,
    dockerTargets: Array.from({ length: docker }, (_, i) => ({
      name: i === 0 ? name : `${name}-${i}`,
      dockerfile: i === 0 ? 'Dockerfile' : `docker/${i}/Dockerfile`,
      context: '.',
      image: `ghcr.io/esempio/${name}`,
      buildArgs: [],
      platforms: ['linux/amd64'],
      source: { kind: 'dockerfile' },
      dependsOn: [],
    })),
    health: summary({ [health]: 1 }, reasons),
  };
}

function project(name: string, services: Service[], groupId: string | null = null): Project {
  const counts = { ...EMPTY };
  for (const s of services) {
    counts[s.health.state]++;
  }
  const branches = [...new Set(services.map((s) => s.git?.branch ?? ''))].filter(Boolean).sort();
  const reasons: HealthReason[] = branches.length > 1 ? [{ kind: 'branchMismatch', branches }] : [];
  return {
    id: `demo:/${name}`,
    name,
    nameSource: 'folder',
    origin: services.length > 1 ? 'auto_folder' : 'auto_single',
    anchorPath: `C:\\Projects\\${name}`,
    groupId,
    color: null,
    icon: null,
    registry: null,
    dockerDefaults: EMPTY_DOCKER_DEFAULTS,
    services,
    health: summary(counts, reasons),
  };
}

/** Workspace di esempio, con tutti gli stati rappresentati. */
export function demoTree(): Tree {
  const shop = project('shop', [
    service('shop', 'api', 'error'),
    service('shop', 'web', 'idle'),
    service('shop', 'worker', 'running'),
    service('shop', 'auth', 'idle'),
    service('shop', 'payments', 'error', 'feature/stripe'),
    service('shop', 'search', 'warning'),
    service('shop', 'notifications', 'analyzing'),
  ]);
  const clientA = project(
    'cliente-rossi',
    [service('cliente-rossi', 'backend', 'idle'), service('cliente-rossi', 'frontend', 'warning')],
    'group:1',
  );
  const clientB = project(
    'cliente-verdi',
    [
      service('cliente-verdi', 'gestionale', 'idle'),
      service('cliente-verdi', 'portale', 'idle'),
      service('cliente-verdi', 'sync', 'idle', 'main', 0),
    ],
    'group:1',
  );
  const clientC = project(
    'cliente-bianchi',
    [service('cliente-bianchi', 'sito', 'unknown', 'main', 0)],
    'group:1',
  );
  const projects: Project[] = [
    project('blog', [service('blog', 'blog', 'idle', 'main', 0)]),
    clientA,
    clientB,
    clientC,
    project('dotfiles', [service('dotfiles', 'dotfiles', 'warning', 'main', 0)]),
    project('kiwi', [
      service('kiwi', 'kiwi-crud', 'idle', 'main', 2),
      service('kiwi', 'kiwi-web', 'idle'),
      service('kiwi', 'kiwi-jobs', 'idle'),
    ]),
    project('promo-tool', [
      service('promo-tool', 'promo-tool-backend', 'idle', 'develop', 2),
      service('promo-tool', 'promo-tool-frontend', 'idle', 'develop'),
    ]),
    shop,
    project('tools', [service('tools', 'tools', 'idle', 'main', 0)]),
  ];
  const clientProjects = [clientA, clientB, clientC];
  const groupCounts = { ...EMPTY };
  for (const p of clientProjects) {
    for (const s of p.services) {
      groupCounts[s.health.state]++;
    }
  }
  const group: Group = {
    id: 'group:1',
    name: 'Clienti',
    color: '#7c6cf0',
    order: 0,
    projectIds: clientProjects.map((p) => p.id),
    health: summary(groupCounts),
  };
  return {
    revision: 1,
    fromCache: false,
    scannedAtMs: Date.UTC(2026, 11, 11, 9, 30),
    scanDurationMs: 640,
    roots: [
      {
        root: {
          id: 1,
          path: 'C:\\Projects',
          options: { maxDepth: 4, excludePatterns: [], nestedRepos: false },
        },
        repoCount: 21,
        warnings: [],
      },
    ],
    groups: [group],
    projects,
    orphanOverrides: 0,
  };
}

/** Workspace sintetico con `count` progetti, per lo stress test del canvas. */
export function stressTree(count: number): Tree {
  const states: Health[] = ['idle', 'idle', 'idle', 'idle', 'warning', 'idle', 'error', 'unknown'];
  const projects: Project[] = [];
  for (let i = 0; i < count; i++) {
    const n = 1 + ((i * 7) % 6);
    const name = `progetto-${String(i + 1).padStart(3, '0')}`;
    const services = Array.from({ length: n }, (_, j) =>
      service(name, `svc-${j + 1}`, states[(i + j) % states.length] ?? 'idle'),
    );
    projects.push(project(name, services));
  }
  return { ...demoTree(), groups: [], projects };
}

/** Sessione AI di esempio (fix proposto su `shop/api`) per l'anteprima del pannello AI. */
export function demoAiSessions(): AiSession[] {
  const svc = {
    id: 'demo:/shop/api',
    name: 'api',
    path: 'C:\\Projects\\shop\\api',
    project: 'shop',
  };
  const now = Date.now();
  return [
    {
      id: 'demo-ai-fix',
      mode: 'fix',
      status: 'succeeded',
      provider: 'antigravity',
      title: 'Fix AI · shop/api',
      project: 'shop',
      nodeId: svc.id,
      services: [svc],
      sources: [
        {
          jobId: 'demo-job',
          stepId: 'demo-step',
          attempt: 1,
          service: svc,
          code: 'DOCKER_BUILD_FAILED',
          message: 'la build dell’immagine è fallita',
          jobTitle: 'Build · shop',
        },
      ],
      options: { model: null, timeoutSecs: 600, skipPermissions: false },
      parentId: 'demo-ai-analisi',
      feedback: null,
      conversationId: 'demo',
      model: 'gemini-4-hydrogen-high',
      diagnosis: {
        rootCause:
          'Il Dockerfile copia package-lock.json, ma il file è stato rinominato in npm-shrinkwrap.json: lo step COPY fallisce.',
        files: ['Dockerfile'],
        proposedFix: 'Aggiornare l’istruzione COPY con il nome corretto del lockfile.',
        confidence: 'alta',
      },
      response: null,
      usage: { inputTokens: 18200, outputTokens: 950, totalTokens: 19150 },
      error: null,
      warnings: [],
      fix: {
        service: svc,
        branch: 'archimede/fix-demo-ai-fix',
        baseBranch: 'main',
        baseHead: '4f2c9a1e0b7d3c5a8e6f1b2d4c6a8e0f1a3b5c7d',
        stash: null,
        stashJob: null,
        commit: '9b1d2e3f',
        files: [{ path: 'Dockerfile', additions: 1, deletions: 1 }],
        state: 'proposed',
      },
      createdAt: now - 95_000,
      finishedAt: now - 48_000,
    },
  ];
}

/** Diff del fix di esempio. */
/** Messaggio di commit "generato" in modalità demo (senza agy). */
export const DEMO_COMMIT_MESSAGE =
  "Aggiorna la configurazione del servizio\n\nAllinea le variabili d'ambiente al nuovo registry.";

export const DEMO_AI_DIFF = [
  'diff --git a/Dockerfile b/Dockerfile',
  'index 3c1a2b4..7d9e0f1 100644',
  '--- a/Dockerfile',
  '+++ b/Dockerfile',
  '@@ -3,7 +3,7 @@ FROM node:22-alpine AS build',
  ' WORKDIR /app',
  ' ',
  '-COPY package.json package-lock.json ./',
  '+COPY package.json npm-shrinkwrap.json ./',
  ' RUN npm ci',
  ' COPY . .',
  ' RUN npm run build',
].join('\n');
