// Introduzione al primo avvio: cartella radice, progetti rilevati, strumenti.
import { $, browser, bubble, button, dialog, expect } from '../helpers.mjs';

describe('Introduzione', () => {
  it('al primo avvio guida da cartella radice a costellazione', async () => {
    const intro = dialog('Benvenuto in Archimede');
    await intro.waitForDisplayed({ timeout: 30000 });
    await expect(intro.$('ol')).toHaveText(expect.stringContaining('Cartelle radice'));

    // Avanti è disabilitato finché non c'è una cartella.
    await expect(await button('Avanti', intro)).toBeDisabled();
    await (await button('Aggiungi cartella…', intro)).click();
    // Il percorso è troncato con ellissi: si controlla il testo del DOM, non quello visibile.
    const roots = intro.$('ul.roots');
    await browser.waitUntil(async () => /ws/.test(await roots.getProperty('textContent')), {
      timeoutMsg: 'la cartella radice non compare nell’elenco',
    });

    await (await button('Avanti', intro)).click();
    await expect(intro).toHaveText(expect.stringContaining('Trovati 2 progetti con 3 servizi'));
    await expect(intro.$('ul.preview')).toHaveText(expect.stringContaining('negozio'));

    await (await button('Avanti', intro)).click();
    // Strumenti: git c'è sempre, agy è quello finto messo nel PATH.
    await expect(intro).toHaveText(expect.stringContaining('git'));

    await (await button('Inizia', intro)).click();
    await intro.waitForDisplayed({ reverse: true });
    await expect(bubble('negozio')).toBeDisplayed();
    await expect(bubble('blog')).toBeDisplayed();
  });

  it('il workspace sopravvive al riavvio e la pagina ha un titolo accessibile', async () => {
    await browser.refresh();
    await expect(bubble('negozio')).toBeDisplayed({ wait: 30000 });
    await expect(dialog('Benvenuto in Archimede')).not.toBeDisplayed();
    await expect($('html')).toHaveAttribute('lang', 'it');
    await expect($('[aria-roledescription="costellazione"]')).toExist();
  });
});
