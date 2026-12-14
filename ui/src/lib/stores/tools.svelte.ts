/**
 * Strumenti esterni (git, docker, agy, gh) e loro stato per indicatori, onboarding e
 * motivi delle azioni disabilitate (§6.4).
 */
import { isTauri } from '@tauri-apps/api/core';
import { commands, type DockerStatus_Serialize, type ToolId, type ToolStatus } from '../bindings';
import { call } from '../workspace';

export type ToolHealth = 'ok' | 'missing' | 'stopped' | 'unknown';

export const TOOL_IDS: readonly ToolId[] = ['git', 'docker', 'agy', 'gh'];

export type DockerStatus = DockerStatus_Serialize;

/**
 * Stato sintetico di uno strumento (Docker installato ma non avviato → `stopped`). Per
 * Docker, se c'è, vale lo stato letto dal daemon (`docker`), più preciso del rilevamento
 * nel `PATH`.
 */
export function toolHealth(
  status: ToolStatus | undefined,
  docker?: DockerStatus | null,
): ToolHealth {
  if (docker && status?.id === 'docker') {
    if (docker.cli === null) return 'missing';
    return docker.daemon.reachable ? 'ok' : 'stopped';
  }
  if (!status) {
    return 'unknown';
  }
  if (!status.found) {
    return 'missing';
  }
  if (status.id === 'docker' && status.daemon === 'stopped') {
    return 'stopped';
  }
  return 'ok';
}

const DEMO_TOOLS: ToolStatus[] = [
  { id: 'git', found: true, path: 'C:\\Program Files\\Git\\cmd\\git.exe', daemon: null },
  { id: 'docker', found: true, path: 'C:\\Program Files\\Docker\\docker.exe', daemon: 'stopped' },
  { id: 'agy', found: false, path: null, daemon: null },
  { id: 'gh', found: true, path: 'C:\\Program Files\\GitHub CLI\\gh.exe', daemon: null },
];

const DEMO_DOCKER: DockerStatus = {
  cli: 'C:\\Program Files\\Docker\\docker.exe',
  daemon: {
    reachable: false,
    version: null,
    apiVersion: null,
    platform: null,
    rootDir: null,
    error: 'demo: daemon non avviato',
  },
  buildx: null,
  buildxError: 'demo',
};

/** Il ritorno del focus rilegge lo stato di Docker al massimo ogni 20 s. */
const FOCUS_REFRESH_MS = 20_000;

export class ToolsStore {
  list = $state<ToolStatus[] | null>(null);
  /** Stato di Docker letto dal daemon (CLI, daemon, buildx). */
  docker = $state<DockerStatus | null>(null);
  checking = $state(false);
  #dockerAt = 0;
  #dockerPending: Promise<void> | null = null;

  get(id: ToolId): ToolStatus | undefined {
    return this.list?.find((t) => t.id === id);
  }

  health(id: ToolId): ToolHealth {
    return toolHealth(this.get(id), id === 'docker' ? this.docker : null);
  }

  /** buildx manca (noto solo con Docker raggiungibile). */
  get buildxMissing(): boolean {
    return this.docker !== null && this.docker.daemon.reachable && this.docker.buildx === null;
  }

  async refresh(): Promise<void> {
    this.checking = true;
    if (!isTauri()) {
      this.list = DEMO_TOOLS;
      this.docker = DEMO_DOCKER;
      this.checking = false;
      return;
    }
    const [result] = await Promise.all([call(() => commands.detectTools()), this.refreshDocker()]);
    this.list = result.ok ? result.data : [];
    this.checking = false;
  }

  /**
   * Rilegge lo stato di Docker (nessun polling: all'avvio, al ritorno del focus, a fine
   * job Docker e su richiesta). `minAge` evita letture ravvicinate.
   */
  async refreshDocker(minAge = 0): Promise<void> {
    if (!isTauri()) return;
    if (this.#dockerPending) return this.#dockerPending;
    if (minAge > 0 && Date.now() - this.#dockerAt < minAge) return;
    this.#dockerPending = (async () => {
      const result = await call(() => commands.dockerStatus());
      if (result.ok) this.docker = result.data;
      this.#dockerAt = Date.now();
      this.#dockerPending = null;
    })();
    return this.#dockerPending;
  }

  /** Al ritorno del focus della finestra. */
  onFocus(): void {
    void this.refreshDocker(FOCUS_REFRESH_MS);
  }
}

export const tools = new ToolsStore();
