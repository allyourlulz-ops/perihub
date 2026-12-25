<script lang="ts">
  // A Logitech Litra light: power, brightness and colour temperature. The light is read back over HID++ 0x1990 when
  // it answers, otherwise the last value sent is shown.
  import { onDestroy } from "svelte";
  import { api, errorText, type LitraChange, type LitraInfo } from "../lib/api";
  import { acceptNoWarranty, noWarrantyAccepted } from "../lib/noWarranty";
  import { readOnly } from "../lib/readOnly.svelte";
  import { t } from "../lib/i18n/index.svelte";
  import NoWarranty from "../components/NoWarranty.svelte";
  import DeviceSources from "../components/DeviceSources.svelte";

  interface Props {
    info: LitraInfo | null;
    error: string | null;
  }

  let { info: initial, error: connectError }: Props = $props();

  let live = $state<LitraInfo | null>(null);
  const info = $derived(initial && live?.key === initial.key ? live : initial);
  const name = $derived(info ? `Logitech ${info.model}` : "Logitech Litra");

  let on = $state(false);
  let percent = $state(0);
  let kelvin = $state(4600);
  let lastSynced = $state("");
  let busy = $state<string | null>(null);
  let error = $state<string | null>(null);
  let message = $state<string | null>(null);
  const warrantyKey = $derived(`litra:${initial?.key ?? "litra"}`);
  let pending = $state<(() => void) | null>(null);
  let understood = $state(false);

  function sync(i: LitraInfo) {
    lastSynced = `${i.key}:${i.state.on}:${i.state.brightness_lumens}:${i.state.temperature_kelvin}`;
    on = i.state.on;
    const span = i.brightness_max - i.brightness_min;
    percent = span > 0 ? Math.round(((i.state.brightness_lumens - i.brightness_min) * 100) / span) : 0;
    kelvin = i.state.temperature_kelvin;
  }

  $effect(() => {
    const i = info;
    if (!i) return;
    const sig = `${i.key}:${i.state.on}:${i.state.brightness_lumens}:${i.state.temperature_kelvin}`;
    if (sig !== lastSynced) sync(i);
  });

  async function refresh() {
    if (!initial || busy || document.hidden) return;
    try {
      const next = await api.litraLive(initial.key);
      if (next.key === initial.key) live = next;
    } catch {
      /* asleep or busy: tried again later */
    }
  }

  $effect(() => {
    const key = initial?.key;
    if (key) refresh();
    else live = null;
  });
  const timer = setInterval(refresh, 2000);
  onDestroy(() => clearInterval(timer));

  function lumensFor(i: LitraInfo, p: number): number {
    const span = i.brightness_max - i.brightness_min;
    const raw = i.brightness_min + Math.round((span * p) / 100);
    const step = Math.max(1, i.brightness_step);
    const snapped = i.brightness_min + Math.round((raw - i.brightness_min) / step) * step;
    return Math.max(i.brightness_min, Math.min(i.brightness_max, snapped));
  }

  function kelvinFor(i: LitraInfo, k: number): number {
    const step = Math.max(1, i.temperature_step);
    const snapped = i.temperature_min + Math.round((k - i.temperature_min) / step) * step;
    return Math.max(i.temperature_min, Math.min(i.temperature_max, snapped));
  }

  async function run(label: string, change: LitraChange) {
    if (!info || busy) return;
    busy = label;
    error = message = null;
    try {
      live = await api.litraSet(info.key, change);
      message = t("devices.litra.saved");
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = null;
    }
  }

  function guarded(task: () => void) {
    if (busy || readOnly.on || !info) return;
    if (noWarrantyAccepted(warrantyKey)) task();
    else pending = task;
  }

  function confirm() {
    const p = pending;
    pending = null;
    understood = false;
    acceptNoWarranty(warrantyKey);
    if (!readOnly.on && info) p?.();
  }

  function setPower() {
    guarded(() => void run(t("devices.litra.saving"), { kind: "power", on }));
  }

  function setBrightness() {
    if (!info) return;
    guarded(() => void run(t("devices.litra.saving"), { kind: "brightness", lumens: lumensFor(info, percent) }));
  }

  function setTemperature() {
    if (!info) return;
    guarded(() => void run(t("devices.litra.saving"), { kind: "temperature", kelvin: kelvinFor(info, kelvin) }));
  }
</script>

<header class="page-head">
  <h1>{name}</h1>
</header>

<DeviceSources family="litra" />

{#if connectError && !info}
  <div class="notice error" role="alert">{connectError}</div>
{:else if !info}
  <p class="muted">{t("devices.litra.notFound")}</p>
{:else}
  <div class="notice warn">{t("devices.litra.experimental")}</div>
  {#if info.problem}<div class="notice warn">{info.problem}</div>{/if}
  {#if info.raw_only}<p class="small muted">{t("devices.litra.rawOnly")}</p>{/if}

  <div class="col gap">
    <section class="card col">
      <div class="row field">
        <label class="row inline">
          <input type="checkbox" bind:checked={on} disabled={!!busy || readOnly.on} />
          {on ? t("devices.litra.on") : t("devices.litra.off")}
        </label>
        <button class="primary" disabled={!!busy || readOnly.on} onclick={setPower}>{t("devices.litra.apply")}</button>
      </div>
      {#if info.brightness_max > info.brightness_min}
        <label class="field col">
          <span>{t("devices.litra.brightness")} · {t("devices.litra.lumens", { value: lumensFor(info, percent) })}</span>
          <input type="range" min="0" max="100" step="1" bind:value={percent} disabled={!!busy || readOnly.on} />
        </label>
        <div class="row end">
          <button class="primary" disabled={!!busy || readOnly.on} onclick={setBrightness}>{t("devices.litra.apply")}</button>
        </div>
      {/if}
      {#if info.temperature_max > info.temperature_min}
        <label class="field col">
          <span>{t("devices.litra.temperature")} · {t("devices.litra.kelvin", { value: kelvinFor(info, kelvin) })}</span>
          <input
            type="range"
            min={info.temperature_min}
            max={info.temperature_max}
            step={Math.max(1, info.temperature_step)}
            bind:value={kelvin}
            disabled={!!busy || readOnly.on}
          />
        </label>
        <div class="row end">
          <button class="primary" disabled={!!busy || readOnly.on} onclick={setTemperature}>{t("devices.litra.apply")}</button>
        </div>
      {/if}
    </section>
    {#if busy}<p class="muted small" role="status">{busy}</p>{/if}
    {#if message}<p class="saved small" role="status">{message}</p>{/if}
    {#if error}<div class="notice error" role="alert">{error}</div>{/if}
    {#if pending}
      <div class="ask col">
        <p>
          <b>{t("devices.litra.ask", { name })}</b> {t("devices.litra.askBody")}
        </p>
        <NoWarranty device={name} bind:accepted={understood} />
        <div class="row end">
          <button onclick={() => ((pending = null), (understood = false))}>{t("devices.qmk.cancel")}</button>
          <button class="primary" disabled={!understood || readOnly.on} onclick={confirm}>{t("devices.mx.changeIt")}</button>
        </div>
      </div>
    {/if}
  </div>
{/if}

<style>
  .field { gap: 6px; }
  .inline { gap: 8px; align-items: center; }
  .card { gap: 10px; }
  .card input[type="range"] { width: 100%; }
  .saved { color: var(--ok); }
  .ask { gap: 10px; margin-top: 12px; }
  .end { justify-content: flex-end; gap: 8px; margin-top: 10px; }
</style>
