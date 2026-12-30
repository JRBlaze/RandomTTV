// @vitest-environment-options {"url":"http://127.0.0.1:45002/player.html"}
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const origin = "http://127.0.0.1:45001";
const tune = { type: "tune", channel: "stream_1", volume: 29, muted: false };
const post = vi.fn();
let host: Window;
class FakeEmbed {
  static VIDEO_READY = "video-ready";
  static PLAYING = "playing";
  static OFFLINE = "offline";
  static PLAYBACK_BLOCKED = "blocked";
  static ENDED = "ended";
  static ERROR = "error";
  static instance: FakeEmbed;
  listeners = new Map<string, () => void>();
  controls = {
    play: vi.fn(),
    setChannel: vi.fn(),
    setVolume: vi.fn(),
    setMuted: vi.fn(),
    getVolume: vi.fn(() => 0.29),
    getMuted: vi.fn(() => false),
  };
  getPlayer = vi.fn(() => this.controls);
  destroy = vi.fn();
  constructor(
    public id: string,
    public options: object,
  ) {
    FakeEmbed.instance = this;
  }
  addEventListener(event: string, callback: () => void) {
    this.listeners.set(event, callback);
  }
  emit(event: string) {
    this.listeners.get(event)!();
  }
}

function message(data: unknown, from = origin, source = host) {
  window.dispatchEvent(
    new MessageEvent("message", { data, origin: from, source }),
  );
}

function state(value: string) {
  expect(post).toHaveBeenLastCalledWith(
    { type: "state", state: value },
    origin,
  );
}

async function boot() {
  await import("../src/player");
  expect(post).toHaveBeenCalledExactlyOnceWith({ type: "ready" }, origin);
}

function script() {
  return document.querySelector<HTMLScriptElement>("script[src]")!;
}

function start() {
  window.Twitch = { Embed: FakeEmbed };
  message(tune);
  const embed = FakeEmbed.instance;
  embed.emit("video-ready");
  embed.emit("playing");
  return {
    ...embed.controls,
    emit: embed.emit.bind(embed),
    destroy: embed.destroy,
  };
}

beforeEach(() => {
  vi.resetModules();
  post.mockClear();
  vi.useFakeTimers();
  const frame = document.createElement("iframe");
  document.body.append(frame);
  host = frame.contentWindow!;
  host.postMessage = post;
  vi.stubGlobal("parent", host);
  location.hash = encodeURIComponent(origin);
});

afterEach(() => {
  window.dispatchEvent(new Event("pagehide"));
  vi.useRealTimers();
  vi.unstubAllGlobals();
  delete window.Twitch;
  document.body.replaceChildren();
});

describe("isolated Twitch player", () => {
  it.each([
    "https://example.org",
    "http://127.0.0.1:65536",
    "http://127.0.0.1:45002",
  ])("rejects parent %s", async (bad) => {
    location.hash = encodeURIComponent(bad);
    await import("../src/player");
    expect(post).not.toHaveBeenCalled();
  });

  it("requires the exact app frame, origin and a valid command", async () => {
    await boot();
    message(tune, "http://127.0.0.1:45003");
    message(tune, origin, window);
    for (const data of [
      null,
      { type: "play" },
      { ...tune, volume: -1 },
      { ...tune, volume: 101 },
      { ...tune, muted: 1 },
      { ...tune, channel: "a/b" },
      { ...tune, channel: 0 },
      { ...tune, type: "unexpected" },
    ])
      message(data);
    expect(post).toHaveBeenCalledTimes(1);
    expect(script()).toBeNull();
  });

  it("uses the latest request while loading and reuses a single player", async () => {
    await boot();
    message(tune);
    state("loading");
    expect(script().src).toBe("https://embed.twitch.tv/embed/v1.js");
    message({ ...tune, channel: "second" });
    expect(document.querySelectorAll("script[src]")).toHaveLength(1);
    window.Twitch = { Embed: FakeEmbed };
    script().dispatchEvent(new Event("load"));
    const embed = FakeEmbed.instance;
    const p = embed.controls;
    expect(embed.id).toBe("player");
    expect(embed.options).toEqual({
      layout: "video",
      width: "100%",
      height: "100%",
      autoplay: true,
      muted: false,
      channel: "second",
      parent: ["127.0.0.1"],
    });
    message({ ...tune, channel: "third" });
    message({ type: "audio", volume: 31, muted: true });
    expect(p.play).not.toHaveBeenCalled();
    expect(embed.getPlayer).not.toHaveBeenCalled();
    embed.emit("video-ready");
    expect(embed.getPlayer).toHaveBeenCalledOnce();
    expect(p.setChannel).toHaveBeenCalledExactlyOnceWith("third");
    expect(p.setVolume).toHaveBeenLastCalledWith(0.31);
    expect(p.setMuted).toHaveBeenLastCalledWith(true);
    expect(p.play).toHaveBeenCalledTimes(1);
    embed.emit("playing");
    state("playing");
    message({ ...tune, channel: "next" });
    expect(p.setChannel).toHaveBeenLastCalledWith("next");
    expect(p.play).toHaveBeenCalledTimes(2);
    message({ type: "play" });
    expect(p.play).toHaveBeenCalledTimes(3);
    embed.emit("offline");
    state("offline");
    embed.emit("ended");
    state("offline");
    embed.emit("error");
    state("error");
    expect(embed.destroy).toHaveBeenCalledOnce();
  });

  it("retries blocked playback muted once, preserves sound preference and permits explicit retry", async () => {
    await boot();
    const p = start();
    p.emit("blocked");
    expect(p.setMuted).toHaveBeenLastCalledWith(true);
    expect(p.play).toHaveBeenCalledTimes(2);
    p.emit("blocked");
    state("blocked");
    expect(p.play).toHaveBeenCalledTimes(2);
    message({ type: "play" });
    expect(p.setMuted).toHaveBeenLastCalledWith(false);
    p.emit("blocked");
    p.emit("playing");
    state("muted");
    p.getMuted.mockReturnValue(true);
    vi.advanceTimersByTime(1200);
    state("muted");
    message({ ...tune, channel: "second" });
    expect(p.setMuted).toHaveBeenLastCalledWith(false);
    p.emit("blocked");
    p.emit("playing");
    message({ type: "audio", volume: 41, muted: false });
    state("playing");
    expect(p.setMuted).toHaveBeenLastCalledWith(false);
    expect(p.setVolume).toHaveBeenLastCalledWith(0.41);
    message({ ...tune, muted: true });
    p.emit("blocked");
    state("blocked");
  });

  it("keeps the preferred volume when Twitch reports its default while muted", async () => {
    await boot();
    const p = start();
    message({ type: "audio", volume: 37, muted: true });
    p.getMuted.mockReturnValue(true);
    p.getVolume.mockReturnValue(0.5);
    vi.advanceTimersByTime(2000);
    state("playing");
    p.setVolume.mockClear();
    p.getMuted.mockReturnValue(false);
    vi.advanceTimersByTime(400);
    expect(p.setVolume).toHaveBeenCalledExactlyOnceWith(0.37);
    expect(post).toHaveBeenLastCalledWith(
      { type: "audio", volume: 37, muted: false },
      origin,
    );
  });

  it("tracks Twitch controls, skips stale values, and snapshots just before a switch", async () => {
    await boot();
    const p = start();
    p.emit("playing");
    vi.advanceTimersByTime(400);
    expect(p.getVolume).not.toHaveBeenCalled();
    vi.advanceTimersByTime(400);
    state("playing");
    p.getVolume.mockReturnValue(Number.NaN);
    vi.advanceTimersByTime(400);
    state("playing");
    p.getVolume.mockReturnValue(0.416);
    vi.advanceTimersByTime(400);
    expect(post).toHaveBeenLastCalledWith(
      { type: "audio", volume: 42, muted: false },
      origin,
    );
    p.getMuted.mockReturnValue(true);
    message({ ...tune, channel: "another" });
    expect(post).toHaveBeenCalledWith(
      { type: "audio", volume: 42, muted: true },
      origin,
    );
    expect(p.setMuted).toHaveBeenLastCalledWith(true);
    expect(p.setVolume).toHaveBeenLastCalledWith(0.42);
    message({ ...tune, channel: "next" });
    p.emit("blocked");
    p.emit("playing");
    p.getMuted.mockReturnValue(false);
    vi.advanceTimersByTime(800);
    expect(post).toHaveBeenCalledWith(
      { type: "state", state: "playing" },
      origin,
    );
    expect(post).toHaveBeenLastCalledWith(
      { type: "audio", volume: 42, muted: false },
      origin,
    );
  });

  it("keeps the native player available when a loaded embed needs interaction", async () => {
    await boot();
    const p = start();
    message({ ...tune, channel: "second" });
    vi.advanceTimersByTime(20_000);
    state("blocked");
    expect(p.destroy).not.toHaveBeenCalled();
    message({ type: "play" });
    p.emit("playing");
    state("playing");
    expect(p.play).toHaveBeenCalledTimes(3);
  });

  it("recovers from SDK errors and timeouts, then stops on page exit", async () => {
    await boot();
    message(tune);
    script().dispatchEvent(new Event("error"));
    state("error");
    message({ type: "play" });
    script().dispatchEvent(new Event("load"));
    state("error");
    message({ type: "play" });
    vi.advanceTimersByTime(20_000);
    state("error");
    expect(script()).toBeNull();
    const p = start();
    window.dispatchEvent(new Event("pagehide"));
    expect(p.destroy).toHaveBeenCalledOnce();
    post.mockClear();
    message(tune);
    vi.advanceTimersByTime(30_000);
    expect(post).not.toHaveBeenCalled();
  });
});
