<script lang="ts">
  import { api, errorText, type LightingBatch, type LightingPreset, type LogitechPreset, type LightsLook } from "../lib/api";
  import { t } from "../lib/i18n/index.svelte";
  import { previewDetails } from "../lib/lightingPresets";

  interface Props {
    saved: LightingBatch;
    model?: string | null;
    compatible?: (look: LightsLook) => boolean;
    onimport: (batch: LightingBatch) => void;
    disabled?: boolean;
  }

  let { saved, model = null, compatible, onimport, disabled = false }: Props = $props();
  let pending = $state<LightingBatch | null>(null);
  const preview: (LightingPreset | LogitechPreset)[] = $derived(pending?.presets ?? []);
  let busy = $state(false);
  let error = $state("");
  let message = $state("");

  async function transfer(action: "export" | "preview" | "save") {
    if (busy || disabled) return;
    busy = true;
    error = message = "";
    try {
      if (action === "export") {
        if (await api.exportLightings(saved)) message = t("devices.presets.exported");
      } else if (action === "preview") {
        pending = null;
        const batch = await api.previewLightings(model);
        if (!batch) return;
        if (batch.keyboard !== saved.keyboard || (batch.keyboard === "logitech" && batch.presets.some((p) => !compatible?.(p.look)))) {
          error = t("devices.presets.incompatible");
          return;
        }
        pending = batch;
      } else if (pending) {
        const updated = await api.importLightings(model, pending);
        onimport(updated);
        pending = null;
        message = t("devices.presets.imported");
      }
    } catch (e) {
      error = action === "preview" ? t("devices.presets.invalid", { reason: errorText(e) }) : errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="row wrap">
  <button disabled={disabled || busy || !!pending || !saved.presets.length} onclick={() => transfer("export")}>{t("devices.presets.export")}</button>
  <button disabled={disabled || busy || !!pending} onclick={() => transfer("preview")}>{t("devices.presets.import")}</button>
  {#if message}<span class="small muted" role="status">{message}</span>{/if}
</div>
{#if pending}
  <section class="preview col" aria-label={t("devices.presets.preview")}>
    <strong>{t("devices.presets.preview")} · {pending.presets.length}</strong>
    <ul>
      {#each preview as preset (preset.name)}
        {@const details = previewDetails("look" in preset ? preset.look : preset.lighting)}
        <li class="row wrap">
          <span class="strip" aria-hidden="true">
            {#each details.colors as color, i (i)}<span style:background={color} title={color}></span>{/each}
          </span>
          <b>{preset.name}</b>
          <span class="small muted">{details.label}</span>
        </li>
      {/each}
    </ul>
    <div class="row wrap">
      <button class="primary" disabled={disabled || busy} onclick={() => transfer("save")}>{t("devices.presets.confirm")}</button>
      <button disabled={busy} onclick={() => { pending = null; error = ""; }}>{t("dialogs.cancel")}</button>
    </div>
  </section>
{/if}
{#if error}<div role="alert" class="notice error">{error}</div>{/if}

<style>
  .preview {
    padding: 14px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    border-radius: var(--radius-sm);
    gap: 12px;
  }
  ul { margin: 0; padding: 0; max-height: 16rem; overflow: auto; }
  li { padding: 9px 0; border-top: 1px solid var(--line); overflow-wrap: anywhere; }
  .strip { width: 88px; height: 16px; border-radius: 4px; overflow: hidden; display: flex; }
  .strip span { flex: 1; }
  .error { overflow-wrap: anywhere; }
</style>
