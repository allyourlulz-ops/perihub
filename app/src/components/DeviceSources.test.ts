import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { afterEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ openProtocolNote: vi.fn() }));
vi.mock("../lib/api", async (original) => ({ ...(await original<typeof import("../lib/api")>()), api }));

import DeviceSources from "./DeviceSources.svelte";

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("DeviceSources", () => {
  it("shows where a family's support comes from, its license and code use, and opens protocol notes", async () => {
    api.openProtocolNote.mockResolvedValue(undefined);
    render(DeviceSources, { props: { family: "g300" } });
    const section = screen.getByRole("region", { name: "Sources and licenses" });
    expect(section.textContent).toContain("libratbag");
    expect(section.textContent).toContain("MIT license");
    expect(section.textContent).toContain("Clean-room");
    expect(section.textContent).toContain("GPL-2.0");
    await fireEvent.click(screen.getByRole("button", { name: "Protocol note: logitech-g300" }));
    expect(api.openProtocolNote).toHaveBeenCalledWith("docs/protocols/logitech-g300.md");
  });

  it("renders nothing for a family without sources", () => {
    const page = render(DeviceSources, { props: { family: "not-a-family" } });
    expect(page.container.textContent?.trim()).toBe("");
  });
});
