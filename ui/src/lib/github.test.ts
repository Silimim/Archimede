import { describe, expect, it } from 'vitest';
import { serviceKey } from './canvas/scene';
import { demoTree } from './demo';
import {
  authState,
  ciActive,
  ciBadge,
  demoStatuses,
  issueText,
  watchKey,
  watchSet,
  type GithubAuth,
  type GithubStatus,
} from './github';

const AUTH: GithubAuth = {
  authenticated: true,
  source: 'gh_cli',
  login: 'octo',
  ghFound: true,
  keyringToken: false,
  error: null,
  rate: null,
  checkedAt: 0,
};

describe('servizi da osservare (§10.3)', () => {
  const tree = demoTree();
  const all = tree.projects.flatMap((p) => p.services.map((s) => s.id)).sort();

  it('alla radice tutti i servizi sono di sfondo (dentro bolle di progetti e gruppi)', () => {
    const set = watchSet(tree, { kind: 'root' }, null);
    expect(set.visible).toEqual([]);
    expect(set.background).toEqual(all);
  });

  it('in un gruppo solo i servizi dei suoi progetti', () => {
    const set = watchSet(tree, { kind: 'group', id: 'group:1' }, null);
    expect(set.visible).toEqual([]);
    expect(set.background).toHaveLength(6);
    expect(set.background.every((id) => id.startsWith('demo:/cliente-'))).toBe(true);
  });

  it('dentro un progetto i servizi sono visibili; il servizio selezionato sempre', () => {
    const shop = tree.projects.find((p) => p.name === 'shop');
    expect(shop).toBeDefined();
    const set = watchSet(tree, { kind: 'project', id: shop?.id ?? '' }, null);
    expect(set.visible).toHaveLength(7);
    expect(set.background).toEqual([]);

    const blog = tree.projects.find((p) => p.name === 'blog')?.services[0];
    const root = watchSet(tree, { kind: 'root' }, serviceKey(blog?.id ?? ''));
    expect(root.visible).toEqual([blog?.id]);
    expect(root.background).not.toContain(blog?.id);
  });

  it('ignora i servizi senza remote GitHub o senza branch', () => {
    const copy = demoTree();
    const first = copy.projects[0]?.services[0];
    if (first?.git) first.git.github = null;
    const second = copy.projects[1]?.services[0];
    if (second?.git) second.git.branch = null;
    const set = watchSet(copy, { kind: 'root' }, null);
    expect(set.background).not.toContain(first?.id);
    expect(set.background).not.toContain(second?.id);
  });

  it('la chiave cambia con la finestra attiva o con l’insieme', () => {
    const set = watchSet(tree, { kind: 'root' }, null);
    expect(watchKey(set, true)).not.toBe(watchKey(set, false));
    expect(watchKey(set, true)).toBe(watchKey(watchSet(tree, { kind: 'root' }, null), true));
  });
});

describe('badge e testi', () => {
  it('nessun badge senza run', () => {
    const [status] = demoStatuses(demoTree());
    expect(status).toBeDefined();
    expect(ciBadge(undefined)).toBeNull();
    expect(ciBadge({ ...(status as GithubStatus), ci: 'none' })).toBeNull();
    expect(ciBadge({ ...(status as GithubStatus), ci: 'failure' })).toBe('failure');
    expect(ciActive('running')).toBe(true);
    expect(ciActive('queued')).toBe(true);
    expect(ciActive('success')).toBe(false);
  });

  it('il limite di richieste dice quando si riprende', () => {
    const at = new Date(2026, 11, 14, 15, 7).getTime();
    expect(issueText({ code: 'GH_RATE_LIMIT', message: 'x', retryAt: at })).toContain('15:07');
    expect(issueText({ code: 'GH_RATE_LIMIT', message: 'x', retryAt: null })).toMatch(/sospesi/);
    expect(issueText({ code: 'GH_NETWORK', message: 'rete', retryAt: null })).toBe('rete');
  });

  it('stato dell’autenticazione', () => {
    expect(authState(null)).toBe('unknown');
    expect(authState(AUTH)).toBe('ok');
    expect(authState({ ...AUTH, authenticated: false })).toBe('missing');
    const error = { code: 'GH_AUTH', message: 'token rifiutato', detail: null, retryable: false };
    expect(authState({ ...AUTH, authenticated: false, error } as GithubAuth)).toBe('error');
  });

  it('i dati di esempio coprono tutti i servizi con GitHub', () => {
    const tree = demoTree();
    const statuses = demoStatuses(tree);
    expect(statuses.length).toBe(tree.projects.reduce((n, p) => n + p.services.length, 0));
    expect(statuses.some((s) => s.ci === 'failure')).toBe(true);
    expect(statuses.some((s) => s.pulls.length > 0)).toBe(true);
  });
});
