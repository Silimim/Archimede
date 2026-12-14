<script lang="ts">
  /**
   * Log di un job in diretta (§6.5): storico e nuove righe arrivano a lotti (~50 ms) su un
   * `Channel` Tauri; la lista è virtualizzata (righe di altezza fissa, nel DOM solo quelle
   * visibili), così regge migliaia di righe al secondo senza scatti.
   */
  import { Channel, isTauri } from '@tauri-apps/api/core';
  import { commands, type LogBatch, type LogLine } from '../bindings';
  import Icon from '../glass/Icon.svelte';
  import { t } from '../i18n';
  import { LogBuffer, formatLogTime, visibleRange, type Job } from '../jobs';
  import { jobs } from '../stores/jobs.svelte';

  /** `compact`: senza filtro per step (pannello AI, job di un solo step). */
  let { job, compact = false }: { job: Job; compact?: boolean } = $props();

  const ROW = 18;
  const buffer = new LogBuffer();
  let counter = 0;
  let version = $state(0);
  let scrollTop = $state(0);
  let viewport = $state(0);
  let follow = $state(true);
  let query = $state('');
  let failed = $state<string | null>(null);
  let el: HTMLDivElement | undefined = $state();

  const jobId = $derived(job.id);

  // Una sottoscrizione per job: storico, poi diretta finché il pannello resta aperto.
  $effect(() => {
    const id = jobId;
    buffer.clear();
    version = ++counter;
    failed = null;
    follow = true;
    if (!isTauri()) return;
    let closed = false;
    let subscription: number | null = null;
    const channel = new Channel<LogBatch>();
    channel.onmessage = (batch) => {
      if (closed || batch.jobId !== id) return;
      if (buffer.push(batch.lines, batch.dropped) > 0 || batch.dropped > 0) {
        version = ++counter;
      }
    };
    void commands
      .subscribeJobLog(id, channel)
      .then((r) => {
        if (r.status !== 'ok') {
          failed = `${r.error.code}: ${r.error.message}`;
          return;
        }
        if (closed) {
          void commands.unsubscribeJobLog(r.data);
        } else {
          subscription = r.data;
        }
      })
      .catch((e: unknown) => (failed = String(e)));
    return () => {
      closed = true;
      if (subscription !== null) void commands.unsubscribeJobLog(subscription);
    };
  });

  const stepNames = $derived(
    new Map(job.steps.map((s) => [s.id, `${s.service.name} · ${s.label}`])),
  );

  const indices = $derived.by(() => {
    void version;
    const step = compact ? null : jobs.logStep;
    return step === null && query.trim() === '' ? null : buffer.filter(step, query);
  });
  const count = $derived.by(() => {
    void version;
    return indices?.length ?? buffer.length;
  });
  const range = $derived(visibleRange(scrollTop, viewport, ROW, count));
  const rows = $derived.by((): { key: string; line: LogLine }[] => {
    void version;
    const out: { key: string; line: LogLine }[] = [];
    for (let i = range.start; i < range.end; i++) {
      const line = indices ? buffer.at(indices[i] ?? -1) : buffer.at(i);
      if (line) out.push({ key: `${line.stepId}.${line.attempt}.${line.seq}`, line });
    }
    return out;
  });

  // In coda: si segue l'ultima riga finché l'utente non scorre verso l'alto.
  $effect(() => {
    void count;
    if (follow && el) {
      el.scrollTop = el.scrollHeight;
      scrollTop = el.scrollTop;
    }
  });

  function onscroll(): void {
    if (!el) return;
    scrollTop = el.scrollTop;
    follow = el.scrollTop + el.clientHeight >= el.scrollHeight - ROW * 2;
  }

  function toBottom(): void {
    follow = true;
    if (el) el.scrollTop = el.scrollHeight;
  }
</script>

<div class="viewer">
  <div class="tools">
    {#if !compact}
      <label class="sr-only" for="log-step">{t('log.step')}</label>
      <select id="log-step" bind:value={jobs.logStep}>
        <option value={null}>{t('log.allSteps')}</option>
        {#each job.steps as s (s.id)}<option value={s.id}>{stepNames.get(s.id)}</option>{/each}
      </select>
    {/if}
    <label class="search">
      <Icon name="search" size={14} />
      <span class="sr-only">{t('log.search')}</span>
      <input type="search" bind:value={query} placeholder={t('log.search')} />
    </label>
    <span class="meta" aria-live="off">
      {t('log.lines', { count: count.toLocaleString() })}
      {#if buffer.dropped > 0}· {t('log.dropped', { count: buffer.dropped })}{/if}
    </span>
    {#if !follow}
      <button type="button" class="link" onclick={toBottom}>
        <Icon name="chevronDown" size={14} />{t('log.follow')}
      </button>
    {/if}
    <button type="button" class="link" onclick={() => jobs.openFolder(job.id)}>
      <Icon name="folder" size={14} />{t('log.openFolder')}
    </button>
  </div>
  {#if failed}
    <p class="note" role="alert">{t('log.unavailable')} ({failed})</p>
  {:else if job.logsPurged}
    <p class="note">{t('log.purged')}</p>
  {:else if count === 0}
    <p class="note">{job.status === 'running' ? t('log.waiting') : t('log.empty')}</p>
  {/if}
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div
    class="lines"
    bind:this={el}
    bind:clientHeight={viewport}
    {onscroll}
    role="log"
    aria-label={t('log.label', { title: job.title })}
    tabindex="0"
  >
    <div class="spacer" style:height="{count * ROW}px">
      <div class="rows" style:transform="translateY({range.start * ROW}px)">
        {#each rows as { key, line } (key)}
          <div class="row {line.stream}">
            <span class="time">{formatLogTime(line.ts)}</span>
            <span class="step" title={stepNames.get(line.stepId)}>
              {job.steps.find((s) => s.id === line.stepId)?.service.name ??
                line.stepId}{line.attempt > 1 ? ` #${line.attempt}` : ''}
            </span>
            <span class="text">{line.text}</span>
          </div>
        {/each}
      </div>
    </div>
  </div>
</div>

<style>
  /* Colonna flessibile: la nota è facoltativa e la lista (contain: strict) prende il resto. */
  .viewer {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }

  .tools {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding: 6px var(--space-3);
    border-bottom: 1px solid var(--line);
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  select,
  input {
    height: 26px;
    padding: 0 8px;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    background: var(--field);
    color: var(--text);
    font-size: var(--text-sm);
  }

  select {
    max-width: 260px;
  }

  select option {
    background: var(--bg-elevated);
  }

  .search {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .search input {
    width: 160px;
  }

  .meta {
    margin-left: auto;
    font-variant-numeric: tabular-nums;
  }

  .link {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 6px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--text-muted);
    font-size: var(--text-sm);
    cursor: pointer;
  }

  .link:hover {
    background: var(--hover);
    color: var(--text);
  }

  .note {
    margin: 0;
    padding: 6px var(--space-3);
    font-size: var(--text-sm);
    color: var(--text-faint);
  }

  .lines {
    position: relative;
    flex: 1 1 0;
    min-height: 0;
    overflow: auto;
    font-family: var(--font-mono);
    font-size: 12px;
    contain: strict;
  }

  .spacer {
    position: relative;
  }

  .rows {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    will-change: transform;
  }

  .row {
    display: flex;
    gap: 10px;
    height: 18px;
    padding: 0 var(--space-3);
    line-height: 18px;
    white-space: pre;
  }

  .row:hover {
    background: var(--hover);
  }

  .time {
    flex: none;
    color: var(--text-faint);
    font-variant-numeric: tabular-nums;
  }

  .step {
    flex: none;
    width: 120px;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--text-faint);
  }

  .text {
    color: var(--text);
  }

  .err .text {
    color: color-mix(in oklch, var(--state-err) 70%, var(--text));
  }

  .sys .text {
    color: var(--text-muted);
    font-style: italic;
  }
</style>
