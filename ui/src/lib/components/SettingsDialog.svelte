<script lang="ts">
  import type { ExclusionView, OverridesView } from '../bindings';
  import Button from '../glass/Button.svelte';
  import Dialog from '../glass/Dialog.svelte';
  import { glass } from '../glass/runtime.svelte';
  import { TIERS, type Quality } from '../glass/tier';
  import { t, type MessageKey } from '../i18n';
  import { AI_TIMEOUT_MAX, AI_TIMEOUT_MIN, clampTimeout, lightModel } from '../ai';
  import { ai } from '../stores/ai.svelte';
  import { clockTime } from '../github';
  import { github } from '../stores/github.svelte';
  import {
    settings,
    type LanguagePreference,
    type MotionPreference,
    type ThemePreference,
  } from '../stores/settings.svelte';
  import { ui } from '../stores/ui.svelte';
  import { updates } from '../stores/updates.svelte';
  import { workspace } from '../stores/workspace.svelte';

  let open = $state(false);
  let overrides = $state<OverridesView | null>(null);

  $effect(() => {
    if (ui.settingsOpen && !open) {
      open = true;
      void loadOverrides();
      // I modelli del piano (qualche secondo, solo all'apertura delle impostazioni).
      void ai.refreshHealth(true, false);
    } else if (!ui.settingsOpen && open) {
      open = false;
    }
  });

  async function loadOverrides(): Promise<void> {
    const r = await workspace.overrides();
    overrides = r.ok ? r.data : null;
  }

  function close(): void {
    ui.settingsOpen = false;
  }

  const QUALITIES: Quality[] = ['auto', ...TIERS];
  const THEMES: ThemePreference[] = ['dark', 'light', 'system'];
  const LANGUAGES: LanguagePreference[] = ['it', 'en', 'system'];
  const MOTIONS: MotionPreference[] = ['auto', 'full', 'reduced'];

  const models = $derived(ai.health?.models ?? null);
  /** Il modello che il core sceglierebbe in automatico per i messaggi di commit. */
  const autoCommitModel = $derived(models ? lightModel(models) : null);
  const unknownCommitModel = $derived(
    settings.aiCommitModel !== '' &&
      (models === null || !models.some((m) => m.id === settings.aiCommitModel)),
  );
  const claudeModels = $derived(models?.filter((m) => m.claude) ?? []);
  /** Il modello salvato non è più nel piano: resta selezionabile, segnalato. */
  const unknownModel = $derived(
    settings.aiModel !== '' && models !== null && !models.some((m) => m.id === settings.aiModel),
  );

  const decision = $derived(glass.decision);
  const stats = $derived(glass.stats);

  /** Token inserito: resta solo nel campo finché non viene salvato nel keyring. */
  let token = $state('');
  const auth = $derived(github.auth);

  async function saveToken(): Promise<void> {
    const value = token.trim();
    if (value === '') return;
    const r = await github.setToken(value);
    token = '';
    if (r.ok && r.data.authenticated && !r.data.error) {
      ui.notify(t('settings.ghTokenSavedToast', { login: r.data.login ?? '?' }), 'success');
    } else if (!r.ok) {
      ui.notify(t('settings.saveFailed'), 'error', r.error.message);
    }
  }

  async function removeToken(): Promise<void> {
    const r = await github.setToken(null);
    if (!r.ok) ui.notify(t('settings.saveFailed'), 'error', r.error.message);
  }

  async function setDepth(id: number, depth: number): Promise<void> {
    const root = workspace.tree?.roots.find((r) => r.root.id === id);
    if (!root) return;
    const r = await workspace.updateRoot(id, { ...root.root.options, maxDepth: depth });
    if (!r.ok) ui.notify(t('settings.saveFailed'), 'error', r.error.message);
  }

  async function removeRoot(id: number): Promise<void> {
    const r = await workspace.removeRoot(id);
    if (!r.ok) ui.notify(t('settings.saveFailed'), 'error', r.error.message);
  }

  async function include(ex: ExclusionView): Promise<void> {
    const r = await workspace.override({ kind: 'includePath', path: ex.path });
    if (!r.ok) ui.notify(t('settings.saveFailed'), 'error', r.error.message);
    await loadOverrides();
  }

  async function add(): Promise<void> {
    const r = await workspace.addRoot();
    if (!r.ok) ui.notify(t('workspace.addFailed'), 'error', r.error.message);
  }
</script>

<Dialog bind:open title={t('settings.title')} size="lg" onclose={close}>
  <div class="sections">
    <section aria-labelledby="set-look">
      <h3 id="set-look">{t('settings.appearance')}</h3>

      <fieldset>
        <legend>{t('settings.theme')}</legend>
        <div class="seg">
          {#each THEMES as theme (theme)}
            <label>
              <input
                type="radio"
                name="theme"
                value={theme}
                checked={settings.theme === theme}
                onchange={() => settings.update({ theme })}
              />
              <span>{t(`settings.theme.${theme}` as MessageKey)}</span>
            </label>
          {/each}
        </div>
      </fieldset>

      <fieldset>
        <legend>{t('settings.language')}</legend>
        <div class="seg">
          {#each LANGUAGES as language (language)}
            <label>
              <input
                type="radio"
                name="language"
                value={language}
                checked={settings.language === language}
                onchange={() => settings.update({ language })}
              />
              <span lang={language === 'system' ? undefined : language}>
                {t(`settings.language.${language}` as MessageKey)}
              </span>
            </label>
          {/each}
        </div>
      </fieldset>

      <fieldset>
        <legend>{t('settings.quality')}</legend>
        <div class="seg">
          {#each QUALITIES as quality (quality)}
            <label>
              <input
                type="radio"
                name="quality"
                value={quality}
                checked={settings.quality === quality}
                onchange={() => settings.update({ quality })}
              />
              <span>{t(`tier.${quality}` as MessageKey)}</span>
            </label>
          {/each}
        </div>
        <p class="hint">
          {t('settings.qualityNow', { tier: t(`tier.${decision.tier}` as MessageKey) })}
          — {t(`tier.reason.${decision.reason}` as MessageKey)}
          {#if stats && stats.samples > 0}
            <br />{t('settings.probe', {
              p50: stats.p50.toFixed(1),
              p95: stats.p95.toFixed(1),
              n: stats.samples,
            })}
          {/if}
        </p>
        <p class="hint">{t(`tier.desc.${decision.tier}` as MessageKey)}</p>
        <Button size="sm" icon="gauge" onclick={() => glass.reprobe()} loading={glass.probing}>
          {t('settings.reprobe')}
        </Button>
      </fieldset>

      {#if glass.env.os === 'windows'}
        <label class="switch">
          <input
            type="checkbox"
            checked={settings.windowEffect}
            onchange={(e) => settings.update({ windowEffect: e.currentTarget.checked })}
          />
          <span>
            {t('settings.mica')}
            <small>
              {glass.windowEffect === 'mica'
                ? t('settings.micaOn')
                : (glass.windowEffectReason ?? t('settings.micaOff'))}
              · {t('settings.micaHelp')}
            </small>
          </span>
        </label>
      {/if}

      <fieldset>
        <legend>{t('settings.motion')}</legend>
        <div class="seg">
          {#each MOTIONS as motion (motion)}
            <label>
              <input
                type="radio"
                name="motion"
                value={motion}
                checked={settings.motion === motion}
                onchange={() => settings.update({ motion })}
              />
              <span>{t(`settings.motion.${motion}` as MessageKey)}</span>
            </label>
          {/each}
        </div>
      </fieldset>
    </section>

    <section aria-labelledby="set-ws">
      <h3 id="set-ws">{t('settings.workspace')}</h3>
      {#if (workspace.tree?.roots.length ?? 0) === 0}
        <p class="hint">{t('workspace.none')}</p>
      {/if}
      <ul class="rows">
        {#each workspace.tree?.roots ?? [] as r (r.root.id)}
          <li>
            <span class="mono grow">{r.root.path}</span>
            <label class="depth">
              {t('settings.depth')}
              <select
                value={r.root.options.maxDepth}
                onchange={(e) => setDepth(r.root.id, Number(e.currentTarget.value))}
              >
                {#each [1, 2, 3, 4, 5, 6, 8, 10, 12] as d (d)}<option value={d}>{d}</option>{/each}
              </select>
            </label>
            <Button
              size="sm"
              variant="ghost"
              icon="trash"
              iconOnly
              onclick={() => removeRoot(r.root.id)}
            >
              {t('settings.removeRoot')}
            </Button>
          </li>
          {#each r.warnings as w, i (i)}
            <li class="warn">{w}</li>
          {/each}
        {/each}
      </ul>
      <div class="row">
        <Button size="sm" icon="plus" onclick={add}>{t('workspace.add')}</Button>
        <Button
          size="sm"
          icon="refresh"
          onclick={() => workspace.rescan()}
          loading={workspace.busy === 'scan'}
        >
          {t('workspace.rescan')}
        </Button>
        <Button
          size="sm"
          variant="ghost"
          onclick={() => ((ui.settingsOpen = false), (ui.onboardingOpen = true))}
        >
          {t('empty.showIntro')}
        </Button>
      </div>

      <h4>{t('settings.exclusions')}</h4>
      {#if !overrides || overrides.exclusions.length === 0}
        <p class="hint">{t('settings.noExclusions')}</p>
      {:else}
        <ul class="rows">
          {#each overrides.exclusions as ex (ex.pathKey)}
            <li>
              <span class="mono grow">{ex.path}</span>
              {#if ex.orphan}<span class="tag">{t('settings.orphan')}</span>{/if}
              <Button size="sm" icon="eye" onclick={() => include(ex)}>
                {t('settings.include')}
              </Button>
            </li>
          {/each}
        </ul>
      {/if}
      {#if (workspace.tree?.orphanOverrides ?? 0) > 0}
        <p class="hint">{t('settings.orphans', { count: workspace.tree?.orphanOverrides ?? 0 })}</p>
      {/if}
    </section>

    <section aria-labelledby="set-ai">
      <h3 id="set-ai">{t('settings.ai')}</h3>
      <p class="hint">
        {#if ai.status === 'ok'}
          {t('settings.aiReady', { version: ai.health?.version ?? '?' })}
        {:else if ai.status === 'unauthenticated'}
          {t('tool.agyLogin')}
        {:else if ai.status === 'missing'}
          {t('reason.agyMissing')}
        {:else}
          {t('settings.aiUnknown')}
        {/if}
      </p>

      <label class="field">
        <span>{t('settings.aiModel')}</span>
        <select
          value={settings.aiModel}
          onchange={(e) => settings.update({ aiModel: e.currentTarget.value })}
        >
          <option value="">{t('settings.aiModelDefault')}</option>
          {#if claudeModels.length > 0}
            <optgroup label="Claude">
              {#each claudeModels as m (m.id)}<option value={m.id}>{m.name}</option>{/each}
            </optgroup>
          {/if}
          {#each models?.filter((m) => !m.claude) ?? [] as m (m.id)}
            <option value={m.id}>{m.name}</option>
          {/each}
          {#if unknownModel || (settings.aiModel !== '' && models === null)}
            <option value={settings.aiModel}>{settings.aiModel}</option>
          {/if}
        </select>
      </label>
      <p class="hint">
        {#if ai.checking && models === null}
          {t('settings.aiModelsLoading')}
        {:else if models !== null && claudeModels.length === 0}
          {t('settings.aiNoClaude')}
        {:else if unknownModel}
          {t('settings.aiModelGone')}
        {:else}
          {t('settings.aiModelHelp')}
        {/if}
      </p>

      <label class="field">
        <span>{t('settings.aiCommitModel')}</span>
        <select
          value={settings.aiCommitModel}
          onchange={(e) => settings.update({ aiCommitModel: e.currentTarget.value })}
        >
          <option value="">
            {autoCommitModel
              ? t('settings.aiCommitModelAutoNamed', { model: autoCommitModel.name })
              : t('settings.aiCommitModelAuto')}
          </option>
          {#each models ?? [] as m (m.id)}
            <option value={m.id}>{m.name}</option>
          {/each}
          {#if unknownCommitModel}
            <option value={settings.aiCommitModel}>{settings.aiCommitModel}</option>
          {/if}
        </select>
      </label>
      <p class="hint">{t('settings.aiCommitModelHelp')}</p>

      <label class="field">
        <span>{t('settings.aiTimeout')}</span>
        <input
          type="number"
          min={AI_TIMEOUT_MIN}
          max={AI_TIMEOUT_MAX}
          step="30"
          value={settings.aiTimeoutSecs}
          onchange={(e) =>
            settings.update({ aiTimeoutSecs: clampTimeout(e.currentTarget.valueAsNumber) })}
        />
      </label>

      <label class="switch">
        <input
          type="checkbox"
          checked={settings.aiAutoAnalyze}
          onchange={(e) => settings.update({ aiAutoAnalyze: e.currentTarget.checked })}
        />
        <span>
          {t('settings.aiAuto')}
          <small>{t('settings.aiAutoHelp')}</small>
        </span>
      </label>

      <details class="advanced">
        <summary>{t('settings.advanced')}</summary>
        <label class="switch">
          <input
            type="checkbox"
            checked={settings.aiSkipPermissions}
            onchange={(e) => settings.update({ aiSkipPermissions: e.currentTarget.checked })}
          />
          <span>
            {t('settings.aiSkipPermissions')}
            <small class="danger">{t('settings.aiSkipPermissionsWarning')}</small>
          </span>
        </label>
      </details>
    </section>

    <section aria-labelledby="set-gh">
      <h3 id="set-gh">GitHub</h3>
      <p class="hint" role="status">
        {#if github.authState === 'ok' && auth}
          {t(
            auth.source === 'keyring' ? 'settings.ghConnectedKeyring' : 'settings.ghConnectedCli',
            {
              login: auth.login ?? '?',
            },
          )}
        {:else if github.authState === 'error' && auth?.error}
          <span class="danger">{auth.error.message}</span>
        {:else if github.authState === 'missing'}
          {auth?.ghFound ? t('settings.ghNoLogin') : t('settings.ghMissing')}
        {:else}
          {t('settings.ghChecking')}
        {/if}
      </p>
      {#if auth?.rate}
        <p class="hint">
          {t('settings.ghRate', { remaining: auth.rate.remaining, limit: auth.rate.limit })}
          {#if auth.rate.resetAt != null}
            · {t('settings.ghRateReset', { time: clockTime(auth.rate.resetAt) })}
          {/if}
        </p>
      {/if}
      <label class="field">
        <span>{t('settings.ghToken')}</span>
        <input
          type="password"
          autocomplete="off"
          spellcheck="false"
          bind:value={token}
          placeholder={auth?.keyringToken ? t('settings.ghTokenStored') : 'github_pat_…'}
          onkeydown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault();
              void saveToken();
            }
          }}
        />
      </label>
      <p class="hint">{t('settings.ghTokenHelp')}</p>
      <div class="row">
        <Button
          size="sm"
          disabled={token.trim() === '' || github.checking}
          loading={github.checking && token.trim() !== ''}
          onclick={saveToken}
        >
          {t('settings.ghTokenSave')}
        </Button>
        {#if auth?.keyringToken}
          <Button size="sm" variant="ghost" icon="trash" onclick={removeToken}>
            {t('settings.ghTokenRemove')}
          </Button>
        {/if}
        <Button
          size="sm"
          variant="ghost"
          icon="refresh"
          loading={github.checking && token.trim() === ''}
          onclick={() => github.recheck()}
        >
          {t('settings.ghRecheck')}
        </Button>
      </div>
    </section>

    {#if workspace.appInfo}
      <section aria-labelledby="set-info">
        <h3 id="set-info">{t('settings.info')}</h3>
        <dl>
          <dt>{t('settings.version')}</dt>
          <dd>{workspace.appInfo.version}</dd>
          <dt>{t('settings.dataDir')}</dt>
          <dd class="mono">{workspace.appInfo.dataDir}</dd>
        </dl>
        {#if updates.supported}
          <div class="row">
            {#if updates.phase === 'available' || updates.phase === 'installing'}
              <Button
                size="sm"
                variant="primary"
                loading={updates.phase === 'installing'}
                onclick={() => updates.install()}
              >
                {t('settings.updateInstall', { version: updates.info?.version ?? '' })}
              </Button>
            {:else}
              <Button
                size="sm"
                icon="refresh"
                loading={updates.phase === 'checking'}
                onclick={() => updates.check()}
              >
                {t('settings.updateCheck')}
              </Button>
            {/if}
          </div>
          <p class="hint" role="status">
            {#if updates.phase === 'upToDate'}{t('settings.updateNone')}
            {:else if updates.phase === 'available'}{t('settings.updateAvailable', {
                version: updates.info?.version ?? '',
              })}
            {:else if updates.phase === 'installing'}{t('settings.updateInstalling')}
            {:else if updates.phase === 'disabled'}{t('settings.updateDisabled')}
            {:else if updates.phase === 'error'}{t('settings.updateFailed', {
                message: updates.error ?? '',
              })}
            {/if}
          </p>
        {/if}
      </section>
    {/if}
  </div>
</Dialog>

<style>
  .sections {
    display: grid;
    gap: var(--space-5);
  }

  section {
    display: grid;
    gap: var(--space-3);
  }

  h3 {
    margin: 0;
    font-size: var(--text-lg);
  }

  h4 {
    margin: var(--space-2) 0 0;
    font-size: var(--text-md);
    color: var(--text-muted);
  }

  fieldset {
    display: grid;
    gap: var(--space-2);
    margin: 0;
    padding: 0;
    border: none;
    justify-items: start;
  }

  legend {
    padding: 0;
    margin-bottom: 6px;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .seg {
    display: inline-flex;
    padding: 3px;
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
    background: var(--field);
  }

  .seg label {
    position: relative;
  }

  .seg input {
    position: absolute;
    opacity: 0;
    inset: 0;
    margin: 0;
    cursor: pointer;
  }

  .seg span {
    display: block;
    padding: 5px 12px;
    border-radius: 7px;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .seg input:checked + span {
    background: var(--active);
    color: var(--text);
    box-shadow: inset 0 0 0 1px var(--line-strong);
  }

  .seg input:focus-visible + span {
    box-shadow: var(--focus-ring);
  }

  .hint {
    margin: 0;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .switch {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    font-size: var(--text-md);
  }

  .switch small {
    display: block;
    color: var(--text-faint);
    font-size: var(--text-xs);
  }

  .rows {
    display: grid;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .rows li {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    min-height: 38px;
    padding: 0 6px 0 10px;
    border-radius: var(--radius-control);
    background: var(--hover);
    font-size: var(--text-sm);
  }

  .rows li.warn {
    background: none;
    color: var(--state-warn);
    min-height: 0;
  }

  .grow {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .depth {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--text-muted);
  }

  select {
    height: 28px;
    border: 1px solid var(--line-strong);
    border-radius: 7px;
    background: var(--field);
  }

  select option {
    background: var(--bg-elevated);
  }

  .tag {
    font-size: var(--text-xs);
    color: var(--state-warn);
  }

  .field {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    margin-top: var(--space-2);
  }

  .field select,
  .field input {
    min-width: 220px;
    padding: 4px 8px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--field);
    color: var(--text);
    font: inherit;
  }

  .advanced {
    margin-top: var(--space-3);
  }

  .advanced summary {
    cursor: pointer;
    color: var(--text-muted);
  }

  .danger {
    color: var(--state-err);
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }

  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px var(--space-3);
    margin: 0;
    font-size: var(--text-sm);
  }

  dt {
    color: var(--text-faint);
  }

  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
</style>
