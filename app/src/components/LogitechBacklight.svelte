<script lang="ts">
  // A Logitech keyboard's backlight (0x1982): what it reports, and the changes PeriHub can make.
  import { api, errorText, type BacklightChange, type LogitechBacklight } from "../lib/api";
  import { acceptNoWarranty, noWarrantyAccepted } from "../lib/noWarranty";
  import { readOnly } from "../lib/readOnly.svelte";
  import { t } from "../lib/i18n/index.svelte";
  import NoWarranty from "./NoWarranty.svelte";

  interface Props {
    receiverId: number;
    slot: number;
    name: string;
    backlight: LogitechBacklight;
    changeable: boolean;
    open: boolean;
    changed: () => Promise<void>;
  }

  let { receiverId, slot, name, backlight, changeable, open, changed }: Props = $props();

  const editable = $derived(changeable && open);
  const warrantyKey = $derived(`backlight:${name}`);

  let enabled = $state(false);
  let automatic = $state(false);
  let level = $state<number | null>(0);
  let seconds = $state<number | null>(5);
  let synced = "";
  let busy = $state<string | null>(null);
  let error = $state<string | null>(null);
  let message = $state<string | null>(null);
  let pending = $state<(() => void) | null>(null);
  let understood = $state(false);

  $effect(() => {
    const signature = `${backlight.enabled}:${backlight.mode}:${backlight.level}:${backlight.hands_out_s}`;
    if (signature === synced) return;
    synced = signature;
    enabled = backlight.enabled;
    automatic = backlight.mode === 1 || backlight.mode === 2;
    level = backlight.level;
    seconds = backlight.hands_out_s || 5;
  });

  async function run(label: string, change: BacklightChange, done: string) {
    busy = label;
    error = message = null;
    try {
      await api.logitechSetBacklight(receiverId, slot, change);
      message = done;
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = null;
    }
    await changed();
  }

  function guarded(task: () => void) {
    if (busy || readOnly.on || !editable) return;
    if (noWarrantyAccepted(warrantyKey)) task();
    else pending = task;
  }

  function confirm() {
    const p = pending;
    pending = null;
    understood = false;
    acceptNoWarranty(warrantyKey);
    if (!readOnly.on && editable) p?.();
  }

  function send(change: BacklightChange, done: string) {
    guarded(() => void run(t("devices.backlight.saving"), change, done));
  }

  function sendLevel() {
    if (level === null) return;
    send({ kind: "level", level: Math.round(level) }, t("devices.backlight.set"));
  }

  function sendTimer() {
    if (seconds === null) return;
    send({ kind: "duration", seconds: Math.round(seconds) }, t("devices.backlight.set"));
  }
</script>

<section class="card backlight">
  <h2>{t("devices.logitech.backlight")}</h2>
  <p class="small muted">
    {backlight.enabled ? t("devices.logitech.on") : t("devices.logitech.off")}
    {#if backlight.levels}{t("devices.logitech.levelOf", { level: backlight.level, levels: backlight.levels })}{/if}
  </p>
  {#if editable}
    <p class="small muted">{t("devices.backlight.note")}</p>
    <div class="row field">
      <label class="row inline">
        <input type="checkbox" bind:checked={enabled} disabled={!!busy} />
        {t("devices.backlight.enabled")}
      </label>
      <button class="primary" disabled={!!busy} onclick={() => send({ kind: "enabled", enabled }, t("devices.backlight.set"))}>
        {t("devices.backlight.applyEnabled")}
      </button>
    </div>
    {#if backlight.automatic && backlight.permanent}
      <div class="row field">
        <label class="row inline">
          <input type="checkbox" bind:checked={automatic} disabled={!!busy} />
          {t("devices.backlight.automatic")}
        </label>
        <button class="primary" disabled={!!busy} onclick={() => send({ kind: "automatic", automatic }, t("devices.backlight.set"))}>
          {t("devices.backlight.applyMode")}
        </button>
      </div>
    {/if}
    {#if backlight.levels && backlight.levels > 1}
      <div class="row field">
        <label class="row inline">
          {t("devices.backlight.level")}
          <input type="number" min="0" max={(backlight.levels ?? 1) - 1} step="1" bind:value={level} disabled={!!busy} />
        </label>
        <button
          class="primary"
          disabled={!!busy || level === null || level < 0 || level >= (backlight.levels ?? 0)}
          onclick={sendLevel}
        >
          {t("devices.backlight.applyLevel")}
        </button>
      </div>
    {/if}
    <div class="row field">
      <label class="row inline">
        {t("devices.backlight.timer")}
        <input type="number" min="5" max="7200" step="5" bind:value={seconds} disabled={!!busy} />
        {t("devices.backlight.seconds")}
      </label>
      <button class="primary" disabled={!!busy || seconds === null || seconds < 5 || seconds > 7200 || seconds % 5 !== 0} onclick={sendTimer}>
        {t("devices.backlight.applyTimer")}
      </button>
    </div>
  {:else if open}
    <p class="small muted">{t("devices.backlight.readOnly")}</p>
  {/if}
  {#if busy}<p class="muted small" role="status">{busy}</p>{/if}
  {#if message}<p class="saved small" role="status">{message}</p>{/if}
  {#if error}<div class="notice error" role="alert">{error}</div>{/if}
  {#if pending}
    <div class="ask col">
      <p>
        <b>{t("devices.hosts.ask", { name })}</b> {t("devices.hosts.askBody")}
      </p>
      <NoWarranty device={`Logitech ${name}`} bind:accepted={understood} />
      <div class="row end">
        <button onclick={() => ((pending = null), (understood = false))}>{t("devices.qmk.cancel")}</button>
        <button class="primary" disabled={!understood || readOnly.on} onclick={confirm}>{t("devices.mx.changeIt")}</button>
      </div>
    </div>
  {/if}
</section>

<style>
  .backlight h2 { margin: 0 0 8px; font-size: 1rem; }
  .field { gap: 10px; align-items: center; flex-wrap: wrap; margin-bottom: 8px; }
  .inline { gap: 6px; align-items: center; }
  .field input[type="number"] { width: 80px; }
  .saved { color: var(--ok); }
  .ask { gap: 10px; margin-top: 12px; }
  .end { justify-content: flex-end; gap: 8px; margin-top: 10px; }
  p { margin: 0 0 8px; }
</style>
