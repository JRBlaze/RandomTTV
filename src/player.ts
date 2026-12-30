// Served on its own loopback origin. Only this document loads Twitch's SDK.
type Audio = { volume: number; muted: boolean };
type State = "playing" | "offline" | "blocked" | "muted" | "error" | "loading";

interface Player {
  play(): void;
  setChannel(channel: string): void;
  setVolume(level: number): void;
  setMuted(muted: boolean): void;
  getVolume(): number;
  getMuted(): boolean;
}

interface Embed {
  getPlayer(): Player;
  addEventListener(event: string, callback: () => void): void;
  destroy(): void;
}

type TwitchEmbed = {
  new (
    id: string,
    options: {
      channel: string;
      layout: "video";
      width: string;
      height: string;
      parent: string[];
      autoplay: boolean;
      muted: boolean;
    },
  ): Embed;
  VIDEO_READY: string;
  PLAYING: string;
  PLAYBACK_BLOCKED: string;
  OFFLINE: string;
  ENDED: string;
  ERROR: string;
};

declare global {
  interface Window {
    Twitch?: { Embed: TwitchEmbed };
  }
}

function validAudio({ volume, muted }: Audio) {
  return (
    Number.isFinite(volume) &&
    volume >= 0 &&
    volume <= 100 &&
    typeof muted === "boolean"
  );
}

function mount(origin: string) {
  const send = (message: object) => window.parent.postMessage(message, origin);
  let embed: Embed | undefined;
  let player: Player | undefined;
  let script: HTMLScriptElement | undefined;
  let wanted = "";
  let current = "";
  let audio: Audio = { volume: 0, muted: true };
  let mutedLevel: number | undefined;
  let fallback = false;
  let status: State;
  let settleUntil = 0;
  let watchdog: number;

  function reset() {
    if (script) {
      script.onload = script.onerror = null;
      script.remove();
      script = undefined;
    }
    embed?.destroy();
    embed = undefined;
    player = undefined;
  }

  function state(value: State) {
    status = value;
    clearTimeout(watchdog);
    if (value === "loading") {
      // If the SDK has loaded, keep Twitch's own controls and notices available.
      watchdog = window.setTimeout(
        () => state(player ? "blocked" : "error"),
        20_000,
      );
    }
    if (value === "error") reset();
    send({ type: "state", state: value });
  }

  function applyAudio() {
    // SDK getters reflect asynchronous updates from Twitch's inner frame.
    settleUntil = Date.now() + 700;
    mutedLevel = undefined;
    player!.setVolume(audio.volume / 100);
    player!.setMuted(audio.muted || fallback);
  }

  function readControls() {
    if (
      (status !== "playing" && status !== "muted") ||
      Date.now() < settleUntil
    )
      return;
    let volume = Math.round(player!.getVolume() * 100);
    const muted = player!.getMuted();
    if (!validAudio({ volume, muted })) return;
    // Twitch may report its own default (50%) for the entire time it
    // is muted. Don't save that value or carry it into the next stream.
    if (muted) {
      mutedLevel = volume;
      if (fallback) return;
      volume = audio.volume;
    } else {
      if (volume === mutedLevel && volume !== audio.volume) {
        volume = audio.volume;
        player!.setVolume(volume / 100);
        settleUntil = Date.now() + 700;
      }
      mutedLevel = undefined;
    }
    if (fallback) {
      fallback = false;
      state("playing");
    }
    if (volume !== audio.volume || muted !== audio.muted) {
      audio = { volume, muted };
      send({ type: "audio", ...audio });
      return audio;
    }
  }

  function play() {
    if (current !== wanted) {
      current = wanted;
      player!.setChannel(current);
    }
    applyAudio();
    player!.play();
  }

  function connect(Embed: TwitchEmbed) {
    current = wanted;
    // Twitch manages its own web session. Never send the discovery token.
    const instance = new Embed("player", {
      layout: "video",
      width: "100%",
      height: "100%",
      parent: [window.location.hostname],
      channel: current,
      autoplay: true,
      muted: audio.muted,
    });
    embed = instance;
    // Events belong to the embed. Its player only exposes playback commands.
    instance.addEventListener(Embed.VIDEO_READY, () => {
      player = instance.getPlayer();
      play();
    });
    instance.addEventListener(Embed.PLAYBACK_BLOCKED, () => {
      if (fallback || audio.muted) return state("blocked");
      // Retry once without overwriting the viewer's preference.
      fallback = true;
      play();
    });
    instance.addEventListener(Embed.PLAYING, () => {
      if (status === "loading") applyAudio();
      state(fallback ? "muted" : "playing");
    });
    instance.addEventListener(Embed.OFFLINE, () => state("offline"));
    instance.addEventListener(Embed.ENDED, () => state("offline"));
    instance.addEventListener(Embed.ERROR, () => state("error"));
  }

  function start() {
    fallback = false;
    state("loading");
    if (player) return play();
    if (embed || script) return; // VIDEO_READY will pick up the latest channel.
    if (window.Twitch?.Embed) return connect(window.Twitch.Embed);
    script = document.createElement("script");
    script.src = "https://embed.twitch.tv/embed/v1.js";
    script.onload = () => {
      if (window.Twitch?.Embed) connect(window.Twitch.Embed);
      else state("error");
    };
    script.onerror = () => state("error");
    document.head.append(script);
  }

  function receive({ source, origin: from, data }: MessageEvent) {
    if (source !== window.parent || from !== origin || !data) return;
    if (data.type === "play" && wanted) return start();
    if (!validAudio(data)) return;
    const { volume, muted, channel } = data;
    if (data.type === "audio") {
      audio = { volume, muted };
      fallback = false;
      if (player) applyAudio();
      if (status === "muted") state("playing");
    } else if (
      data.type === "tune" &&
      typeof channel === "string" &&
      /^[a-z0-9_]{1,25}$/i.test(channel)
    ) {
      // Catch a Twitch control change made just before the next poll.
      audio = readControls() ?? { volume, muted };
      wanted = channel;
      start();
    }
  }

  window.addEventListener("message", receive);
  const poll = window.setInterval(readControls, 400);
  window.addEventListener(
    "pagehide",
    () => {
      window.removeEventListener("message", receive);
      clearInterval(poll);
      clearTimeout(watchdog);
      reset();
    },
    { once: true },
  );
  send({ type: "ready" });
}

const match = /^#http%3A%2F%2F127\.0\.0\.1%3A([1-9]\d{0,4})$/i.exec(
  location.hash,
);
if (
  match &&
  Number(match[1]) <= 65535 &&
  location.hostname === "127.0.0.1" &&
  location.port !== match[1] &&
  window !== window.parent
) {
  mount(decodeURIComponent(location.hash.slice(1)));
}

export {};
