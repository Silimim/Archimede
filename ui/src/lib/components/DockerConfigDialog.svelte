<script lang="ts">
  /**
   * Configurazione Docker di un progetto (§5.4, D1, D2): registry, tag, piattaforme, build
   * arg (anche segreti) e nome delle immagini per target. Precedenza: impostazioni qui >
   * `archimede.toml` > rilevamento automatico; un campo vuoto lascia decidere al livello
   * successivo. I valori dei segreti vanno solo nel keyring di sistema: qui si vede solo
   * se ce n'è uno salvato.
   */
  import { findNode } from '../canvas/scene';
  import {
    SOURCE_LABEL,
    formatList,
    getDockerConfig,
    parseList,
    setDockerConfig,
    type DockerConfigView,
    type DockerSettings,
  } from '../docker';
  import Button from '../glass/Button.svelte';
  import Dialog from '../glass/Dialog.svelte';
  import Icon from '../glass/Icon.svelte';
  import { t } from '../i18n';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';

  interface ArgRow {
    name: string;
    value: string;
    secret: boolean;
    /** Nuovo valore del segreto (`null` = invariato, `''` = elimina). */
    secretValue: string | null;
  }

  const request = $derived(ui.dialog?.action === 'dockerConfig' ? ui.dialog : null);
  const projectId = $derived.by(() => {
    if (!request || !workspace.tree) return null;
    const ref = findNode(workspace.tree, request.nodeId);
    return ref?.kind === 'project'
      ? ref.project.id
      : ref?.kind === 'service'
        ? ref.project.id
        : null;
  });

  let open = $state(false);
  let view = $state<DockerConfigView | null>(null);
  let loadError = $state<string | null>(null);
  let saveError = $state<string | null>(null);
  let saving = $state(false);
  let registry = $state('');
  let latest = $state<'inherit' | 'yes' | 'no'>('inherit');
  let extraTags = $state('');
  let platforms = $state('');
  let args = $state<ArgRow[]>([]);
  let images = $state<Record<string, string>>({});

  const imageKey = (serviceId: string, target: string): string => `${serviceId}\u0000${target}`;

  function load(v: DockerConfigView): void {
    view = v;
    const s = v.settings;
    registry = s.registry ?? '';
    latest = s.tagLatest === null ? 'inherit' : s.tagLatest ? 'yes' : 'no';
    extraTags = formatList(s.extraTags);
    platforms = formatList(s.platforms);
    args = s.buildArgs.map((a) => ({
      name: a.name,
      value: a.value ?? '',
      secret: a.secret,
      secretValue: null,
    }));
    images = Object.fromEntries(s.images.map((i) => [imageKey(i.serviceId, i.target), i.image]));
  }

  $effect(() => {
    const id = projectId;
    if (!request || !id) {
      open = false;
      return;
    }
    open = true;
    view = null;
    loadError = null;
    saveError = null;
    void getDockerConfig(id).then((r) => {
      if (projectId !== id) return;
      if (r.ok) load(r.data);
      else loadError = `${r.error.code}: ${r.error.message}`;
    });
  });

  function close(): void {
    const focus = ui.dialog?.returnFocus;
    open = false;
    ui.dialog = null;
    focus?.focus({ preventScroll: true });
  }

  function addArg(): void {
    args = [...args, { name: '', value: '', secret: false, secretValue: null }];
  }

  function removeArg(index: number): void {
    args = args.filter((_, i) => i !== index);
  }

  function settings(): DockerSettings {
    const tags = parseList(extraTags);
    const plats = parseList(platforms);
    return {
      registry: registry.trim() === '' ? null : registry.trim(),
      tagLatest: latest === 'inherit' ? null : latest === 'yes',
      extraTags: extraTags.trim() === '' ? null : tags,
      platforms: platforms.trim() === '' ? null : plats,
      buildArgs: args
        .filter((a) => a.name.trim() !== '')
        .map((a) => ({
          name: a.name.trim(),
          value: a.secret ? null : a.value,
          secret: a.secret,
        })),
      images: Object.entries(images)
        .filter(([, image]) => image.trim() !== '')
        .map(([key, image]) => {
          const [serviceId = '', target = ''] = key.split('\u0000');
          return { serviceId, target, image: image.trim() };
        }),
    };
  }

  async function save(): Promise<void> {
    const id = projectId;
    if (!id || saving) return;
    saving = true;
    saveError = null;
    const secrets: Record<string, string> = {};
    for (const a of args) {
      if (a.secret && a.secretValue !== null && a.name.trim() !== '') {
        secrets[a.name.trim()] = a.secretValue;
      }
    }
    const r = await setDockerConfig(id, settings(), secrets);
    saving = false;
    if (r.ok) {
      load(r.data);
      ui.notify(t('dockerConfig.saved', { name: r.data.projectName }), 'success');
      close();
    } else {
      saveError = `${r.error.code}: ${r.error.message}`;
    }
  }

  const defaults = $derived(view?.configDefaults ?? null);
  const latestDefault = $derived(
    defaults?.tagLatest === null || defaults?.tagLatest === undefined
      ? t('dockerConfig.latestDefaultNo')
      : defaults.tagLatest
        ? t('dockerConfig.latestTomlYes')
        : t('dockerConfig.latestTomlNo'),
  );
</script>

{#if request && projectId}
  <Dialog
    bind:open
    title={t('dockerConfig.title')}
    description={view?.projectName ?? ''}
    size="lg"
    onclose={close}
  >
    {#if loadError}
      <p class="error" role="alert">{loadError}</p>
    {:else if !view}
      <p class="hint">{t('dockerConfig.loading')}</p>
    {:else}
      <div class="form">
        <p class="hint">{t('dockerConfig.precedence')}</p>
        <div class="row">
          <label class="field">
            <span>{t('dockerConfig.registry')}</span>
            <input
              bind:value={registry}
              spellcheck="false"
              placeholder={view.configRegistry
                ? t('dockerConfig.fromToml', { value: view.configRegistry })
                : t('dockerConfig.registryNone')}
            />
          </label>
          <label class="field">
            <span>{t('dockerConfig.latest')}</span>
            <select bind:value={latest}>
              <option value="inherit">{latestDefault}</option>
              <option value="yes">{t('dockerConfig.latestYes')}</option>
              <option value="no">{t('dockerConfig.latestNo')}</option>
            </select>
          </label>
        </div>
        <div class="row">
          <label class="field">
            <span>{t('dockerConfig.extraTags')}</span>
            <input
              bind:value={extraTags}
              spellcheck="false"
              placeholder={defaults && defaults.tags.length > 0
                ? t('dockerConfig.fromToml', { value: defaults.tags.join(', ') })
                : t('dockerConfig.extraTagsHint')}
            />
          </label>
          <label class="field">
            <span>{t('dockerConfig.platforms')}</span>
            <input
              bind:value={platforms}
              spellcheck="false"
              placeholder={defaults && defaults.platforms.length > 0
                ? t('dockerConfig.fromToml', { value: defaults.platforms.join(', ') })
                : t('dockerConfig.platformsHint')}
            />
          </label>
        </div>

        <section class="block">
          <header>
            <h4>{t('dockerConfig.buildArgs')}</h4>
            <Button size="sm" icon="plus" onclick={addArg}>{t('dockerConfig.addArg')}</Button>
          </header>
          {#if view.keyringError}
            <p class="warn">
              <Icon name="warning" size={13} />
              {t('dockerConfig.keyringError', { reason: view.keyringError })}
            </p>
          {/if}
          {#if defaults && (defaults.buildArgs.length > 0 || defaults.secretBuildArgs.length > 0)}
            <p class="hint">
              {t('dockerConfig.tomlArgs', {
                names: [
                  ...defaults.buildArgs.map((a) => a.name),
                  ...defaults.secretBuildArgs.map((n) => t('dockerConfig.secretArg', { name: n })),
                ].join(', '),
              })}
            </p>
          {/if}
          {#if args.length === 0}
            <p class="hint">{t('dockerConfig.noArgs')}</p>
          {/if}
          {#each args as arg, i (i)}
            <div class="arg">
              <input
                class="arg-name"
                bind:value={arg.name}
                spellcheck="false"
                placeholder={t('dockerConfig.argName')}
                aria-label={t('dockerConfig.argName')}
              />
              {#if arg.secret}
                <input
                  type="password"
                  autocomplete="off"
                  value={arg.secretValue ?? ''}
                  oninput={(e) => (arg.secretValue = e.currentTarget.value)}
                  placeholder={view.storedSecrets.includes(arg.name)
                    ? t('dockerConfig.secretStored')
                    : t('dockerConfig.secretMissing')}
                  aria-label={t('dockerConfig.argValue')}
                />
              {:else}
                <input
                  bind:value={arg.value}
                  spellcheck="false"
                  placeholder={t('dockerConfig.argValue')}
                  aria-label={t('dockerConfig.argValue')}
                />
              {/if}
              <label class="check">
                <input type="checkbox" bind:checked={arg.secret} />
                {t('dockerConfig.secret')}
              </label>
              {#if arg.secret && view.storedSecrets.includes(arg.name)}
                <Button size="sm" variant="ghost" onclick={() => (arg.secretValue = '')}>
                  {t('dockerConfig.forget')}
                </Button>
              {/if}
              <Button size="sm" variant="ghost" icon="close" iconOnly onclick={() => removeArg(i)}>
                {t('dockerConfig.removeArg')}
              </Button>
            </div>
          {/each}
          <p class="hint">{t('dockerConfig.secretNote')}</p>
        </section>

        <section class="block">
          <h4>{t('dockerConfig.images')}</h4>
          {#if view.targets.length === 0}
            <p class="hint">{t('inspector.noDocker')}</p>
          {/if}
          <ul class="targets">
            {#each view.targets as target (imageKey(target.serviceId, target.resolved.target.name))}
              {@const key = imageKey(target.serviceId, target.resolved.target.name)}
              <li>
                <div class="target-head">
                  <span class="name">
                    {target.serviceName}{target.resolved.target.name !== target.serviceName
                      ? ` / ${target.resolved.target.name}`
                      : ''}
                  </span>
                  <span class="meta">{target.resolved.target.dockerfile}</span>
                  <input
                    class="image-input"
                    value={images[key] ?? ''}
                    oninput={(e) => (images[key] = e.currentTarget.value)}
                    spellcheck="false"
                    placeholder={target.resolved.target.image ?? target.resolved.repository}
                    aria-label={t('dockerConfig.imageName')}
                  />
                </div>
                <div class="refs">
                  {#each target.tags as tag (tag)}
                    <code>{target.resolved.repository}:{tag}</code>
                  {/each}
                  <span class="meta">
                    {t('dockerConfig.sources', {
                      image: t(SOURCE_LABEL[target.resolved.imageSource]),
                      registry: target.resolved.registry
                        ? t(SOURCE_LABEL[target.resolved.registrySource])
                        : t('dockerConfig.noRegistry'),
                    })}
                  </span>
                </div>
                {#if target.problem}
                  <p class="error">{target.problem}</p>
                {/if}
              </li>
            {/each}
          </ul>
          <p class="hint">{t('dockerConfig.previewNote')}</p>
        </section>
        {#if saveError}<p class="error" role="alert">{saveError}</p>{/if}
      </div>
    {/if}
    {#snippet footer()}
      <Button onclick={close}>{t('common.cancel')}</Button>
      <Button variant="primary" onclick={save} loading={saving} disabled={!view || saving}>
        {t('dockerConfig.save')}
      </Button>
    {/snippet}
  </Dialog>
{/if}

<style>
  .form {
    display: grid;
    gap: var(--space-3);
  }

  .row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: var(--space-3);
  }

  .field {
    display: grid;
    gap: 6px;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  input:not([type='checkbox']),
  select {
    height: 34px;
    min-width: 0;
    padding: 0 10px;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    background: var(--field);
    color: var(--text);
    font-size: var(--text-md);
  }

  select option {
    background: var(--bg-elevated);
  }

  p {
    margin: 0;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .block {
    display: grid;
    gap: 6px;
    padding: var(--space-3);
    border: 1px solid var(--line);
    border-radius: 12px;
  }

  .block header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  h4 {
    margin: 0;
    font-size: var(--text-sm);
    font-weight: var(--weight-semibold);
  }

  .arg {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1.4fr) auto auto auto;
    align-items: center;
    gap: 6px;
  }

  .arg-name {
    font-family: var(--font-mono);
  }

  .check {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--text);
    font-size: var(--text-sm);
  }

  .targets {
    display: grid;
    gap: 8px;
    max-height: 220px;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }

  .target-head {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .name {
    flex: none;
    font-size: var(--text-sm);
    font-weight: var(--weight-semibold);
  }

  .image-input {
    flex: 1;
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }

  .refs {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    padding: 2px 0 0;
  }

  code {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--text);
    overflow-wrap: anywhere;
  }

  .meta {
    color: var(--text-faint);
    font-size: var(--text-xs);
  }

  .hint {
    color: var(--text-faint);
  }

  .warn {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--state-warn);
  }

  .error {
    color: var(--state-err);
  }
</style>
