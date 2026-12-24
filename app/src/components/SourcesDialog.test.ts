import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { afterEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ openProtocolNote: vi.fn() }));
vi.mock("../lib/api", async (original) => ({ ...(await original<typeof import("../lib/api")>()), api }));

import SourcesDialog from "./SourcesDialog.svelte";

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("SourcesDialog", () => {
  it("lists the support families with licenses, code use and protocol note buttons", async () => {
    api.openProtocolNote.mockResolvedValue(undefined);
    render(SourcesDialog, { props: { onclose: vi.fn() } });
    const dialog = screen.getByRole("dialog", { name: "Sources and licenses" });
    expect(dialog.textContent).toContain("MIT-licensed");
    expect(dialog.textContent).toContain("Clean-room");
    expect(dialog.textContent).toContain("Code reused");
    expect(dialog.textContent).toContain("libratbag");
    expect(dialog.textContent).toContain("GPL-2.0-or-later");
    const note = screen.getAllByRole("button", { name: /Protocol note:/ })[0];
    await fireEvent.click(note);
    expect(api.openProtocolNote).toHaveBeenCalled();
  });
});
