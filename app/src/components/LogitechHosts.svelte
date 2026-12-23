<script lang="ts">
  // Easy-Switch computers of a Logitech device (0x1814 and 0x1815 HostsInfo): switch to another computer, and
  // rename a paired slot where the device allows it. Switching takes the device away from this computer.
  import { api, errorText, type LogitechLive } from "../lib/api";
  import { acceptNoWarranty, noWarrantyAccepted } from "../lib/noWarranty";
  import { readOnly } from "../lib/readOnly.svelte";
  import { t } from "../lib/i18n/index.svelte";
  import NoWarranty from "./NoWarranty.svelte";

  interface Props {
    receiverId: number;
    slot: number;
    name: string;
    live: LogitechLive;
    open: boolean;
    easySwitch?: { hosts: number; current: number } | null;
    changed: () => Promise<void>;
  }

  let { receiverId, slot, name, live, open, easySwitch = null, changed }: Props = $props();

  const hosts = $derived(live.hosts ?? null);
  const count = $derived(hosts?.slots.length ?? easySwitch?.hosts ?? 0);
  const current = $derived(hosts?.current ?? easySwitch?.current ?? null);
  const canChange = $derived(!!live.hosts_changeable && open);
  const indexes = $derived(Array.from({ length: count }, (_, index) => index));
  const warrantyKey = $derived(`hosts:${name}`);

  let busy = $state<string | null>(null);
  let error = $state<string | null>(null);
  let message = $state<string | null>(null);
  let pending = $state<(() => void) | null>(null);
  let understood = $state(false);
  let drafts = $state<Record<number, string>>({});

  async function run(label: string, task: () => Promise<void>, done: string) {
    busy = label;
    error = message = null;
    try {
      await task();
      message = done;
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = null;
    }
    await changed();
  }

  function guarded(task: () => void) {
    if (busy || readOnly.on || !canChange) return;
    if (noWarrantyAccepted(warrantyKey)) task();
    else pending = task;
  }

  function confirm() {
    const p = pending;
    pending = null;
    understood = false;
    acceptNoWarranty(warrantyKey);
    if (!readOnly.on && canChange) p?.();
  }

  function switchTo(index: number) {
    guarded(() =>
      run(
        t("devices.hosts.switching", { host: index + 1 }),
        () => api.logitechSwitchHost(receiverId, slot, index),
        t("devices.hosts.switched", { host: index + 1 }),
      ),
    );
  }

  function rename(index: number) {
    const value = (drafts[index] ?? "").trim();
    if (!value) return;
    guarded(() => {
      const next = { ...drafts };
      delete next[index];
      drafts = next;
      void run(
        t("devices.hosts.renaming"),
        () => api.logitechRenameHost(receiverId, slot, index, value),
        t("devices.hosts.renamed"),
      );
    });
  }
</script>

{#if count > 0}
  <section class="card">
    <h2>Easy-Switch</h2>
    <p class="small muted">{t("devices.hosts.note")}</p>
    {#if !open}
      <p class="muted">{t("devices.hosts.asleep", { name })}</p>
    {:else if !canChange}
      <p class="small muted">{t("devices.hosts.readOnly")}</p>
    {/if}
    <div class="hosts col">
      {#each indexes as index (index)}
        {@const slotInfo = hosts?.slots.find((s) => s.index === index)}
        {@const paired = slotInfo?.paired ?? true}
        <div class="row host">
          <span class="host-label">
            {t("devices.hosts.channel", { n: index + 1 })}
            {#if index === current}<span class="muted">· {t("devices.hosts.current")}</span>{/if}
          </span>
          {#if slotInfo?.name}<span>{slotInfo.name}</span>{/if}
          {#if slotInfo?.os}<span class="small muted">{slotInfo.os.kind} {slotInfo.os.major}.{slotInfo.os.minor}</span>{/if}
          {#if slotInfo && !paired}<span class="small muted">{t("devices.hosts.empty")}</span>{/if}
          {#if canChange && index !== current}
            <button class="tiny" disabled={!!busy} onclick={() => switchTo(index)}>{t("devices.hosts.switch")}</button>
          {/if}
          {#if canChange && hosts?.can_rename && paired && slotInfo}
            <input
              type="text"
              class="host-name"
              maxlength={slotInfo.name_max_len}
              placeholder={slotInfo.name ?? t("devices.hosts.namePlaceholder")}
              value={drafts[index] ?? slotInfo.name ?? ""}
              oninput={(e) => (drafts = { ...drafts, [index]: (e.currentTarget as HTMLInputElement).value })}
              aria-label={t("devices.hosts.nameLabel", { n: index + 1 })}
            />
            <button class="tiny" disabled={!!busy || !(drafts[index] ?? "").trim()} onclick={() => rename(index)}>
              {t("devices.hosts.rename")}
            </button>
          {/if}
        </div>
      {/each}
    </div>
    {#if !hosts && canChange}
      <p class="small muted">{t("devices.hosts.noDetails")}</p>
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
{/if}

<style>
  .hosts { gap: 8px; }
  .host { gap: 10px; flex-wrap: wrap; align-items: center; }
  .host-label { min-width: 90px; font-weight: 600; }
  .host-name { width: 150px; }
  .saved { color: var(--ok); }
  .ask { gap: 10px; margin-top: 12px; }
  .end { justify-content: flex-end; gap: 8px; margin-top: 10px; }
  p { margin: 0 0 10px; }
</style>
