/**
 * Internazionalizzazione minima (D5): l'italiano è la lingua di riferimento e definisce le
 * chiavi; l'inglese è predisposto e ricade sull'italiano per le chiavi mancanti.
 *
 * Interpolazione: `{nome}` nei messaggi. Plurali: chiavi `…_one` / `…_other` scelte con
 * `Intl.PluralRules` tramite `tn()`.
 */
import { en } from './en';
import { it, type MessageKey } from './it';

export type { MessageKey } from './it';
export type Locale = 'it' | 'en';

type Params = Record<string, string | number>;

const catalogs: Record<Locale, Partial<Record<MessageKey, string>>> = { it, en };

let locale: Locale = 'it';
let plural = new Intl.PluralRules(locale);

/** Lingua corrente. */
export function getLocale(): Locale {
  return locale;
}

/** Cambia lingua (le stringhe già renderizzate si aggiornano al prossimo render). */
export function setLocale(next: Locale): void {
  locale = next;
  plural = new Intl.PluralRules(next);
  if (typeof document !== 'undefined') {
    document.documentElement.lang = next;
  }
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
  const message = catalogs[locale][key] ?? it[key];
  return interpolate(message, params);
}

/**
 * Messaggio al plurale: `base_one` / `base_other` in base a `count` (passato anche come
 * parametro `{count}`).
 */
export function tn(base: string, count: number, params?: Params): string {
  const form = plural.select(count) === 'one' ? 'one' : 'other';
  const key = `${base}_${form}` as MessageKey;
  return t(key, { count, ...params });
}

/** Elenco leggibile ("a, b e c") nella lingua corrente. */
export function list(items: string[]): string {
  return new Intl.ListFormat(locale, { style: 'long', type: 'conjunction' }).format(items);
}
