<script lang="ts">
  // The Sources and licenses view: for every support family, where its support came from, the
  // license, whether the code was reused or reimplemented clean-room, and links to the protocol notes.
  // Esc or Close closes it and focus goes back to what opened it.
  import { onMount } from "svelte";
  import { api, errorText } from "../lib/api";
  import { t } from "../lib/i18n/index.svelte";
  import { NOT_AFFILIATED, NOTICES_FILE, OWN_LICENSE } from "../lib/credits";
  import { codeLabel, docName, supportFamilies } from "../lib/sources";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  let dialog: HTMLDivElement | undefined = $state();
  let closeButton: HTMLButtonElement | undefined = $state();
  let error = $state<string | null>(null);

  async function open(doc: string) {
    error = null;
    try {
      await api.openProtocolNote(doc);
    } catch (e) {
      error = t("sources.openFailed", { error: errorText(e) });
    }
  }

  onMount(() => {
    const opener = document.activeElement;
    closeButton?.focus();
    return () => {
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus();
    };
  });

  function keydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      onclose();
    } else if (e.key === "Tab" && dialog) {
      // Keep Tab inside the dialog while it is open.
      const items = [...dialog.querySelectorAll<HTMLElement>("button, [tabindex='0']")];
      const first = items[0];
      const last = items[items.length - 1];
      const active = document.activeElement;
      if (!items.length || !dialog.contains(active)) {
        e.preventDefault();
        first?.focus();
      } else if (e.shiftKey && active === first) {
        e.preventDefault();
        last?.focus();
      } else if (!e.shiftKey && active === last) {
        e.preventDefault();
        first?.focus();
      }
    }
  }
</script>

<svelte:window onkeydown={keydown} />

<!-- The backdrop closes it with a click; the keyboard has Esc and the Close button. -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="sources-title" bind:this={dialog}>
    <div class="row head">
      <h2 id="sources-title" class="grow">{t("sources.title")}</h2>
      <button bind:this={closeButton} onclick={onclose}>{t("dialogs.close")}</button>
    </div>

    <!-- Focusable so the keyboard can scroll it. -->
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div class="body col" role="region" aria-label={t("sources.region")} tabindex="0">
      <p class="small">{t("sources.mit")}</p>
      <p class="muted small">{t("sources.intro", { notices: NOTICES_FILE() })}</p>
      {#if error}<div class="notice error small" role="alert">{error}</div>{/if}

      {#each supportFamilies as family (family.id)}
        <section class="col" aria-labelledby="source-family-{family.id}">
          <h3 id="source-family-{family.id}">{family.title}</h3>
          <div class="row wrap docs">
            {#each family.docs as doc (doc)}
              <button type="button" class="tiny" onclick={() => open(doc)}>
                {t("sources.protocolNote", { name: docName(doc) })}
              </button>
            {/each}
          </div>
          <ul class="list">
            {#each family.uses as use (use.key + ":" + use.code)}
              <li class="col">
                <div class="row wrap name">
                  <b>{use.name}</b>
                  <span class="chip">{use.license}</span>
                  <span class="chip" class:clean={use.code === "clean-room"}>{codeLabel(use.code)}</span>
                </div>
                <code class="link small">{use.link}</code>
                <p class="small">{use.note}</p>
              </li>
            {/each}
          </ul>
        </section>
      {/each}

      <p class="muted small">{OWN_LICENSE()} {NOT_AFFILIATED()}</p>
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 50;
    display: grid;
    place-items: center;
    padding: 24px;
    background: var(--scrim);
    backdrop-filter: blur(3px);
  }

  .dialog {
    display: flex;
    flex-direction: column;
    gap: 12px;
    width: min(760px, 100%);
    max-height: 100%;
    min-height: 0;
    padding: 24px;
    border-radius: 14px;
    background: var(--panel);
    border: 1px solid var(--line-strong);
    box-shadow: var(--shadow-modal);
  }

  .head {
    flex: none;
  }

  .body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    gap: 20px;
    padding-right: 6px;
    border-radius: var(--radius-sm);
  }

  .body:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  section {
    gap: 8px;
  }

  .docs {
    gap: 6px;
  }

  .list {
    list-style: none;
    margin: 0;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: 10px;
  }

  .list li {
    gap: 4px;
    padding: 12px 14px;
    border-bottom: 1px solid var(--line);
  }

  .list li:last-child {
    border-bottom: none;
  }

  .name {
    gap: 8px;
  }

  .chip {
    white-space: normal;
    font-weight: 500;
  }

  .chip.clean {
    border-color: var(--line-strong);
    color: var(--accent-2);
  }

  .link {
    align-self: flex-start;
    color: var(--accent-2);
    overflow-wrap: anywhere;
    user-select: all;
  }
</style>
