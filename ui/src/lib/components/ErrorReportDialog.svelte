<script lang="ts">
  /** Report Markdown di uno step fallito (§8.6), salvato accanto al log del job. */
  import Button from '../glass/Button.svelte';
  import Dialog from '../glass/Dialog.svelte';
  import { t } from '../i18n';
  import { isAiJob } from '../ai';
  import { ai } from '../stores/ai.svelte';
  import { jobs } from '../stores/jobs.svelte';
  import { ui } from '../stores/ui.svelte';

  let open = $state(false);
  let markdown = $state('');
  let path = $state('');
  let error = $state<string | null>(null);

  $effect(() => {
    const req = jobs.report;
    if (!req) {
      open = false;
      return;
    }
    open = true;
    markdown = '';
    path = '';
    error = null;
    void jobs.errorReport(req.jobId, req.stepId).then((r) => {
      if (jobs.report !== req) return;
      if (r.ok) {
        markdown = r.data.markdown;
        path = r.data.path;
      } else {
        error = `${r.error.code}: ${r.error.message}`;
      }
    });
  });

  function close(): void {
    open = false;
    jobs.report = null;
  }

  const canAnalyze = $derived.by(() => {
    const req = jobs.report;
    const job = req ? jobs.job(req.jobId) : undefined;
    return ai.ready && job !== undefined && !isAiJob(job.kind);
  });

  function analyze(): void {
    const req = jobs.report;
    if (!req) return;
    close();
    void ai.analyzeStep(req.jobId, req.stepId);
  }

  async function copy(): Promise<void> {
    try {
      await navigator.clipboard.writeText(markdown);
      ui.notify(t('report.copied'), 'success');
    } catch {
      ui.notify(t('report.copyFailed'), 'error');
    }
  }
</script>

{#if jobs.report}
  <Dialog bind:open title={t('report.title')} description={path} size="lg" onclose={close}>
    {#if error}
      <p class="error" role="alert">{error}</p>
    {:else}
      <pre class="md">{markdown || t('report.loading')}</pre>
    {/if}
    {#snippet footer()}
      <Button onclick={() => jobs.report && jobs.openFolder(jobs.report.jobId)} icon="folder">
        {t('log.openFolder')}
      </Button>
      <Button onclick={copy} disabled={!markdown} icon="check">{t('report.copy')}</Button>
      {#if canAnalyze}
        <Button onclick={analyze} icon="sparkle">{t('report.analyze')}</Button>
      {/if}
      <Button variant="primary" onclick={close}>{t('common.close')}</Button>
    {/snippet}
  </Dialog>
{/if}

<style>
  .md {
    max-height: 60vh;
    margin: 0;
    padding: var(--space-3);
    overflow: auto;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--field);
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .error {
    color: var(--state-err);
  }
</style>
