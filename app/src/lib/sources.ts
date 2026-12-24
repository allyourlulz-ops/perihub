// Where PeriHub's hardware support comes from: the sources behind each support family, their
// licenses, whether their code was reused or reimplemented clean-room, and the protocol notes.
// The data lives in sources.json next to this file; credits.ts holds the full credits and
// THIRD-PARTY-NOTICES.md the license texts (sources.test.ts keeps all three in step).

import data from "./sources.json";
import { creditCode, creditGroups, type CodeUse, type Credit } from "./credits";
import { t } from "./i18n/index.svelte";

interface RawSource {
  credit: string;
  name: string;
  link: string;
  license: string;
  code: CodeUse;
  note: string;
}

interface RawUse {
  source: string;
  code?: CodeUse;
  note?: string;
}

interface RawFamily {
  id: string;
  title: string;
  docs: string[];
  uses: RawUse[];
}

interface RawData {
  about: string;
  sources: Record<string, RawSource>;
  families: RawFamily[];
}

const raw = data as unknown as RawData;

/** A source as used by one support family, with its credit details resolved. */
export interface SourceUse {
  key: string;
  /** The credit's name: the project and, for one project with several roles, which role. */
  name: string;
  project: string;
  link: string;
  license: string;
  code: CodeUse;
  note: string;
  creditNotes: string[];
}

/** A family of devices and the sources its support was built from. */
export interface SupportFamily {
  id: string;
  title: string;
  docs: string[];
  uses: SourceUse[];
}

const creditByName = new Map<string, { credit: Credit; code: CodeUse | "runtime" }>();
for (const group of creditGroups) {
  for (const credit of group.credits) {
    creditByName.set(credit.name, { credit, code: creditCode(group.id, credit) });
  }
}

function resolve(use: RawUse): SourceUse | null {
  const source = raw.sources[use.source];
  if (!source) return null;
  const found = creditByName.get(source.credit);
  return {
    key: use.source,
    name: found?.credit.name ?? source.name,
    project: source.name,
    link: found?.credit.link ?? source.link,
    license: found?.credit.license ?? source.license,
    code: use.code ?? source.code,
    note: use.note ?? source.note,
    creditNotes: found?.credit.notes ?? [],
  };
}

/** Every support family in the order of the catalogue, with its sources resolved. */
export const supportFamilies: SupportFamily[] = raw.families.map((family) => ({
  id: family.id,
  title: family.title,
  docs: family.docs,
  uses: family.uses.map(resolve).filter((use): use is SourceUse => use !== null),
}));

/** The sources of one support family, or undefined for a family not listed. */
export function family(id: string | null | undefined): SupportFamily | undefined {
  if (!id) return undefined;
  return supportFamilies.find((f) => f.id === id);
}

/** Whether a license is one of the copyleft licenses whose code must stay out of MIT PeriHub. */
export function isCopyleft(license: string): boolean {
  return /GPL/i.test(license);
}

/** The short label of a code use, in the interface's language. */
export function codeLabel(code: CodeUse | "runtime"): string {
  switch (code) {
    case "reused":
      return t("sources.code.reused");
    case "clean-room":
      return t("sources.code.cleanRoom");
    case "runtime":
      return t("sources.code.runtime");
  }
}

/** The file name of a protocol note, e.g. "razer-mice.md" from "docs/protocols/razer-mice.md". */
export function docName(doc: string): string {
  return doc.replace(/^docs\/protocols\//, "").replace(/\.md$/, "");
}
