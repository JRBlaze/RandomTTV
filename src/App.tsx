import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { usePlayerProfile } from "./PlayerProfile";
import {
  ArrowDown,
  ArrowUp,
  Download,
  ExternalLink,
  Keyboard,
  LoaderCircle,
  LogOut,
  Radio,
  Settings,
  Shuffle,
  UserRound,
  Users,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";
import {
  type Account,
  type Device,
  type Direction,
  type Preferences,
  type Stream,
  message,
  platform,
  request,
} from "./bridge";
import { Filters } from "./Filters";
import "./style.css";

export function Application() {
  const [prefs, loaded] = useState<Preferences>();
  const [error, fail] = useState("");
  function load() {
    fail("");
    request("load", undefined)
      .then(loaded)
      .catch((e) => fail(message(e)));
  }
  useEffect(() => {
    load();
  }, []);
  if (!prefs)
    return (
      <div className="startup" role="status">
        {error ? (
          <>
            {error}
            <button onClick={load}>Retry</button>
          </>
        ) : (
          "Opening RandomTTV…"
        )}
      </div>
    );
  return <Workspace initial={prefs} />;
}

const states: Record<string, string> = {
  offline: "This stream has gone offline. Shuffle to find another.",
  error: "Could not load the Twitch player.",
  blocked: "Twitch needs a click to play this stream.",
  muted: "Autoplay started without sound.",
  loading: "Loading video…",
  playing: "",
};

function Workspace({ initial }: { initial: Preferences }) {
  const [prefs, setPrefs] = useState(initial);
  const preferences = useRef(initial);
  const writing = useRef(Promise.resolve());
  const [saveError, saveFailed] = useState("");
  const [invalid, invalidate] = useState(false);
  const [settings, show] = useState(false);
  const settingsButton = useRef<HTMLButtonElement>(null);
  const [account, identify] = useState<Account | null>(null);
  const validation = useRef(0);
  const [device, pending] = useState<Device>();
  const [auth, busy] = useState(true);
  const [authIssue, authFail] = useState("");
  const [channel, view] = useState<Stream>();
  const [state, playback] = useState("");
  const frame = useRef<HTMLIFrameElement>(null);
  const [ready, listening] = useState(false);
  const [generation, recreate] = useState(0);
  const refreshPlayer = useCallback(() => {
    if (frame.current) {
      listening(false);
      playback("loading");
      recreate((n) => n + 1);
    }
  }, []);
  const player = usePlayerProfile(account?.login, refreshPlayer);
  const [finding, searching] = useState(false);
  const [issue, report] = useState("");
  const current = useRef<AbortController | null>(null);
  const queued = useRef<Direction | null>(null);
  const [version, available] = useState("");
  const [later, defer] = useState(false);
  const [update, note] = useState("");
  const [installing, installingNow] = useState(false);
  const { maximum, categories, volume, muted } = prefs;
  const ids = categories.filter((c) => c.enabled).map((c) => c.id);
  const { settings: shortcut, mac } = platform();

  function send(data: object) {
    frame.current?.contentWindow?.postMessage(data, window.desktop.player);
  }
  function persist(changes: Partial<Preferences>) {
    const next = { ...preferences.current, ...changes };
    preferences.current = next;
    setPrefs(next);
    writing.current = writing.current.then(async () => {
      if (next !== preferences.current) return;
      try {
        await request("save", { settings: next });
        saveFailed("");
      } catch (e) {
        saveFailed(message(e));
      }
    });
  }
  function stop() {
    current.current?.abort();
    current.current = null;
    searching(false);
  }
  function filter(changes: Partial<Preferences>) {
    stop();
    report("");
    persist(changes);
  }
  function sound(volume: number, muted: boolean) {
    persist({ volume, muted });
    send({ type: "audio", volume, muted });
  }
  function mute() {
    sound(volume, !muted);
  }
  function onSettings() {
    show(!settings);
    if (settings) settingsButton.current!.focus();
  }

  useLayoutEffect(() => {
    document.documentElement.dataset.platform = window.desktop.platform;
    document.documentElement.dataset.theme = prefs.theme;
  }, [prefs.theme]);

  useLayoutEffect(() => {
    function receive(e: MessageEvent) {
      if (
        e.origin !== window.desktop.player ||
        !frame.current ||
        e.source !== frame.current.contentWindow ||
        !e.data
      )
        return;
      const { type, state, volume, muted } = e.data;
      if (type === "ready") listening(true);
      if (type === "state" && Object.hasOwn(states, state)) playback(state);
      if (
        type === "audio" &&
        Number.isInteger(volume) &&
        volume >= 0 &&
        volume <= 100 &&
        typeof muted === "boolean"
      )
        persist({ volume, muted });
    }
    window.addEventListener("message", receive);
    return () => window.removeEventListener("message", receive);
  }, []);
  useEffect(() => {
    if (!channel || !ready) return;
    const { volume, muted } = preferences.current;
    send({ type: "tune", channel: channel.user_login, volume, muted });
  }, [channel, ready]);

  async function check(manual = false) {
    if (manual) note("Checking for updates…");
    try {
      const next = await request("check", undefined);
      available(next || "");
      defer(false);
      note(next ? "" : "You’re up to date.");
    } catch {
      note("Could not check GitHub for updates. Try again later.");
    }
  }
  async function install() {
    installingNow(true);
    try {
      await writing.current;
      await request("install", { version });
    } catch (e) {
      note(message(e));
      installingNow(false);
      show(true);
    }
  }
  async function activate(code: string) {
    try {
      await request("activate", { code });
    } catch (e) {
      authFail(message(e));
    }
  }
  async function connect() {
    if (device || auth) return;
    validation.current++;
    busy(true);
    authFail("");
    try {
      const d = await request("begin", undefined);
      pending(d);
      await activate(d.userCode);
    } catch (e) {
      queued.current = null;
      authFail(message(e));
    } finally {
      busy(false);
    }
  }
  async function disconnect() {
    validation.current++;
    stop();
    queued.current = null;
    pending(undefined);
    identify(null);
    view(undefined);
    listening(false);
    playback("");
    authFail("");
    report("");
    busy(true);
    try {
      await request("disconnect", undefined);
    } catch (e) {
      authFail(message(e));
    } finally {
      busy(false);
    }
  }
  async function validate(initial: boolean) {
    const attempt = ++validation.current;
    try {
      const value = await request(initial ? "restore" : "account", undefined);
      if (validation.current !== attempt) return;
      identify(value);
      authFail("");
    } catch (e) {
      if (validation.current === attempt) {
        identify(null);
        authFail(message(e));
      }
    } finally {
      if (validation.current === attempt) busy(false);
    }
  }
  useEffect(() => {
    void validate(true);
    void check();
    const session = setInterval(() => void validate(false), 45 * 60 * 1000);
    const updates = setInterval(() => void check(), 6 * 3600 * 1000);
    return () => {
      clearInterval(session);
      validation.current++;
      clearInterval(updates);
      current.current?.abort();
    };
  }, []);
  useEffect(() => {
    if (!device) return;
    let done = false;
    let timer: number;
    async function poll() {
      try {
        const result = await request("poll", undefined);
        if (done) return;
        if (!result) {
          schedule();
          return;
        }
        player.afterApproval.current = true;
        identify(result);
        pending(undefined);
        authFail("");
      } catch (e) {
        if (!done) {
          authFail(message(e));
          pending(undefined);
          queued.current = null;
        }
      }
    }
    function schedule() {
      timer = window.setTimeout(poll, device!.interval * 1000);
    }
    schedule();
    return () => {
      done = true;
      clearTimeout(timer);
    };
  }, [device]);

  async function select(direction: Direction) {
    if (current.current || auth || device || !ids.length || invalid) return;
    report("");
    if (!account) {
      queued.current = direction;
      await connect();
      return;
    }
    queued.current = null;
    const task = new AbortController();
    current.current = task;
    searching(true);
    try {
      const next = await request(
        "pick",
        { ids, maximum, language: prefs.language, direction },
        task.signal,
      );
      if (!task.signal.aborted) {
        view(next);
        playback("loading");
      }
    } catch (e) {
      if (!task.signal.aborted) report(message(e));
    } finally {
      if (current.current === task) stop();
    }
  }
  useEffect(() => {
    if (account && queued.current && !player.waiting) {
      const direction = queued.current;
      queued.current = null;
      void select(direction);
    }
  }, [account, player.waiting]);

  useEffect(() => {
    function keyboard(e: KeyboardEvent) {
      if (e.defaultPrevented || e.repeat || e.altKey || e.shiftKey) return;
      if ((mac ? e.metaKey : e.ctrlKey) && e.key === ",") {
        e.preventDefault();
        onSettings();
        return;
      }
      if (e.ctrlKey || e.metaKey) return;
      if (e.key === "Escape" && settings) {
        onSettings();
        return;
      }
      if (
        e.target instanceof HTMLInputElement ||
        e.target instanceof HTMLSelectElement
      )
        return;
      const key = e.key.toLowerCase();
      if (key === "m") mute();
      if (["arrowup", "arrowdown", "s"].includes(key)) {
        e.preventDefault();
        void select(
          key === "s" ? "shuffle" : key === "arrowup" ? "up" : "down",
        );
      }
    }
    window.addEventListener("keydown", keyboard);
    return () => window.removeEventListener("keydown", keyboard);
  });
  const locked = auth || !!device || invalid || !ids.length || finding;
  const updateNotice = !!version && (!later || settings);
  const hint = account
    ? "Shuffle to find a stream that matches your filters."
    : "Connect Twitch to find live streams with your filters.";
  return (
    <>
      <header>
        <img src="/logo.svg" alt="" />
        <h1>
          Random<span>TTV</span>
        </h1>
        <div className="spacer" />
        {account ? (
          <button className="plain" onClick={() => show(true)}>
            <UserRound />
            {account.login}
          </button>
        ) : (
          <button
            className="connect"
            disabled={auth || !!device}
            onClick={() => void connect()}
          >
            <Radio />
            {device ? "Connecting…" : "Connect Twitch"}
          </button>
        )}
        <span className="separator" />
        <button
          className="icon"
          title={"Settings (" + shortcut + ")"}
          aria-label="Settings"
          ref={settingsButton}
          aria-expanded={settings}
          onClick={onSettings}
        >
          <Settings />
        </button>
      </header>
      {updateNotice && (
        <div className="notice" role="status">
          <Download />
          RandomTTV {version} is available.
          <button onClick={() => void install()} disabled={installing}>
            {installing ? "Installing…" : "Update and restart"}
          </button>
          {!settings && (
            <button disabled={installing} onClick={() => defer(true)}>
              Later
            </button>
          )}
        </div>
      )}
      {device && (
        <div className="notice" role="status">
          Approve sign-in at twitch.tv/activate with code{" "}
          <strong>{device.userCode}</strong>
          <button onClick={() => void activate(device.userCode)}>
            Open Twitch
          </button>
          <button onClick={() => void disconnect()}>Cancel sign-in</button>
        </div>
      )}
      {authIssue && (
        <div className="notice" role="alert">
          {authIssue}
          {!device && (
            <button
              disabled={auth}
              onClick={() => {
                busy(true);
                void validate(false);
              }}
            >
              Retry connection
            </button>
          )}
          <button onClick={() => void disconnect()}>Reset sign-in</button>
        </div>
      )}
      {!settings && player.prompt}
      {saveError && (
        <div className="notice" role="alert">
          {saveError}
          <button onClick={() => persist({})}>Retry save</button>
        </div>
      )}
      <main>
        <section className="watch" aria-label="Watch streams">
          <div className="stage">
            {channel ? (
              <iframe
                key={generation}
                ref={frame}
                title="Twitch video player"
                src={
                  window.desktop.player +
                  "/player.html#" +
                  encodeURIComponent(location.origin)
                }
                allow="autoplay; fullscreen"
                allowFullScreen
              />
            ) : (
              <img
                src="/standby.png"
                alt="A television beside a mountain lake at sunset"
              />
            )}
          </div>
          <div className="now" aria-live="polite" aria-atomic="true">
            {channel ? (
              <>
                <div className="details">
                  <div className="channel">
                    <strong>{channel.user_name}</strong>
                    <span>{channel.game_name}</span>
                    <span
                      aria-label={
                        channel.viewer_count.toLocaleString() + " viewers"
                      }
                    >
                      <Users />
                      {channel.viewer_count.toLocaleString()}
                    </span>
                  </div>
                  <p title={channel.title}>{channel.title}</p>
                </div>
                <button
                  className="external"
                  onClick={() => {
                    request("open", { login: channel.user_login }).catch((e) =>
                      report(message(e)),
                    );
                  }}
                >
                  Open on Twitch
                  <ExternalLink />
                </button>
              </>
            ) : (
              <div className="details">
                <strong>
                  {account ? "Ready to shuffle" : "Find a live stream"}
                </strong>
                <p>{hint}</p>
              </div>
            )}
          </div>
          <div role="status" className="status">
            {finding ? (
              <>
                <LoaderCircle className="spin" />
                Finding a stream…
                <button className="link" onClick={stop}>
                  Cancel
                </button>
              </>
            ) : issue ? (
              <>
                {issue}
                <button className="link" onClick={() => void select("shuffle")}>
                  Retry
                </button>
              </>
            ) : (
              state && (
                <>
                  {states[state]}
                  {(state === "error" || state === "blocked") && (
                    <button
                      className="link"
                      onClick={() => send({ type: "play" })}
                    >
                      Play stream
                    </button>
                  )}
                  {state === "muted" && (
                    <button
                      className="link"
                      onClick={() => sound(volume, false)}
                    >
                      Enable sound
                    </button>
                  )}
                </>
              )
            )}
          </div>
          <div className="controls">
            <button
              className="shuffle"
              aria-label="Shuffle"
              title="Shuffle (S)"
              disabled={locked}
              onClick={() => void select("shuffle")}
            >
              <Shuffle />
              Shuffle <kbd>S</kbd>
            </button>
            <button
              aria-label="Channel up"
              title="Channel up (↑)"
              disabled={locked}
              onClick={() => void select("up")}
            >
              <ArrowUp />
            </button>
            <button
              aria-label="Channel down"
              title="Channel down (↓)"
              disabled={locked}
              onClick={() => void select("down")}
            >
              <ArrowDown />
            </button>
            <div className="spacer" />
            <button
              className="icon"
              aria-label={muted ? "Unmute" : "Mute"}
              title={muted ? "Unmute (M)" : "Mute (M)"}
              onClick={mute}
            >
              {muted ? <VolumeX /> : <Volume2 />}
            </button>
            <input
              type="range"
              min="0"
              max="100"
              aria-label="Volume"
              value={volume}
              onChange={(e) => sound(+e.target.value, false)}
            />
            <output>{volume}%</output>
          </div>
        </section>
        <div className="rail">
          <div hidden={settings} className="filters">
            <Filters
              prefs={prefs}
              connected={!!account}
              connect={() => void connect()}
              change={filter}
              invalid={invalidate}
            />
          </div>
          {settings && (
            <aside className="settings" aria-label="Settings">
              <div className="row">
                <h2>
                  <Settings />
                  Settings
                </h2>
                <button
                  className="icon"
                  aria-label="Close settings"
                  autoFocus
                  onClick={onSettings}
                >
                  <X />
                </button>
              </div>
              <div>
                <h3>Appearance</h3>
                <div className="presets">
                  {(["system", "light", "dark"] as const).map((theme) => (
                    <button
                      key={theme}
                      aria-pressed={prefs.theme === theme}
                      onClick={() => persist({ theme })}
                    >
                      {theme}
                    </button>
                  ))}
                </div>
              </div>
              <div>
                <h3>Stream discovery</h3>
                {account ? (
                  <>
                    <p>
                      {account.login}
                      {!account.persistent && " · This session only"}
                    </p>
                    <button onClick={() => void disconnect()}>
                      <LogOut />
                      Disconnect
                    </button>
                    <p>
                      Disconnect also clears Twitch sign-in data in this app.
                    </p>
                  </>
                ) : (
                  <p>Connect Twitch to search for categories and streams.</p>
                )}
              </div>
              {player.section}
              <div>
                <h3>
                  <Keyboard />
                  Shortcuts
                </h3>
                <dl>
                  {[
                    ["Shuffle", "S"],
                    ["Channel up / down", "↑ / ↓"],
                    ["Mute", "M"],
                    ["Settings", shortcut],
                  ].map(([name, key]) => (
                    <div className="row" key={name}>
                      <dt>{name}</dt>
                      <dd>
                        <kbd>{key}</kbd>
                      </dd>
                    </div>
                  ))}
                </dl>
              </div>
              <div>
                <h3>RandomTTV {window.desktop.version}</h3>
                <p role="status">{update}</p>
                <button
                  onClick={() => void check(true)}
                  disabled={installing || update === "Checking for updates…"}
                >
                  Check for updates
                </button>
              </div>
            </aside>
          )}
        </div>
      </main>
    </>
  );
}
