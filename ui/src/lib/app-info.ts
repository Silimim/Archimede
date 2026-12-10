import { commands, type AppInfo, type CommandError } from './bindings';

/** Stato del caricamento delle informazioni sull'app, per la UI. */
export type AppInfoState =
  | { status: 'loading' }
  | { status: 'ready'; info: AppInfo }
  | { status: 'error'; error: CommandError };

/**
 * Chiama il comando `app_info` e ne traduce l'esito in uno stato per la UI.
 * Non rilancia mai: anche un guasto dell'IPC diventa uno stato `error` visibile.
 */
export async function loadAppInfo(): Promise<AppInfoState> {
  try {
    const result = await commands.appInfo();
    return result.status === 'ok'
      ? { status: 'ready', info: result.data }
      : { status: 'error', error: result.error };
  } catch (cause) {
    return {
      status: 'error',
      error: {
        code: 'INTERNAL_IPC',
        message: cause instanceof Error ? cause.message : String(cause),
      },
    };
  }
}

const OS_LABELS: Readonly<Record<string, string>> = {
  windows: 'Windows',
  linux: 'Linux',
  macos: 'macOS',
};

/** Nome leggibile del sistema operativo restituito da Rust (`std::env::consts::OS`). */
export function osLabel(os: string): string {
  return OS_LABELS[os] ?? os;
}
