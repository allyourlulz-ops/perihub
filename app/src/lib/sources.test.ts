import { describe, expect, it } from "vitest";
import notices from "../../../THIRD-PARTY-NOTICES.md?raw";
import { creditCode, creditGroups } from "./credits";
import raw from "./sources.json";
import { codeLabel, docName, family, isCopyleft, supportFamilies } from "./sources";

interface RawSource {
  credit: string;
  name: string;
  link: string;
  license: string;
  code: "reused" | "clean-room";
  note: string;
}

interface RawFamily {
  id: string;
  title: string;
  docs: string[];
  uses: { source: string; code?: "reused" | "clean-room"; note?: string }[];
}

const data = raw as unknown as { about: string; sources: Record<string, RawSource>; families: RawFamily[] };
const allCredits = creditGroups.flatMap((group) =>
  group.credits.map((credit) => ({ groupId: group.id, credit, code: creditCode(group.id, credit) })),
);

describe("sources", () => {
  it("gives every hardware source a credit, license, code use and notice", () => {
    for (const [key, source] of Object.entries(data.sources)) {
      expect(source.name.trim(), key).not.toBe("");
      expect(source.note.trim(), key).not.toBe("");
      expect(source.link, key).toMatch(/^https:\/\//);
      expect(source.license.trim(), key).not.toBe("");
      expect(["reused", "clean-room"], key).toContain(source.code);
      const found = allCredits.find((entry) => entry.credit.name === source.credit);
      expect(found?.credit.name, key).toBe(source.credit);
      expect(source.link, key).toBe(found!.credit.link);
      expect(source.license, key).toBe(found!.credit.license);
      expect(source.code, key).toBe(found!.code);
      expect(notices, source.credit).toContain(source.link);
    }
  });

  it("covers every credited hardware project and every family uses known sources", () => {
    const nonHardware = new Set(["Phosphor Icons", "USBPcap"]);
    for (const { credit } of allCredits) {
      if (nonHardware.has(credit.name)) continue;
      expect(
        Object.values(data.sources).some((source) => source.credit === credit.name),
        credit.name,
      ).toBe(true);
    }
    const familyIds = new Set<string>();
    for (const entry of data.families) {
      expect(entry.id, entry.id).toMatch(/^[a-z0-9-]+$/);
      expect(familyIds.has(entry.id), entry.id).toBe(false);
      familyIds.add(entry.id);
      expect(entry.title.trim(), entry.id).not.toBe("");
      expect(entry.docs.length, entry.id).toBeGreaterThan(0);
      for (const doc of entry.docs) expect(doc, entry.id).toMatch(/^docs\/protocols\/[a-z0-9-]+\.md$/);
      expect(entry.uses.length, entry.id).toBeGreaterThan(0);
      for (const use of entry.uses) expect(data.sources[use.source], `${entry.id}: ${use.source}`).toBeDefined();
    }
    expect(supportFamilies.map((entry) => entry.id)).toEqual(data.families.map((entry) => entry.id));
    for (const entry of supportFamilies) expect(entry.uses.length, entry.id).toBeGreaterThan(0);
  });

  it("keeps every GPL or AGPL source clean-room and says no code was copied", () => {
    for (const { groupId, credit, code } of allCredits) {
      if (!isCopyleft(credit.license)) continue;
      if (groupId === "runtime") {
        expect(code, credit.name).toBe("runtime");
        continue;
      }
      expect(code, credit.name).toBe("clean-room");
      expect(credit.notes.join(" "), credit.name).toContain("No code was copied.");
    }
    for (const entry of supportFamilies) {
      for (const use of entry.uses) {
        if (!isCopyleft(use.license)) continue;
        expect(use.code, `${entry.id}: ${use.name}`).toBe("clean-room");
        expect(`${use.note} ${use.creditNotes.join(" ")}`, `${entry.id}: ${use.name}`).toContain("No code was copied.");
      }
    }
  });

  it("exposes the support families the device pages ask for", () => {
    for (const id of [
      "apex",
      "logitech-onboard",
      "logitech-direct",
      "lightspeed",
      "bolt",
      "unifying",
      "g300",
      "corsair-mouse",
      "corsair-keyboard",
      "corsair-receiver",
      "litra",
      "qmk",
      "openmouse",
    ]) {
      expect(family(id)?.title, id).toBeTruthy();
    }
    expect(family(null)).toBeUndefined();
    expect(family("not-a-family")).toBeUndefined();
  });

  it("labels code use and protocol note names", () => {
    expect(codeLabel("reused")).toBe("Code reused");
    expect(codeLabel("clean-room")).toBe("Clean-room");
    expect(codeLabel("runtime")).toBe("Downloaded, not shipped");
    expect(docName("docs/protocols/razer-mice.md")).toBe("razer-mice");
  });
});
