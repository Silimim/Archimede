import { describe, expect, it } from 'vitest';
import type { HealthSummary } from './bindings';
import { EMPTY_DOCKER_DEFAULTS } from './demo';
import {
  applyHealthChange,
  call,
  gitSummary,
  healthLabel,
  healthSegments,
  reasonLabel,
  sections,
  type Service,
  type Tree,
} from './workspace';

const idle: HealthSummary = {
  state: 'idle',
  counts: { unknown: 0, idle: 1, running: 0, warning: 0, error: 0, analyzing: 0 },
  reasons: [],
  openErrors: 0,
};

function service(id: string, name: string): Service {
  return {
    id,
    path: `C:\\Projects\\${id}`,
    name,
    nameSource: 'folder',
    rootId: 1,
    autoProjectId: 'c:/projects/shop',
    relocated: false,
    git: {
      branch: 'main',
      head: '0123456789abcdef0123456789abcdef01234567',
      detached: false,
      unborn: false,
      dirty: false,
      upstream: 'origin/main',
      ahead: 0,
      behind: 0,
      remoteUrl: null,
      github: null,
      linkedWorktree: false,
      warnings: [],
    },
    gitError: null,
    dockerTargets: [],
    health: idle,
  };
}

function sampleTree(): Tree {
  return {
    revision: 3,
    fromCache: false,
    scannedAtMs: 0,
    scanDurationMs: 120,
    roots: [],
    groups: [
      {
        id: 'group:1',
        name: 'Clienti',
        color: null,
        order: 0,
        projectIds: ['c:/projects/shop'],
        health: idle,
      },
    ],
    projects: [
      {
        id: 'c:/projects/blog',
        name: 'blog',
        nameSource: 'folder',
        origin: 'auto_single',
        anchorPath: 'C:\\Projects\\blog',
        groupId: null,
        color: null,
        icon: null,
        registry: null,
        dockerDefaults: EMPTY_DOCKER_DEFAULTS,
        services: [service('c:/projects/blog', 'blog')],
        health: idle,
      },
      {
        id: 'c:/projects/shop',
        name: 'shop',
        nameSource: 'folder',
        origin: 'auto_folder',
        anchorPath: 'C:\\Projects\\shop',
        groupId: 'group:1',
        color: null,
        icon: null,
        registry: null,
        dockerDefaults: EMPTY_DOCKER_DEFAULTS,
        services: [service('c:/projects/shop/api', 'api')],
        health: idle,
      },
    ],
    orphanOverrides: 0,
  };
}

const warning: HealthSummary = {
  state: 'warning',
  counts: { unknown: 0, idle: 0, running: 0, warning: 1, error: 0, analyzing: 0 },
  reasons: [{ kind: 'dirty' }],
  openErrors: 0,
};

describe('applyHealthChange', () => {
  it('aggiorna solo i nodi indicati, senza mutare l’albero originale', () => {
    const tree = sampleTree();
    const api = tree.projects[1]!.services[0]!;
    const next = applyHealthChange(tree, {
      revision: 4,
      services: [
        { id: api.id, git: { ...api.git!, dirty: true }, gitError: null, health: warning },
      ],
      projects: [{ id: 'c:/projects/shop', health: warning }],
      groups: [{ id: 'group:1', health: warning }],
    });
    expect(next.revision).toBe(4);
    expect(next.projects[1]!.services[0]!.git!.dirty).toBe(true);
    expect(next.projects[1]!.health.state).toBe('warning');
    expect(next.groups[0]!.health.state).toBe('warning');
    expect(next.projects[0]!.health).toBe(tree.projects[0]!.health);
    expect(tree.projects[1]!.services[0]!.git!.dirty).toBe(false);
  });

  it('ignora eventi più vecchi dell’albero', () => {
    const tree = sampleTree();
    const stale = applyHealthChange(tree, { revision: 1, services: [], projects: [], groups: [] });
    expect(stale).toBe(tree);
  });
});

describe('sections', () => {
  it('mette i progetti nei gruppi e poi quelli senza gruppo', () => {
    const result = sections(sampleTree());
    expect(result.map((s) => [s.title, s.projects.map((p) => p.name)])).toEqual([
      ['Clienti', ['shop']],
      ['Senza gruppo', ['blog']],
    ]);
  });

  it('senza gruppi mostra un’unica sezione', () => {
    const tree = { ...sampleTree(), groups: [] };
    tree.projects = tree.projects.map((p) => ({ ...p, groupId: null }));
    expect(sections(tree).map((s) => s.title)).toEqual(['Progetti']);
  });
});

describe('gitSummary', () => {
  it('descrive branch, upstream e modifiche', () => {
    const s = service('x', 'x');
    expect(gitSummary(s)).toBe('main · allineato');
    s.git = { ...s.git!, ahead: 2, behind: 1, dirty: true };
    expect(gitSummary(s)).toBe('main · ↑2 ↓1 · modifiche');
    s.git = { ...s.git, branch: null, detached: true, upstream: null, dirty: false };
    expect(gitSummary(s)).toBe('HEAD staccato (0123456)');
    s.git = null;
    s.gitError = 'rotto';
    expect(gitSummary(s)).toBe('git non leggibile');
  });
});

describe('etichette', () => {
  it('stati e motivi in italiano', () => {
    expect(healthLabel('warning')).toBe('Attenzione');
    expect(reasonLabel({ kind: 'behind', commits: 3 })).toContain('3 commit');
    expect(reasonLabel({ kind: 'branchMismatch', branches: ['main', 'dev'] })).toBe(
      'branch diversi: main, dev',
    );
  });

  it('segmenti dell’anello proporzionali', () => {
    expect(
      healthSegments({ unknown: 0, idle: 5, running: 0, warning: 0, error: 2, analyzing: 0 }),
    ).toEqual([
      { state: 'error', share: 2 / 7 },
      { state: 'idle', share: 5 / 7 },
    ]);
    expect(
      healthSegments({ unknown: 0, idle: 0, running: 0, warning: 0, error: 0, analyzing: 0 }),
    ).toEqual([]);
  });
});

describe('call', () => {
  it('traduce esiti ed eccezioni', async () => {
    await expect(call(() => Promise.resolve({ status: 'ok', data: 1 }))).resolves.toEqual({
      ok: true,
      data: 1,
    });
    await expect(
      call(() => Promise.resolve({ status: 'error', error: { code: 'X', message: 'm' } })),
    ).resolves.toEqual({ ok: false, error: { code: 'X', message: 'm' } });
    await expect(call(() => Promise.reject(new Error('giù')))).resolves.toEqual({
      ok: false,
      error: { code: 'INTERNAL_IPC', message: 'giù' },
    });
  });
});
