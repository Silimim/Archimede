/**
 * GitHub nella UI (Fase 6, §10): stato della CI, pull request e autenticazione. Logica
 * pura, senza IPC (testata con Vitest): quali servizi osservare in base a ciò che è a
 * schermo, aspetto dei badge e testi.
 */
import type {
  CiRun_Serialize,
  CiState,
  GithubAuthStatus_Serialize,
  GithubIssue_Serialize,
  GithubServiceStatus_Serialize,
  PullRequestInfo_Serialize,
} from './bindings';
import { buildLevel, findNode, type Level } from './canvas/scene';
import type { IconName } from './glass/icons';
import { getLocale, t, type MessageKey } from './i18n';
import type { Project, Service, Tree } from './workspace';

export type GithubStatus = GithubServiceStatus_Serialize;
export type GithubAuth = GithubAuthStatus_Serialize;
export type CiRun = CiRun_Serialize;
export type PullRequest = PullRequestInfo_Serialize;

export const CI_META: Readonly<
  Record<CiState, { color: string; icon: IconName; label: MessageKey }>
> = {
  none: { color: 'var(--state-unknown)', icon: 'github', label: 'ci.none' },
  queued: { color: 'var(--state-run)', icon: 'running', label: 'ci.queued' },
  running: { color: 'var(--state-run)', icon: 'running', label: 'ci.running' },
  success: { color: 'var(--state-ok)', icon: 'ok', label: 'ci.success' },
  failure: { color: 'var(--state-err)', icon: 'error', label: 'ci.failure' },
  cancelled: { color: 'var(--state-unknown)', icon: 'close', label: 'ci.cancelled' },
  neutral: { color: 'var(--state-unknown)', icon: 'info', label: 'ci.neutral' },
};

export function ciText(state: CiState): string {
  return t(CI_META[state].label);
}

/** La CI è in corso (icona animata). */
export function ciActive(state: CiState): boolean {
  return state === 'queued' || state === 'running';
}

/** Il servizio ha un remote GitHub (solo questi si osservano). */
export function onGithub(service: Service): boolean {
  return service.git?.github != null && service.git.branch != null;
}

/** Servizi da osservare: quelli a schermo (completi) e quelli dentro bolle a schermo. */
export interface WatchSet {
  visible: string[];
  background: string[];
}

/**
 * Dal livello corrente e dalla selezione: al livello di un progetto i suoi servizi sono
 * bolle a schermo (polling adattivo + PR); alla radice o in un gruppo i servizi stanno
 * dentro bolle di progetti o gruppi (solo CI, cadenza lenta). Il servizio selezionato è
 * sempre visibile (l'inspector lo mostra).
 */
export function watchSet(tree: Tree, level: Level, selectedId: string | null): WatchSet {
  const visible = new Set<string>();
  const background = new Set<string>();
  const add = (target: Set<string>, services: readonly Service[]): void => {
    for (const s of services) if (onGithub(s)) target.add(s.id);
  };
  const scene = buildLevel(tree, level);
  if (scene) {
    if (level.kind === 'project') {
      const project = tree.projects.find((p) => p.id === level.id);
      if (project) add(visible, project.services);
    } else {
      const byId = new Map<string, Project>(tree.projects.map((p) => [p.id, p]));
      for (const node of scene.nodes) {
        if (node.kind === 'project') {
          add(background, byId.get(node.id)?.services ?? []);
        } else if (node.kind === 'group') {
          const group = tree.groups.find((g) => g.id === node.id);
          for (const id of group?.projectIds ?? []) add(background, byId.get(id)?.services ?? []);
        }
      }
    }
  }
  const selected = selectedId ? findNode(tree, selectedId) : null;
  if (selected?.kind === 'service' && onGithub(selected.service)) {
    visible.add(selected.service.id);
  }
  for (const id of visible) background.delete(id);
  return { visible: [...visible].sort(), background: [...background].sort() };
}

/** Chiave per evitare chiamate ripetute con lo stesso insieme. */
export function watchKey(set: WatchSet, active: boolean): string {
  return `${active ? 1 : 0}|${set.visible.join(',')}|${set.background.join(',')}`;
}

/** Badge sulla bolla: nessuno senza run o senza stato. */
export function ciBadge(status: GithubStatus | undefined): CiState | null {
  if (!status || status.ci === 'none') return null;
  return status.ci;
}

/** Tempo trascorso leggibile ("3 minuti fa"). */
export function relativeTime(from: number, now = Date.now()): string {
  const seconds = Math.round((from - now) / 1000);
  const format = new Intl.RelativeTimeFormat(getLocale(), { numeric: 'auto' });
  const abs = Math.abs(seconds);
  if (abs < 60) return format.format(seconds, 'second');
  if (abs < 3600) return format.format(Math.round(seconds / 60), 'minute');
  if (abs < 86400) return format.format(Math.round(seconds / 3600), 'hour');
  return format.format(Math.round(seconds / 86400), 'day');
}

/** Ora locale (hh:mm) di un istante in ms. */
export function clockTime(ms: number): string {
  return new Intl.DateTimeFormat(getLocale(), { hour: '2-digit', minute: '2-digit' }).format(ms);
}

/** Testo di un problema di lettura (con l'ora del prossimo tentativo, se nota). */
export function issueText(issue: GithubIssue_Serialize): string {
  if (issue.code === 'GH_RATE_LIMIT') {
    return issue.retryAt != null
      ? t('github.rateLimitedUntil', { time: clockTime(issue.retryAt) })
      : t('github.rateLimited');
  }
  return issue.retryAt != null
    ? t('github.issueRetry', { message: issue.message, time: clockTime(issue.retryAt) })
    : issue.message;
}

/** Stato sintetico dell'autenticazione per indicatori e impostazioni. */
export type AuthState = 'unknown' | 'ok' | 'missing' | 'error';

export function authState(auth: GithubAuth | null): AuthState {
  if (!auth) return 'unknown';
  if (auth.authenticated) return auth.error ? 'error' : 'ok';
  return auth.error ? 'error' : 'missing';
}

/** Dati di esempio per l'anteprima nel browser (nessun IPC). */
export function demoStatuses(tree: Tree, now = Date.now()): GithubStatus[] {
  const states: CiState[] = ['success', 'failure', 'running', 'success', 'queued', 'cancelled'];
  const out: GithubStatus[] = [];
  let i = 0;
  for (const project of tree.projects) {
    for (const service of project.services) {
      const github = service.git?.github;
      const branch = service.git?.branch;
      if (!github || !branch) continue;
      const ci = states[i % states.length] ?? 'success';
      const repo = `${github.owner}/${github.repo}`;
      const runs: CiRun[] = [
        {
          id: String(9000 + i),
          workflow: 'CI',
          path: '.github/workflows/ci.yml',
          number: 120 + i,
          attempt: 1,
          state: ci,
          event: 'push',
          headSha: service.git?.head ?? '',
          title: t('github.demoCommit'),
          url: `${github.url}/actions/runs/${9000 + i}`,
          createdAt: new Date(now - (i + 2) * 600_000).toISOString(),
          updatedAt: new Date(now - (i + 1) * 300_000).toISOString(),
        },
      ];
      const pulls: PullRequest[] =
        branch === 'main'
          ? []
          : [
              {
                number: 40 + i,
                title: t('github.demoPull', { branch }),
                state: i % 2 === 0 ? 'open' : 'draft',
                url: `${github.url}/pull/${40 + i}`,
                author: 'esempio',
                base: 'main',
                updatedAt: new Date(now - 3_600_000).toISOString(),
              },
            ];
      out.push({
        serviceId: service.id,
        repo,
        branch,
        ci,
        runs,
        headMatches: i % 4 !== 3,
        pulls,
        checkedAt: now,
        issue: null,
      });
      i += 1;
    }
  }
  return out;
}
