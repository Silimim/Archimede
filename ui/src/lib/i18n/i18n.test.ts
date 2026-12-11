import { afterEach, describe, expect, it } from 'vitest';
import { en } from './en';
import { getLocale, list, setLocale, t, tn } from './index';
import { it as itCatalog } from './it';

afterEach(() => setLocale('it'));

describe('i18n', () => {
  it('interpola i parametri e lascia intatti quelli mancanti', () => {
    expect(t('count.errors_other', { count: 3 })).toBe('3 errori');
    expect(t('count.errors_other')).toBe('{count} errori');
  });

  it('sceglie singolare e plurale', () => {
    expect(tn('count.errors', 1)).toBe('1 errore');
    expect(tn('count.errors', 0)).toBe('0 errori');
    expect(tn('count.errors', 2)).toBe('2 errori');
  });

  it('in inglese ricade sull’italiano per le chiavi mancanti', () => {
    setLocale('en');
    expect(getLocale()).toBe('en');
    const missing = (Object.keys(itCatalog) as (keyof typeof itCatalog)[]).find((k) => !(k in en));
    if (missing) {
      expect(t(missing)).toBe(itCatalog[missing]);
    }
    const translated = (Object.keys(en) as (keyof typeof en)[])[0];
    if (translated) {
      expect(t(translated)).toBe(en[translated]);
    }
  });

  it('le chiavi inglesi esistono tutte in italiano', () => {
    for (const key of Object.keys(en)) {
      expect(itCatalog).toHaveProperty(key);
    }
  });

  it('formatta gli elenchi nella lingua corrente', () => {
    expect(list(['git', 'docker', 'gh'])).toBe('git, docker e gh');
  });
});
