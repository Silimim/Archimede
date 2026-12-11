<script lang="ts">
  import type { HealthCounts } from '../bindings';
  import { HEALTH_META, ringSegments } from './health';

  let {
    counts,
    size,
    stroke = 3,
    running = false,
  }: {
    counts: HealthCounts;
    /** Diametro in px. */
    size: number;
    stroke?: number;
    /** Shimmer che scorre sul bordo (solo `transform`/`opacity`). */
    running?: boolean;
  } = $props();

  const r = $derived(size / 2 - stroke / 2 - 0.5);
  const circumference = $derived(2 * Math.PI * r);
  const segments = $derived(ringSegments(counts, circumference, size > 90 ? 4 : 3));
</script>

<svg class="ring" width={size} height={size} viewBox="0 0 {size} {size}" aria-hidden="true">
  <g transform="rotate(-90 {size / 2} {size / 2})">
    {#if segments.length === 0}
      <circle
        cx={size / 2}
        cy={size / 2}
        {r}
        fill="none"
        stroke="var(--state-unknown)"
        stroke-width={stroke}
        stroke-dasharray="2 5"
        opacity="0.6"
      />
    {/if}
    {#each segments as seg (seg.state)}
      <circle
        class="seg {seg.state}"
        cx={size / 2}
        cy={size / 2}
        {r}
        fill="none"
        stroke={HEALTH_META[seg.state].color}
        stroke-width={stroke}
        stroke-linecap={segments.length > 1 ? 'round' : 'butt'}
        stroke-dasharray="{seg.length} {circumference}"
        stroke-dashoffset={-seg.offset}
      />
    {/each}
  </g>
</svg>
{#if running}
  <svg class="shimmer" width={size} height={size} viewBox="0 0 {size} {size}" aria-hidden="true">
    <circle
      cx={size / 2}
      cy={size / 2}
      {r}
      fill="none"
      stroke="var(--state-run)"
      stroke-width={stroke + 1}
      stroke-linecap="round"
      stroke-dasharray="{circumference * 0.16} {circumference}"
    />
  </svg>
{/if}

<style>
  .ring,
  .shimmer {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }

  .shimmer {
    animation: orbit 1.6s linear infinite;
    filter: drop-shadow(0 0 4px var(--state-run));
  }

  @keyframes orbit {
    to {
      transform: rotate(360deg);
    }
  }

  :global(:root[data-tier='prestazioni']) .shimmer {
    filter: none;
  }
</style>
