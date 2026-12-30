#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use randomttv::{
    api::{self, Native, PlayerAction, PlayerSession},
    loopback::{self, Bridge},
};
use randomttv_twitch::Twitch;
use serde_json::json;
use std::{io, time::Duration};
use tauri::{
    AppHandle, Manager, Runtime, WebviewUrl, WebviewWindowBuilder, webview::NewWindowResponse,
};
use tauri_plugin_updater::{Update, UpdaterExt};

// Keep OS side effects separate from checking, downloading and verifying a release.
struct Desktop<R: Runtime> {
    app: AppHandle<R>,
    browse: fn(&str) -> io::Result<()>,
    install: fn(&Update, Vec<u8>) -> tauri_plugin_updater::Result<()>,
    restart: fn(&AppHandle<R>),
}

impl<R: Runtime> Desktop<R> {
    fn new(app: &AppHandle<R>) -> Self {
        Self {
            app: app.clone(),
            browse: webbrowser::open,
            install: Update::install,
            restart: AppHandle::request_restart,
        }
    }
}

impl<R: Runtime> Native for Desktop<R> {
    fn player(&self, action: PlayerAction) -> Result<PlayerSession, String> {
        manage_player(&self.app, action).map_err(|_| {
            match action {
                PlayerAction::Clear => "Could not clear player data. Restart and reset sign-in.",
                _ => "Could not access the player profile. Try again or use Open on Twitch.",
            }
            .to_owned()
        })
    }

    fn open(&self, url: String) -> Result<(), String> {
        (self.browse)(&url)
            .map_err(|_| "Could not open the default browser. Check your browser settings.".into())
    }

    async fn update(&self, version: Option<String>) -> Result<Option<String>, String> {
        let updater = self
            .app
            .updater_builder()
            .timeout(Duration::from_secs(12))
            .build()
            .map_err(|_| "Updates are unavailable in this build.")?;
        let available = updater
            .check()
            .await
            .map_err(|_| "Could not check GitHub for releases. Try again later.")?;
        let Some(requested) = version else {
            return Ok(available.map(|release| release.version));
        };
        // Recheck the feed on consent, and never silently install a different release.
        let mut release = available
            .filter(|release| release.version == requested)
            .ok_or("That update is no longer available. Check again.")?;
        release.timeout = Some(Duration::from_secs(600));
        let bytes = release
            .download(|_, _| {}, || {})
            .await
            .map_err(|_| "Could not download and verify the update. Try again later.")?;
        (self.install)(&release, bytes)
            .map_err(|_| "Could not install the update. Check disk space and permissions.")?;
        // Windows exits as the installer starts. Other platforms return here.
        (self.restart)(&self.app);
        Ok(None)
    }
}

fn initialization(bridge: &Bridge) -> String {
    let config = json!({
        "player": bridge.player, "token": bridge.token,
        "platform": std::env::consts::OS, "version": env!("CARGO_PKG_VERSION")
    });
    format!(
        "if (window === window.top && location.origin === {}) {{ window.desktop = Object.freeze({config}); }}",
        json!(bridge.origin)
    )
}

fn deny_popup<R: Runtime>(_: tauri::Url, _: impl Sized) -> NewWindowResponse<R> {
    NewWindowResponse::Deny
}

const SIGN_IN: &str = "twitch-sign-in";

fn twitch_navigation(url: &tauri::Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some("www.twitch.tv" | "twitch.tv" | "id.twitch.tv" | "passport.twitch.tv")
        )
}

// This is a local session hint, never proof that Twitch granted a benefit.
// Only the public login label may cross the bridge. Never read the token value.
fn session_hint(cookies: &[tauri::webview::Cookie<'_>], open: bool) -> PlayerSession {
    let active = cookies.iter().any(|c| c.name() == "auth-token");
    let login = cookies
        .iter()
        .find(|c| active && c.name() == "login")
        .map(|c| c.value())
        .filter(|v| {
            (1..=25).contains(&v.len())
                && v.bytes().all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
        })
        .map(str::to_owned);
    PlayerSession {
        active,
        login,
        open,
    }
}

fn close_sign_in<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    match app.get_webview_window(SIGN_IN) {
        Some(window) => window.destroy(),
        None => Ok(()),
    }
}

fn show_sign_in<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(SIGN_IN) {
        return window.unminimize().and_then(|()| window.set_focus());
    }
    // Default app profile shared with main. No initialization script,
    // loopback token, Tauri capabilities or arbitrary URL from the UI.
    let url = "https://www.twitch.tv/login?redirect=%2Fdirectory"
        .parse()
        .expect("static Twitch URL");
    WebviewWindowBuilder::new(app, SIGN_IN, WebviewUrl::External(url))
        .title("Twitch player sign-in · www.twitch.tv")
        .inner_size(880., 720.)
        .center()
        .on_navigation(twitch_navigation)
        .on_new_window(deny_popup)
        .build()
        .map(drop)
}

fn manage_player<R: Runtime>(
    app: &AppHandle<R>,
    action: PlayerAction,
) -> tauri::Result<PlayerSession> {
    let main = app
        .get_webview_window("main")
        .ok_or(tauri::Error::WindowNotFound)?;
    let inspect = || {
        let url = "https://embed.twitch.tv/"
            .parse()
            .expect("static embed URL");
        main.cookies_for_url(url)
            .map(|cookies| session_hint(&cookies, app.get_webview_window(SIGN_IN).is_some()))
    };
    match action {
        PlayerAction::Inspect => inspect(),
        PlayerAction::SignIn => show_sign_in(app).and_then(|()| inspect()),
        // Still clear the app profile if the window closed concurrently.
        PlayerAction::Clear => close_sign_in(app)
            .and(main.clear_all_browsing_data())
            .map(|()| PlayerSession::default()),
    }
}

fn window_event<R: Runtime>(window: &tauri::Window<R>, event: &tauri::WindowEvent) {
    if window.label() == "main" && matches!(event, tauri::WindowEvent::Destroyed) {
        let _ = close_sign_in(window.app_handle());
    }
}

fn open_window<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let bridge = app.state::<Bridge>();
    // Wry enables autoplay by default on all three desktop engines.
    WebviewWindowBuilder::new(
        app,
        "main",
        WebviewUrl::External(bridge.origin.parse().map_err(tauri::Error::InvalidUrl)?),
    )
    .title("RandomTTV")
    .inner_size(1220., 780.)
    .min_inner_size(680., 590.)
    .center()
    .initialization_script(initialization(&bridge))
    .on_new_window(deny_popup)
    .build()?;
    Ok(())
}

fn setup<R: Runtime>(app: &mut tauri::App<R>) -> Result<(), Box<dyn std::error::Error>> {
    let api = api::router(
        app.path().app_config_dir()?,
        Desktop::new(app.handle()),
        Twitch::new(),
    );
    let handle = app.handle().clone();
    let bridge = tauri::async_runtime::block_on(loopback::serve(
        move |key| {
            let asset = handle.asset_resolver().get(key)?;
            Some((asset.mime_type, asset.bytes))
        },
        api,
    ));
    attach(app.handle(), bridge)
}

fn attach<R: Runtime>(
    app: &AppHandle<R>,
    bridge: io::Result<Bridge>,
) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(bridge?);
    open_window(app)?;
    Ok(())
}

fn context<R: Runtime>() -> tauri::Context<R> {
    tauri::generate_context!()
}

fn configured<R: Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder
        .on_window_event(window_event)
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(setup)
}

// Return through Rust's normal shutdown path so native resources and diagnostic
// writers can flush when the last window is closed.
#[cfg(not(target_os = "macos"))]
fn run_desktop<R: Runtime>(app: tauri::App<R>) -> std::process::ExitCode {
    std::process::ExitCode::from(app.run_return(|_, _| {}) as u8)
}

fn main() -> tauri::Result<std::process::ExitCode> {
    let builder = configured(tauri::Builder::default());
    #[cfg(not(target_os = "macos"))]
    {
        builder.build(context()).map(run_desktop)
    }
    #[cfg(target_os = "macos")]
    {
        use tauri::menu::{Menu, MenuItem, MenuItemKind};
        let app = builder.menu(|app| {
            let menu = Menu::default(app)?;
            if let Some(MenuItemKind::Submenu(first)) = menu.items()?.first() {
                let item = MenuItem::with_id(app, "settings", "Settings…", true, Some("Cmd+,"))?;
                first.insert(&item, 2)?;
            }
            Ok(menu)
        }).on_menu_event(|app, event| {
            if event.id() == "settings" && let Some(main) = app.get_webview_window("main") {
                let _ = main.eval("window.dispatchEvent(new KeyboardEvent('keydown', {key: ',', metaKey: true}))");
            }
        }).build(context())?;
        app.run(|app, event| match event {
            tauri::RunEvent::ExitRequested {
                code: None, api, ..
            } => api.prevent_exit(),
            tauri::RunEvent::Reopen { .. } if app.get_webview_window("main").is_none() => {
                let _ = open_window(app);
            }
            _ => {}
        });
        Ok(std::process::ExitCode::SUCCESS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, routing::get};
    use std::sync::atomic::{AtomicBool, Ordering};
    use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};
    use tokio::net::TcpListener;

    #[test]
    fn only_twitch_sign_in_hosts_are_allowed() {
        for url in ["https://www.twitch.tv/login", "https://id.twitch.tv/"] {
            assert!(twitch_navigation(&url.parse().unwrap()));
        }
        for url in [
            "http://www.twitch.tv/",
            "https://www.twitch.tv:8443/",
            "https://user@www.twitch.tv/",
            "https://:pw@www.twitch.tv/",
            "https://www.twitch.tv.evil.example/",
            "http://127.0.0.1:4089/",
            "https://evil.example/?next=https://www.twitch.tv",
        ] {
            assert!(!twitch_navigation(&url.parse().unwrap()));
        }
    }

    #[test]
    fn player_hint_never_exposes_secrets_or_untrusted_labels() {
        use tauri::webview::Cookie;
        for (name, expected) in [
            ("tester_2", Some("tester_2")),
            ("", None),
            ("bad/name", None),
            ("abcdefghijklmnopqrstuvwxy1", None),
        ] {
            let cookies = [
                Cookie::new("login", name),
                Cookie::new("auth-token", "never-export"),
                Cookie::new("other", "private"),
            ];
            assert_eq!(session_hint(&cookies[..1], false), PlayerSession::default());
            assert_eq!(
                json!(session_hint(&cookies, true)),
                json!({"active":true,"open":true,"login":expected})
            );
            assert_eq!(session_hint(&cookies[1..], false).login, None);
        }
    }

    #[test]
    fn isolated_player_profile_and_single_sign_in_window() {
        let app = tauri::test::mock_app();
        let desktop = Desktop::new(app.handle());
        for action in [PlayerAction::Inspect, PlayerAction::Clear] {
            assert!(desktop.player(action).is_err());
        }
        let main = WebviewWindowBuilder::new(app.handle(), "main", WebviewUrl::default())
            .build()
            .unwrap();
        let window = main.as_ref().window();
        assert_eq!(
            desktop.player(PlayerAction::Inspect).unwrap(),
            PlayerSession::default()
        );
        assert_eq!(
            desktop.player(PlayerAction::Clear).unwrap(),
            PlayerSession::default()
        );
        for _ in 0..2 {
            assert!(desktop.player(PlayerAction::SignIn).unwrap().open);
            assert_eq!(app.webview_windows().len(), 2);
            let login = app.get_webview_window(SIGN_IN).unwrap();
            assert_eq!(login.url().unwrap().host_str(), Some("www.twitch.tv"));
            assert_eq!(login.url().unwrap().path(), "/login");
            assert_eq!(login.url().unwrap().query(), Some("redirect=%2Fdirectory"));
        }
        window_event(&window, &tauri::WindowEvent::Focused(true));
        window_event(&window, &tauri::WindowEvent::Destroyed);
        assert_eq!(
            desktop.player(PlayerAction::Clear).unwrap(),
            PlayerSession::default()
        );
        drop(main);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn closing_the_last_window_returns_success() {
        let app = configured(mock_builder())
            .setup(|app| {
                setup(app).unwrap();
                app.get_webview_window("main").unwrap().close().unwrap();
                Ok(())
            })
            .build(context())
            .unwrap();
        assert_eq!(run_desktop(app), std::process::ExitCode::SUCCESS);
    }

    #[test]
    fn bundled_app_has_one_privileged_origin_and_isolated_player() {
        let mut app = configured(mock_builder()).build(context()).unwrap();
        setup(&mut app).unwrap();
        let bridge = app.state::<Bridge>();
        let window = app.get_webview_window("main").unwrap();
        assert_eq!(app.webview_windows().len(), 1);
        assert!(open_window(app.handle()).is_err());
        assert_eq!(
            window.url().unwrap().origin().ascii_serialization(),
            bridge.origin
        );
        let script = initialization(&bridge);
        assert!(script.starts_with(&format!(
            "if (window === window.top && location.origin === {})",
            json!(bridge.origin)
        )));
        assert!(script.contains(&bridge.token) && script.contains(&bridge.player));
        assert!(
            script.contains(env!("CARGO_PKG_VERSION")) && script.contains(std::env::consts::OS)
        );
        assert!(matches!(
            deny_popup::<MockRuntime>("https://example.org".parse().unwrap(), ()),
            NewWindowResponse::Deny
        ));
        tauri::async_runtime::block_on(async {
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            for url in [
                bridge.origin.clone(),
                format!("{}/player.html", bridge.player),
            ] {
                let result = client.get(url).send().await.unwrap();
                assert!(result.status().is_success());
                let html = result.text().await.unwrap();
                assert!(html.contains("<script") && !html.contains(&bridge.token));
            }
        });
    }

    #[test]
    fn startup_reports_invalid_paths_and_unavailable_services() {
        let mut context = mock_context(noop_assets());
        context.config_mut().app.app_directories_override = Some(
            tauri::utils::config::AppDirectoriesOverride::Root("$UNKNOWN/test".into()),
        );
        let mut invalid = mock_builder().build(context).unwrap();
        assert!(setup(&mut invalid).is_err());
        let mut app = tauri::test::mock_app();
        assert!(attach(app.handle(), Err(io::Error::other("port unavailable"))).is_err());
        assert!(app.webview_windows().is_empty());
        setup(&mut app).unwrap();
        let url = &app.state::<Bridge>().origin;
        tauri::async_runtime::block_on(async {
            let response = reqwest::Client::builder()
                .no_proxy()
                .build()
                .unwrap()
                .get(url)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 404);
        });
        let malformed = Bridge {
            origin: "invalid".into(),
            player: String::new(),
            token: String::new(),
        };
        assert!(attach(invalid.handle(), Ok(malformed)).is_err());
        assert!(invalid.webview_windows().is_empty());
    }

    #[tokio::test]
    async fn native_browser_and_unconfigured_update_errors() {
        let mut context = mock_context(noop_assets());
        context
            .config_mut()
            .plugins
            .0
            .insert("updater".into(), json!({"pubkey": KEY, "endpoints": []}));
        let app = configured(mock_builder()).build(context).unwrap();
        let mut desktop = Desktop::new(app.handle());
        desktop.browse = |url| {
            assert_eq!(url, "https://www.twitch.tv/example");
            Ok(())
        };
        desktop
            .open("https://www.twitch.tv/example".into())
            .unwrap();
        desktop.browse = |_| Err(io::Error::other("no browser"));
        assert!(
            desktop
                .open("https://www.twitch.tv/example".into())
                .is_err()
        );
        assert!(
            desktop
                .update(None)
                .await
                .unwrap_err()
                .contains("unavailable")
        );
    }

    // Tauri updater's public test fixture. The signed payload is the four bytes b"test".
    const KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEE0OUVGNDc0NkZBNkU2RDcKUldUWDVxWnZkUFNlcERHV2cyYno4bjZBclFuQk13Z1FLMWdlVm9zb3JjYkx6Y3VuRCtLSitjWWU=";
    const SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUWDVxWnZkUFNlcFBGMnpzanZQL0wvVFF0QkxSbldSdmFxKzRvbUsxVUV1Z3RRcC9VU3JHaUkxdjc2MnNEeTNpZDNhb3I3YlJDOUVUeWVvdDZsTUhIcldvWjVoalVNMVFjPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzkxNjQ5MDUxCWZpbGU6cGF5bG9hZAl2ZXJzaW9uOjIuMC4wCkREcTJDTE9FbDVjUW1DMmVKUkhsblpQVlZpT1pzdTFDanBQS1FvZWk0QS9YQmZrRHFHTzBCK1FNcmNySGdFUTVxVjNtbmU3NXRkRldoSnBxVVhoOUFBPT0=";

    #[tokio::test]
    async fn updates_use_the_real_plugin_and_require_consent_and_a_valid_signature() {
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let package = format!("{base}/payload");
        static VALID: AtomicBool = AtomicBool::new(false);
        static RESTARTED: AtomicBool = AtomicBool::new(false);
        let routes = Router::new()
            .route(
                "/current",
                get(|| async { axum::http::StatusCode::NO_CONTENT }),
            )
            .route(
                "/release",
                get(move || async move {
                    Json(json!({"version":"2.0.0","url":package,"signature":SIGNATURE}))
                }),
            )
            .route(
                "/payload",
                get(|| async {
                    if VALID.load(Ordering::Relaxed) {
                        "test"
                    } else {
                        "bad"
                    }
                }),
            );
        let task = tokio::spawn(axum::serve(server, routes).into_future());
        let build = |endpoint: &str| {
            let mut context = mock_context(noop_assets());
            context.config_mut().plugins.0.insert(
                "updater".into(),
                json!({
                    "pubkey":KEY,"endpoints":[format!("{base}/{endpoint}")],
                    "dangerousInsecureTransportProtocol":true,"requireSignedVersion":true
                }),
            );
            configured(mock_builder()).build(context).unwrap()
        };
        let unavailable = build("missing");
        assert!(
            Desktop::new(unavailable.handle())
                .update(None)
                .await
                .unwrap_err()
                .contains("GitHub")
        );
        let current = build("current");
        assert_eq!(
            Desktop::new(current.handle()).update(None).await.unwrap(),
            None
        );
        let app = build("release");
        let mut desktop = Desktop::new(app.handle());
        desktop.restart = |_| RESTARTED.store(true, Ordering::Relaxed);
        desktop.install = |_, _| Err(tauri_plugin_updater::Error::Network("test".into()));
        let version = Some("2.0.0".to_owned());
        assert_eq!(desktop.update(None).await.unwrap(), version);
        assert!(
            desktop
                .update(Some("2.0.1".into()))
                .await
                .unwrap_err()
                .contains("no longer")
        );
        assert!(
            desktop
                .update(version.clone())
                .await
                .unwrap_err()
                .contains("verify")
        );
        VALID.store(true, Ordering::Relaxed);
        assert!(
            desktop
                .update(version.clone())
                .await
                .unwrap_err()
                .contains("install")
        );
        assert!(!RESTARTED.load(Ordering::Relaxed));
        desktop.install = |release, data| {
            assert_eq!(data, b"test");
            release.verify(&data)
        };
        assert_eq!(desktop.update(version).await.unwrap(), None);
        assert!(RESTARTED.load(Ordering::Relaxed));
        task.abort();
    }
}
