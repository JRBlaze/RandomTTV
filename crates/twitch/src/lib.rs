//! Twitch public-client device authorization and authenticated, read-only Helix calls.
//! Call restore on startup and account at least hourly while the application is open.

use std::{sync::Arc, time::Duration};

use keyring::Entry;
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::{sync::Mutex, task::spawn_blocking, time::Instant};

pub const BUNDLED_CLIENT_ID: &str = match option_env!("TWITCH_CLIENT_ID") {
    Some(id) => id,
    None => "h5i3cmvp8j9s2t4srzpm6lhhu07csg",
};

const CONNECT: &str = "Connect to Twitch to find live channels.";
const EXPIRED: &str = "Your Twitch session expired. Connect again.";
const DEVICE_ERROR: &str = "Twitch sign-in expired or was declined. Start a new sign-in.";
const INVALID_ID: &str = "Check that your Twitch Client ID belongs to a registered public app.";
const INVALID_RESPONSE: &str = "Twitch returned unexpected data. Try again.";
const UNAVAILABLE: &str = "Twitch is unavailable. Check your connection and try again.";
const LIMITED: &str = "Twitch is limiting requests. Wait a minute and try again.";
const KEYRING_ERROR: &str =
    "Couldn't remove the saved session. Disconnect RandomTTV in Twitch Settings → Connections.";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub login: String,
    pub persistent: bool,
}

// Explicit allowlist for IPC. The confidential device code stays in Rust.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Deserialize)]
struct Challenge {
    device_code: String,
    user_code: String,
    expires_in: u64,
    interval: u64,
}

struct Pending {
    client_id: String,
    code: String,
    expires: Instant,
    interval: Duration,
    next: Instant,
}

#[derive(Deserialize, Serialize)]
struct Tokens {
    access_token: String,
    refresh_token: String,
}

#[derive(Deserialize, Serialize)]
struct Grant {
    client_id: String,
    tokens: Tokens,
    #[serde(skip)]
    persistent: bool,
}

#[derive(Default)]
struct Session {
    grant: Option<Grant>,
    pending: Option<Pending>,
}

impl Session {
    fn authorized(&self) -> Result<&Grant, String> {
        self.grant.as_ref().ok_or_else(|| CONNECT.to_owned())
    }
}

/// Clones share one grant. Only authentication and refresh operations are serialized.
#[derive(Clone)]
pub struct Twitch {
    http: Client,
    oauth: String,
    helix: String,
    key: Option<Arc<Entry>>,
    session: Arc<Mutex<Session>>,
}

impl Default for Twitch {
    fn default() -> Self {
        Self::configured(
            "https://id.twitch.tv/oauth2",
            "https://api.twitch.tv/helix",
            Entry::new("RandomTTV", "twitch-oauth").ok(),
        )
    }
}

impl Twitch {
    fn configured(oauth: &str, helix: &str, key: Option<Entry>) -> Self {
        Self {
            http: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(15))
                .build()
                .expect("initialize native HTTPS"),
            oauth: oauth.into(),
            helix: helix.into(),
            key: key.map(Arc::new),
            session: Arc::default(),
        }
    }

    /// Use a private in-memory credential entry and an integration-test HTTP server.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_testing(base_url: &str) -> Self {
        let entry = Entry::new_with_credential(Box::<keyring::mock::MockCredential>::default());
        Self::configured(base_url, base_url, Some(entry))
    }
}

async fn send(request: RequestBuilder) -> Result<Response, String> {
    let response = request.send().await.map_err(|_| UNAVAILABLE)?;
    match response.status() {
        StatusCode::TOO_MANY_REQUESTS => Err(LIMITED.into()),
        s if s.is_success() || s.is_client_error() => Ok(response),
        _ => Err(UNAVAILABLE.into()),
    }
}

async fn decode<T: DeserializeOwned>(response: Response) -> Result<T, String> {
    if !response.status().is_success() {
        return Err(INVALID_RESPONSE.into());
    }
    response.json().await.map_err(bad_data)
}

fn bad_data(_: reqwest::Error) -> String {
    INVALID_RESPONSE.into()
}

impl Twitch {
    pub fn new() -> Self {
        Self::default()
    }

    /// Restore only a matching client. A missing keychain never causes a plaintext fallback.
    pub async fn restore(&self, client_id: &str) -> Result<Option<Account>, String> {
        let mut state = self.session.lock().await;
        let key = self.key.clone();
        let saved = spawn_blocking(move || {
            let raw = key?.get_password().ok()?;
            serde_json::from_str::<Grant>(&raw).ok()
        })
        .await
        .unwrap_or_default();
        let Some(mut grant) = saved.filter(|g| g.client_id == client_id.trim()) else {
            return Ok(None);
        };
        grant.persistent = true;
        state.grant = Some(grant);
        self.validate(&mut state).await.map(Some)
    }

    pub async fn begin(&self, client_id: &str) -> Result<Device, String> {
        let id = client_id.trim();
        if id.is_empty() || id.len() > 64 || !id.bytes().all(|ch| ch.is_ascii_alphanumeric()) {
            return Err(INVALID_ID.into());
        }
        let mut state = self.session.lock().await;
        if state.grant.is_some() {
            return Err("Disconnect your current Twitch account first.".into());
        }
        let response = send(
            self.http
                .post(format!("{}/device", self.oauth))
                .form(&[("client_id", id), ("scopes", "")]),
        )
        .await?;
        if response.status().is_client_error() {
            return Err(INVALID_ID.into());
        }
        let challenge: Challenge = decode(response).await?;
        let user_code = challenge.user_code;
        if !(1..=32).contains(&user_code.len())
            || !user_code
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-')
        {
            return Err(INVALID_RESPONSE.into());
        }
        let now = Instant::now();
        let interval = challenge.interval.clamp(1, 3600);
        let expires_in = challenge.expires_in.min(86_400);
        state.pending = Some(Pending {
            client_id: id.to_owned(),
            code: challenge.device_code,
            expires: now + Duration::from_secs(expires_in),
            interval: Duration::from_secs(interval),
            next: now + Duration::from_secs(interval),
        });
        // Never pass a server-supplied URL to an operating system opener.
        Ok(Device {
            verification_uri: format!(
                "https://www.twitch.tv/activate?public=true&device-code={user_code}"
            ),
            user_code,
            interval,
            expires_in,
        })
    }

    /// Early polling is a no-op. The server's minimum polling interval is enforced here.
    pub async fn poll(&self) -> Result<Option<Account>, String> {
        let mut state = self.session.lock().await;
        let pending = state.pending.as_mut().ok_or(DEVICE_ERROR)?;
        let now = Instant::now();
        if now >= pending.expires {
            state.pending = None;
            return Err(DEVICE_ERROR.into());
        }
        if now < pending.next {
            return Ok(None);
        }
        pending.next = now + pending.interval;
        let response = send(self.http.post(format!("{}/token", self.oauth)).form(&[
            ("client_id", pending.client_id.as_str()),
            ("device_code", &pending.code),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("scopes", ""),
        ]))
        .await?;
        if response.status().is_client_error() {
            let body: serde_json::Value = response.json().await.map_err(bad_data)?;
            match body["message"].as_str() {
                Some("authorization_pending") => return Ok(None),
                Some("slow_down") => {
                    pending.interval += Duration::from_secs(5);
                    pending.next = now + pending.interval;
                    return Ok(None);
                }
                _ => {
                    state.pending = None;
                    return Err(DEVICE_ERROR.into());
                }
            }
        }
        let tokens = decode(response).await?;
        let grant = Grant {
            client_id: pending.client_id.clone(),
            tokens,
            persistent: false,
        };
        state.pending = None;
        self.save(&mut state, grant).await;
        self.validate(&mut state).await.map(Some)
    }

    async fn save<'a>(&self, state: &'a mut Session, mut grant: Grant) -> &'a Grant {
        let key = self.key.clone();
        let raw = serde_json::to_string(&grant).ok();
        grant.persistent = spawn_blocking(move || {
            let (entry, json) = key.zip(raw)?;
            entry.set_password(&json).ok()
        })
        .await
        .ok()
        .flatten()
        .is_some();
        state.grant.insert(grant)
    }

    async fn forget(&self, state: &mut Session) -> Result<(), String> {
        if state.grant.take().is_some_and(|grant| grant.persistent) {
            let key = self.key.clone();
            let deleted = spawn_blocking(move || {
                matches!(
                    key?.delete_credential(),
                    Ok(()) | Err(keyring::Error::NoEntry)
                )
                .then_some(())
            })
            .await;
            if !matches!(deleted, Ok(Some(()))) {
                return Err(KEYRING_ERROR.into());
            }
        }
        Ok(())
    }

    /// End a pending sign-in or remove credentials locally and revoke the current token.
    pub async fn disconnect(&self) -> Result<(), String> {
        let mut state = self.session.lock().await;
        state.pending = None;
        let Some(grant) = &state.grant else {
            return Ok(());
        };
        let request = self.http.post(format!("{}/revoke", self.oauth)).form(&[
            ("client_id", &grant.client_id),
            ("token", &grant.tokens.access_token),
        ]);
        let local = self.forget(&mut state).await;
        let _ = send(request).await;
        local
    }

    pub async fn account(&self) -> Result<Option<Account>, String> {
        let mut state = self.session.lock().await;
        if state.grant.is_none() {
            return Ok(None);
        }
        self.validate(&mut state).await.map(Some)
    }

    async fn validate(&self, state: &mut Session) -> Result<Account, String> {
        #[derive(Deserialize)]
        struct Identity {
            client_id: String,
            login: String,
        }

        let check = |grant: &Grant| {
            self.http
                .get(format!("{}/validate", self.oauth))
                .bearer_auth(&grant.tokens.access_token)
        };
        let mut grant = state.authorized()?;
        let mut response = send(check(grant)).await?;
        if response.status() == StatusCode::UNAUTHORIZED {
            grant = self.refresh(state, None).await?;
            response = send(check(grant)).await?;
        }
        if response.status().is_client_error() {
            self.forget(state).await?;
            return Err(EXPIRED.into());
        }
        let identity: Identity = decode(response).await?;
        if identity.client_id != grant.client_id || identity.login.is_empty() {
            self.forget(state).await?;
            return Err(EXPIRED.into());
        }
        Ok(Account {
            login: identity.login,
            persistent: grant.persistent,
        })
    }

    async fn refresh<'a>(
        &self,
        state: &'a mut Session,
        rejected: Option<&str>,
    ) -> Result<&'a Grant, String> {
        let grant = state.authorized()?;
        // A concurrent request may have already rotated the single-use refresh token.
        if rejected.is_some_and(|old| old != grant.tokens.access_token) {
            return state.authorized();
        }
        let response = send(self.http.post(format!("{}/token", self.oauth)).form(&[
            ("client_id", grant.client_id.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", &grant.tokens.refresh_token),
        ]))
        .await?;
        if response.status().is_client_error() {
            self.forget(state).await?;
            return Err(EXPIRED.into());
        }
        let replacement = Grant {
            client_id: grant.client_id.clone(),
            tokens: decode(response).await?,
            persistent: false,
        };
        Ok(self.save(state, replacement).await)
    }

    async fn get<T: DeserializeOwned>(
        &self,
        endpoint: &str,
        params: &[(&str, &str)],
    ) -> Result<T, String> {
        let request = |grant: &Grant| {
            self.http
                .get(format!("{}/{}", self.helix, endpoint))
                .query(params)
                .header("Client-Id", &grant.client_id)
                .bearer_auth(&grant.tokens.access_token)
        };
        let (initial, token) = {
            let state = self.session.lock().await;
            let grant = state.authorized()?;
            (request(grant), grant.tokens.access_token.clone())
        };
        let mut response = send(initial).await?;
        if response.status() == StatusCode::UNAUTHORIZED {
            let retry = {
                let mut state = self.session.lock().await;
                request(self.refresh(&mut state, Some(&token)).await?)
            };
            response = send(retry).await?;
        }
        decode(response).await
    }

    pub async fn search<T: DeserializeOwned>(&self, query: &str) -> Result<Vec<T>, String> {
        #[derive(Deserialize)]
        struct Results<T> {
            data: Vec<T>,
        }
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let results: Results<T> = self
            .get("search/categories", &[("query", query), ("first", "20")])
            .await?;
        Ok(results.data)
    }

    /// T represents an entire Helix page including its pagination object.
    pub async fn streams<T: DeserializeOwned>(
        &self,
        game_id: &str,
        after: Option<&str>,
        language: &str,
    ) -> Result<T, String> {
        let mut params = vec![("first", "100"), ("type", "live")];
        if !game_id.is_empty() {
            params.push(("game_id", game_id));
        }
        if !language.is_empty() {
            params.push(("language", language));
        }
        if let Some(cursor) = after {
            params.push(("after", cursor));
        }
        self.get("streams", &params).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, body::Bytes, http::request::Parts};
    use keyring::mock::MockCredential;
    use serde_json::{Value, json};
    use std::{collections::VecDeque, sync::Mutex as StdMutex};
    use tokio::net::TcpListener;

    const ID: &str = "abc123";
    const DEVICE: &str = r#"{"device_code":"private","user_code":"WXYZ-42","interval":5,"expires_in":300,"verification_uri":"https://malicious.example"}"#;
    const TOKENS: &str = r#"{"access_token":"old","refresh_token":"refresh+/="}"#;
    const ROTATED: &str = r#"{"access_token":"new","refresh_token":"rotated"}"#;
    const VALID: &str = r#"{"client_id":"abc123","login":"alice"}"#;
    const PAGE: &str = r#"{"data":[{"id":"3","name":"Drawing"}],"pagination":{"cursor":"next"}}"#;

    struct Mock {
        api: Twitch,
        calls: Arc<StdMutex<Vec<String>>>,
        server: tokio::task::JoinHandle<std::io::Result<()>>,
    }

    impl Mock {
        async fn new(replies: &[(u16, &'static str)]) -> Self {
            let replies = Arc::new(StdMutex::new(VecDeque::from(replies.to_vec())));
            let calls = Arc::new(StdMutex::new(Vec::new()));
            let captured = calls.clone();
            let router = Router::new().fallback(move |parts: Parts, body: Bytes| {
                let calls = captured.clone();
                let replies = replies.clone();
                async move {
                    let body = String::from_utf8(body.to_vec()).unwrap();
                    calls.lock().unwrap().push(format!(
                        "{} {} {:?} {}",
                        parts.method, parts.uri, parts.headers, body
                    ));
                    let (status, body) = replies.lock().unwrap().pop_front().unwrap();
                    (StatusCode::from_u16(status).unwrap(), body)
                }
            });
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let server = tokio::spawn(axum::serve(listener, router).into_future());
            let api = Twitch::for_testing(&base);
            Self { api, calls, server }
        }

        fn call(&self, index: usize) -> String {
            self.calls.lock().unwrap()[index].clone()
        }

        async fn poll(&self) -> Result<Option<Account>, String> {
            self.api.session.lock().await.pending.as_mut().unwrap().next = Instant::now();
            self.api.poll().await
        }

        fn stored(&self) -> &Entry {
            self.api.key.as_ref().unwrap()
        }

        async fn seed(&self) {
            let mut state = self.api.session.lock().await;
            let grant = Grant {
                client_id: ID.into(),
                tokens: serde_json::from_str(TOKENS).unwrap(),
                persistent: false,
            };
            self.api.save(&mut state, grant).await;
        }

        fn fail_keyring(&self) {
            let mock: &MockCredential = self.stored().get_credential().downcast_ref().unwrap();
            mock.set_error(keyring::Error::Invalid("locked".into(), "test".into()));
        }
    }

    #[test]
    fn production_defaults_are_official_https_origins() {
        keyring::set_default_credential_builder(keyring::mock::default_credential_builder());
        let api = Twitch::new();
        assert_eq!(api.oauth, "https://id.twitch.tv/oauth2");
        assert_eq!(api.helix, "https://api.twitch.tv/helix");
    }

    #[tokio::test]
    async fn device_sign_in_respects_intervals_and_does_not_expose_tokens() {
        let mock = Mock::new(&[
            (200, DEVICE),
            (400, r#"{"message":"authorization_pending"}"#),
            (400, r#"{"message":"slow_down"}"#),
            (200, TOKENS),
            (200, VALID),
            (200, VALID),
            (200, VALID),
            (200, ""),
        ])
        .await;
        let api = &mock.api;
        assert!(api.restore(ID).await.unwrap().is_none());
        assert!(api.account().await.unwrap().is_none());
        assert_eq!(
            api.streams::<Value>("", None, "").await.unwrap_err(),
            CONNECT
        );
        let device = api.begin(" abc123 ").await.unwrap();
        assert_eq!(
            serde_json::to_value(device).unwrap(),
            json!({
                "verificationUri":"https://www.twitch.tv/activate?public=true&device-code=WXYZ-42",
                "userCode":"WXYZ-42", "interval":5, "expiresIn":300
            })
        );
        assert!(mock.call(0).starts_with("POST /device "));
        assert!(mock.call(0).ends_with("client_id=abc123&scopes="));
        assert!(api.poll().await.unwrap().is_none());
        assert_eq!(mock.calls.lock().unwrap().len(), 1);
        assert!(mock.poll().await.unwrap().is_none());
        assert!(mock.poll().await.unwrap().is_none());
        assert_eq!(
            api.session
                .lock()
                .await
                .pending
                .as_ref()
                .unwrap()
                .interval
                .as_secs(),
            10
        );
        let account = mock.poll().await.unwrap().unwrap();
        assert_eq!(
            serde_json::to_value(account).unwrap(),
            json!({"login":"alice","persistent":true})
        );
        assert!(mock.call(3).contains("device_code=private&grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code&scopes="));
        assert!(mock.call(4).contains("Bearer old"));
        assert!(api.begin(ID).await.unwrap_err().contains("Disconnect"));
        assert_eq!(api.clone().account().await.unwrap().unwrap().login, "alice");
        let restarted = Twitch {
            session: Arc::default(),
            ..api.clone()
        };
        assert!(restarted.restore("different").await.unwrap().is_none());
        assert!(restarted.restore(ID).await.unwrap().unwrap().persistent);
        restarted.disconnect().await.unwrap();
        assert!(mock.call(7).starts_with("POST /revoke "));
        assert!(mock.call(7).ends_with("client_id=abc123&token=old"));
        assert!(restarted.restore(ID).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn sign_in_invalid_declined_expired_cancelled_and_untrusted_code() {
        let mock = Mock::new(&[
            (400, "rejected"),
            (
                200,
                r#"{"device_code":"secret","user_code":"&id=a","interval":1,"expires_in":30}"#,
            ),
            (200, DEVICE),
            (400, r#"{"message":"access_denied"}"#),
            (200, DEVICE),
            (200, DEVICE),
        ])
        .await;
        let api = &mock.api;
        for id in ["", "evil\npayload", "rejected"] {
            assert_eq!(api.begin(id).await.unwrap_err(), INVALID_ID);
        }
        assert_eq!(api.begin(ID).await.unwrap_err(), INVALID_RESPONSE);
        api.begin(ID).await.unwrap();
        assert_eq!(mock.poll().await.unwrap_err(), DEVICE_ERROR);
        api.begin(ID).await.unwrap();
        api.session.lock().await.pending.as_mut().unwrap().expires = Instant::now();
        assert_eq!(api.poll().await.unwrap_err(), DEVICE_ERROR);
        api.begin(ID).await.unwrap();
        api.disconnect().await.unwrap();
        assert_eq!(api.poll().await.unwrap_err(), DEVICE_ERROR);
    }

    #[tokio::test]
    async fn helix_encoded_search_pages_and_automatic_refresh() {
        let mock = Mock::new(&[
            (200, PAGE),
            (401, ""),
            (200, ROTATED),
            (200, PAGE),
            (200, PAGE),
        ])
        .await;
        mock.seed().await;
        let api = &mock.api;
        assert!(api.search::<Value>("  ").await.unwrap().is_empty());
        let search = api.search::<Value>(" Art & # ").await.unwrap();
        assert_eq!(search[0]["name"], "Drawing");
        assert!(
            mock.call(0)
                .starts_with("GET /search/categories?query=Art+%26+%23&first=20 ")
        );
        assert!(mock.call(0).contains(r#""client-id": "abc123""#));
        let page = api.streams::<Value>("3", Some("xy+="), "fr").await.unwrap();
        assert_eq!(page["pagination"]["cursor"], "next");
        assert!(
            mock.call(1).starts_with(
                "GET /streams?first=100&type=live&game_id=3&language=fr&after=xy%2B%3D "
            )
        );
        assert!(mock.call(1).contains("Bearer old"));
        assert!(
            mock.call(2).ends_with(
                "client_id=abc123&grant_type=refresh_token&refresh_token=refresh%2B%2F%3D"
            )
        );
        assert!(mock.call(3).contains("Bearer new"));
        assert!(mock.call(3).contains("language=fr"));
        assert!(mock.stored().get_password().unwrap().contains("rotated"));
        api.streams::<Value>("", None, "").await.unwrap();
        assert!(
            mock.call(4)
                .starts_with("GET /streams?first=100&type=live ")
        );
    }

    #[tokio::test]
    async fn expired_token_on_startup_refreshes_once_or_ends_session() {
        let mock = Mock::new(&[
            (401, ""),
            (200, ROTATED),
            (200, VALID),
            (401, ""),
            (200, ROTATED),
            (401, ""),
            (401, ""),
            (400, "invalid refresh token"),
            (200, r#"{"client_id":"other","login":"alice"}"#),
        ])
        .await;
        mock.seed().await;
        assert_eq!(mock.api.restore(ID).await.unwrap().unwrap().login, "alice");
        assert!(mock.call(2).contains("Bearer new"));
        for _ in 0..3 {
            mock.seed().await;
            assert_eq!(mock.api.account().await.unwrap_err(), EXPIRED);
            assert!(mock.api.account().await.unwrap().is_none());
            assert!(mock.stored().get_password().is_err());
        }
    }

    #[tokio::test]
    async fn unavailable_keychain_uses_memory_and_deletion_failures_are_visible() {
        let mock = Mock::new(&[(200, VALID), (200, ""), (200, "")]).await;
        mock.fail_keyring();
        mock.seed().await;
        assert!(!mock.api.account().await.unwrap().unwrap().persistent);
        assert!(mock.stored().get_password().is_err());
        mock.api.disconnect().await.unwrap();
        mock.seed().await;
        mock.fail_keyring();
        assert_eq!(mock.api.disconnect().await.unwrap_err(), KEYRING_ERROR);
        assert!(mock.api.account().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn challenge_and_poll_failures_preserve_server_privacy() {
        let mock = Mock::new(&[
            (502, "server details"),
            (200, "invalid json"),
            (200, DEVICE),
            (429, "server details"),
            (400, "invalid json"),
            (200, "invalid json"),
        ])
        .await;
        assert_eq!(mock.api.begin(ID).await.unwrap_err(), UNAVAILABLE);
        assert_eq!(mock.api.begin(ID).await.unwrap_err(), INVALID_RESPONSE);
        mock.api.begin(ID).await.unwrap();
        for message in [LIMITED, INVALID_RESPONSE, INVALID_RESPONSE] {
            assert_eq!(mock.poll().await.unwrap_err(), message);
        }
        assert!(mock.api.account().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn search_and_streams_handle_expiry_and_retry_limits() {
        let mock = Mock::new(&[
            (429, ""),
            (400, ""),
            (401, ""),
            (200, ROTATED),
            (429, ""),
            (401, ""),
            (400, ""),
        ])
        .await;
        let api = &mock.api;
        assert_eq!(api.search::<Value>("art").await.unwrap_err(), CONNECT);
        mock.seed().await;
        assert_eq!(api.search::<Value>("art").await.unwrap_err(), LIMITED);
        assert_eq!(
            api.search::<Value>("art").await.unwrap_err(),
            INVALID_RESPONSE
        );
        assert_eq!(
            api.streams::<Value>("3", None, "").await.unwrap_err(),
            LIMITED
        );
        assert_eq!(
            api.streams::<Value>("3", None, "").await.unwrap_err(),
            EXPIRED
        );
        assert!(api.account().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn failed_refresh_and_retries_do_not_spend_tokens_twice() {
        let mock = Mock::new(&[
            (401, ""),
            (500, ""),
            (401, ""),
            (200, "malformed"),
            (401, ""),
            (200, ROTATED),
            (502, ""),
        ])
        .await;
        mock.seed().await;
        for message in [UNAVAILABLE, INVALID_RESPONSE, UNAVAILABLE] {
            assert_eq!(mock.api.search::<Value>("art").await.unwrap_err(), message);
        }
        let mut state = mock.api.session.lock().await;
        let grant = mock.api.refresh(&mut state, Some("old")).await.unwrap();
        assert_eq!(grant.tokens.access_token, "new");
        assert_eq!(mock.calls.lock().unwrap().len(), 7);
        mock.api.forget(&mut state).await.unwrap();
        assert!(mock.api.refresh(&mut state, Some("new")).await.is_err());
        assert_eq!(mock.api.validate(&mut state).await.unwrap_err(), CONNECT);
    }

    #[tokio::test]
    async fn invalid_credentials_clear_memory_even_when_keyring_is_locked() {
        let mock = Mock::new(&[
            (401, ""),
            (200, ROTATED),
            (500, ""),
            (200, "malformed identity"),
            (400, ""),
            (401, ""),
            (400, ""),
            (200, r#"{"client_id":"other","login":"eve"}"#),
        ])
        .await;
        mock.seed().await;
        assert_eq!(mock.api.account().await.unwrap_err(), UNAVAILABLE);
        assert_eq!(mock.api.account().await.unwrap_err(), INVALID_RESPONSE);
        for _ in 0..3 {
            mock.seed().await;
            mock.fail_keyring();
            assert_eq!(mock.api.account().await.unwrap_err(), KEYRING_ERROR);
            assert!(mock.api.account().await.unwrap().is_none());
        }
    }

    #[tokio::test]
    async fn missing_keychain_falls_back_to_session_only() {
        let mut mock = Mock::new(&[(200, ""), (200, VALID)]).await;
        mock.seed().await;
        mock.api.key = None;
        assert_eq!(mock.api.disconnect().await.unwrap_err(), KEYRING_ERROR);
        assert!(mock.api.restore(ID).await.unwrap().is_none());
        mock.seed().await;
        assert!(!mock.api.account().await.unwrap().unwrap().persistent);
    }

    #[tokio::test]
    async fn network_failures_preserve_grant_and_hide_server_details() {
        let mock = Mock::new(&[
            (429, "secret"),
            (503, "secret"),
            (302, "secret"),
            (400, "secret"),
            (200, "secret"),
        ])
        .await;
        mock.seed().await;
        for message in [
            LIMITED,
            UNAVAILABLE,
            UNAVAILABLE,
            INVALID_RESPONSE,
            INVALID_RESPONSE,
        ] {
            assert_eq!(
                mock.api.streams::<Value>("", None, "").await.unwrap_err(),
                message
            );
        }
        mock.server.abort();
        let _ = mock.server.await;
        assert_eq!(mock.api.account().await.unwrap_err(), UNAVAILABLE);
        assert!(mock.api.session.lock().await.grant.is_some());
    }
}
