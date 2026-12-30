//! Serve the desktop UI and the remote-script player on separate ephemeral origins.
//! Only the native window receives the per-launch API token.
use axum::{
    Router,
    extract::Request,
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, Uri, header},
    middleware::{self, Next},
    response::IntoResponse,
    routing::{MethodRouter, get},
};
use rand::distr::{Alphanumeric, SampleString};
use std::{io, net::Ipv4Addr};
use tokio::net::TcpListener;

pub struct Bridge {
    pub origin: String,
    pub player: String,
    pub token: String,
}

fn exact(headers: &HeaderMap, name: HeaderName, expected: &str) -> bool {
    headers
        .get_all(name)
        .iter()
        .map(HeaderValue::as_bytes)
        .eq([expected.as_bytes()])
}

fn file_key(path: &str, player: bool) -> Option<&str> {
    match (player, path) {
        (false, "/") => Some("index.html"),
        (false, "/standby.png" | "/logo.svg") | (true, "/player.html") => Some(&path[1..]),
        _ => {
            // Vite emits flat chunks. Share preload helpers, never the other entry point.
            let name = path.strip_prefix("/assets/")?;
            let other_entry = if player { "index-" } else { "player-" };
            (name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                && (name.ends_with(".js") || name.ends_with(".css"))
                && !name.starts_with(other_entry))
            .then_some(&path[1..])
        }
    }
}

fn files<F>(assets: F, player: bool) -> MethodRouter
where
    F: Fn(String) -> Option<(String, Vec<u8>)> + Clone + Send + Sync + 'static,
{
    get(move |uri: Uri| {
        let file = file_key(uri.path(), player).and_then(|key| assets(key.to_owned()));
        async move {
            match file {
                Some((mime, bytes)) => ([(header::CONTENT_TYPE, mime)], bytes).into_response(),
                None => StatusCode::NOT_FOUND.into_response(),
            }
        }
    })
}

fn start(socket: TcpListener, host: String, policy: String, router: Router) {
    let policy = HeaderValue::from_str(&policy)
        .expect("policy uses only static text and loopback addresses");
    let router = router.layer(middleware::from_fn(move |req: Request, next: Next| {
        let local = exact(req.headers(), header::HOST, &host);
        let policy = policy.clone();
        async move {
            if !local {
                return StatusCode::FORBIDDEN.into_response();
            }
            let mut response = next.run(req).await;
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_SECURITY_POLICY, policy);
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            headers.insert(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            response
        }
    }));
    tokio::spawn(axum::serve(socket, router).into_future());
}

pub async fn serve<F>(assets: F, api: Router) -> io::Result<Bridge>
where
    F: Fn(String) -> Option<(String, Vec<u8>)> + Clone + Send + Sync + 'static,
{
    serve_on(assets, api, [0, 0]).await
}

async fn bind(port: u16) -> io::Result<(TcpListener, String)> {
    let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
    socket.local_addr().map(|addr| (socket, addr.to_string()))
}

async fn serve_on<F>(
    assets: F,
    api: Router,
    [app_port, player_port]: [u16; 2],
) -> io::Result<Bridge>
where
    F: Fn(String) -> Option<(String, Vec<u8>)> + Clone + Send + Sync + 'static,
{
    // Acquire both listeners before exposing either origin.
    let (app_socket, app_host) = bind(app_port).await?;
    let (player_socket, player_host) = bind(player_port).await?;
    let origin = format!("http://{app_host}");
    let player = format!("http://{player_host}");
    let token = Alphanumeric.sample_string(&mut rand::rng(), 48);
    let bearer = format!("Bearer {token}");
    let trusted = origin.clone();

    let app = api
        .route_layer(middleware::from_fn(move |req: Request, next: Next| {
            let authorized = exact(req.headers(), header::ORIGIN, &trusted)
                && exact(req.headers(), header::AUTHORIZATION, &bearer);
            async move {
                if authorized {
                    next.run(req).await
                } else {
                    StatusCode::FORBIDDEN.into_response()
                }
            }
        }))
        .fallback_service(files(assets.clone(), false));
    let base =
        "default-src 'none'; base-uri 'none'; form-action 'none'; style-src 'self' 'unsafe-inline'";
    start(
        app_socket,
        app_host,
        format!(
            "{base}; script-src 'self'; connect-src 'self'; img-src 'self' https://static-cdn.jtvnw.net; frame-src {player}; frame-ancestors 'none'"
        ),
        app,
    );
    start(
        player_socket,
        player_host,
        format!(
            "{base}; script-src 'self' https://player.twitch.tv; frame-src https://player.twitch.tv; frame-ancestors {origin}"
        ),
        Router::new().fallback_service(files(assets, true)),
    );
    Ok(Bridge {
        origin,
        player,
        token,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::post;
    use reqwest::Client;

    fn asset(key: String) -> Option<(String, Vec<u8>)> {
        (key != "assets/missing.js").then(|| ("text/plain".into(), key.into_bytes()))
    }

    async fn setup() -> (Bridge, Client) {
        let api = Router::new().route("/api", post(|body: String| async move { body }));
        let bridge = serve(asset, api).await.unwrap();
        (bridge, Client::builder().no_proxy().build().unwrap())
    }

    #[tokio::test]
    async fn both_origins_require_a_free_port() {
        let (reserved, _) = bind(0).await.unwrap();
        let port = reserved.local_addr().unwrap().port();
        for pair in [[port, 0], [0, port]] {
            assert!(serve_on(asset, Router::new(), pair).await.is_err());
        }
    }

    #[tokio::test]
    async fn each_origin_serves_only_its_files_with_its_own_policy() {
        let (bridge, client) = setup().await;
        let (ui, player) = (&bridge.origin, &bridge.player);
        assert_ne!(ui, player);
        assert!(
            bridge.token.len() >= 32 && bridge.token.bytes().all(|b| b.is_ascii_alphanumeric())
        );
        for (base, path, key) in [
            (ui, "/", "index.html"),
            (ui, "/standby.png", "standby.png"),
            (ui, "/logo.svg", "logo.svg"),
            (ui, "/assets/index-a_b.js", "assets/index-a_b.js"),
            (ui, "/assets/index-A.css", "assets/index-A.css"),
            (player, "/player.html?channel=example", "player.html"),
            (player, "/assets/player-X.js", "assets/player-X.js"),
            (player, "/assets/preload-1.js", "assets/preload-1.js"),
        ] {
            assert!(base.starts_with("http://127.0.0.1:"));
            let response = client.get(format!("{base}{path}")).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let headers = response.headers();
            assert_eq!(headers[header::CONTENT_TYPE], "text/plain");
            assert_eq!(headers[header::CACHE_CONTROL], "no-store");
            assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
            assert!(!headers.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
            let policy = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
            assert!(!policy.contains(&bridge.token));
            assert!(policy.starts_with("default-src 'none'"));
            if base == ui {
                assert!(policy.contains(&format!("frame-src {player}; frame-ancestors 'none'")));
                assert!(policy.contains("script-src 'self'; connect-src 'self'"));
                assert!(policy.contains("img-src 'self' https://static-cdn.jtvnw.net"));
            } else {
                assert!(policy.contains(&format!(
                    "frame-src https://player.twitch.tv; frame-ancestors {ui}"
                )));
                assert!(policy.contains("script-src 'self' https://player.twitch.tv;"));
                assert!(!policy.contains("connect-src"));
            }
            assert_eq!(response.text().await.unwrap(), key);
        }
        for (base, path) in [
            (ui, "/player.html"),
            (ui, "/assets/player-X.js"),
            (ui, "/assets/missing.js"),
            (ui, "/assets/other.html"),
            (ui, "/assets/dir/app.js"),
            (ui, "/assets/%2fsecret.js"),
            (player, "/"),
            (player, "/logo.svg"),
            (player, "/assets/index-1.js"),
            (player, "/api"),
        ] {
            let response = client.get(format!("{base}{path}")).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
        }
        for base in [ui, player] {
            let response = client
                .get(base)
                .header(header::HOST, "example.org")
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
        }
    }

    #[tokio::test]
    async fn post_requires_a_single_matching_origin_and_ephemeral_token() {
        let (bridge, client) = setup().await;
        let (other, _) = setup().await;
        let url = format!("{}/api", bridge.origin);
        let request = || client.post(&url).header(header::ORIGIN, &bridge.origin);
        let valid = || request().bearer_auth(&bridge.token);
        for attempt in [
            client.post(&url).bearer_auth(&bridge.token),
            client
                .post(&url)
                .header(header::ORIGIN, &bridge.player)
                .bearer_auth(&bridge.token),
            request(),
            request().bearer_auth(&other.token),
            valid().header(header::ORIGIN, &bridge.origin),
            valid().bearer_auth(&bridge.token),
            valid().header(header::HOST, "untrusted.test"),
        ] {
            let response = attempt.send().await.unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
            assert!(
                !response
                    .headers()
                    .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            );
        }
        let response = valid().body("echo").send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.text().await.unwrap(), "echo");
        let response = client
            .post(format!("{}/api", bridge.player))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    }
}
