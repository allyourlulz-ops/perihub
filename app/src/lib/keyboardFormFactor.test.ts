import { describe, expect, it } from "vitest";
import catalogue from "./devices.generated.json";
import { FORM_FACTORS, detectFormFactor, detectSize, formFactorLabel, sizeFromName, sizeFromUsages, type FormFactor } from "./keyboardFormFactor";
import { standardCaps } from "./keyboardGeometry";

/** The size of every keyboard PeriHub knows that is not full size, by model name. */
const NOT_FULL: Record<string, FormFactor> = {
  "Huntsman Mini": "60",
  "Huntsman Mini JP": "60",
  "Huntsman Mini Analog": "60",
  "Huntsman V3 Pro Mini": "60",
  "K65 RGB MINI": "60",
  "K70 PRO MINI WIRELESS": "60",
  W60: "60",
  "BlackWidow V3 Mini HyperSpeed (Wired)": "65",
  "BlackWidow V3 Mini HyperSpeed (Wireless)": "65",
  "BlackWidow V4 Mini HyperSpeed": "65",
  "BlackWidow V4 Mini HyperSpeed (wireless)": "65",
  "K65 PRO MINI": "65",
  "MX Keys Mini": "75",
  "K65 PLUS WIRELESS": "75",
  "MAKR 75": "75",
  "G316 X 75": "75",
  "BlackWidow V4 75%": "75",
  Joro: "75",
  "Apex 3 TKL": "tkl",
  "Apex 7 TKL": "tkl",
  "Apex 9 TKL": "tkl",
  "PRO X RAPID": "tkl",
  "PRO K/DA": "tkl",
  "G515 LS TKL": "tkl",
  "K55 CORE TKL RGB": "tkl",
  "K70 CORE TKL": "tkl",
  "K70 CORE TKL WIRELESS": "tkl",
  "K70 PRO TKL": "tkl",
  "K70 RGB TKL": "tkl",
  "K70 RGB TKL CS": "tkl",
  "BlackWidow Tournament Edition 2014": "tkl",
  "BlackWidow Tournament Edition Chroma": "tkl",
  "BlackWidow X Tournament Edition Chroma": "tkl",
  "BlackWidow Lite": "tkl",
  "Huntsman Tournament Edition": "tkl",
  "Huntsman V2 Tenkeyless": "tkl",
  "DeathStalker V2 Pro TKL (Wireless)": "tkl",
  "DeathStalker V2 Pro TKL (Wired)": "tkl",
  "Ornata V3 Tenkeyless": "tkl",
  "Huntsman V3 Pro TKL": "tkl",
  "BlackWidow V4 Low-profile Tenkeyless HyperSpeed (Wireless)": "tkl",
  "BlackWidow V4 Low-profile Tenkeyless HyperSpeed (Wired)": "tkl",
  "BlackWidow V4 Tenkeyless HyperSpeed (Wireless)": "tkl",
  "BlackWidow V4 Tenkeyless HyperSpeed (Wired)": "tkl",
  "Huntsman V3 HE Magnetic Tenkeyless 8KHz": "tkl",
  "BlackWidow V3 TK": "tkl",
  "G915 TKL": "tkl",
  "K60 RGB PRO TKL": "tkl",
  "Apex 9 Mini": "60",
  "Apex Pro TKL": "tkl",
  "Apex Pro TKL 2023 Wired": "tkl",
  "Apex Pro TKL 2023 Wireless": "tkl",
  "Apex Pro TKL Gen 3 Wired": "tkl",
  "Apex Pro TKL Gen 3 Wireless": "tkl",
  "HID++ 2.0 G515 LS TKL (wireless)": "tkl",
  "ROG Strix Scope RX TKL Wireless Deluxe": "tkl",
  "ROG Strix Scope TKL": "tkl",
  "ROG Strix Scope TKL PNK LTD": "tkl",
  "Blackwidow V4 Pro 75% (Wired)": "75",
  "Blackwidow V4 Pro 75% (Wireless)": "75",
  "Magma Mini": "60",
  "Vulcan TKL": "tkl",
  "Vulcan TKL Pro": "tkl",
  "Keyboard CCF MX 1.0 TKL BL": "tkl",
  "Keyboard CCF MX 1.0 TKL NBL": "tkl",
  "Keyboard CCF MX 8.0 TKL BL": "tkl",
  "Keyboard G80-3000 TKL NBL": "tkl",
  "Keyboard G80-3000 TKL NBL KOREAN": "tkl",
  "Keyboard G80-3000 TKL RGB": "tkl",
  "Keyboard G80-3000N TKL RGB (EU)": "tkl",
  "Keyboard G80-3000N TKL RGB (US)": "tkl",
  "Keyboard MX BOARD 1.0 TKL RGB": "tkl",
  "Keyboard MX BOARD 8.0 TKL RGB": "tkl",
  "One 2 RGB TKL": "tkl",
  "Legion K510 Mini Pro": "60",
  "Square Keyrox TKL Classic": "tkl",
  "Beach Vulcan II TKL": "tkl",
  "Beach Vulcan II TKL Pro": "tkl",
};

const keyboards = catalogue.brands.flatMap((b) => b.models.filter((m) => m.kind === "keyboard").map((m) => `${b.brand} ${m.name}`));

describe("the size of a keyboard by its model name", () => {
  it("is right for every keyboard in the catalogue (EVision and Artery boards have no size in their name: full size until they report their keys)", () => {
    expect(keyboards.length).toBeGreaterThan(100);
    const wrong = keyboards.filter((name) => {
      const model = name.replace(/^\S+ /, "");
      return sizeFromName(name) !== (NOT_FULL[model] ?? "100");
    });
    expect(wrong).toEqual([]);
    // Every model of the list is still in the catalogue.
    for (const model of Object.keys(NOT_FULL)) expect(keyboards.some((k) => k.endsWith(` ${model}`)), model).toBe(true);
  });

  it("reads the usual ways of writing a size", () => {
    expect(detectFormFactor("SteelSeries Apex 3 TKL")).toBe("tkl");
    expect(detectFormFactor("Some board 65%")).toBe("65");
    expect(detectFormFactor("Some board 60%")).toBe("60");
    expect(detectFormFactor("Logitech G915 X LS")).toBe("100");
    expect(detectFormFactor("Logitech G316 X 75")).toBe("75");
    expect(detectFormFactor("Logitech G915 TKL")).toBe("tkl");
    expect(detectFormFactor("SteelSeries Apex Pro Mini")).toBe("60");
  });
});

describe("the size of a keyboard by the keys it reports", () => {
  it("is the size of each standard board, whatever its shape", () => {
    for (const size of FORM_FACTORS) {
      for (const physical of ["ansi", "iso", "jis", "abnt"] as const) {
        const usages = standardCaps(size, physical).map((c) => c.usage);
        expect(sizeFromUsages(usages), `${size} ${physical}`).toBe(size);
      }
    }
  });

  it("wins over the name, unless the list misses letters", () => {
    const tkl = standardCaps("tkl", "ansi").map((c) => c.usage);
    expect(detectSize("EVision RGB keyboard 320f 5064", tkl)).toEqual({ size: "tkl", from: "keys" });
    expect(detectSize("EVision RGB keyboard 320f 5064", [0x04, 0x3a, 0x53])).toEqual({ size: "100", from: "model" });
    expect(detectSize("Razer Huntsman Mini", [])).toEqual({ size: "60", from: "model" });
    // A TKL whose map has no Print Screen, Scroll Lock and Pause, as the Apex 3 TKL.
    expect(sizeFromUsages(tkl.filter((u) => u < 0x46 || u > 0x48))).toBe("tkl");
  });

  it("formats readable labels", () => {
    expect(FORM_FACTORS.map(formFactorLabel)).toEqual(["60%", "65%", "75%", "TKL", "100%"]);
  });
});
