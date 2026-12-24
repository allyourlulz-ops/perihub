import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import KeyboardLighting from "./KeyboardLighting.svelte";

const api = vi.hoisted(() => ({
  keyboardConfig: vi.fn(async () => ({ lighting: { type: "off" }, brightness: 16 })),
  presets: vi.fn(async () => [{ name: "Night", lighting: { type: "off" } }]),
  setLighting: vi.fn(),
  previewLightings: vi.fn(),
  exportLightings: vi.fn(),
  importLightings: vi.fn(),
}));
vi.mock("../lib/api", async (original) => ({ ...(await original<typeof import("../lib/api")>()), api }));

const batch = { keyboard: "apex", presets: [{ name: "Night (2)", lighting: { type: "wave", period_ms: 2000, reverse: false } }] };
const button = (name: string) => screen.getByRole("button", { name });

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("Apex lighting transfer", () => {
  it("exports saved effects, previews without applying, and saves only after confirmation", async () => {
    api.previewLightings.mockResolvedValue(batch);
    api.importLightings.mockResolvedValue({ keyboard: "apex", presets: [...await api.presets(), ...batch.presets] });
    render(KeyboardLighting, { props: { connected: false } });
    await screen.findByRole("button", { name: "Night" });
    await fireEvent.click(button("Export"));
    expect(api.exportLightings).toHaveBeenCalledWith({ keyboard: "apex", presets: await api.presets() });
    await fireEvent.click(button("Import"));
    expect(await screen.findByText("Night (2)")).toBeTruthy();
    expect(screen.getByText(/Wave · 2 s/)).toBeTruthy();
    await fireEvent.click(button("Cancel"));
    expect(screen.queryByText("Night (2)")).toBeNull();
    expect(api.importLightings).not.toHaveBeenCalled();
    await fireEvent.click(button("Import"));
    await fireEvent.click(button("Save presets"));
    expect(api.importLightings).toHaveBeenCalledExactlyOnceWith(null, batch);
    expect(button("Night (2)")).toBeTruthy();
    expect(button("Night")).toBeTruthy();
    expect(api.setLighting).not.toHaveBeenCalled();
  });

  it("keeps the saved list intact when the file is invalid or the user cancels the picker", async () => {
    api.previewLightings.mockRejectedValueOnce("preset 2: invalid colour").mockResolvedValueOnce(null);
    render(KeyboardLighting, { props: { connected: false } });
    await screen.findByRole("button", { name: "Night" });
    await fireEvent.click(button("Import"));
    expect((await screen.findByRole("alert")).textContent).toContain("preset 2: invalid colour");
    await fireEvent.click(button("Import"));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(button("Night")).toBeTruthy();
    expect(api.importLightings).not.toHaveBeenCalled();
    expect(api.setLighting).not.toHaveBeenCalled();
  });
});
