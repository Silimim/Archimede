// Un job git reale (fetch da remote locali) dal menu contestuale fino al dock.
import {
  $,
  browser,
  button,
  dialog,
  menuItem,
  openDock,
  openMenu,
  waitForJob,
  ready,
} from '../helpers.mjs';

describe('Job git', () => {
  before(ready);

  it('Fetch su un progetto: anteprima, esecuzione e riepilogo nel dock', async () => {
    const m = await openMenu('negozio');
    await menuItem(m, 'Fetch / Pull').click();
    const git = dialog('Fetch / Pull');
    await git.waitForDisplayed();
    await git.$('input[type="radio"][value="fetch"]').click();
    // L'anteprima conta i servizi da eseguire.
    const run = await button('Esegui su 2', git);
    await run.click();
    await git.waitForDisplayed({ reverse: true });

    await openDock();
    const job = await waitForJob('Fetch · negozio', 'Completato');
    await job.click();
    // Lo stato dei passi è troncato con ellissi: WebKitWebDriver non lo conta come testo
    // visibile, quindi si legge il DOM.
    const detail = $('section.detail');
    await browser.waitUntil(async () => /Riuscito/.test(await detail.getProperty('textContent')), {
      timeoutMsg: 'il riepilogo del job non mostra i passi riusciti',
    });
  });
});
