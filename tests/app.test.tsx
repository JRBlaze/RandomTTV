import { it, expect, vi, afterEach, beforeEach } from "vitest";
import * as client from "react-dom/client";
import {
  cleanup,
  screen,
  render,
  fireEvent,
  act,
} from "@testing-library/react";
import { Application } from "../src/App";
vi.mock("react-dom/client", { spy: true });
const prefs = {
  theme: "system",
  volume: 50,
  muted: false,
  maximum: 100,
  language: "",
  categories: [{ id: "74", name: "Art", enabled: true }],
};
const stream = {
  user_login: "streamer",
  user_name: "Streamer",
  title: "Landscape study",
  game_name: "Art",
  viewer_count: 23,
};
const account = { login: "alice", persistent: true };
const device = { userCode: "A-123", interval: 1 };
let actions: Record<string, any>;
let calls: any[];
function requests(action: string) {
  return calls.filter((item) => item.action === action);
}
function button(name: string) {
  return screen.getByRole("button", { name }) as HTMLButtonElement;
}
function click(name: string) {
  fireEvent.click(button(name));
}
function key(key: string, extra = {}) {
  fireEvent.keyDown(window, { key, ...extra });
}
function rejected(reason: string) {
  return () => Response.json(reason, { status: 400 });
}
function deferred() {
  let finish!: (response: Response) => void;
  const promise = new Promise<Response>((resolve) => {
    finish = resolve;
  });
  return {
    run: () => promise,
    finish: async (data: unknown, status = 200) => {
      await act(async () => {
        finish(Response.json(data, { status }));
      });
    },
  };
}
async function start() {
  vi.useFakeTimers({
    toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"],
  });
  await act(async () => {
    render(<Application />);
  });
}
async function advance(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}
async function press(name: string) {
  await act(async () => {
    click(name);
  });
}
async function shortcut(name: string, extra = {}) {
  await act(async () => {
    key(name, extra);
  });
}
beforeEach(() => {
  window.desktop = {
    platform: "windows",
    version: "1.0.0",
    token: "secret",
    player: "http://127.0.0.1:9993",
  };
  actions = {
    load: prefs,
    restore: account,
    pick: stream,
    playerSession: { active: false, login: null, open: false },
  };
  calls = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (_: string, init: RequestInit) => {
      const data = JSON.parse(String(init.body));
      calls.push(data);
      const value = actions[data.action];
      return typeof value === "function"
        ? value(data, init.signal)
        : Response.json(value ?? null);
    }),
  );
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});
it("boots from the native entry and recovers unreadable settings", async () => {
  const host = document.createElement("div");
  host.id = "root";
  document.body.append(host);
  actions.load = () => Response.json("Invalid settings", { status: 400 });
  const create = vi.mocked(client.createRoot).mockClear();
  await act(async () => {
    await import("../src/main");
  });
  await screen.findByText("Invalid settings");
  actions.load = prefs;
  click("Retry");
  await screen.findByText("Ready to shuffle");
  const instance = create.mock.results[0].value as client.Root;
  await act(async () => {
    instance.unmount();
  });
  host.remove();
});
it("shuffles, supports arrows and maintains the same video frame", async () => {
  render(<Application />);
  await screen.findByText("Ready to shuffle");
  click("Shuffle");
  await screen.findByText("Streamer");
  expect(
    screen.getByLabelText("23 viewers").closest("[aria-live=polite]"),
  ).toBeTruthy();
  const frame = screen.getByTitle("Twitch video player") as HTMLIFrameElement;
  const spy = vi.spyOn(frame.contentWindow!, "postMessage");
  const receive = (data: any) =>
    fireEvent(
      window,
      new MessageEvent("message", {
        source: frame.contentWindow,
        origin: window.desktop.player,
        data,
      }),
    );
  receive({ type: "ready" });
  expect(spy).toHaveBeenCalledWith(
    { type: "tune", muted: false, volume: 50, channel: "streamer" },
    window.desktop.player,
  );
  receive({ type: "audio", muted: false, volume: 35 });
  await press("Channel up");
  await shortcut("ArrowDown");
  expect(requests("pick").map((c) => c.direction)).toEqual([
    "shuffle",
    "up",
    "down",
  ]);
  expect(screen.getByTitle("Twitch video player")).toBe(frame);
  expect(calls.some((c) => c.settings?.volume === 35)).toBe(true);
  click("Open on Twitch");
  expect(calls.at(-1)).toEqual({ action: "open", login: "streamer" });
});
it("applies settings, allows deferral and retries update failures", async () => {
  actions.check = "1.1.0";
  actions.install = () => Response.json("Signature invalid", { status: 400 });
  render(<Application />);
  await screen.findByText("Ready to shuffle");
  click("Later");
  click("Settings");
  expect(document.activeElement).toBe(button("Close settings"));
  click("dark");
  expect(document.documentElement.dataset.theme).toBe("dark");
  click("Update and restart");
  await screen.findByText("Signature invalid");
  click("Close settings");
});

it("holds a channel change through sign-in, retries activation, then picks exactly once", async () => {
  const restoring = deferred();
  actions.restore = restoring.run;
  actions.begin = device;
  actions.activate = rejected("No default browser");
  await start();
  expect(button("Connect Twitch").disabled).toBe(true);
  key("s");
  const search = screen.getByLabelText("Find a category");
  fireEvent.change(search, { target: { value: "art" } });
  await press("Connect Twitch to search");
  expect(requests("begin")).toHaveLength(0);
  await restoring.finish(null);
  await press("Clear search");
  await press("Channel down");
  expect(screen.getByText(device.userCode)).toBeTruthy();
  expect(screen.getByText("No default browser")).toBeTruthy();
  expect(button("Connecting…").disabled).toBe(true);
  await shortcut("s");
  actions.activate = null;
  await press("Open Twitch");
  expect(requests("activate")).toEqual(
    Array(2).fill({ action: "activate", code: device.userCode }),
  );
  await advance(1000);
  expect(requests("poll")).toHaveLength(1);
  expect(requests("pick")).toHaveLength(0);
  actions.poll = { ...account, persistent: false };
  actions.playerSignIn = { active: false, login: null, open: true };
  await advance(1000);
  expect(requests("playerSignIn")).toHaveLength(1);
  expect(requests("pick")).toHaveLength(0);
  actions.playerSession = { active: true, login: "alice", open: false };
  await advance(2000);
  expect(requests("pick")).toEqual([
    {
      action: "pick",
      ids: ["74"],
      maximum: 100,
      language: "",
      direction: "down",
    },
  ]);
  expect(screen.getByText("Streamer")).toBeTruthy();
  expect(screen.queryByText("No default browser")).toBeNull();
  await advance(5000);
  expect(requests("poll")).toHaveLength(2);
  await press("alice");
  expect(screen.getByText(/This session only/)).toBeTruthy();
  await press("Disconnect");
  expect(screen.queryByTitle("Twitch video player")).toBeNull();
  expect(
    screen.getByText(/Connect Twitch to search for categories/),
  ).toBeTruthy();
});

it("handles failed session restore, reset and sign-in, with no stale queued shuffle", async () => {
  actions.restore = rejected("Stored session expired");
  actions.disconnect = rejected("Keyring locked");
  actions.begin = rejected("Cannot start sign-in");
  await start();
  expect(screen.getByText("Stored session expired")).toBeTruthy();
  await press("Reset sign-in");
  expect(screen.getByText("Keyring locked")).toBeTruthy();
  actions.disconnect = null;
  await press("Reset sign-in");
  expect(screen.queryByRole("alert")).toBeNull();
  await press("Shuffle");
  expect(screen.getByText("Cannot start sign-in")).toBeTruthy();
  actions.begin = device;
  actions.poll = rejected("Sign-in declined");
  await press("Channel up");
  await advance(1000);
  expect(screen.getByText("Sign-in declined")).toBeTruthy();
  expect(screen.queryByText(device.userCode)).toBeNull();
  actions.poll = account;
  actions.playerSignIn = rejected("Window unavailable");
  await press("Connect Twitch");
  await advance(1000);
  expect(screen.getByText("Window unavailable")).toBeTruthy();
  expect(screen.getByText("Ready to shuffle")).toBeTruthy();
  expect(requests("pick")).toHaveLength(0);
});

it.each([200, 400])(
  "ignores a pending device poll after cancellation (%i)",
  async (status) => {
    const pending = deferred();
    Object.assign(actions, { restore: null, begin: device, poll: pending.run });
    await start();
    await press("Shuffle");
    await advance(1000);
    expect(requests("poll")).toHaveLength(1);
    await press("Cancel sign-in");
    await pending.finish(status === 200 ? account : "stale failure", status);
    await advance(5000);
    expect(requests("poll")).toHaveLength(1);
    expect(requests("pick")).toHaveLength(0);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(button("Connect Twitch").disabled).toBe(false);
  },
);

it("revalidates at 45 minutes, checks for updates every six hours and releases timers", async () => {
  actions.account = rejected("Validation failed");
  await start();
  const period = 45 * 60 * 1000;
  await advance(period - 1);
  expect(requests("account")).toHaveLength(0);
  await advance(1);
  expect(screen.getByText("Validation failed")).toBeTruthy();
  actions.account = account;
  actions.check = "1.3.1";
  await advance(period * 7);
  expect(requests("account")).toHaveLength(8);
  expect(requests("check")).toHaveLength(2);
  expect(screen.queryByText("Validation failed")).toBeNull();
  expect(screen.getByText(/1\.3\.1 is available/)).toBeTruthy();
  cleanup();
  await advance(period * 8);
  expect(requests("account")).toHaveLength(8);
  expect(requests("check")).toHaveLength(2);
});

it("retries manual update checks and waits for pending saves before installation", async () => {
  actions.check = rejected("No connection");
  await start();
  await press("Settings");
  expect(screen.getByText(/Could not check GitHub/)).toBeTruthy();
  const check = deferred();
  actions.check = check.run;
  await press("Check for updates");
  expect(button("Check for updates").disabled).toBe(true);
  await check.finish(null);
  expect(screen.getByText("You’re up to date.")).toBeTruthy();
  actions.check = "1.2.0";
  await press("Check for updates");
  const save = deferred();
  actions.save = save.run;
  await press("light");
  await press("Close settings");
  await press("Update and restart");
  expect(button("Installing…").disabled).toBe(true);
  expect(button("Later").disabled).toBe(true);
  expect(requests("install")).toHaveLength(0);
  await save.finish(null);
  expect(requests("install")).toEqual([
    { action: "install", version: "1.2.0" },
  ]);
});

it.each(["windows", "macos"])(
  "uses the %s shortcut, restores focus, and leaves editing keys alone",
  async (os) => {
    window.desktop.platform = os;
    await start();
    const modifier = os === "macos" ? { metaKey: true } : { ctrlKey: true };
    const settings = button("Settings");
    key(",", modifier);
    expect(settings.getAttribute("aria-expanded")).toBe("true");
    key("Escape");
    expect(document.activeElement).toBe(settings);
    expect(settings.getAttribute("aria-expanded")).toBe("false");
    const input = screen.getByLabelText("Max viewers");
    input.focus();
    fireEvent.keyDown(input, { key: "ArrowDown" });
    const select = document.createElement("select");
    document.body.append(select);
    fireEvent.keyDown(select, { key: "ArrowUp" });
    select.remove();
    const prevented = new KeyboardEvent("keydown", {
      key: "s",
      cancelable: true,
    });
    prevented.preventDefault();
    fireEvent(window, prevented);
    for (const extra of [
      { repeat: true },
      { altKey: true },
      { shiftKey: true },
      { ctrlKey: true },
      { metaKey: true },
    ])
      key("s", extra);
    key("x");
    fireEvent.change(input, { target: { value: "abc" } });
    expect(button("Shuffle").disabled).toBe(true);
    key("s");
    await press("25");
    await press("Clear all");
    expect(button("Channel up").disabled).toBe(true);
    key("ArrowUp");
    expect(requests("pick")).toHaveLength(0);
    await press("Select all");
    for (const name of ["s", "ArrowUp", "ArrowDown"]) await shortcut(name);
    expect(requests("pick").map((c) => c.direction)).toEqual([
      "shuffle",
      "up",
      "down",
    ]);
    expect(requests("pick").every((c) => c.maximum === 25)).toBe(true);
  },
);

it("coalesces rapid volume changes and retries saving with the newest settings", async () => {
  actions.save = rejected("Storage unavailable");
  await start();
  const volume = screen.getByLabelText("Volume");
  await act(async () => {
    fireEvent.change(volume, { target: { value: "31" } });
    fireEvent.change(volume, { target: { value: "32" } });
  });
  expect(requests("save")).toHaveLength(1);
  expect(screen.getByText("Storage unavailable")).toBeTruthy();
  actions.save = null;
  await press("Retry save");
  expect(requests("save")[1].settings).toEqual({ ...prefs, volume: 32 });
  expect(screen.queryByText("Storage unavailable")).toBeNull();
  await shortcut("m");
  expect(requests("save").at(-1).settings.muted).toBe(true);
  await press("Unmute");
  expect(requests("save").at(-1).settings.muted).toBe(false);
});

it("cancels selection on request, ignores stale results and retries genuine errors", async () => {
  const stale = deferred();
  const signals: AbortSignal[] = [];
  actions.pick = (_: unknown, signal: AbortSignal) => {
    signals.push(signal);
    return stale.run();
  };
  await start();
  await press("Shuffle");
  expect(screen.getByText("Finding a stream…")).toBeTruthy();
  await shortcut("ArrowDown");
  expect(requests("pick")).toHaveLength(1);
  await press("Cancel");
  expect(signals[0].aborted).toBe(true);
  const second = deferred();
  actions.pick = second.run;
  await press("Channel up");
  await stale.finish(stream);
  expect(screen.queryByText("Streamer")).toBeNull();
  expect(button("Shuffle").disabled).toBe(true);
  await press("10");
  await second.finish("Stale search", 400);
  expect(screen.queryByText("Stale search")).toBeNull();
  actions.pick = rejected("Nothing live");
  await press("Channel down");
  expect(screen.getByText("Nothing live")).toBeTruthy();
  actions.pick = { ...stream, viewer_count: 3 };
  await press("Retry");
  expect(screen.getByText("Streamer")).toBeTruthy();
  expect(requests("pick").at(-1)).toEqual({
    action: "pick",
    ids: ["74"],
    maximum: 10,
    language: "",
    direction: "shuffle",
  });
  actions.open = rejected("Browser unavailable");
  await press("Open on Twitch");
  expect(screen.getByText("Browser unavailable")).toBeTruthy();
});

it("restores language, cancels stale picks and filters all three navigation actions", async () => {
  actions.load = { ...prefs, language: "fr" };
  const pending = deferred();
  actions.pick = pending.run;
  await start();
  const field = screen.getByLabelText("Stream language") as HTMLSelectElement;
  expect(field.value).toBe("fr");
  await press("Shuffle");
  await act(async () => {
    fireEvent.change(field, { target: { value: "es" } });
  });
  expect(requests("save").at(-1).settings.language).toBe("es");
  await pending.finish(stream);
  expect(screen.queryByText("Streamer")).toBeNull();
  actions.pick = stream;
  for (const action of ["Shuffle", "Channel up", "Channel down"])
    await press(action);
  expect(requests("pick").map((item) => item.language)).toEqual([
    "fr",
    "es",
    "es",
    "es",
  ]);
});
it("aborts pending discovery on unmount", async () => {
  const pending = deferred();
  let signal!: AbortSignal;
  actions.pick = (_: unknown, controller: AbortSignal) => {
    signal = controller;
    return pending.run();
  };
  await start();
  await press("Shuffle");
  cleanup();
  expect(signal.aborted).toBe(true);
  await pending.finish(stream);
});

it("accepts only the current player origin, validates messages and restores sound on retune", async () => {
  await start();
  const origin = window.desktop.player;
  fireEvent(
    window,
    new MessageEvent("message", { origin, data: { type: "ready" } }),
  );
  await press("Shuffle");
  const frame = screen.getByTitle("Twitch video player") as HTMLIFrameElement;
  expect(frame.getAttribute("allow")).toBe("autoplay; fullscreen");
  const target = frame.contentWindow!;
  const sent = vi.spyOn(target, "postMessage");
  function receive(data: unknown, source: Window = target, from = origin) {
    fireEvent(
      window,
      new MessageEvent("message", { origin: from, source, data }),
    );
  }
  receive({ type: "ready" }, window);
  receive({ type: "ready" }, target, "https://example.invalid");
  receive(null);
  expect(sent).not.toHaveBeenCalled();
  receive({ type: "ready" });
  expect(sent).toHaveBeenCalledTimes(1);
  for (const volume of [-1, 101, 0.5, "50"])
    receive({ type: "audio", volume, muted: false });
  receive({ type: "audio", volume: 30, muted: 1 });
  receive({ type: "state", state: "__proto__" });
  expect(screen.getByText("Loading video…")).toBeTruthy();
  expect(screen.getByText("50%")).toBeTruthy();
  for (const state of ["blocked", "error"]) {
    receive({ type: "state", state });
    await press("Play stream");
    expect(sent).toHaveBeenLastCalledWith({ type: "play" }, origin);
  }
  receive({ type: "state", state: "muted" });
  await press("Enable sound");
  expect(sent).toHaveBeenLastCalledWith(
    { type: "audio", volume: 50, muted: false },
    origin,
  );
  receive({ type: "state", state: "offline" });
  expect(screen.getByText(/has gone offline/)).toBeTruthy();
  receive({ type: "state", state: "playing" });
  expect(screen.queryByText(/has gone offline/)).toBeNull();
  await act(async () => {
    receive({ type: "audio", volume: 70, muted: true });
  });
  expect(screen.getByText("70%")).toBeTruthy();
  actions.pick = { ...stream, user_login: "newchannel" };
  await press("Channel down");
  expect(sent).toHaveBeenLastCalledWith(
    { type: "tune", channel: "newchannel", volume: 70, muted: true },
    origin,
  );
  expect(screen.getByTitle("Twitch video player")).toBe(frame);
});

it("recognizes an existing player profile without sending discovery credentials to the embed", async () => {
  actions.playerSession = { active: true, login: "ALICE", open: false };
  await start();
  expect(screen.queryByText("Sign in to player")).toBeNull();
  await press("Settings");
  expect(screen.getByText("Twitch session detected for ALICE.")).toBeTruthy();
  actions.playerSignIn = { active: true, login: "ALICE", open: true };
  await press("Manage player account");
  expect(requests("playerSignIn")).toEqual([{ action: "playerSignIn" }]);
  actions.playerSession = { active: true, login: null, open: false };
  await advance(2000);
  expect(screen.getByText("Twitch session detected.")).toBeTruthy();
  await press("Disconnect");
  expect(screen.queryByText("Twitch player")).toBeNull();
  await act(async () => {
    fireEvent.focus(window);
  });
  expect(requests("playerSession")).toHaveLength(2);
});

it("reloads the same channel when Twitch signs in, retains volume and reports mismatched logins", async () => {
  await start();
  await press("Shuffle");
  const first = screen.getByTitle("Twitch video player");
  await shortcut("m");
  const opening = deferred();
  actions.playerSignIn = opening.run;
  await press("Sign in to player");
  expect(button("Opening Twitch…").disabled).toBe(true);
  await act(async () => {
    fireEvent.focus(window);
  });
  expect(requests("playerSession")).toHaveLength(1);
  await opening.finish({ active: false, login: null, open: true });
  expect(button("Return to Twitch")).toBeTruthy();
  actions.playerSession = { active: true, login: "bob", open: false };
  await advance(2000);
  expect(screen.getByText(/profile shows bob/)).toBeTruthy();
  const replacement = screen.getByTitle(
    "Twitch video player",
  ) as HTMLIFrameElement;
  expect(replacement).not.toBe(first);
  const sent = vi.spyOn(replacement.contentWindow!, "postMessage");
  fireEvent(
    window,
    new MessageEvent("message", {
      origin: window.desktop.player,
      source: replacement.contentWindow,
      data: { type: "ready" },
    }),
  );
  expect(sent).toHaveBeenCalledExactlyOnceWith(
    { type: "tune", channel: "streamer", volume: 50, muted: true },
    window.desktop.player,
  );
  await advance(4000);
  expect(requests("playerSession")).toHaveLength(2);
  await press("Dismiss");
  expect(screen.queryByText(/profile shows bob/)).toBeNull();
  await act(async () => {
    fireEvent.focus(window);
  });
  expect(screen.getByTitle("Twitch video player")).toBe(replacement);
  actions.playerSession = { active: true, login: "alice", open: false };
  await act(async () => {
    fireEvent.focus(window);
  });
  expect(screen.getByTitle("Twitch video player")).not.toBe(replacement);
  expect(requests("pick")).toHaveLength(1);
  expect(screen.queryByText(/profile shows/)).toBeNull();
});

it.each([
  { active: true, login: "alice", open: false },
  { active: true, login: "bob", open: false },
  { active: false, login: null, open: true },
])(
  "reuses an existing player session or window after approval %o",
  async (profile) => {
    Object.assign(actions, {
      restore: null,
      begin: device,
      poll: account,
      playerSession: profile,
    });
    await start();
    await press("Connect Twitch");
    await advance(1000);
    expect(requests("playerSession")).toHaveLength(1);
    expect(requests("playerSignIn")).toHaveLength(0);
    if (profile.login === "bob")
      expect(screen.getByText(/profile shows bob/)).toBeTruthy();
  },
);

it("allows closing the automatic window without reopening or repeating a queued shuffle", async () => {
  Object.assign(actions, {
    restore: null,
    begin: device,
    poll: account,
    playerSignIn: { active: false, login: null, open: true },
  });
  await start();
  await press("Shuffle");
  await advance(1000);
  expect(button("Return to Twitch")).toBeTruthy();
  await advance(2000);
  await act(async () => {
    fireEvent.focus(window);
  });
  expect(requests("playerSignIn")).toHaveLength(1);
  expect(requests("pick")).toHaveLength(1);
  expect(button("Sign in to player")).toBeTruthy();
});

it("ignores automatic sign-in completion after disconnect", async () => {
  const slow = deferred();
  Object.assign(actions, {
    restore: null,
    begin: device,
    poll: account,
    playerSignIn: slow.run,
  });
  await start();
  await press("Shuffle");
  await advance(1000);
  await press("Settings");
  await press("Disconnect");
  await slow.finish({ active: true, login: "alice", open: true });
  expect(requests("pick")).toHaveLength(0);
  expect(button("Connect Twitch")).toBeTruthy();
});

it("prioritizes player sign-in over an in-flight focus check", async () => {
  await start();
  const slow = deferred();
  actions.playerSession = slow.run;
  await act(async () => {
    fireEvent.focus(window);
  });
  actions.playerSignIn = { active: false, login: null, open: true };
  await press("Sign in to player");
  await slow.finish({ active: false, login: null, open: false });
  expect(button("Return to Twitch")).toBeTruthy();
});

it("recovers from unavailable player profile checks and sign-in errors", async () => {
  actions.playerSession = rejected("Profile unavailable");
  actions.playerSignIn = rejected("Window unavailable");
  await start();
  expect(screen.getByText("Profile unavailable")).toBeTruthy();
  await press("Sign in to player");
  expect(screen.getByText("Window unavailable")).toBeTruthy();
  actions.playerSignIn = { active: false, login: null, open: true };
  await press("Sign in to player");
  actions.playerSession = { active: false, login: null, open: false };
  await advance(2000);
  expect(button("Sign in to player")).toBeTruthy();
  expect(screen.queryByText("Window unavailable")).toBeNull();
});

it.each([200, 400])(
  "ignores profile and account responses after disconnect (%i)",
  async (status) => {
    const profile = deferred(),
      validation = deferred();
    actions.playerSession = profile.run;
    actions.account = validation.run;
    await start();
    await press("Settings");
    expect(screen.getByText("Checking the player profile…")).toBeTruthy();
    await advance(45 * 60000);
    await press("Disconnect");
    await profile.finish(
      status === 200 ? { active: true, login: "bob", open: false } : "late",
      status,
    );
    await validation.finish(status === 200 ? account : "late", status);
    expect(screen.queryByText(/late|bob|alice/)).toBeNull();
    expect(button("Connect Twitch").disabled).toBe(false);
  },
);

it("removes a stale discovery identity and retries validation without clearing the profile", async () => {
  actions.account = rejected("Offline");
  await start();
  await advance(45 * 60000);
  expect(screen.queryByText("alice")).toBeNull();
  actions.account = account;
  await press("Retry connection");
  expect(button("alice")).toBeTruthy();
  expect(requests("disconnect")).toHaveLength(0);
});
