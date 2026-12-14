/**
 * Internazionalizzazione minima (D5): l'italiano è la lingua di riferimento e definisce le
 * chiavi; l'inglese è predisposto e ricade sull'italiano per le chiavi mancanti.
 *
 * Interpolazione: `{nome}` nei messaggi. Plurali: chiavi `…_one` / `…_other` scelte con
 * `Intl.PluralRules` tramite `tn()`.
 */
import { en } from './en';
import { it, type MessageKey } from './it';
import { localeState, type Locale } from './state.svelte';

export type { MessageKey } from './it';
export type { Locale } from './state.svelte';

type Params = Record<string, string | number>;

const catalogs: Record<Locale, Partial<Record<MessageKey, string>>> = { it, en };
const plurals: Record<Locale, Intl.PluralRules> = {
  it: new Intl.PluralRules('it'),
  en: new Intl.PluralRules('en'),
};

/** Lingua corrente (reattiva: letta dentro un template o un `$derived` lo aggiorna). */
export function getLocale(): Locale {
  return localeState.current;
}

/** Cambia lingua: i testi a schermo si aggiornano subito. */
export function setLocale(next: Locale): void {
  if (localeState.current !== next) {
    localeState.current = next;
  }
  if (typeof document !== 'undefined') {
    document.documentElement.lang = next;
  }
}

/** Lingua da usare per la preferenza "sistema": italiano se il sistema lo è, sennò inglese. */
export function systemLocale(languages: readonly string[] = systemLanguages()): Locale {
  const first = languages[0]?.toLowerCase() ?? 'it';
  return first.startsWith('it') ? 'it' : 'en';
}

function systemLanguages(): readonly string[] {
  if (typeof navigator === 'undefined') {
    return [];
  }
  return navigator.languages?.length ? navigator.languages : [navigator.language];
}

function interpolate(message: string, params?: Params): string {
  if (!params) {
    return message;
  }
  return message.replace(/\{(\w+)\}/g, (match, name: string) =>
    name in params ? String(params[name]) : match,
  );
}

/** Messaggio tradotto, con eventuali parametri. */
export function t(key: MessageKey, params?: Params): string {
  const message = catalogs[localeState.current][key] ?? it[key];
  return interpolate(message, params);
}

/**
 * Messaggio al plurale: `base_one` / `base_other` in base a `count` (passato anche come
 * parametro `{count}`).
 */
export function tn(base: string, count: number, params?: Params): string {
  const form = plurals[localeState.current].select(count) === 'one' ? 'one' : 'other';
  const key = `${base}_${form}` as MessageKey;
  return t(key, { count, ...params });
}

/** Elenco leggibile ("a, b e c") nella lingua corrente. */
export function list(items: string[]): string {
  return new Intl.ListFormat(localeState.current, { style: 'long', type: 'conjunction' }).format(
    items,
  );
}
