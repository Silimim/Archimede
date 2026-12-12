<script lang="ts">
  import Button from '../glass/Button.svelte';
  import Dialog from '../glass/Dialog.svelte';
  import Icon from '../glass/Icon.svelte';
  import StateBadge from '../glass/StateBadge.svelte';
  import { t, tn } from '../i18n';
  import { settings } from '../stores/settings.svelte';
  import { tools } from '../stores/tools.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { originLabel } from '../workspace';
  import ToolsPanel from './ToolsPanel.svelte';

  let step = $state(0);
  let open = $state(false);

  $effect(() => {
    if (ui.onboardingOpen && !open) {
      step = workspace.hasRoots ? 1 : 0;
      open = true;
      void tools.refresh();
    } else if (!ui.onboardingOpen && open) {
      open = false;
    }
  });

  const STEPS = ['onboarding.step1', 'onboarding.step2', 'onboarding.step3'] as const;
  const roots = $derived(workspace.tree?.roots ?? []);
  const projects = $derived(workspace.tree?.projects ?? []);

  async function addRoot(): Promise<void> {
    const r = await workspace.addRoot();
    if (!r.ok) {
      ui.notify(t('workspace.addFailed'), 'error', r.error.message);
    }
  }

  function finish(): void {
    settings.update({ onboardingDone: true });
    ui.onboardingOpen = false;
  }
</script>

<Dialog
  bind:open
  title={t('onboarding.title')}
  description={t('onboarding.subtitle')}
  size="lg"
  onclose={finish}
>
  <ol class="steps" aria-label={t('onboarding.progress')}>
    {#each STEPS as key, i (key)}
      <li
        class:done={i < step}
        class:current={i === step}
        aria-current={i === step ? 'step' : undefined}
      >
        <span class="num">
          {#if i < step}<Icon name="check" size={13} />{:else}{i + 1}{/if}
        </span>
        {t(key)}
      </li>
    {/each}
  </ol>

  {#if step === 0}
    <section>
      <p>{t('onboarding.rootsBody')}</p>
      {#if roots.length > 0}
        <ul class="roots">
          {#each roots as r (r.root.id)}
            <li>
              <Icon name="folder" size={16} />
              <span class="mono grow">{r.root.path}</span>
              <span class="muted">{tn('count.repos', r.repoCount)}</span>
              <Button
                size="sm"
                variant="ghost"
                icon="trash"
                iconOnly
                onclick={() => workspace.removeRoot(r.root.id)}
              >
                {t('settings.removeRoot')}
              </Button>
            </li>
          {/each}
        </ul>
      {/if}
      <Button
        icon="plus"
        variant={roots.length === 0 ? 'primary' : 'secondary'}
        onclick={addRoot}
        loading={workspace.busy === 'roots'}
      >
        {t('workspace.add')}
      </Button>
      <p class="hint">{t('onboarding.rootsHint')}</p>
    </section>
  {:else if step === 1}
    <section>
      <p>
        {t('onboarding.previewBody', {
          projects: tn('count.projects', projects.length),
          services: tn('count.services', workspace.serviceCount),
        })}
      </p>
      {#if projects.length === 0}
        <p class="hint">{t('empty.noProjectsBody')}</p>
      {:else}
        <ul class="preview">
          {#each projects.slice(0, 14) as p (p.id)}
            <li>
              <StateBadge state={p.health.state} compact />
              <span class="grow">{p.name}</span>
              <span class="muted">
                {tn('count.services', p.services.length)} · {originLabel(p.origin)}
              </span>
            </li>
          {/each}
        </ul>
        {#if projects.length > 14}<p class="hint">
            {t('onboarding.more', { count: projects.length - 14 })}
          </p>{/if}
      {/if}
      <p class="hint">{t('onboarding.previewHint')}</p>
    </section>
  {:else}
    <section>
      <p>{t('onboarding.toolsBody')}</p>
      <ToolsPanel />
    </section>
  {/if}

  {#snippet footer()}
    {#if step > 0}<Button onclick={() => step--}>{t('common.back')}</Button>{/if}
    <div class="spacer"></div>
    <Button variant="ghost" onclick={finish}>{t('onboarding.skip')}</Button>
    {#if step < 2}
      <Button variant="primary" disabled={step === 0 && roots.length === 0} onclick={() => step++}>
        {t('common.next')}
      </Button>
    {:else}
      <Button variant="primary" onclick={finish}>{t('onboarding.finish')}</Button>
    {/if}
  {/snippet}
</Dialog>

<style>
  .steps {
    display: flex;
    gap: var(--space-2);
    margin: 0 0 var(--space-4);
    padding: 0;
    list-style: none;
  }

  .steps li {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 1;
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
    color: var(--text-faint);
    font-size: var(--text-sm);
  }

  .steps li.current {
    color: var(--text);
    border-color: var(--accent);
    background: color-mix(in oklch, var(--accent) 10%, transparent);
  }

  .steps li.done {
    color: var(--text-muted);
  }

  .num {
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border-radius: 50%;
    background: var(--hover);
    font-weight: var(--weight-semibold);
    font-size: var(--text-xs);
  }

  .current .num {
    background: var(--accent);
    color: var(--text-on-accent);
  }

  section {
    display: grid;
    gap: var(--space-3);
    justify-items: start;
  }

  section > :global(*) {
    justify-self: stretch;
  }

  section > :global(.btn) {
    justify-self: start;
  }

  p {
    margin: 0;
  }

  .hint {
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .roots,
  .preview {
    display: grid;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
    max-height: 300px;
    overflow: auto;
  }

  .roots li,
  .preview li {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 36px;
    padding: 0 10px;
    border-radius: var(--radius-control);
    background: var(--hover);
    font-size: var(--text-sm);
  }

  .grow {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .muted {
    color: var(--text-muted);
  }

  .spacer {
    flex: 1;
  }
</style>
