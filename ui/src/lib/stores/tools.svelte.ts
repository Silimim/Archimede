/**
 * Strumenti esterni (git, docker, agy, gh) e loro stato per indicatori, onboarding e
 * motivi delle azioni disabilitate (§6.4).
 */
import { isTauri } from '@tauri-apps/api/core';
import { commands, type ToolId, type ToolStatus } from '../bindings';
import { call } from '../workspace';

export type ToolHealth = 'ok' | 'missing' | 'stopped' | 'unknown';

export const TOOL_IDS: readonly ToolId[] = ['git', 'docker', 'agy', 'gh'];

/** Stato sintetico di uno strumento (Docker installato ma non avviato → `stopped`). */
export function toolHealth(status: ToolStatus | undefined): ToolHealth {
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

export class ToolsStore {
  list = $state<ToolStatus[] | null>(null);
  checking = $state(false);

  get(id: ToolId): ToolStatus | undefined {
    return this.list?.find((t) => t.id === id);
  }

  health(id: ToolId): ToolHealth {
    return toolHealth(this.get(id));
  }

  async refresh(): Promise<void> {
    this.checking = true;
    if (!isTauri()) {
      this.list = DEMO_TOOLS;
      this.checking = false;
      return;
    }
    const result = await call(() => commands.detectTools());
    this.list = result.ok ? result.data : [];
    this.checking = false;
  }
}

export const tools = new ToolsStore();
