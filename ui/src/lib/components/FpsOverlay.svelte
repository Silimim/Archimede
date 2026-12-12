<script lang="ts">
  /**
   * Overlay di debug delle prestazioni (`Ctrl+Shift+P`, §12.4 regola 8): FPS, tempi di
   * frame, stato del loop unico, bolle, superfici con blur live, memoria JS. Mentre è
   * aperto tiene acceso il loop (misura), quindi va chiuso per verificare la CPU a riposo.
   */
  import { onMount } from 'svelte';
  import { frameLoop } from '../canvas/frame-loop';
  import { glass } from '../glass/runtime.svelte';
  import { LIVE_GLASS_MAX, analyzeFrames, type FrameStats } from '../glass/tier';
  import { t, type MessageKey } from '../i18n';

  let { bubbles = 0, simulating = false }: { bubbles?: number; simulating?: boolean } = $props();

  let fps = $state(0);
  let stats = $state<FrameStats | null>(null);
  let heap = $state<number | null>(null);
  let loopFrames = $state(0);

  onMount(() => {
    const window: number[] = [];
    let last = 0;
    let since = 0;
    const remove = frameLoop.add((now) => {
      if (last > 0) {
        window.push(now - last);
        if (window.length > 240) window.shift();
      }
      last = now;
      if (now - since > 500) {
        since = now;
        const recent = window.slice(-120);
        const total = recent.reduce((a, b) => a + b, 0);
        fps = total > 0 ? Math.round((recent.length * 1000) / total) : 0;
        stats = analyzeFrames(window);
        loopFrames = frameLoop.frames;
        const mem = (performance as Performance & { memory?: { usedJSHeapSize: number } }).memory;
        heap = mem ? Math.round(mem.usedJSHeapSize / 1048576) : null;
      }
      return true;
    });
    return remove;
  });
</script>

<div class="fps" role="status" aria-label={t('fps.label')}>
  <div class="big" class:bad={fps > 0 && fps < 50}>{fps} <small>fps</small></div>
  {#if stats}
    <dl>
      <dt>p50 / p95</dt>
      <dd>{stats.p50.toFixed(1)} / {stats.p95.toFixed(1)} ms</dd>
      <dt>max</dt>
      <dd>{stats.max.toFixed(1)} ms</dd>
      <dt>&gt;33 ms</dt>
      <dd>{stats.longFrames}</dd>
      <dt>{t('fps.tier')}</dt>
      <dd>
        {t(`tier.${glass.decision.tier}` as MessageKey)}{glass.decision.auto ? ' (auto)' : ''}
      </dd>
      <dt>{t('fps.live')}</dt>
      <!-- Gli slot sono assegnati sempre; il blur si applica solo in Alto senza Mica. -->
      <dd>{glass.liveBlur ? glass.liveSurfaces : 0}/{LIVE_GLASS_MAX}</dd>
      <dt>{t('fps.window')}</dt>
      <dd>{glass.windowEffect}</dd>
      <dt>{t('fps.bubbles')}</dt>
      <dd>{bubbles}</dd>
      <dt>{t('fps.sim')}</dt>
      <dd>{simulating ? t('fps.running') : t('fps.stable')}</dd>
      <dt>{t('fps.frames')}</dt>
      <dd>{loopFrames}</dd>
      {#if heap !== null}
        <dt>JS heap</dt>
        <dd>{heap} MB</dd>
      {/if}
    </dl>
  {/if}
  <p>{t('fps.hint')}</p>
</div>

<style>
  .fps {
    position: absolute;
    top: 74px;
    left: 18px;
    z-index: var(--z-debug);
    width: 210px;
    padding: 10px 12px;
    border: 1px solid var(--line-strong);
    border-radius: 12px;
    background: rgb(8 8 16 / 0.86);
    color: #e8e8f0;
    font-family: var(--font-mono);
    font-size: 11px;
    pointer-events: none;
  }

  .big {
    font-size: 26px;
    font-weight: 700;
    color: oklch(0.82 0.14 155);
  }

  .big.bad {
    color: oklch(0.72 0.18 30);
  }

  small {
    font-size: 12px;
    opacity: 0.7;
  }

  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 2px 10px;
    margin: 6px 0;
  }

  dt {
    opacity: 0.6;
  }

  dd {
    margin: 0;
    text-align: right;
  }

  p {
    margin: 0;
    opacity: 0.55;
  }
</style>
