/**
 * Tooltip unico per tutta l'app: un'azione (`use:tooltip`) sugli elementi e un solo host
 * (`TooltipHost.svelte`). Compare al passaggio del mouse (con ritardo) e al focus da
 * tastiera, e collega il testo con `aria-describedby`.
 */
import type { Action } from 'svelte/action';

export const TOOLTIP_ID = 'archimede-tooltip';

class TooltipState {
  text = $state('');
  x = $state(0);
  y = $state(0);
  placement = $state<'top' | 'bottom'>('top');
  visible = $state(false);
  owner: HTMLElement | null = null;

  show(node: HTMLElement, text: string): void {
    const rect = node.getBoundingClientRect();
    this.owner = node;
    this.text = text;
    this.x = rect.left + rect.width / 2;
    this.placement = rect.top < 64 ? 'bottom' : 'top';
    this.y = this.placement === 'top' ? rect.top - 8 : rect.bottom + 8;
    this.visible = true;
    node.setAttribute('aria-describedby', TOOLTIP_ID);
  }

  hide(node?: HTMLElement): void {
    if (node && node !== this.owner) {
      return;
    }
    this.owner?.removeAttribute('aria-describedby');
    this.owner = null;
    this.visible = false;
  }
}

export const tooltipState = new TooltipState();

const DELAY_MS = 450;

export const tooltip: Action<HTMLElement, string | null | undefined> = (node, initial) => {
  let text = initial ?? '';
  let timer: ReturnType<typeof setTimeout> | null = null;

  const clear = (): void => {
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
  };
  const enter = (): void => {
    clear();
    if (text) {
      timer = setTimeout(() => tooltipState.show(node, text), DELAY_MS);
    }
  };
  const focus = (): void => {
    clear();
    if (text && node.matches(':focus-visible')) {
      tooltipState.show(node, text);
    }
  };
  const leave = (): void => {
    clear();
    tooltipState.hide(node);
  };
  const key = (e: KeyboardEvent): void => {
    if (e.key === 'Escape' && tooltipState.owner === node) {
      tooltipState.hide(node);
    }
  };

  node.addEventListener('pointerenter', enter);
  node.addEventListener('pointerleave', leave);
  node.addEventListener('focus', focus);
  node.addEventListener('blur', leave);
  node.addEventListener('pointerdown', leave);
  node.addEventListener('keydown', key);

  return {
    update(next) {
      text = next ?? '';
      if (tooltipState.owner === node) {
        if (text) {
          tooltipState.text = text;
        } else {
          tooltipState.hide(node);
        }
      }
    },
    destroy() {
      clear();
      tooltipState.hide(node);
      node.removeEventListener('pointerenter', enter);
      node.removeEventListener('pointerleave', leave);
      node.removeEventListener('focus', focus);
      node.removeEventListener('blur', leave);
      node.removeEventListener('pointerdown', leave);
      node.removeEventListener('keydown', key);
    },
  };
};
