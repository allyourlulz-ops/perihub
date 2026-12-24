<script lang="ts">
  // On a device page: where PeriHub's support for this family comes from, its license, whether the
  // code was reused or reimplemented clean-room, and links to the protocol notes.
  import { api, errorText } from "../lib/api";
  import { t } from "../lib/i18n/index.svelte";
  import { codeLabel, docName, family as familyOf } from "../lib/sources";

  interface Props {
    family: string | null | undefined;
  }

  let { family: id }: Props = $props();
  const info = $derived(familyOf(id));
  let error = $state<string | null>(null);

  async function open(doc: string) {
    error = null;
    try {
      await api.openProtocolNote(doc);
    } catch (e) {
      error = t("sources.openFailed", { error: errorText(e) });
    }
  }
</script>

{#if info && info.uses.length > 0}
  <section class="device-sources" aria-label={t("sources.title")}>
    <div class="row wrap sources-row">
      <b class="small">{t("sources.title")}</b>
      <span class="muted small">{t("sources.from")}</span>
      {#each info.uses as use (use.key + ":" + use.code)}
        <span class="use small">
          <span>{use.name}</span>
          <span class="muted">{use.license}</span>
          <span class="chip" class:clean={use.code === "clean-room"}>{codeLabel(use.code)}</span>
        </span>
      {/each}
      {#each info.docs as doc (doc)}
        <button type="button" class="tiny ghost" onclick={() => open(doc)}>
          {t("sources.protocolNote", { name: docName(doc) })}
        </button>
      {/each}
    </div>
    {#if error}<p class="small error" role="alert">{error}</p>{/if}
  </section>
{/if}

<style>
  .device-sources {
    margin-bottom: var(--space-4);
    padding: 8px 12px;
    border: 1px solid var(--line);
    border-radius: var(--radius-sm);
    background: var(--panel);
  }

  .sources-row {
    align-items: center;
    gap: 6px 10px;
  }

  .use {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 5px;
  }

  .chip.clean {
    border-color: var(--line-strong);
    color: var(--accent-2);
  }

  .error {
    margin-top: 6px;
  }
</style>
