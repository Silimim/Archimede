/**
 * Dati di esempio per l'anteprima nel browser (`npm run dev:ui`, IPC assente), per il
 * playground e per lo stress test del canvas (300 bolle, §12.2). Mai usati nell'app
 * quando il core risponde.
 */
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
