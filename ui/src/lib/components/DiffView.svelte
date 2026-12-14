<script lang="ts">
  /**
   * Diff unificato del fix proposto dall'AI, per file (aggiunte e rimozioni evidenziate
   * anche con il segno, non solo con il colore). Le righe oltre il limite per file restano
   * fuori dal DOM: il diff completo è nel file `fix.diff` della cartella del job.
   */
  import type { DiffFile } from '../ai';
  import { t } from '../i18n';

  let { files }: { files: DiffFile[] } = $props();

  const MAX_LINES = 1500;
</script>

{#if files.length === 0}
  <p class="muted">{t('ai.diffEmpty')}</p>
{:else}
  <div class="files">
    {#each files as file (file.path)}
      <details open={files.length <= 6}>
        <summary>
          <span class="path mono">{file.path}</span>
          <span class="stat mono">
            <span class="add">+{file.additions}</span>
            <span class="del">−{file.deletions}</span>
          </span>
        </summary>
        {#if file.binary}
          <p class="muted small">{t('ai.diffBinary')}</p>
        {:else}
          <div class="diff mono">
            {#each file.lines.slice(0, MAX_LINES) as line, i (i)}
              <div class="line {line.kind}">{line.text === '' ? ' ' : line.text}</div>
            {/each}
          </div>
          {#if file.lines.length > MAX_LINES}
            <p class="muted small">
              {t('ai.diffTruncated', { count: file.lines.length - MAX_LINES })}
            </p>
          {/if}
        {/if}
      </details>
    {/each}
  </div>
{/if}

<style>
  .files {
    display: grid;
    gap: var(--space-2);
  }

  details {
    border: 1px solid var(--line);
    border-radius: var(--radius-card);
    background: var(--hover);
    overflow: hidden;
  }

  summary {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding: 6px 10px;
    cursor: pointer;
    font-size: var(--text-sm);
  }

  .path {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .stat {
    display: inline-flex;
    gap: 6px;
  }

  .add {
    color: var(--state-ok);
  }

  .del {
    color: var(--state-err);
  }

  .diff {
    margin: 0;
    max-height: 340px;
    overflow: auto;
    padding: 6px 0;
    border-top: 1px solid var(--line);
    font-size: 12px;
    line-height: 18px;
    background: var(--bg-elevated);
  }

  .line {
    display: block;
    padding: 0 10px;
    white-space: pre;
  }

  .line.add {
    background: color-mix(in oklch, var(--state-ok) 14%, transparent);
    color: var(--text);
  }

  .line.del {
    background: color-mix(in oklch, var(--state-err) 14%, transparent);
    color: var(--text);
  }

  .line.hunk {
    color: var(--text-muted);
    background: color-mix(in oklch, var(--accent) 10%, transparent);
  }

  .line.meta {
    color: var(--text-muted);
  }

  .muted {
    color: var(--text-muted);
  }

  .small {
    margin: 6px 10px;
    font-size: var(--text-sm);
  }
</style>
