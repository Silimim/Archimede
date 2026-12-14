/**
 * Lingua corrente come stato reattivo: `t()` la legge, quindi i template che mostrano
 * testi tradotti si aggiornano da soli quando cambia (senza ricaricare la pagina).
 */
export type Locale = 'it' | 'en';

export const localeState = $state<{ current: Locale }>({ current: 'it' });
