<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLAttributes } from 'svelte/elements';
  import { surface } from './surface';

  let {
    live = false,
    tag = 'div',
    class: className = '',
    children,
    ...rest
  }: {
    /** Chiede uno slot di blur live (solo pannelli grandi). */
    live?: boolean;
    tag?: 'div' | 'section' | 'aside' | 'header' | 'footer' | 'nav';
    class?: string;
    children?: Snippet;
  } & HTMLAttributes<HTMLElement> = $props();
</script>

<svelte:element this={tag} class="glass {className}" use:surface={{ live }} {...rest}>
  {@render children?.()}
</svelte:element>
