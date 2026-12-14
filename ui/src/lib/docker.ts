/**
 * Docker nella UI (§7.3, §7.4): richieste di build/push, configurazione del progetto e
 * funzioni pure per i dialog (testate senza Tauri).
 */
import { isTauri } from '@tauri-apps/api/core';
import {
  commands,
  type CommandError,
  type DockerConfigView_Serialize,
  type DockerMode,
  type DockerSettings_Deserialize,
  type ExecutionPolicy,
  type SettingSource,
} from './bindings';
import type { ActionId } from './actions/catalog';
import { t, type MessageKey } from './i18n';
import type { JobPlan, JobRequest } from './jobs';
import { call } from './workspace';

export type DockerConfigView = DockerConfigView_Serialize;
export type DockerSettings = DockerSettings_Deserialize;

/** Modalità dell'azione del menu. */
export const MODE_OF: Readonly<Partial<Record<ActionId, DockerMode>>> = {
  dockerBuild: 'build',
  dockerPush: 'push',
  dockerBuildPush: 'build_push',
};

export const MODE_LABEL: Readonly<Record<DockerMode, MessageKey>> = {
  build: 'dockerDialog.modeBuild',
  push: 'dockerDialog.modePush',
  build_push: 'dockerDialog.modeBuildPush',
};

export const SOURCE_LABEL: Readonly<Record<SettingSource, MessageKey>> = {
  ui: 'dockerConfig.sourceUi',
  config: 'dockerConfig.sourceConfig',
  auto: 'dockerConfig.sourceAuto',
  default: 'dockerConfig.sourceDefault',
};

export function dockerRequest(
  nodeId: string,
  mode: DockerMode,
  policy: ExecutionPolicy,
): JobRequest {
  return { kind: 'docker', nodeId, mode, policy };
}

/** Elenco da un campo di testo: separato da virgole o spazi, senza vuoti né doppioni. */
export function parseList(text: string): string[] {
  const out: string[] = [];
  for (const item of text.split(/[\s,]+/)) {
    const v = item.trim();
    if (v !== '' && !out.includes(v)) out.push(v);
  }
  return out;
}

/** Campo di testo da un elenco opzionale (`null` = non impostato). */
export function formatList(list: readonly string[] | null | undefined): string {
  return list ? list.join(', ') : '';
}

/** Immagini e tag che il piano produrrà, per il riepilogo del dialog. */
export function planImages(plan: JobPlan): { images: number; references: number } {
  let images = 0;
  let references = 0;
  for (const s of plan.services) {
    if (s.outcome.kind !== 'run') continue;
    images += s.images.length;
    references += s.images.reduce((n, i) => n + i.references.length, 0);
  }
  return { images, references };
}

type Outcome<T> = { ok: true; data: T } | { ok: false; error: CommandError };

function demo<T>(): Outcome<T> {
  return { ok: false, error: { code: 'DEMO_MODE', message: t('demo.unavailable') } };
}

export async function getDockerConfig(projectId: string): Promise<Outcome<DockerConfigView>> {
  if (!isTauri()) return demo();
  return call(() => commands.getDockerConfig(projectId));
}

/**
 * Salva le impostazioni. `secretValues`: valori nuovi dei build arg segreti (vanno solo nel
 * keyring; stringa vuota = elimina il valore salvato).
 */
export async function setDockerConfig(
  projectId: string,
  settings: DockerSettings,
  secretValues: Record<string, string>,
): Promise<Outcome<DockerConfigView>> {
  if (!isTauri()) return demo();
  return call(() => commands.setDockerConfig(projectId, settings, secretValues));
}
