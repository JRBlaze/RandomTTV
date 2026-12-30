# RandomTTV

RandomTTV is a Rust desktop app for finding live Twitch channels by category and audience size. It uses Twitch’s video-only player. Select **Open on Twitch** to open the channel in your default browser and join chat.

![RandomTTV with the stream filters open](docs/desktop.png)

## Start watching

1. Choose **Connect Twitch** and approve the device code in your browser. RandomTTV checks for a player session and opens Twitch automatically if needed. Sign in with the same account for Turbo or eligible subscriber benefits, then close the window. You can also close it to skip this step. If you started with **Shuffle**, playback starts after the window closes. No chat or moderation scopes are requested.
2. Type a maximum viewer count, including zero, or choose a preset. A stream with exactly that many viewers qualifies.
3. Choose a **Stream language** or keep **Any language**. RandomTTV remembers the choice and uses the broadcaster’s [Twitch language label](https://dev.twitch.tv/docs/api/reference/streams#get-streams). **Other** matches only broadcasts labeled as other. Changing language resets the random history and applies to the next pick without interrupting playback.
4. Search for categories and choose **+** to add them. Check or uncheck a saved category to include or pause it. **×** removes it from the saved list. You can undo the last removal.
5. Use **Shuffle** for a new pick. **↑** moves back and **↓** moves forward through your randomized history. Either direction finds new streams at the end of the list. A fresh shuffle replaces the forward history.

| Key | Action |
| --- | --- |
| S | Shuffle |
| ↑ / ↓ | Channel up / down |
| M | Mute or unmute |
| Ctrl+, or ⌘, | Toggle Settings |
| Escape | Close Settings or clear category search |

Shortcuts work in the app controls. Twitch handles keystrokes inside its own frame. Use **Tab** to return to the app.

## Twitch player sign-in

Already connected in version 1.0.0? Choose **Sign in to player** on the watch screen or under **Settings → Twitch player**. Sign in on Twitch in the new window, then close it. The window shares RandomTTV’s WebView profile with the [video-only Twitch embed](https://dev.twitch.tv/docs/embed/everything/). When the detected session changes, RandomTTV reloads the same channel and reapplies your audio settings.

The name in the header identifies the [API connection](https://dev.twitch.tv/docs/authentication/). The player uses a separate website session. Rust checks for a Twitch session cookie in the app’s own profile and compares the public login label when available. Cookie values used for authentication never go to the RandomTTV interface. The player receives no API tokens. **Disconnect** clears the app’s browsing data and disconnects the API. Your external browser stays signed in.

The session indicator cannot confirm that the iframe can use the session or that Twitch has granted ad-free viewing. If Twitch rejects the WebView or the platform restricts cookies, choose **Open on Twitch** and check the account in a [supported browser](https://help.twitch.tv/s/article/supported-browsers?language=en_US). [Turbo](https://help.twitch.tv/s/article/twitch-turbo-guide?language=en_US) allows some sponsorships and promotions. [Subscriber ad settings](https://help.twitch.tv/s/article/ads-manager?language=en_US) vary by channel.

## How discovery works

RandomTTV starts with a 50-viewer limit and four selected categories. Save up to 24 categories. Each category with eligible channels has an equal chance of selection. When possible, a fresh pick skips the last category and avoids already seen channels in that category.

Twitch returns viewer counts as snapshots. Audience sizes can change or channels can go offline after selection. Filters apply to the next pick. The app keeps a pool and up to 100 history entries for 90 seconds or until filters change. It requests up to 100 streams per page with a budget of 24 pages per pick and at most eight pages per category. A very low cap in a busy category can take multiple attempts. **Retry** resumes the search from Twitch’s pagination cursor.

The app asks Twitch to play on each switch and keeps volume and mute preferences. If autoplay with sound is blocked, it retries muted and offers **Enable sound**. Twitch may require interaction, show ads or restrict a broadcast. Use the player's own controls for those prompts.

## Privacy and updates

Twitch credentials stay in Rust and use the operating system credential store when available. Otherwise sign-in lasts for this session. **Settings → Disconnect** clears the session and attempts token revocation. Filters, volume and appearance are stored separately in `settings.json` in the operating system's app configuration directory for `com.jrblaze.randomttv`.

The app contacts Twitch for sign-in, categories, artwork and video. It checks the [latest stable GitHub release](https://github.com/JRBlaze/RandomTTV/releases/latest) on startup and every six hours. A release appears only after publication. Choose **Later** to keep watching, or **Update and restart** to install. The updater rechecks the version and verifies the signed package. See [the release guide](RELEASE.md) for the four builds and signing setup.

## Develop

Install a stable Rust toolchain, Node.js 24 or later, npm and the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/). Linux builds use WebKitGTK 4.1, OpenSSL, D-Bus development headers and a Secret Service provider. Linux playback also depends on installed GStreamer codecs.

```sh
npm ci
npm run dev
```

A separate public Twitch application registration can be supplied at compile time with `TWITCH_CLIENT_ID`. Use [Twitch device authorization](https://dev.twitch.tv/docs/authentication/getting-tokens-oauth/#device-code-grant-flow). Never embed a client secret.

### Verification

```sh
npm run build
npm run check
npm run test:layout
cargo test --locked --manifest-path crates/discovery/Cargo.toml
cargo test --locked --manifest-path crates/twitch/Cargo.toml
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

The layout test uses installed Edge or the channel named by `BROWSER_CHANNEL` (for example, `chrome`). It runs against local fixtures and checks accessibility and player geometry. The unit tests use mock Twitch API responses, an isolated credential store, and a local signed updater fixture. The frontend coverage gate checks all lines, statements, branches and functions.

For Rust coverage, install `cargo-llvm-cov` and the Rust `llvm-tools-preview` component. Run the following on Windows, closing the instrumented window normally after it appears. This includes application startup in the coverage measurement.

```sh
cargo llvm-cov --manifest-path crates/discovery/Cargo.toml --summary-only
cargo llvm-cov --manifest-path crates/twitch/Cargo.toml --summary-only
cargo llvm-cov --manifest-path src-tauri/Cargo.toml --include-build-script --summary-only
cargo llvm-cov run --manifest-path src-tauri/Cargo.toml --bin randomttv --no-clean --summary-only
cargo llvm-cov report --manifest-path src-tauri/Cargo.toml --include-build-script --summary-only --fail-under-lines 100 --fail-under-functions 100 --fail-under-regions 100
```

### Architecture and interface

- `crates/discovery` owns random selection, paging and history. `crates/twitch` owns OAuth, validation, refresh and Helix.
- `src-tauri` hosts two separate ephemeral loopback origins. The controller uses narrow commands authenticated by the exact origin and a per-launch token. The player origin has no access to those commands. Only the player loads the [Twitch SDK](https://dev.twitch.tv/docs/embed/video-and-clips/). Native OS window decorations remain intact.
- `src/bridge.ts` defines the typed boundary and platform shortcuts. `App.tsx` manages transient interface state. `Filters.tsx` handles selection and search. `player.ts` talks to the SDK and checks the source and origin of every command.
- Reuse the semantic tokens and states in `src/style.css`. Use the system font, Lucide icons, the existing button classes and the 8px spacing rhythm. Keep status messages and controls outside the video. At narrow sizes the filter rail moves below playback. Explicit appearance choices override the system color scheme. Reduced motion, forced colors and focus outlines remain available.

RandomTTV is an independent application and is not affiliated with Twitch.
