<script lang="ts">
  // Fork addition: the Receivers page, PeriHub's replacement for Logitech's Unifying Software. It lists what is paired
  // with each Unifying, Nano and Logi Bolt receiver (reads only), and pairs or unpairs a device when asked: the
  // receiver's own HID++ 1.0 registers (perihub-core hidpp/pairing.rs, ported from OpenLogi). Nothing here is tried on
  // hardware by the fork yet, so the page says it is experimental and asks for the No warranty box first.
  import { onDestroy, onMount } from "svelte";
  import { api, errorText, type Discovered, type PairingEvent, type ReceiversPairing } from "../lib/api";
  import { t } from "../lib/i18n/index.svelte";
  import { acceptNoWarranty, noWarrantyAccepted } from "../lib/noWarranty";
  import { readOnly } from "../lib/readOnly.svelte";
  import ConfirmButton from "../components/ConfirmButton.svelte";
  import NoWarranty from "../components/NoWarranty.svelte";
  import Section from "../components/Section.svelte";
  import DeviceSources from "../components/DeviceSources.svelte";

  const WARRANTY = "receivers:pairing";
  const hex = (n: number) => n.toString(16).padStart(4, "0");

  let data = $state<ReceiversPairing | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let message = $state<string | null>(null);
  /** The receiver a session runs on, and what it reported last. */
  let session = $state<number | null>(null);
  let step = $state<PairingEvent | null>(null);
  let found = $state<Discovered[]>([]);
  let pending = $state<(() => void) | null>(null);
  let understood = $state(false);
  let unlisten: (() => void) | null = null;

  async function load() {
    loading = true;
    error = null;
    try {
      data = await api.receiversPairing();
      session = data.session;
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }

  onMount(async () => {
    unlisten = await api.onPairing(({ product_id, event }) => {
      session = product_id;
      step = event;
      if (event.state === "found") found = [...found, event.device];
      if (event.state === "paired" || event.state === "failed") {
        session = null;
        found = [];
        message = event.state === "paired" ? t("receivers.paired", { slot: event.slot }) : null;
        if (event.state === "failed") error = failure(event.error);
        void load();
      }
    });
    await load();
  });
  onDestroy(() => unlisten?.());

  function failure(e: { kind: string; code?: number | string }): string {
    switch (e.kind) {
      case "timeout":
        return t("receivers.error.timeout");
      case "receiver_full":
        return t("receivers.error.full");
      case "lock_not_opened":
        return t("receivers.error.lock");
      case "cancelled":
        return t("receivers.error.cancelled");
      default:
        return t("receivers.error.generic", { detail: `${e.kind}${e.code !== undefined ? ` ${e.code}` : ""}` });
    }
  }

  function guarded(task: () => void) {
    if (readOnly.on) return;
    if (noWarrantyAccepted(WARRANTY)) task();
    else pending = task;
  }

  function confirm() {
    const p = pending;
    pending = null;
    understood = false;
    acceptNoWarranty(WARRANTY);
    p?.();
  }

  function pair(productId: number) {
    guarded(async () => {
      error = message = null;
      found = [];
      step = null;
      try {
        await api.receiverPairStart(productId);
        session = productId;
      } catch (e) {
        error = errorText(e);
      }
    });
  }

  async function pick(device: Discovered) {
    try {
      await api.receiverPairSelect(device);
    } catch (e) {
      error = errorText(e);
    }
  }

  function unpair(productId: number, slot: number) {
    guarded(async () => {
      error = message = null;
      try {
        await api.receiverUnpair(productId, slot);
        message = t("receivers.unpaired", { slot });
      } catch (e) {
        error = errorText(e);
      }
      await load();
    });
  }

  function presenceName(p: string): string {
    if (p === "online") return t("receivers.presence.online");
    if (p === "asleep") return t("receivers.presence.asleep");
    if (p === "empty") return t("receivers.presence.empty");
    return t("receivers.presence.unknown");
  }

  function kindName(kind: number | null): string {
    const names: Record<number, string> = {
      1: t("receivers.kind.keyboard"),
      2: t("receivers.kind.mouse"),
      3: t("receivers.kind.numpad"),
      4: t("receivers.kind.presenter"),
      8: t("receivers.kind.trackball"),
      9: t("receivers.kind.touchpad"),
    };
    return kind !== null ? (names[kind] ?? t("receivers.kind.generic")) : "";
  }
</script>

<header class="page-head">
  <h1>{t("receivers.title")}</h1>
</header>

<p class="lead">{t("receivers.lead")}</p>
<div class="notice warn">{t("receivers.experimental")}</div>

<div class="col gap">
  {#if error}<div class="notice error" role="alert">{error}</div>{/if}
  {#if message}<div class="notice ok">{message}</div>{/if}
  {#if pending}
    <div class="card col">
      <NoWarranty device={t("receivers.warrantyDevice")} bind:accepted={understood} />
      <div class="row end">
        <button onclick={() => ((pending = null), (understood = false))}>{t("receivers.cancel")}</button>
        <button class="primary" disabled={!understood || readOnly.on} onclick={confirm}>{t("receivers.goOn")}</button>
      </div>
    </div>
  {/if}

  <div class="row">
    <button disabled={loading || session !== null} onclick={load}>{loading ? t("receivers.reading") : t("receivers.refresh")}</button>
  </div>

  {#if data}
    {#if data.receivers.length === 0 && session === null}
      <p class="muted">{t("receivers.none")}</p>
    {/if}
    {#each data.refused as r (r)}<div class="notice warn">{r}</div>{/each}
    {#each data.receivers as r (r.product_id)}
      <Section title={`${r.name} (046d:${hex(r.product_id)})`} meta={r.serial ? t("receivers.serial", { serial: r.serial }) : undefined}>
        <p class="small muted">
          {t("receivers.slots", { paired: r.paired ?? "?", count: r.slot_count })}
          {#if r.family === "nano"} {t("receivers.nanoNote")}{/if}
        </p>
        <DeviceSources family={r.family === "bolt" ? "bolt" : "unifying"} />
        <table class="slots">
          <tbody>
            {#each r.slots as s (s.slot)}
              <tr>
                <th scope="row">{t("receivers.slot", { slot: s.slot })}</th>
                <td>{s.name ?? t("receivers.unknownDevice")}</td>
                <td class="muted">{kindName(s.kind)}{#if s.wireless_id !== null} · {hex(s.wireless_id)}{/if}</td>
                <td>{presenceName(s.presence)}</td>
                <td>
                  {#if r.can_unpair}
                    <ConfirmButton class="tiny" disabled={readOnly.on || session !== null} onconfirm={() => unpair(r.product_id, s.slot)}>
                      {t("receivers.unpair")}
                    </ConfirmButton>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
        {#each r.errors as e (e)}<p class="small muted">{e}</p>{/each}
        <div class="row">
          <button class="primary" disabled={readOnly.on || session !== null} onclick={() => pair(r.product_id)}>
            {t("receivers.pairNew")}
          </button>
        </div>
      </Section>
    {/each}
  {/if}

  {#if session !== null}
    <div class="card col" role="status">
      {#if step === null || step.state === "searching" || step.state === "found"}
        <p>{t(session === 0xc548 ? "receivers.bolt.searching" : "receivers.searching")}</p>
      {:else if step.state === "passkey"}
        {#if step.clicks}
          <p>{t("receivers.bolt.clicks")}</p>
          <p><b>{step.clicks.map((c) => (c === "left" ? t("receivers.bolt.left") : t("receivers.bolt.right"))).join(" · ")}</b></p>
        {:else}
          <p>{t("receivers.bolt.type", { digits: step.digits })}</p>
        {/if}
      {/if}
      {#each found as d (d.address.join(":"))}
        <div class="row">
          <span class="grow">{d.name} ({kindName(d.kind)})</span>
          <button class="tiny" onclick={() => pick(d)}>{t("receivers.bolt.pair")}</button>
        </div>
      {/each}
      <div class="row"><button onclick={() => api.receiverPairCancel()}>{t("receivers.cancel")}</button></div>
    </div>
  {/if}
</div>

<style>
  .slots th {
    text-align: left;
    padding-right: 1em;
    font-weight: 500;
  }
  .slots td {
    padding: 0.25em 1em 0.25em 0;
  }
</style>
