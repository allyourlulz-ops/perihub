import type { KeyboardLighting, LightsLook, UnsupportedReceiverDevice } from "./api";
import { previewFrame } from "./effects";
import { t, type MessageKey } from "./i18n/index.svelte";
import { canonicalEffect, effectName, EFFECT, keyGroups, perKeyKeys, waveDirections } from "./logitechFeatures";

type Lighting = NonNullable<UnsupportedReceiverDevice["lighting"]>;

/** Loading a preset must not drop a zone, silently flatten key colours, or select an unavailable effect. */
export function fitsEditor(look: LightsLook, lighting: Lighting): boolean {
  const zones = lighting.effects?.zones ?? [];
  if (look.zones.length !== zones.length) return false;
  for (const zone of zones) {
    const edit = look.zones.find((z) => z.zone === zone.index);
    if (!edit) return false;
    const effect = zone.effects.find((e) => canonicalEffect(e.id) === edit.effect);
    if (!effect) return false;
    if (edit.effect === EFFECT.wave && !waveDirections(effect.caps).some((d) => d.value === edit.direction)) return false;
  }
  if (!look.keys.length) return true;
  const ids = perKeyKeys(lighting);
  const colors = new Map(look.keys);
  const keysZone = zones.find((z) => z.location === 1);
  return !!keysZone && look.zones.some((z) => z.zone === keysZone.index && z.effect === EFFECT.fixed)
    && colors.size === ids.length && ids.every((id) => colors.has(id))
    && keyGroups(ids).every(({ keys }) => keys.every((key) => colors.get(key) === colors.get(keys[0])));
}

const labels: Record<KeyboardLighting["type"], MessageKey> = {
  static: "devices.lighting.static", gradient: "devices.lighting.gradient", breathing: "devices.lighting.breathing",
  color_cycle: "devices.lighting.colorCycle", wave: "devices.lighting.wave", reactive: "devices.lighting.reactive",
  hardware_rainbow: "devices.lighting.hardwareRainbow", off: "devices.lighting.off",
};

/** Still frames only: previewing must never drive the keyboard or start a reactive listener. */
export function previewDetails(lighting: KeyboardLighting | LightsLook) {
  const time = (ms: number | null) => ms ? ` · ${t("devices.lighting.seconds", { s: ms / 1000 })}` : "";
  if ("zones" in lighting) {
    const labels = lighting.zones.map((z) => effectName(z.effect) + time(z.period_ms));
    const colors = lighting.zones.flatMap((z) => {
      if (z.color) return [z.color];
      if (z.effect === EFFECT.off) return ["#000000"];
      return previewFrame({ type: "hardware_rainbow" }, 0);
    });
    colors.push(...new Set(lighting.keys.map(([, color]) => color)));
    return { label: labels.join(" / "), colors };
  }
  const period = "period_ms" in lighting ? lighting.period_ms : lighting.type === "reactive" ? lighting.fade_ms : null;
  const colors = lighting.type === "reactive" ? [lighting.base, lighting.flash] : previewFrame(lighting, (period ?? 0) / 2);
  return { label: t(labels[lighting.type]) + time(period), colors };
}
