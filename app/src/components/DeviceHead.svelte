<script lang="ts">
  // The top of a device's page, the same as on the pages of supported devices: the name (with the state as a chip),
  // a line under it, and on the right what the device reports now.
  import { t } from "../lib/i18n/index.svelte";
  import { api } from "../lib/api";
  import Status from "./Status.svelte";
  import type { StatusKind } from "../lib/status";

  interface Props {
    title: string;
    sub?: string;
    status?: { kind: StatusKind; label: string } | null;
    metrics?: { label: string; value: string; title?: string; tone?: "accent" | "warn" }[];
    vendorId?: number | null;
    productId?: number | null;
  }

  let { title, sub, status = null, metrics = [], vendorId = null, productId = null }: Props = $props();

  let picture = $state<string | null>(null);
  $effect(() => {
    const name = title;
    const vendor = vendorId;
    const product = productId;
    let cancelled = false;
    picture = null;
    if (typeof api.devicePicture !== "function") return;
    api
      .devicePicture(name, null, vendor, product)
      .then((value) => {
        if (!cancelled) picture = value;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  });

  const genericKind = $derived.by(() => {
    const lower = title.toLowerCase();
    if (/headset|headphone|earbud/.test(lower)) return "headset";
    if (/keyboard|keypad/.test(lower)) return "keyboard";
    if (/receiver|dongle|lightspeed|bolt/.test(lower)) return "receiver";
    return "mouse";
  });
</script>

<header class="page-head device-head">
  <div class="device-pic" aria-hidden="true">
    {#if picture}
      <img src={picture} alt="" />
    {:else if genericKind === "keyboard"}
      <svg viewBox="0 0 48 32"><rect x="3" y="7" width="42" height="20" rx="4" /><path d="M8 12h4m4 0h4m4 0h4m4 0h4m4 0h4M8 17h4m4 0h4m4 0h4m4 0h4m4 0h4M13 22h22" /></svg>
    {:else if genericKind === "receiver"}
      <svg viewBox="0 0 32 32"><rect x="8" y="10" width="16" height="16" rx="4" /><path d="M16 10V5m-4 10h8" /><circle cx="16" cy="18" r="2" /></svg>
    {:else if genericKind === "headset"}
      <svg viewBox="0 0 32 32"><path d="M7 18v-2a9 9 0 0 1 18 0v2" /><rect x="5" y="17" width="5" height="8" rx="2" /><rect x="22" y="17" width="5" height="8" rx="2" /></svg>
    {:else}
      <svg viewBox="0 0 32 32"><rect x="10" y="4" width="12" height="21" rx="6" /><path d="M16 4v8M10 15h12" /></svg>
    {/if}
  </div>
  <div class="col tight grow">
    <div class="row title">
      <h1>{title}</h1>
      {#if status}<Status kind={status.kind} label={status.label} chip />{/if}
    </div>
    {#if sub}<span class="muted small">{sub}</span>{/if}
  </div>
  {#if metrics.length > 0}
    <div class="telemetry" role="group" aria-label={t("shell.deviceHead.reports")}>
      {#each metrics as m, i (m.label)}
        {#if i > 0}<span class="metric-sep" aria-hidden="true"></span>{/if}
        <div class="metric" title={m.title}>
          <span class="metric-label">{m.label}</span>
          <strong class="metric-val" class:live={m.tone === "accent"} class:low={m.tone === "warn"}>{m.value}</strong>
        </div>
      {/each}
    </div>
  {/if}
</header>

<style>
  .device-pic {
    flex: 0 0 auto;
    width: 56px;
    height: 56px;
    border-radius: 12px;
    background: var(--surface-2, rgba(127, 127, 127, 0.12));
    display: grid;
    place-items: center;
    overflow: hidden;
  }

  .device-pic img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
  }

  .device-pic svg {
    width: 30px;
    height: 30px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.7;
    stroke-linecap: round;
    stroke-linejoin: round;
    opacity: 0.7;
  }

  .tight {
    gap: 4px;
  }

  .title {
    gap: 12px;
    flex-wrap: wrap;
  }

</style>
