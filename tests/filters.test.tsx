import { it, expect, vi, afterEach, beforeEach } from "vitest";
import { useState } from "react";
import {
  cleanup,
  screen,
  render,
  fireEvent,
  act,
} from "@testing-library/react";
import { Filters } from "../src/Filters";
import { message, platform, request, type Preferences } from "../src/bridge";
const cat = { id: "74", name: "Art", enabled: true };
const connect = vi.fn();
function View({ connected = true, count = 1 }) {
  const [prefs, set] = useState<Preferences>({
    theme: "dark",
    volume: 50,
    muted: false,
    maximum: 100,
    language: "",
    categories: Array.from({ length: count }, (_, i) =>
      i ? { ...cat, id: "" + i, name: "Game " + i, enabled: false } : cat,
    ),
  });
  return (
    <Filters
      prefs={prefs}
      connected={connected}
      connect={connect}
      invalid={vi.fn()}
      change={(p) => set({ ...prefs, ...p })}
    />
  );
}
beforeEach(() => {
  window.desktop = {
    token: "123",
    platform: "macos",
    version: "0",
    player: "",
  };
  vi.useFakeTimers();
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});
const click = (name: string) =>
  fireEvent.click(screen.getByRole("button", { name }));
const type = (name: string, value: string) =>
  fireEvent.change(screen.getByLabelText(name), { target: { value } });
const pause = () =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(305);
  });
it("lets viewers select and clear a language without connecting", () => {
  render(<View connected={false} />);
  const select = screen.getByRole("combobox", {
    name: "Stream language",
  }) as HTMLSelectElement;
  expect(select.value).toBe("");
  for (const option of select.options)
    expect(option.value).toMatch(/^(?:[a-z]{2}|other)?$/);
  type("Stream language", "en");
  expect(select.selectedOptions[0].text).toBe("English");
  type("Stream language", "other");
  expect(select.value).toBe("other");
  type("Stream language", "");
  expect(select.selectedOptions[0].text).toBe("Any language");
});
it("persists selections and supports correcting invalid limits", () => {
  render(<View count={2} />);
  fireEvent.error(document.querySelector("img")!);
  click("Select all");
  click("Clear all");
  screen.getByText("Select a category to shuffle.");
  fireEvent.click(screen.getByLabelText("Art"));
  click("Remove Art");
  click("Undo removal of Art");
  expect((screen.getByLabelText("Art") as HTMLInputElement).checked).toBe(true);
  type("Max viewers", "");
  screen.getByRole("alert");
  type("Max viewers", "10000001");
  type("Max viewers", "0");
  click("50");
  expect((screen.getByLabelText("Max viewers") as HTMLInputElement).value).toBe(
    "50",
  );
});
it("supports disconnected search and empty lists", () => {
  render(<View connected={false} />);
  click("Remove Art");
  screen.getByText("Search for a category to start.");
  type("Find a category", "a");
  click("Connect Twitch to search");
  expect(connect).toHaveBeenCalled();
  fireEvent.keyDown(screen.getByLabelText("Find a category"), { key: "a" });
  fireEvent.keyDown(screen.getByLabelText("Find a category"), {
    key: "Escape",
  });
});
it("authenticated bridge loads categories and supports retry after offline or empty responses", async () => {
  const music = { id: "99", name: "Music" };
  const fetch = vi
    .fn()
    .mockResolvedValueOnce(Response.json("Unavailable", { status: 400 }))
    .mockResolvedValueOnce(Response.json([]))
    .mockResolvedValueOnce(Response.json([cat, music]));
  vi.stubGlobal("fetch", fetch);
  render(<View />);
  type("Find a category", "m");
  screen.getByText("Searching Twitch…");
  expect(screen.queryByText("Retry search")).toBeNull();
  await pause();
  screen.getByText("Unavailable");
  click("Retry search");
  expect(screen.queryByText("Retry search")).toBeNull();
  await pause();
  screen.getByText(/No categories/);
  click("Retry search");
  await pause();
  screen.getByRole("button", { name: "Added Art" });
  click("Add Music");
  screen.getByLabelText("Music");
  expect(fetch.mock.calls[0][1].headers.Authorization).toBe("Bearer 123");
  expect(platform().settings).toBe("⌘,");
  window.desktop.platform = "windows";
  expect(platform().modifier).toBe("Ctrl+");
  expect(message(new Error())).toMatch(/restart/);
});
it("keeps only settings writes alive after exit and sends no token in the body", async () => {
  const fetch = vi.fn().mockResolvedValueOnce(Response.json(null));
  vi.stubGlobal("fetch", fetch);
  const settings: Preferences = {
    categories: [cat],
    language: "es",
    maximum: 5,
    muted: true,
    volume: 30,
    theme: "system",
  };
  await request("save", { settings });
  expect(fetch).toHaveBeenCalledWith(
    "/api",
    expect.objectContaining({
      method: "POST",
      keepalive: true,
      body: JSON.stringify({ action: "save", settings }),
    }),
  );
});
it("ignores out-of-order failures and successes, enforces category maximum", async () => {
  let done!: (r: Response) => void, fail!: (e: string) => void;
  vi.stubGlobal(
    "fetch",
    vi
      .fn()
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            done = resolve;
          }),
      )
      .mockImplementationOnce(
        () =>
          new Promise((_, reject) => {
            fail = reject;
          }),
      )
      .mockResolvedValue(Response.json([{ ...cat, id: "888" }])),
  );
  render(<View count={24} />);
  for (const q of ["art", "music", "s"]) {
    type("Find a category", q);
    await pause();
    expect(screen.queryByText("Retry search")).toBeNull();
  }
  await act(async () => {
    done(Response.json([]));
    fail("failed");
  });
  expect(
    (screen.getByRole("button", { name: "Add Art" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
  click("Clear search");
});
