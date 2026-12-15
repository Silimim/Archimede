// Utilità condivise dalle specifiche E2E. I selettori usano ruoli ARIA, etichette e testi
// dell'interfaccia in italiano (lingua predefinita), non classi di stile.

import { $, $$, browser, expect } from '@wdio/globals';

/** Ambiente preparato da wdio.conf.mjs (percorsi del fixture). */
export function fixture() {
  return JSON.parse(process.env.E2E_FIXTURE);
}

const quote = (text) => (text.includes('"') ? `'${text}'` : `"${text}"`);

/** Elemento `tag` che contiene il testo indicato (spazi normalizzati). */
export function byText(tag, text) {
  return $(`//${tag}[contains(normalize-space(.), ${quote(text)})]`);
}

/** Pulsante visibile con il testo indicato, dentro `scope` (un elemento) se dato. */
export async function button(text, scope) {
  const xpath = `.//button[contains(normalize-space(.), ${quote(text)})]`;
  const el = scope ? scope.$(xpath) : $(`/${xpath.slice(1)}`);
  await el.waitForDisplayed();
  return el;
}

/**
 * Attende l'app pronta. Ogni specifica è una nuova sessione WebDriver con dati della webview
 * nuovi: l'introduzione può ricomparire anche se le cartelle radice sono già nel database
 * della home, e in quel caso si salta.
 */
export async function ready() {
  const intro = dialog('Benvenuto in Archimede');
  // Le bolle sono più d'una: senza `strict: false` WebdriverIO rifiuta il selettore.
  const anyBubble = $('button.bubble', { strict: false });
  await browser.waitUntil(
    async () => (await intro.isDisplayed()) || (await anyBubble.isDisplayed()),
    {
      timeout: 30000,
      timeoutMsg: 'l’app non mostra né l’introduzione né la costellazione',
    },
  );
  if (await intro.isDisplayed()) {
    await (await button('Salta', intro)).click();
    await intro.waitForDisplayed({ reverse: true });
  }
  await anyBubble.waitForDisplayed();
}

/** Bolla della costellazione il cui nome è `name`. */
export function bubble(name) {
  return $(`button.bubble[aria-label^=${quote(`${name}.`)}]`);
}

/** Dialog aperto con il titolo indicato. */
export function dialog(title) {
  return $(`//dialog[@open][.//*[contains(normalize-space(.), ${quote(title)})]]`);
}

/** Menu contestuale aperto per `name`. */
export function menu(name) {
  return $(`[role="menu"][aria-label="Azioni per ${name}"]`);
}

/** Voce di un menu aperto. */
export function menuItem(menuEl, label) {
  return menuEl.$(`.//*[@role="menuitem"][contains(normalize-space(.), ${quote(label)})]`);
}

/** Apre il menu contestuale di una bolla con il tasto destro. */
export async function openMenu(name) {
  const el = bubble(name);
  await el.waitForDisplayed();
  const m = menu(name);
  // Con msedgedriver il primo clic destro dopo un menu aperto da tastiera arriva alla pagina
  // ma il menu non compare (a mano, nello stesso Chromium, sì): si riprova una volta.
  for (let attempt = 0; attempt < 2; attempt++) {
    await el.click({ button: 'right' });
    if (await m.waitForDisplayed({ timeout: 3000 }).catch(() => false)) break;
  }
  await m.waitForDisplayed();
  return m;
}

/** Espande il pannello operazioni se è chiuso. */
export async function openDock() {
  const toggle = $('button[aria-controls="dock-panel"]');
  await toggle.waitForDisplayed();
  if ((await toggle.getAttribute('aria-expanded')) !== 'true') {
    await toggle.click();
  }
  await expect($('#dock-panel')).toBeDisplayed();
}

/** Attende che il job con il titolo indicato abbia lo stato atteso nel dock. */
export async function waitForJob(title, status, timeout = 60000) {
  const job = $(
    `//ul[@aria-label="Job recenti"]//button[contains(normalize-space(.), ${quote(title)})]`,
  );
  await job.waitForDisplayed({ timeout });
  await browser.waitUntil(async () => (await job.getText()).includes(status), {
    timeout,
    timeoutMsg: `il job «${title}» non è arrivato a «${status}»`,
  });
  return job;
}

export { $, $$, browser, expect };
