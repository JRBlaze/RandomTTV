//! Authenticated commands for the bundled controller. No arbitrary URLs, paths or tokens cross this boundary.
use crate::{Category, Preferences, load, save, valid_id};
use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use discovery::{Deck, Direction};
use randomttv_twitch::{BUNDLED_CLIENT_ID, Twitch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{future::Future, path::PathBuf, sync::Arc};
use tokio::sync::Mutex;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
enum Command {
    Load,
    Save {
        settings: Preferences,
    },
    Restore,
    Account,
    Begin,
    Activate {
        code: String,
    },
    Poll,
    PlayerSession,
    PlayerSignIn,
    Disconnect,
    Search {
        query: String,
    },
    Pick {
        ids: Vec<String>,
        maximum: u32,
        #[serde(default)]
        language: String,
        direction: Direction,
    },
    Open {
        login: String,
    },
    Check,
    Install {
        version: String,
    },
}

#[derive(serde::Serialize, Debug, Default, PartialEq)]
pub struct PlayerSession {
    pub active: bool,
    pub login: Option<String>,
    pub open: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum PlayerAction {
    Inspect,
    SignIn,
    Clear,
}

pub trait Native: Send + Sync + 'static {
    fn player(&self, action: PlayerAction) -> Result<PlayerSession, String>;
    fn open(&self, url: String) -> Result<(), String>;
    fn update(
        &self,
        version: Option<String>,
    ) -> impl Future<Output = Result<Option<String>, String>> + Send;
}

struct App<N> {
    dir: PathBuf,
    native: Arc<N>,
    profile: Mutex<()>,
    twitch: Twitch,
    deck: Mutex<Deck>,
    writing: Mutex<()>,
    updating: Mutex<()>,
}

pub fn router<N: Native>(dir: PathBuf, native: N, twitch: Twitch) -> Router {
    let state = Arc::new(App {
        dir,
        native: Arc::new(native),
        profile: Mutex::default(),
        twitch,
        deck: Mutex::default(),
        writing: Mutex::default(),
        updating: Mutex::default(),
    });
    Router::new()
        .route("/api", post(handle::<N>))
        .with_state(state)
}

async fn handle<N: Native>(
    State(app): State<Arc<App<N>>>,
    Json(cmd): Json<Command>,
) -> Result<Json<Value>, (StatusCode, Json<String>)> {
    app.execute(cmd)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(e)))
}

impl<N: Native> App<N> {
    async fn player(&self, action: PlayerAction) -> Result<PlayerSession, String> {
        // WebView2 profile queries cannot run on the GUI thread.
        let _guard = self.profile.lock().await;
        let host = self.native.clone();
        tokio::task::spawn_blocking(move || host.player(action))
            .await
            .unwrap_or(Err("Could not access the Twitch player profile.".into()))
    }

    async fn execute(&self, cmd: Command) -> Result<Value, String> {
        let twitch = &self.twitch;
        let dir = self.dir.clone();
        Ok(match cmd {
            Command::Load => json!(
                tokio::task::spawn_blocking(move || load(&dir))
                    .await
                    .unwrap_or(Err("Could not open preferences.".into()))?
            ),
            Command::Save { settings } => {
                let _guard = self.writing.lock().await;
                tokio::task::spawn_blocking(move || save(&dir, &settings))
                    .await
                    .unwrap_or(Err("Could not write preferences.".into()))?;
                Value::Null
            }
            Command::Restore => json!(twitch.restore(BUNDLED_CLIENT_ID).await?),
            Command::Account => json!(twitch.account().await?),
            Command::Begin => json!(twitch.begin(BUNDLED_CLIENT_ID).await?),
            Command::Poll => json!(twitch.poll().await?),
            Command::PlayerSession => json!(self.player(PlayerAction::Inspect).await?),
            Command::PlayerSignIn => json!(self.player(PlayerAction::SignIn).await?),
            Command::Disconnect => {
                let (disconnected, cleared) =
                    tokio::join!(twitch.disconnect(), self.player(PlayerAction::Clear));
                // Forget cached channels even if the OS could not delete the saved credential.
                *self.deck.lock().await = Deck::default();
                return disconnected.and(cleared).map(|_| Value::Null);
            }
            Command::Activate { code } => {
                if code.is_empty()
                    || code.len() > 32
                    || !code.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                {
                    return Err("Invalid sign-in code.".into());
                }
                self.native.open(format!(
                    "https://www.twitch.tv/activate?public=true&device-code={code}"
                ))?;
                Value::Null
            }
            Command::Open { login } => {
                if login.is_empty()
                    || login.len() > 25
                    || !login
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'_')
                {
                    return Err("Invalid Twitch channel.".into());
                }
                self.native.open(format!("https://www.twitch.tv/{login}"))?;
                Value::Null
            }
            Command::Search { query } => {
                if query.len() > 512 {
                    return Err("Use a shorter category name.".into());
                }
                json!(twitch.search::<Category>(&query).await?)
            }
            Command::Pick {
                ids,
                maximum,
                language,
                direction,
            } => {
                if maximum > 10_000_000
                    || !crate::valid_language(&language)
                    || ids.iter().any(|id| !valid_id(id))
                {
                    return Err("Check your stream filters.".into());
                }
                let mut deck = self.deck.lock().await;
                deck.set_language(&language);
                let language = language.as_str();
                let stream = deck
                    .pick(&ids, maximum, direction, |game, after| async move {
                        twitch.streams(&game, after.as_deref(), language).await
                    })
                    .await?;
                json!(stream)
            }
            Command::Check | Command::Install { .. } => {
                let _guard = self
                    .updating
                    .try_lock()
                    .map_err(|_| "An update is already in progress.")?;
                let version = if let Command::Install { version } = cmd {
                    Some(version)
                } else {
                    None
                };
                json!(self.native.update(version).await?)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use axum::routing::get;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::net::TcpListener;
    use tower::ServiceExt;

    #[derive(Default)]
    struct TestHost {
        fail_profile: bool,
    }
    impl Native for TestHost {
        fn player(&self, action: PlayerAction) -> Result<PlayerSession, String> {
            if self.fail_profile {
                return Err("Player unavailable.".into());
            }
            Ok(PlayerSession {
                open: action == PlayerAction::SignIn,
                ..Default::default()
            })
        }
        fn open(&self, url: String) -> Result<(), String> {
            if url.ends_with("unavailable") {
                return Err("Browser unavailable.".into());
            }
            assert!(
                url == "https://www.twitch.tv/activate?public=true&device-code=A-1"
                    || url == "https://www.twitch.tv/artist_23"
            );
            Ok(())
        }
        async fn update(&self, version: Option<String>) -> Result<Option<String>, String> {
            tokio::task::yield_now().await;
            if version.as_deref() == Some("0.9.0") {
                return Err("Update no longer available.".into());
            }
            assert!(version.is_none() || version.as_deref() == Some("1.0.1"));
            Ok(Some("1.0.1".into()))
        }
    }

    async fn call(router: &Router, command: Value, status: u16) -> Value {
        let req = Request::post("/api")
            .header("Content-Type", "application/json")
            .body(Body::from(command.to_string()))
            .unwrap();
        let res = router.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), status, "{command}");
        serde_json::from_slice(&to_bytes(res.into_body(), 10000).await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn profile_errors_are_visible_including_during_disconnect() {
        let tmp = tempfile::tempdir().unwrap();
        let app = router(
            tmp.path().to_owned(),
            TestHost { fail_profile: true },
            Twitch::for_testing("http://127.0.0.1:0"),
        );
        for action in ["playerSignIn", "playerSession", "disconnect"] {
            assert_eq!(
                call(&app, json!({"action": action}), 400).await,
                "Player unavailable."
            );
        }
    }

    #[tokio::test]
    async fn routes() {
        let tmp = tempfile::tempdir().unwrap();
        let app = router(
            tmp.path().to_owned(),
            TestHost::default(),
            Twitch::for_testing("http://127.0.0.1:0"),
        );
        let mut prefs = call(&app, json!({"action":"load"}), 200).await;
        for (action, open) in [("playerSession", false), ("playerSignIn", true)] {
            assert_eq!(
                call(&app, json!({"action":action}), 200).await,
                json!({"active":false,"open":open,"login":null})
            );
        }
        prefs["volume"] = json!(31);
        call(&app, json!({"action":"save","settings":prefs}), 200).await;
        assert_eq!(
            call(&app, json!({"action":"load"}), 200).await["volume"],
            31
        );
        for cmd in [
            json!({"action":"account"}),
            json!({"action":"disconnect"}),
            json!({"action":"activate","code":"A-1"}),
            json!({"action":"open","login":"artist_23"}),
            json!({"action":"check"}),
            json!({"action":"install","version":"1.0.1"}),
            json!({"action":"search","query":""}),
        ] {
            call(&app, cmd, 200).await;
        }
        for cmd in [
            json!({"action":"poll"}),
            json!({"action":"activate","code":"#"}),
            json!({"action":"activate","code":"unavailable"}),
            json!({"action":"open","login":"unavailable"}),
            json!({"action":"open","login":"../.."}),
            json!({"action":"install","version":"0.9.0"}),
            json!({"action":"pick","ids":["a"],"direction":"up","maximum":100}),
            json!({"action":"pick","ids":["3"],"direction":"down","maximum":10,"language":"invalid"}),
            json!({"action":"pick","ids":["12"],"direction":"shuffle","maximum":0}),
            json!({"action":"search","query":"Art"}),
            json!({"action":"search","query":"a".repeat(513)}),
        ] {
            call(&app, cmd, 400).await;
        }
        prefs["volume"] = json!(101);
        call(&app, json!({"action":"save","settings":prefs}), 400).await;
        assert_eq!(
            call(&app, json!({"action":"load"}), 200).await["volume"],
            31
        );
        std::fs::write(tmp.path().join("settings.json"), "{").unwrap();
        call(&app, json!({"action":"load"}), 400).await;
        let (version, error) = tokio::join!(
            biased;
            call(&app, json!({"action":"check"}), 200),
            call(&app, json!({"action":"install","version":"1.0.1"}), 400)
        );
        assert_eq!(version, "1.0.1");
        assert_eq!(error, "An update is already in progress.");
    }

    #[tokio::test]
    async fn sign_in_search_pick_restore_and_disconnect_with_local_twitch() {
        let online = Arc::new(AtomicBool::new(true));
        let available = online.clone();
        let mock = Router::new()
            .route(
                "/device",
                post(|| async {
                    Json(json!({
                        "device_code":"private", "user_code":"A-1", "interval":1, "expires_in":300
                    }))
                }),
            )
            .route(
                "/token",
                post(|| async {
                    Json(json!({
                        "access_token":"private", "refresh_token":"private"
                    }))
                }),
            )
            .route(
                "/validate",
                get(move || {
                    let online = available.load(Ordering::Relaxed);
                    async move {
                        if online {
                            Ok(Json(json!({"login":"test","client_id":BUNDLED_CLIENT_ID})))
                        } else {
                            Err(StatusCode::SERVICE_UNAVAILABLE)
                        }
                    }
                }),
            )
            .route(
                "/search/categories",
                get(|| async {
                    Json(json!({
                        "data":[{"name":"Art", "id":"3"}]
                    }))
                }),
            )
            .route(
                "/streams",
                get(|| async {
                    Json(json!({"data":[{
                        "game_id":"3", "game_name":"Art", "title":"Painting","language":"es",
                        "user_login":"artist_23", "user_name":"Artist_23", "viewer_count":5
                    }]}))
                }),
            )
            .route("/revoke", post(|| async { StatusCode::OK }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let twitch = Twitch::for_testing(&format!("http://{}", listener.local_addr().unwrap()));
        let server = tokio::spawn(axum::serve(listener, mock).into_future());
        let tmp = tempfile::tempdir().unwrap();
        let app = router(tmp.path().to_owned(), TestHost::default(), twitch);
        assert!(call(&app, json!({"action":"restore"}), 200).await.is_null());
        let challenge = call(&app, json!({"action":"begin"}), 200).await;
        assert_eq!(challenge["userCode"], "A-1");
        assert!(!challenge.to_string().contains("private"));
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let user = call(&app, json!({"action":"poll"}), 200).await;
        assert_eq!(user, json!({"login":"test","persistent":true}));
        call(&app, json!({"action":"begin"}), 400).await;
        let found = call(&app, json!({"action":"search","query":"art"}), 200).await;
        assert_eq!(found[0]["id"], "3");
        let pick =
            json!({"action":"pick","ids":["3"],"maximum":5,"direction":"shuffle","language":"es"});
        assert_eq!(
            call(&app, pick.clone(), 200).await["user_login"],
            "artist_23"
        );
        let mismatch =
            json!({"action":"pick","ids":["3"],"maximum":5,"direction":"up","language":"de"});
        assert!(
            call(&app, mismatch, 400)
                .await
                .as_str()
                .unwrap()
                .contains("No matching")
        );
        online.store(false, Ordering::Relaxed);
        for action in ["account", "restore"] {
            call(&app, json!({"action":action}), 400).await;
        }
        online.store(true, Ordering::Relaxed);
        assert_eq!(call(&app, json!({"action":"restore"}), 200).await, user);
        call(&app, json!({"action":"disconnect"}), 200).await;
        assert!(call(&app, json!({"action":"restore"}), 200).await.is_null());
        let error = call(&app, pick, 400).await;
        assert!(error.as_str().unwrap().contains("Connect"));
        server.abort();
    }
}
