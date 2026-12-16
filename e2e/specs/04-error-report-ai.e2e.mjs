// Errore reale (remote inesistente), report e analisi con l'agy finto.
import {
  $,
  button,
  dialog,
  expect,
  menuItem,
  openDock,
  openMenu,
  waitForJob,
  ready,
} from '../helpers.mjs';

describe('Report dell’errore e pannello AI', () => {
  before(ready);

  it('un fetch fallito produce un report con codice stabile', async () => {
    const m = await openMenu('blog');
    await menuItem(m, 'Fetch / Pull').click();
    const git = dialog('Fetch / Pull');
    await git.waitForDisplayed();
    await git.$('input[type="radio"][value="fetch"]').click();
    await (await button('Esegui su 1', git)).click();
    await git.waitForDisplayed({ reverse: true });

    await openDock();
    const job = await waitForJob('Fetch · blog', 'Fallito');
    await job.click();
    await (await button('Report', $('section.detail'))).click();
    const report = dialog('Report dell’errore');
    await report.waitForDisplayed();
    const markdown = report.$('pre.md');
    await expect(markdown).toHaveText(expect.stringMatching(/GIT_[A-Z_]+/));
    await expect(markdown).toHaveText(expect.stringContaining('blog'));
    await expect(await button('Copia Markdown', report)).toBeEnabled();
  });

  it('l’analisi con Antigravity mostra la diagnosi nel pannello AI', async () => {
    const report = dialog('Report dell’errore');
    await (await button('Analizza con Antigravity', report)).click();
    const panel = dialog('Analisi AI');
    await panel.waitForDisplayed();
    const diagnosis = panel.$('section[aria-label="Diagnosi"]');
    await diagnosis.waitForDisplayed({ timeout: 60000 });
    await expect(diagnosis).toHaveText(expect.stringContaining('Causa'));
    await expect(panel).toHaveText(expect.stringContaining('Completata'));
    // «Chiudi» c'è anche nell'intestazione del dialog: si usa quello del piè di pagina.
    await (await button('Chiudi', panel.$('footer'))).click();
  });
});
