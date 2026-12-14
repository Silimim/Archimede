/**
 * GitHub (Fase 6): stato della CI e delle PR per servizio e autenticazione. Gli stati
 * arrivano dagli eventi `github_status_changed` / `github_auth_changed`; la UI dice al core
 * solo cosa è a schermo e se la finestra è attiva (`github_watch`): il polling lo fa il
 * core, e si ferma con la finestra nascosta o non attiva.
 */
import { isTauri } from '@tauri-apps/api/core';
import { commands, events } from '../bindings';
import { SERVICE_KEY_PREFIX, type Level } from '../canvas/scene';
import {
  authState,
  demoStatuses,
  watchKey,
  watchSet,
  type AuthState,
  type GithubAuth,
  type GithubStatus,
} from '../github';
import { t } from '../i18n';
import { call, type Tree } from '../workspace';
import type { Outcome } from './jobs.svelte';

/** Attesa prima di comunicare un nuovo insieme (navigazione rapida tra i livelli). */
const WATCH_DEBOUNCE_MS = 250;

function windowActive(): boolean {
  if (typeof document === 'undefined') return true;
  return document.visibilityState === 'visible' && document.hasFocus();
}

export class GithubStore {
  statuses = $state<Record<string, GithubStatus>>({});
  auth = $state<GithubAuth | null>(null);
  /** Finestra visibile e attiva. */
  active = $state(windowActive());
  checking = $state(false);

  #unlisten: (() => void)[] = [];
  #watchKey = '';
  #timer: ReturnType<typeof setTimeout> | null = null;
  #demo = false;

  get authState(): AuthState {
    return authState(this.auth);
  }

  status(serviceId: string): GithubStatus | undefined {
    return this.statuses[serviceId];
  }

  /** Stato per chiave UI di un servizio (`svc:` + id). */
  forKey(key: string): GithubStatus | undefined {
    return key.startsWith(SERVICE_KEY_PREFIX)
      ? this.statuses[key.slice(SERVICE_KEY_PREFIX.length)]
      : undefined;
  }

  async init(): Promise<void> {
    if (typeof window !== 'undefined') {
      const sync = (): void => {
        this.active = windowActive();
      };
      window.addEventListener('focus', sync);
      window.addEventListener('blur', sync);
      document.addEventListener('visibilitychange', sync);
      this.#unlisten.push(() => {
        window.removeEventListener('focus', sync);
        window.removeEventListener('blur', sync);
        document.removeEventListener('visibilitychange', sync);
      });
    }
    if (!isTauri()) {
      this.#demo = true;
      this.auth = {
        authenticated: true,
        source: 'gh_cli',
        login: 'esempio',
        ghFound: true,
        keyringToken: false,
        error: null,
        rate: { limit: 5000, remaining: 4870, used: 130, resetAt: Date.now() + 1_800_000 },
        checkedAt: Date.now(),
      };
      return;
    }
    try {
      this.#unlisten.push(
        await events.githubStatusChanged.listen((event) => {
          const status = event.payload;
          this.statuses = { ...this.statuses, [status.serviceId]: status };
        }),
        await events.githubAuthChanged.listen((event) => {
          this.auth = event.payload;
          if (!event.payload.authenticated) this.statuses = {};
        }),
      );
    } catch {
      // Senza eventi resta la lettura iniziale.
    }
    const [statuses, auth] = await Promise.all([
      call(() => commands.githubStatuses()),
      call(() => commands.githubAuthStatus(false)),
    ]);
    if (statuses.ok) {
      this.statuses = Object.fromEntries(statuses.data.map((s) => [s.serviceId, s]));
    }
    if (auth.ok) this.auth = auth.data;
  }

  dispose(): void {
    this.#unlisten.forEach((off) => off());
    this.#unlisten = [];
    if (this.#timer) clearTimeout(this.#timer);
    this.#timer = null;
  }

  /** Comunica al core cosa osservare (solo se cambia, con un breve ritardo). */
  watch(tree: Tree, level: Level, selectedId: string | null): void {
    if (this.#demo) {
      if (Object.keys(this.statuses).length === 0) {
        this.statuses = Object.fromEntries(demoStatuses(tree).map((s) => [s.serviceId, s]));
      }
      return;
    }
    const set = watchSet(tree, level, selectedId);
    const key = watchKey(set, this.active);
    if (key === this.#watchKey) return;
    this.#watchKey = key;
    if (this.#timer) clearTimeout(this.#timer);
    const send = (): void => {
      this.#timer = null;
      void call(() => commands.githubWatch(set.visible, set.background, this.active));
    };
    // La finestra che diventa inattiva ferma subito il polling.
    if (!this.active) send();
    else this.#timer = setTimeout(send, WATCH_DEBOUNCE_MS);
  }

  /** Controllo immediato di un servizio (pulsante nell'inspector). */
  async refresh(serviceId: string): Promise<Outcome> {
    if (this.#demo) return this.#demoError();
    const r = await call(() => commands.githubRefresh(serviceId));
    return r.ok ? { ok: true, data: undefined } : r;
  }

  /** Rilegge l'autenticazione (gh auth token o keyring). */
  async recheck(): Promise<void> {
    if (this.#demo) return;
    this.checking = true;
    const r = await call(() => commands.githubAuthStatus(true));
    if (r.ok) this.auth = r.data;
    this.checking = false;
  }

  /** Salva (o con `null` rimuove) il token nel keyring di sistema. */
  async setToken(token: string | null): Promise<Outcome<GithubAuth>> {
    if (this.#demo) return this.#demoError();
    this.checking = true;
    const r = await call(() => commands.setGithubToken(token));
    if (r.ok) this.auth = r.data;
    this.checking = false;
    return r;
  }

  async openLink(url: string): Promise<Outcome> {
    if (this.#demo) return this.#demoError();
    const r = await call(() => commands.openGithubLink(url));
    return r.ok ? { ok: true, data: undefined } : r;
  }

  #demoError<T>(): Outcome<T> {
    return { ok: false, error: { code: 'DEMO_MODE', message: t('demo.unavailable') } };
  }
}

export const github = new GithubStore();
