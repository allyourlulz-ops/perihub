import { models } from "../../../site/catalog-index.json";
import openrgbTsv from "../../../crates/perihub-core/data/openrgb-mice-keyboards.tsv?raw";
import { t } from "./i18n/index.svelte";

export type Level = "supported" | "experimental" | "read_only" | "by_memory_format" | "recognized";

export interface DeviceModel {
  name: string;
  closed?: boolean;
  aliases?: string[];
  kind: "mouse" | "keyboard" | "receiver";
  level: Level;
}

export interface DeviceBrand {
  brand: string;
  models: DeviceModel[];
}

/** From the most to the least supported. */
/** From the most to the least supported. The words are getters, so that they follow the language. */
export const LEVELS: { level: Level; label: string; note: string }[] = [
  {
    level: "supported",
    get label() {
      return t("shell.level.supported.label");
    },
    get note() {
      return t("shell.level.supported.note");
    },
  },
  {
    level: "experimental",
    get label() {
      return t("shell.level.experimental.label");
    },
    get note() {
      return t("shell.level.experimental.note");
    },
  },
  {
    level: "read_only",
    get label() {
      return t("shell.level.read_only.label");
    },
    get note() {
      return t("shell.level.read_only.note");
    },
  },
  {
    level: "by_memory_format",
    get label() {
      return t("shell.level.by_memory_format.label");
    },
    get note() {
      return t("shell.level.by_memory_format.note");
    },
  },
  {
    level: "recognized",
    get label() {
      return t("shell.level.recognized.label");
    },
    get note() {
      return t("shell.level.recognized.note");
    },
  },
];

export const brands: DeviceBrand[] = [];
type Revision = { brand: string; name: string; level: string; linux: { kind: string } };
const revisions = new Map<string, Revision[]>();
const knownIds = new Set<string>();
const knownNames = new Set<string>();
for (const { brand, name, kind, level, variants, aliases } of models) {
  let group = brands.find((b) => b.brand === brand);
  if (!group) {
    group = { brand, models: [] };
    brands.push(group);
  }
  group.models.push({ name, kind: kind as DeviceModel["kind"], level: level as Level, aliases });
  knownNames.add(`${brand.toLowerCase()}\0${name.toLowerCase()}`);
  for (const variant of variants) {
    const ids = [...variant.usb_ids];
    if ("wireless_id" in variant) ids.push(variant.wireless_id);
    if ("bluetooth_id" in variant) ids.push(variant.bluetooth_id);
    const keys = new Set(ids.filter((id): id is string => !!id)
      .flatMap((id) => [id.replace(":", ""), id.slice(-4)]));
    for (const id of ids.filter((id): id is string => !!id)) knownIds.add(id.toLowerCase());
    for (const key of keys) {
      const entries = revisions.get(key) ?? [];
      entries.push({ brand, name, level: variant.level, linux: variant.linux });
      revisions.set(key, entries);
    }
  }
}

type OpenRgbRow = { brand: string; name: string; kind: DeviceModel["kind"]; usbIds: string[] };

/** The mice and keyboards OpenRGB recognizes, from its clean-room facts. Only facts are kept:
 * names, types and USB ids, with no code from OpenRGB (GPL-2.0-or-later). */
function openRgbRows(text: string): OpenRgbRow[] {
  const rows: OpenRgbRow[] = [];
  for (const line of text.split(/\r?\n/)) {
    if (!line || line.startsWith("kind\t")) continue;
    const [kind, brand, name, usb] = line.split("\t");
    if ((kind !== "mouse" && kind !== "keyboard") || !brand || !name || !usb) continue;
    const usbIds = usb.split(",").map((id) => id.trim().toLowerCase())
      .filter((id) => /^[0-9a-f]{4}:[0-9a-f]{4}$/.test(id));
    if (usbIds.length) rows.push({ brand, name, kind, usbIds });
  }
  return rows;
}

for (const row of openRgbRows(openrgbTsv)) {
  const key = `${row.brand.toLowerCase()}\0${row.name.toLowerCase()}`;
  const missing = row.usbIds.filter((id) => !knownIds.has(id));
  if (!missing.length) continue;
  if (!knownNames.has(key)) {
    let group = brands.find((b) => b.brand === row.brand);
    if (!group) {
      group = { brand: row.brand, models: [] };
      brands.push(group);
    }
    group.models.push({ name: row.name, kind: row.kind, level: "recognized" });
    knownNames.add(key);
  }
  for (const id of missing) {
    knownIds.add(id);
    const keys = [id.replace(":", ""), id.slice(-4)];
    for (const lookup of keys) {
      const entries = revisions.get(lookup) ?? [];
      entries.push({ brand: row.brand, name: row.name, level: "recognized", linux: { kind: "closed" } });
      revisions.set(lookup, entries);
    }
  }
}

export function hardwareMatches(normalizedId: string) {
  return revisions.get(normalizedId) ?? [];
}

/** The models of a brand at each level that has any, most supported first. */
export function byLevel(models: DeviceModel[]) {
  return LEVELS.map((l) => ({ ...l, models: models.filter((m) => m.level === l.level) })).filter(
    (l) => l.models.length > 0,
  );
}
