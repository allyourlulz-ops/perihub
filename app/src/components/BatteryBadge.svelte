<script lang="ts">
  // A device's battery in the sidebar: the percentage, with a bolt while it charges and a warning
  // mark below 16% when it is not charging. The same reading the tray shows.
  import { t } from "../lib/i18n/index.svelte";
  import type { DeviceBattery } from "../lib/api";

  interface Props {
    battery: DeviceBattery;
  }

  let { battery }: Props = $props();
  const low = $derived(battery.percent <= 15 && !battery.charging);
  const label = $derived(
    battery.charging
      ? t("shell.battery.charging", { percent: battery.percent })
      : low
        ? t("shell.battery.low", { percent: battery.percent })
        : t("shell.battery.title", { percent: battery.percent }),
  );
</script>

<span class="battery" class:low class:charging={battery.charging} role="img" aria-label={label} title={label}>
  {#if battery.charging}
    <svg viewBox="0 0 16 16" width="12" height="12" fill="currentColor" aria-hidden="true">
      <path d="M9.3 1.5 3.2 9h4.1l-.6 5.5L12.8 7H8.5z" />
    </svg>
  {:else if low}
    <svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.5"
      stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M8 2.3 14.2 13.2H1.8z" />
      <path d="M8 6.6v2.9" />
      <path d="M8 11.3h.01" />
    </svg>
  {/if}
  <span>{t("shell.battery.level", { percent: battery.percent })}</span>
</span>

<style>
  .battery {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    font-size: 12px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    color: var(--muted);
    white-space: nowrap;
  }

  .battery.low {
    color: var(--warn);
  }

  .battery.charging svg {
    color: var(--accent);
  }

  .battery svg {
    flex: none;
  }
</style>
