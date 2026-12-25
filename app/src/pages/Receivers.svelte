<script lang="ts">
  // Fork addition: the Receivers page lists what is paired with each Unifying, Nano and Logi Bolt receiver.
  // It only reads; no pairing or unpairing commands are sent to the receiver.
  import { onMount } from "svelte";
  import { api, errorText, type ReceiversPairing } from "../lib/api";
  import { t } from "../lib/i18n/index.svelte";
  import Section from "../components/Section.svelte";
  import DeviceSources from "../components/DeviceSources.svelte";

  const hex = (n: number) => n.toString(16).padStart(4, "0");

  let data = $state<ReceiversPairing | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);

  async function load() {
    loading = true;
    error = null;
    try {
      data = await api.receiversPairing();
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    void load();
  });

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
<div class="notice info">{t("receivers.experimental")}</div>

<div class="col gap">
  {#if error}<div class="notice error" role="alert">{error}</div>{/if}

  <div class="row">
    <button disabled={loading} onclick={load}>{loading ? t("receivers.reading") : t("receivers.refresh")}</button>
  </div>

  {#if data}
    {#if data.receivers.length === 0}
      <p class="muted">{t("receivers.none")}</p>
    {/if}
    {#each data.refused as r (r)}<div class="notice warn">{r}</div>{/each}
    {#each data.receivers as r (r.product_id)}
      <Section title={`${r.name} (046d:${hex(r.product_id)})`} meta={r.serial ? t("receivers.serial", { serial: r.serial }) : undefined}>
        <p class="small muted">
          {t("receivers.slots", { paired: r.paired ?? "?", count: r.slot_count })}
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
              </tr>
            {/each}
          </tbody>
        </table>
        {#each r.errors as e (e)}<p class="small muted">{e}</p>{/each}
      </Section>
    {/each}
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
