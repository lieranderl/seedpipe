//! Desktop HLS on the API: web apps start, poll, pace and close conversion
//! sessions with the management credential, then play them through signed
//! media paths that need no header (hls.js, `<video>` and `<track>` cannot
//! send one).
//!
//! - `POST /api/v1/torrents/{ih}/files/{file}/hls` starts a session;
//!   `GET|DELETE /api/v1/hls/{id}` and `POST /api/v1/hls/{id}/rate` follow it.
//! - `GET /hls/{id}/{expires}/{signature}/index.m3u8` (and the segments it
//!   names, relative to it) and `.../subs/{track}.vtt` serve its media. The
//!   signature is an HMAC, under a key made at start, of the session id and
//!   the expiry, so a path opens one session only. Session ids are 32 random
//!   bytes.
//!
//! Without a worker ([`with_hls`] not applied) the routes answer
//! `404 hls-unavailable`, and `GET /api/v1/status` reports `"hls": false`.

#[cfg(all(feature = "hls", not(target_os = "android")))]
mod session;

use std::sync::Arc;

use axum::{
    Extension, Json, Router,
    extract::{Path, Request, State, rejection::JsonRejection},
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use seedpipe_engine::Engine;
use serde::Deserialize;

use crate::{Authenticator, problem::Problem};

#[cfg(all(feature = "hls", not(target_os = "android")))]
pub use session::Hls;

/// Stands in for desktop HLS in builds without it: never made, so every
/// route answers `hls-unavailable`.
#[cfg(not(all(feature = "hls", not(target_os = "android"))))]
#[derive(Clone)]
pub(crate) enum Hls {}

#[cfg(not(all(feature = "hls", not(target_os = "android"))))]
impl Hls {
    async fn begin(&self, _: &str, _: u32, _: u64, _: Option<&str>) -> Result<String, Refusal> {
        match *self {}
    }
    async fn status(&self, _: &str) -> Option<Status> {
        match *self {}
    }
    async fn close(&self, _: &str) {
        match *self {}
    }
    async fn rate(&self, _: &str, _: u16) -> Result<(), Refusal> {
        match *self {}
    }
    fn media_path(&self, _: &str) -> Option<String> {
        match *self {}
    }
    fn verify(&self, _: &str, _: &str, _: &str) -> bool {
        match *self {}
    }
    async fn subtitle(&self, _: &str, _: &str) -> Result<Response, StatusCode> {
        match *self {}
    }
    async fn asset(&self, _: &str, _: &str) -> Result<Response, StatusCode> {
        match *self {}
    }
}

/// Serve `hls`'s sessions on the API and its signed media paths, and report
/// `"hls": true` in `GET /api/v1/status`. Apply it after the API routes are
/// in `router` (it is a layer).
#[cfg(all(feature = "hls", not(target_os = "android")))]
pub fn with_hls(router: Router, hls: Hls) -> Router {
    router.layer(Extension(hls))
}

const MANIFEST: &str = "index.m3u8";

/// Why a session was not started or changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(all(feature = "hls", not(target_os = "android"))),
    allow(dead_code)
)]
pub(crate) enum Refusal {
    /// No such torrent, or the file is not a Matroska video.
    NotFound,
    /// No such session (it was closed or expired).
    NoSession,
    BadStart,
    BadAudio,
    BadRate,
    /// Every conversion slot is taken.
    Busy,
    Unavailable,
}

impl Refusal {
    #[cfg(all(feature = "web-ui", not(target_os = "android")))]
    pub(crate) fn status(self) -> StatusCode {
        self.problem().status()
    }

    fn problem(self) -> Problem {
        match self {
            Self::NotFound => NOT_CONVERTIBLE,
            Self::NoSession => NO_SESSION,
            Self::BadStart => Problem::new(
                StatusCode::BAD_REQUEST,
                "invalid-start",
                "start_ms must be at most 30 days",
            ),
            Self::BadAudio => Problem::new(
                StatusCode::BAD_REQUEST,
                "invalid-audio",
                "audio must be a Matroska track number from the file's tracks",
            ),
            Self::BadRate => Problem::new(
                StatusCode::BAD_REQUEST,
                "invalid-rate",
                "percent must be between 50 and 200",
            ),
            Self::Busy => Problem::new(
                StatusCode::TOO_MANY_REQUESTS,
                "hls-busy",
                "every conversion slot is in use; close a session or wait for one to expire",
            ),
            Self::Unavailable => Problem::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "hls-failed-to-start",
                "the conversion could not be started",
            ),
        }
    }
}

const NOT_CONVERTIBLE: Problem = Problem::new(
    StatusCode::NOT_FOUND,
    "not-convertible",
    "no such torrent, or the file is not a Matroska video",
);
const NO_SESSION: Problem = Problem::new(
    StatusCode::NOT_FOUND,
    "hls-session-not-found",
    "no such HLS session; it was closed or expired",
);
const UNAVAILABLE: Problem = Problem::new(
    StatusCode::NOT_FOUND,
    "hls-unavailable",
    "this server does not convert to HLS (start it with --web-hls and the worker)",
);

/// A session's state.
#[cfg_attr(
    not(all(feature = "hls", not(target_os = "android"))),
    allow(dead_code)
)]
pub(crate) enum Status {
    Starting,
    Ready {
        start_ms: u64,
        duration_ms: u64,
        audio: Option<String>,
    },
    /// `conversion`, `unsupported` or `seek`.
    Failed(&'static str),
}

impl Status {
    /// The JSON both the console and the API answer, with `stream` the
    /// manifest's URL once ready (and `subtitles`, the prefix of
    /// `{track}.vtt`, when given).
    pub(crate) fn json(self, stream: &str, subtitles: Option<&str>) -> serde_json::Value {
        match self {
            Self::Starting => serde_json::json!({"state": "starting"}),
            Self::Failed(error) => serde_json::json!({"state": "failed", "error": error}),
            Self::Ready {
                start_ms,
                duration_ms,
                audio,
            } => {
                let mut ready = serde_json::json!({
                    "state": "ready", "stream": stream,
                    "start_ms": start_ms, "duration_ms": duration_ms, "audio": audio,
                });
                if let Some(subtitles) = subtitles {
                    ready["subtitles"] = subtitles.into();
                }
                ready
            }
        }
    }
}

/// The API routes; [`crate::router_with`] puts them behind the credential.
pub(crate) fn api_routes() -> Router<Engine> {
    Router::new()
        .route("/api/v1/torrents/{ih}/files/{file}/hls", post(start))
        .route("/api/v1/hls/{id}", get(status).delete(close))
        .route("/api/v1/hls/{id}/rate", post(rate))
}

/// The signed media routes, open to anyone with a signed path.
pub(crate) fn media_routes(auth: Arc<dyn Authenticator>) -> Router<Engine> {
    Router::new()
        .route(
            "/hls/{id}/{expires}/{signature}/subs/{file}",
            get(media_subtitle),
        )
        .route("/hls/{id}/{expires}/{signature}/{file}", get(media_asset))
        .route_layer(axum::middleware::from_fn_with_state(auth, media_guard))
        .route_layer(axum::middleware::map_response(crate::playback_headers))
}

fn enabled(hls: Option<Extension<Hls>>) -> Result<Hls, Problem> {
    hls.map(|Extension(hls)| hls).ok_or(UNAVAILABLE)
}

/// A Matroska track number, as the tracks route gives it (a string) or as
/// a number.
#[derive(Deserialize)]
#[serde(untagged)]
enum Track {
    Text(String),
    Number(u64),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    #[serde(default)]
    start_ms: u64,
    audio: Option<Track>,
}

async fn start(
    hls: Option<Extension<Hls>>,
    Path((ih, file)): Path<(String, String)>,
    input: Result<Json<Start>, JsonRejection>,
) -> Result<Response, Problem> {
    let hls = enabled(hls)?;
    let Json(input) = input.map_err(|error| {
        Problem::new(
            error.status(),
            "invalid-hls-request",
            "send a JSON object with optional start_ms and audio",
        )
    })?;
    let file = file.parse::<u32>().map_err(|_| NOT_CONVERTIBLE)?;
    let audio = input.audio.map(|track| match track {
        Track::Text(text) => text,
        Track::Number(number) => number.to_string(),
    });
    let id = hls
        .begin(&ih, file, input.start_ms, audio.as_deref())
        .await
        .map_err(Refusal::problem)?;
    let media = hls.media_path(&id).ok_or(NO_SESSION)?;
    let status = format!("/api/v1/hls/{id}");
    let body = serde_json::json!({
        "id": id,
        "status": status,
        "stream": format!("{media}/{MANIFEST}"),
        "subtitles": format!("{media}/subs/"),
    });
    Ok((
        StatusCode::ACCEPTED,
        [
            (header::LOCATION, status),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        Json(body),
    )
        .into_response())
}

async fn status(hls: Option<Extension<Hls>>, Path(id): Path<String>) -> Result<Response, Problem> {
    let hls = enabled(hls)?;
    let status = hls.status(&id).await.ok_or(NO_SESSION)?;
    let media = hls.media_path(&id).ok_or(NO_SESSION)?;
    let body = status.json(
        &format!("{media}/{MANIFEST}"),
        Some(&format!("{media}/subs/")),
    );
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

async fn close(hls: Option<Extension<Hls>>, Path(id): Path<String>) -> Result<StatusCode, Problem> {
    enabled(hls)?.close(&id).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rate {
    percent: u16,
}

async fn rate(
    hls: Option<Extension<Hls>>,
    Path(id): Path<String>,
    input: Result<Json<Rate>, JsonRejection>,
) -> Result<StatusCode, Problem> {
    let hls = enabled(hls)?;
    let Json(input) = input.map_err(|error| {
        Problem::new(
            error.status(),
            "invalid-rate",
            "send a JSON object with percent, 50 to 200",
        )
    })?;
    hls.rate(&id, input.percent)
        .await
        .map_err(Refusal::problem)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Signed media follows `/stream`'s rule for a server without a token: only
/// loopback peers, unless the listener admits others for control.
async fn media_guard(
    State(auth): State<Arc<dyn Authenticator>>,
    req: Request,
    next: Next,
) -> Response {
    let (parts, body) = req.into_parts();
    if auth.open() && crate::auth::remote_on_local_control(&parts) {
        return crate::auth::unauthorized();
    }
    let mut response = next.run(Request::from_parts(parts, body)).await;
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// The session `id`'s manager, if `expires` and `signature` are valid for it.
fn signed(
    hls: Option<Extension<Hls>>,
    id: &str,
    expires: &str,
    signature: &str,
) -> Result<Hls, Response> {
    let hls = enabled(hls).map_err(IntoResponse::into_response)?;
    if !hls.verify(id, expires, signature) {
        return Err(Problem::new(
            StatusCode::FORBIDDEN,
            "invalid-signature",
            "the media path's signature is invalid or expired; GET the session's status for a new one",
        )
        .into_response());
    }
    Ok(hls)
}

async fn media_asset(
    hls: Option<Extension<Hls>>,
    Path((id, expires, signature, file)): Path<(String, String, String, String)>,
) -> Response {
    match signed(hls, &id, &expires, &signature) {
        Ok(hls) => hls.asset(&id, &file).await.into_response(),
        Err(response) => response,
    }
}

async fn media_subtitle(
    hls: Option<Extension<Hls>>,
    Path((id, expires, signature, file)): Path<(String, String, String, String)>,
) -> Response {
    match signed(hls, &id, &expires, &signature) {
        Ok(hls) => hls.subtitle(&id, &file).await.into_response(),
        Err(response) => response,
    }
}

#[cfg(test)]
#[cfg(all(unix, feature = "hls", not(target_os = "android")))]
mod tests {
    use std::time::Duration;

    use axum::{
        body::{Body, to_bytes},
        http::{Method, Request},
    };
    use tower::ServiceExt;

    use super::*;

    const TOKEN: &str = "s3cret";
    const ALLOWED: &str = "https://moviestracker.net";

    /// A worker that publishes at once, then writes subtitle track 6 after a
    /// second; it records the audio track it was given in `timing.json`.
    const WORKER: &str = r#"#!/bin/sh
if [ "$1" = "--check" ]; then exit 0; fi
printf '{"start_ms":150000,"duration_ms":300000,"audio":"%s"}' "$4" > timing.json
printf 'segment' > segment00000.ts
printf 'WEBVTT\n\n00:00:02.000 --> 00:00:03.000\nExample\n' > subs-4.vtt
: > subs-6.vtt
printf '#EXTM3U\n#EXTINF:2,\nsegment00000.ts\n' > index.m3u8
sleep 2
printf 'WEBVTT\n\n00:00:04.000 --> 00:00:05.000\nLater\n' > subs-6.vtt
exec sleep 30
"#;

    struct Fixture {
        engine: Engine,
        hls: Hls,
        app: Router,
        base: String,
        _dir: tempfile::TempDir,
    }

    async fn fixture(worker: Option<&str>) -> Fixture {
        fixture_of(worker, false).await
    }

    /// With a temporary torrent, one that is removed soon after its last use.
    async fn fixture_of(worker: Option<&str>, temporary: bool) -> Fixture {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("test directory");
        let path = dir.path().join("test-worker");
        std::fs::write(&path, worker.unwrap_or(WORKER)).expect("write worker");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
            .expect("executable worker");
        let mut config = seedpipe_engine::EngineConfig {
            dht: false,
            upnp: false,
            listen: None,
            ..Default::default()
        };
        if temporary {
            config.sleep_after = Duration::from_millis(100);
            config.temporary_linger = Duration::from_millis(100);
        }
        let engine = Engine::start(config).await;
        let mut metainfo =
            b"d4:infod6:lengthi1048576e4:name9:movie.mkv12:piece lengthi262144e6:pieces80:"
                .to_vec();
        metainfo.extend_from_slice(&[7; 80]);
        metainfo.extend_from_slice(b"ee");
        let meta = seedpipe_engine::Meta::from_torrent(&metainfo).expect("valid fixture");
        let options = seedpipe_engine::AddOptions {
            temporary,
            ..Default::default()
        };
        let torrent = engine.add(meta, options).expect("register fixture");
        let hls = Hls::start(engine.clone(), path)
            .await
            .expect("worker check");
        let auth: Arc<dyn Authenticator> = Arc::new(crate::TokenAuth::new(TOKEN));
        let app = crate::with_cors(
            with_hls(crate::router_with(engine.clone(), auth), hls.clone()),
            crate::CorsOrigins::new([ALLOWED.to_owned()]).expect("origin"),
        )
        .layer(Extension(crate::auth::LoopbackPeer(true)));
        let base = format!(
            "/api/v1/torrents/{}/files/0",
            torrent.info_hash().as_string()
        );
        Fixture {
            engine,
            hls,
            app,
            base,
            _dir: dir,
        }
    }

    async fn call(
        app: &Router,
        method: Method,
        uri: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Response {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "127.0.0.1:7373");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        app.clone()
            .oneshot(request.body(Body::from(body.to_owned())).expect("request"))
            .await
            .expect("response")
    }

    async fn json(response: Response) -> serde_json::Value {
        let body = to_bytes(response.into_body(), 64 << 10)
            .await
            .expect("body");
        serde_json::from_slice(&body).expect("JSON body")
    }

    const AUTHED: &[(&str, &str)] = &[
        ("authorization", "Bearer s3cret"),
        ("content-type", "application/json"),
        ("origin", ALLOWED),
    ];

    async fn ready(app: &Router, status: &str) -> serde_json::Value {
        let poll = async {
            loop {
                let status = json(call(app, Method::GET, status, AUTHED, "").await).await;
                if status["state"] == "ready" {
                    return status;
                }
                assert_eq!(status["state"], "starting", "{status}");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(3), poll)
            .await
            .expect("session became ready")
    }

    #[tokio::test]
    async fn control_routes_need_the_token() {
        let Fixture {
            engine,
            app,
            base,
            _dir,
            ..
        } = fixture(None).await;
        let no_token = &[("content-type", "application/json")][..];
        let start = format!("{base}/hls");
        let some = "/api/v1/hls/00";
        for (method, uri, body) in [
            (Method::POST, start.as_str(), "{}"),
            (Method::GET, some, ""),
            (Method::DELETE, some, ""),
            (Method::POST, "/api/v1/hls/00/rate", r#"{"percent":100}"#),
            (Method::GET, &format!("{base}/tracks"), ""),
        ] {
            let response = call(&app, method.clone(), uri, no_token, body).await;
            assert_eq!(
                response.status(),
                StatusCode::UNAUTHORIZED,
                "{method} {uri}"
            );
        }
        let created = call(&app, Method::POST, &start, AUTHED, "{}").await;
        assert_eq!(created.status(), StatusCode::ACCEPTED);
        let created = json(created).await;
        let status = created["status"].as_str().expect("status URL");
        assert_eq!(
            call(&app, Method::GET, status, AUTHED, "").await.status(),
            StatusCode::OK
        );
        let rate = format!("{status}/rate");
        for (body, expected) in [
            (r#"{"percent":201}"#, StatusCode::BAD_REQUEST),
            (r#"{"percent":150}"#, StatusCode::NO_CONTENT),
        ] {
            assert_eq!(
                call(&app, Method::POST, &rate, AUTHED, body).await.status(),
                expected
            );
        }
        assert_eq!(
            call(&app, Method::DELETE, status, AUTHED, "")
                .await
                .status(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            call(&app, Method::GET, status, AUTHED, "").await.status(),
            StatusCode::NOT_FOUND
        );
        drop(app);
        engine.shutdown().await;
    }

    #[tokio::test]
    async fn preflights_admit_only_the_listed_origin() {
        let Fixture {
            engine,
            app,
            base,
            _dir,
            ..
        } = fixture(None).await;
        let start = format!("{base}/hls");
        for (uri, method) in [
            (start.as_str(), "POST"),
            ("/api/v1/hls/00", "DELETE"),
            ("/api/v1/hls/00/rate", "POST"),
            ("/hls/00/1/00/index.m3u8", "GET"),
        ] {
            for (origin, admitted) in [(ALLOWED, true), ("https://evil.example", false)] {
                let response = call(
                    &app,
                    Method::OPTIONS,
                    uri,
                    &[
                        ("origin", origin),
                        ("access-control-request-method", method),
                        (
                            "access-control-request-headers",
                            "authorization, content-type",
                        ),
                        ("access-control-request-private-network", "true"),
                    ],
                    "",
                )
                .await;
                let headers = response.headers();
                assert_eq!(
                    headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_some(),
                    admitted,
                    "{method} {uri} from {origin}"
                );
                if admitted {
                    assert_eq!(response.status(), StatusCode::NO_CONTENT);
                    assert_eq!(headers["access-control-allow-private-network"], "true");
                    let methods = headers[header::ACCESS_CONTROL_ALLOW_METHODS]
                        .to_str()
                        .expect("methods");
                    assert!(methods.contains(method), "{methods}");
                }
            }
        }
        drop(app);
        engine.shutdown().await;
    }

    #[tokio::test]
    async fn signed_paths_play_one_session_without_a_token() {
        let Fixture {
            engine,
            hls,
            app,
            base,
            _dir,
            ..
        } = fixture(None).await;
        let start = format!("{base}/hls");
        let created = call(&app, Method::POST, &start, AUTHED, r#"{"start_ms":151000}"#).await;
        assert_eq!(created.status(), StatusCode::ACCEPTED);
        assert_eq!(
            created.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            ALLOWED
        );
        let created = json(created).await;
        let status = created["status"].as_str().expect("status URL").to_owned();
        let id = created["id"].as_str().expect("id").to_owned();
        assert_eq!(id.len(), 64, "32 random bytes");
        let ready = ready(&app, &status).await;
        assert_eq!(ready["start_ms"], 150000);
        assert_eq!(ready["duration_ms"], 300000);
        let stream = ready["stream"].as_str().expect("stream URL").to_owned();
        let first = created["stream"].as_str().expect("first stream URL");
        assert!(first.starts_with(&format!("/hls/{id}/")), "{first}");
        assert!(stream.starts_with(&format!("/hls/{id}/")) && stream.ends_with("/index.m3u8"));

        // No token: the signature is the credential.
        let page = &[("origin", ALLOWED)][..];
        let manifest = call(&app, Method::GET, &stream, page, "").await;
        assert_eq!(manifest.status(), StatusCode::OK);
        let headers = manifest.headers();
        assert_eq!(
            headers[header::CONTENT_TYPE],
            "application/vnd.apple.mpegurl"
        );
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], ALLOWED);
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        let text = to_bytes(manifest.into_body(), 4096)
            .await
            .expect("manifest");
        assert!(
            text.ends_with(b"\nsegment00000.ts\n"),
            "segments stay relative"
        );
        let segment_url = stream.replace("index.m3u8", "segment00000.ts");
        let segment = call(&app, Method::GET, &segment_url, page, "").await;
        assert_eq!(segment.status(), StatusCode::OK);
        assert_eq!(segment.headers()[header::CONTENT_TYPE], "video/mp2t");
        assert_eq!(
            segment.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            ALLOWED
        );
        assert_eq!(
            to_bytes(segment.into_body(), 4096).await.expect("segment"),
            "segment"
        );
        let other = call(
            &app,
            Method::GET,
            &segment_url,
            &[("origin", "https://evil.example")],
            "",
        )
        .await;
        assert!(
            other
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none()
        );
        let internal = stream.replace("index.m3u8", "timing.json");
        assert_eq!(
            call(&app, Method::GET, &internal, page, "").await.status(),
            StatusCode::NOT_FOUND
        );

        // The path signed at start still works after status renews it.
        let manifest = call(&app, Method::GET, first, page, "").await;
        assert_eq!(manifest.status(), StatusCode::OK);

        // Tampered, expired and borrowed signatures open nothing.
        let (prefix, _) = stream.rsplit_once('/').expect("prefix");
        let mut parts = prefix.rsplitn(3, '/');
        let (signature, expires) = (parts.next().expect("sig"), parts.next().expect("exp"));
        let mut tampered = signature.to_owned();
        tampered.replace_range(0..1, if signature.starts_with('0') { "1" } else { "0" });
        let past = crate::auth::unix_seconds().expect("clock") - 1;
        let later = expires.parse::<u64>().expect("expiry") + 1;
        for path in [
            format!("/hls/{id}/{expires}/{tampered}/index.m3u8"),
            format!("/hls/{id}/{later}/{signature}/index.m3u8"),
            format!("/hls/{id}/{past}/{}/index.m3u8", hls.sign(&id, past)),
            format!("/hls/{id}/{expires}/nothex/index.m3u8"),
        ] {
            assert_eq!(
                call(&app, Method::GET, &path, page, "").await.status(),
                StatusCode::FORBIDDEN,
                "{path}"
            );
        }
        let other = json(call(&app, Method::POST, &start, AUTHED, "{}").await).await;
        let other_id = other["id"].as_str().expect("second id");
        assert_ne!(other_id, id);
        let borrowed = stream.replace(&id, other_id);
        assert_eq!(
            call(&app, Method::GET, &borrowed, page, "").await.status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            call(&app, Method::POST, &start, AUTHED, "{}")
                .await
                .status(),
            StatusCode::TOO_MANY_REQUESTS
        );

        // Closed: the signature still verifies, but there is no session.
        assert_eq!(
            call(&app, Method::DELETE, &status, AUTHED, "")
                .await
                .status(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            call(&app, Method::GET, &stream, page, "").await.status(),
            StatusCode::NOT_FOUND
        );
        drop(app);
        engine.shutdown().await;
    }

    /// Publishes a playlist that has its end already, then waits for a rate,
    /// which says how it goes on.
    const ENDING_WORKER: &str = r#"#!/bin/sh
if [ "$1" = "--check" ]; then exit 0; fi
printf '{"start_ms":0,"duration_ms":300000,"audio":null}' > timing.json
printf 'segment' > segment00000.ts
printf '#EXTM3U\n#EXTINF:2,\nsegment00000.ts\n#EXT-X-ENDLIST' > index.m3u8
until [ -s rate ]; do sleep 0.05; done
case $(cat rate) in
50) exit 0 ;;
60) exit 1 ;;
65) exit 3 ;;
70) kill -TERM $$ ;;
80) i=0; while [ $i -lt 100 ]; do : > file$i; i=$((i + 1)); done ;;
esac
exec sleep 30
"#;

    /// The warnings of this thread, which runs a whole `#[tokio::test]`.
    #[derive(Clone, Default)]
    struct Warnings(Arc<std::sync::Mutex<Vec<String>>>);

    impl Warnings {
        fn lines(&self) -> Vec<String> {
            self.0.lock().expect("lines").clone()
        }
    }

    impl tracing::Subscriber for Warnings {
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            *metadata.level() <= tracing::Level::WARN
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            struct Line(String);
            impl tracing::field::Visit for Line {
                fn record_debug(&mut self, field: &tracing::field::Field, v: &dyn std::fmt::Debug) {
                    self.0 += &format!("{field}={v:?} ");
                }
            }
            let mut line = Line(String::new());
            event.record(&mut line);
            self.0.lock().expect("lines").push(line.0.trim().to_owned());
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    /// Play [`ENDING_WORKER`]'s session until its manifest changes, then give
    /// that answer, the session's status and the warnings.
    async fn ending(percent: u16) -> (StatusCode, String, serde_json::Value, Vec<String>) {
        let warnings = Warnings::default();
        let _log = tracing::subscriber::set_default(warnings.clone());
        let Fixture {
            engine,
            app,
            base,
            _dir,
            ..
        } = fixture(Some(ENDING_WORKER)).await;
        let created =
            json(call(&app, Method::POST, &format!("{base}/hls"), AUTHED, "{}").await).await;
        let status = created["status"].as_str().expect("status URL");
        let ready = ready(&app, status).await;
        let stream = ready["stream"].as_str().expect("stream").to_owned();
        let manifest = async || {
            let response = call(&app, Method::GET, &stream, &[], "").await;
            let code = response.status();
            let body = to_bytes(response.into_body(), 4096).await.expect("body");
            (code, String::from_utf8(body.to_vec()).expect("text"))
        };
        let live = "#EXTM3U\n#EXTINF:2,\nsegment00000.ts\n".to_owned();
        assert_eq!(manifest().await, (StatusCode::OK, live.clone()));
        let rate = format!(r#"{{"percent":{percent}}}"#);
        let rated = call(&app, Method::POST, &format!("{status}/rate"), AUTHED, &rate).await;
        assert_eq!(rated.status(), StatusCode::NO_CONTENT);
        let changed = async {
            loop {
                let (code, text) = manifest().await;
                if (code, &text) != (StatusCode::OK, &live) {
                    return (code, text);
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let (code, text) = tokio::time::timeout(Duration::from_secs(10), changed)
            .await
            .expect("the worker's end shows in the manifest");
        let after = json(call(&app, Method::GET, status, AUTHED, "").await).await;
        drop(app);
        engine.shutdown().await;
        (code, text, after, warnings.lines())
    }

    #[tokio::test]
    async fn only_a_finished_conversion_ends_its_playlist() {
        let (code, text, status, warnings) = ending(50).await;
        assert_eq!(code, StatusCode::OK);
        assert!(text.ends_with("\n#EXT-X-ENDLIST"), "{text}");
        assert_eq!(status["state"], "ready");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[tokio::test]
    async fn a_failed_conversion_withdraws_its_playlist_and_logs_why() {
        // Told to stop, as by Ctrl-C along with the daemon, is no failure.
        for (percent, error, reason) in [
            (60, "conversion", Some("the worker failed (exit status: 1)")),
            (
                65,
                "unsupported",
                Some("the worker failed (exit status: 3)"),
            ),
            (70, "conversion", None),
            (80, "conversion", Some("its files outgrew the limit")),
        ] {
            let (code, _, status, warnings) = ending(percent).await;
            assert_eq!(code, StatusCode::NOT_FOUND, "{percent}");
            assert_eq!(status["state"], "failed", "{percent}");
            assert_eq!(status["error"], error, "{percent}");
            // The whole line: it names neither the film nor the source.
            let line = reason.map(|why| format!("message=HLS conversion stopped reason={why}"));
            assert_eq!(warnings, Vec::from_iter(line), "{percent}");
        }
    }

    #[tokio::test]
    async fn an_abandoned_conversion_stops_without_a_warning() {
        let warnings = Warnings::default();
        let _log = tracing::subscriber::set_default(warnings.clone());
        let Fixture {
            engine,
            hls,
            app,
            base,
            _dir,
        } = fixture(None).await;
        let created =
            json(call(&app, Method::POST, &format!("{base}/hls"), AUTHED, "{}").await).await;
        ready(&app, created["status"].as_str().expect("status URL")).await;
        let id = created["id"].as_str().expect("id");
        hls.abandon(id);
        let closed = async {
            while hls.media_path(id).is_some() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), closed)
            .await
            .expect("the session expired");
        assert!(warnings.lines().is_empty(), "{:?}", warnings.lines());
        drop(app);
        engine.shutdown().await;
    }

    /// A worker that publishes, then does nothing more but stay alive.
    const STUCK_WORKER: &str = r#"#!/bin/sh
if [ "$1" = "--check" ]; then exit 0; fi
printf '{"start_ms":0,"duration_ms":300000,"audio":null}' > timing.json
printf 'segment' > segment00000.ts
printf '#EXTM3U\n#EXTINF:2,\nsegment00000.ts\n' > index.m3u8
exec sleep 60
"#;

    /// A stuck conversion fails with a warning however much its player asks, and
    /// then gives its slot back even if its status is polled on.
    #[tokio::test]
    async fn a_stuck_conversion_fails_and_frees_its_slot() {
        let warnings = Warnings::default();
        let _log = tracing::subscriber::set_default(warnings.clone());
        let Fixture {
            engine,
            hls,
            app,
            base,
            _dir,
        } = fixture(Some(STUCK_WORKER)).await;
        let start = format!("{base}/hls");
        let mut open = Vec::new();
        for _ in 0..2 {
            let created = json(call(&app, Method::POST, &start, AUTHED, "{}").await).await;
            let status = created["status"].as_str().expect("status URL").to_owned();
            let stream = ready(&app, &status).await["stream"].clone();
            open.push((
                created["id"].as_str().expect("id").to_owned(),
                status,
                stream,
            ));
        }
        let (id, status, stream) = &open[0];
        // Quiet for a while is not stuck yet.
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert_eq!(ready(&app, status).await["state"], "ready");
        hls.stall(id);
        let failed = async {
            loop {
                let state = json(call(&app, Method::GET, status, AUTHED, "").await).await;
                if state["state"] == "failed" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), failed)
            .await
            .expect("the stuck conversion failed");
        let stream = stream.as_str().expect("stream");
        let manifest = call(&app, Method::GET, stream, &[], "").await;
        assert_eq!(manifest.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            warnings.lines(),
            ["message=HLS conversion stopped reason=it got stuck"]
        );
        assert_eq!(ready(&app, &open[1].1).await["state"], "ready");

        hls.abandon(id);
        let freed = async {
            while call(&app, Method::POST, &start, AUTHED, "{}")
                .await
                .status()
                != StatusCode::ACCEPTED
            {
                let _ = call(&app, Method::GET, status, AUTHED, "").await;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), freed)
            .await
            .expect("its slot is free");
        drop(app);
        engine.shutdown().await;
    }

    #[tokio::test]
    async fn signed_subtitles_wait_for_their_first_cue() {
        let Fixture {
            engine,
            app,
            base,
            _dir,
            ..
        } = fixture(None).await;
        let created =
            json(call(&app, Method::POST, &format!("{base}/hls"), AUTHED, "{}").await).await;
        let status = created["status"].as_str().expect("status URL");
        let ready = ready(&app, status).await;
        let subtitles = ready["subtitles"]
            .as_str()
            .expect("subtitles prefix")
            .to_owned();
        let id = created["id"].as_str().expect("id");
        assert!(subtitles.starts_with(&format!("/hls/{id}/")), "{subtitles}");
        let page = &[("origin", ALLOWED)][..];
        let written = call(&app, Method::GET, &format!("{subtitles}4.vtt"), page, "").await;
        assert_eq!(written.status(), StatusCode::OK);
        assert_eq!(
            written.headers()[header::CONTENT_TYPE],
            "text/vtt; charset=utf-8"
        );
        assert_eq!(
            written.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            ALLOWED
        );
        let pending = call(&app, Method::GET, &format!("{subtitles}6.vtt"), page, "").await;
        assert_eq!(pending.status(), StatusCode::NO_CONTENT);
        assert_eq!(pending.headers()[header::CACHE_CONTROL], "no-store");
        let later = async {
            loop {
                let response =
                    call(&app, Method::GET, &format!("{subtitles}6.vtt"), page, "").await;
                if response.status() == StatusCode::OK {
                    let text = to_bytes(response.into_body(), 4096).await.expect("cue");
                    assert!(text.starts_with(b"WEBVTT"));
                    break;
                }
                assert_eq!(response.status(), StatusCode::NO_CONTENT);
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), later)
            .await
            .expect("track 6 was written");
        assert_eq!(
            call(&app, Method::GET, &format!("{subtitles}0.vtt"), page, "")
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        drop(app);
        engine.shutdown().await;
    }

    #[tokio::test]
    async fn status_reports_whether_hls_is_on() {
        let Fixture {
            engine, app, _dir, ..
        } = fixture(None).await;
        let on = json(call(&app, Method::GET, "/api/v1/status", AUTHED, "").await).await;
        assert_eq!(on["hls"], true);
        let off = crate::router(engine.clone());
        let off = json(call(&off, Method::GET, "/api/v1/status", &[], "").await).await;
        assert_eq!(off["hls"], false);
        let missing = call(
            &off_router(&engine),
            Method::POST,
            "/api/v1/hls/00/rate",
            &[("content-type", "application/json")],
            r#"{"percent":100}"#,
        )
        .await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            json(missing).await["type"],
            "urn:seedpipe:problem:hls-unavailable"
        );
        drop(app);
        engine.shutdown().await;
    }

    #[tokio::test]
    async fn without_a_token_signed_media_answers_loopback_only() {
        let Fixture {
            engine, hls, _dir, ..
        } = fixture(None).await;
        let control = crate::local_control(with_hls(crate::router(engine.clone()), hls));
        let local = control
            .clone()
            .layer(Extension(crate::auth::LoopbackPeer(true)));
        let remote = control.layer(Extension(crate::auth::LoopbackPeer(false)));
        let json_body = &[("content-type", "application/json")][..];
        let hash = engine.list()[0].info_hash().as_string();
        let start = format!("/api/v1/torrents/{hash}/files/0/hls");
        let created = call(&local, Method::POST, &start, json_body, "{}").await;
        assert_eq!(created.status(), StatusCode::ACCEPTED);
        let created = json(created).await;
        let status = created["status"].as_str().expect("status");
        let poll = async {
            loop {
                let state = json(call(&local, Method::GET, status, &[], "").await).await;
                if state["state"] == "ready" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(3), poll)
            .await
            .expect("ready");
        let stream = created["stream"].as_str().expect("stream");
        let mine = call(&local, Method::GET, stream, &[], "").await;
        assert_eq!(mine.status(), StatusCode::OK);
        assert_eq!(mine.headers()[header::REFERRER_POLICY], "no-referrer");
        assert_eq!(
            call(&remote, Method::GET, stream, &[], "").await.status(),
            StatusCode::UNAUTHORIZED
        );
        drop((local, remote));
        engine.shutdown().await;
    }

    fn off_router(engine: &Engine) -> Router {
        crate::router(engine.clone()).layer(Extension(crate::auth::LoopbackPeer(true)))
    }

    #[tokio::test]
    async fn a_failing_worker_check_turns_hls_off() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("test directory");
        let path = dir.path().join("broken-worker");
        std::fs::write(&path, "#!/bin/sh\nexit 1\n").expect("write worker");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
            .expect("executable worker");
        let engine = Engine::start(seedpipe_engine::EngineConfig {
            dht: false,
            upnp: false,
            listen: None,
            ..Default::default()
        })
        .await;
        assert!(Hls::start(engine.clone(), path).await.is_err());
        assert!(
            Hls::start(engine.clone(), dir.path().join("missing"))
                .await
                .is_err()
        );
        engine.shutdown().await;
    }

    /// The console and web apps end their session when paused for long, and
    /// start another to go on: their temporary torrent may be gone by then.
    #[tokio::test]
    async fn a_new_session_brings_a_removed_temporary_torrent_back() {
        let Fixture {
            engine,
            app,
            base,
            _dir,
            ..
        } = fixture_of(None, true).await;
        let info_hash = engine.list()[0].info_hash();
        let start = format!("{base}/hls");
        let film = engine.get(&info_hash).expect("registered");
        drop(film.open(seedpipe_types::FileIdx(0), 0).expect("played"));
        drop(film);
        let gone = async {
            while engine.get(&info_hash).is_some() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), gone)
            .await
            .expect("removed while idle");
        let missing = start.replace("/files/0/", "/files/1/");
        for (path, status) in [
            (&missing, StatusCode::NOT_FOUND),
            (&start, StatusCode::ACCEPTED),
        ] {
            let answer = call(&app, Method::POST, path, AUTHED, "{}").await;
            assert_eq!(answer.status(), status, "{path}");
        }
        assert!(engine.get(&info_hash).is_some_and(|t| t.is_temporary()));
        engine.shutdown().await;
    }

    #[tokio::test]
    async fn a_listed_track_id_selects_the_audio() {
        let Fixture {
            engine,
            app,
            base,
            _dir,
            ..
        } = fixture(None).await;
        let tracks =
            json(call(&app, Method::GET, &format!("{base}/tracks"), AUTHED, "").await).await;
        // No piece is resident, so the header cannot be read yet.
        assert_eq!(tracks["state"], "pending");
        let listed = crate::api::tracks_json(seedpipe_engine::ProbedTracks::Found(vec![
            seedpipe_engine::MatroskaTrack {
                number: 1,
                kind: seedpipe_engine::TrackKind::Video,
                codec: "V_MPEG4/ISO/AVC".into(),
                language: "und".into(),
                name: None,
                default: true,
                forced: false,
                enabled: true,
            },
            seedpipe_engine::MatroskaTrack {
                number: 2,
                kind: seedpipe_engine::TrackKind::Audio,
                codec: "A_AC3".into(),
                language: "eng".into(),
                name: Some("Surround".into()),
                default: false,
                forced: false,
                enabled: true,
            },
        ]));
        assert_eq!(listed["state"], "ready");
        let audio = &listed["tracks"][1];
        assert_eq!(audio["kind"], "audio");
        assert_eq!(audio["supported"], true);
        let id = audio["id"].as_str().expect("string id");
        assert_eq!(id, "2");
        let body = serde_json::json!({ "audio": id }).to_string();
        let created =
            json(call(&app, Method::POST, &format!("{base}/hls"), AUTHED, &body).await).await;
        let ready = ready(&app, created["status"].as_str().expect("status")).await;
        assert_eq!(ready["audio"], "2", "the worker was given --audio 2");
        let start = format!("{base}/hls");
        for (body, status) in [
            (r#"{"audio":"0"}"#, StatusCode::BAD_REQUEST),
            (r#"{"audio":"two"}"#, StatusCode::BAD_REQUEST),
            (r#"{"start_ms":2592000001}"#, StatusCode::BAD_REQUEST),
            (r#"{"loop":true}"#, StatusCode::UNPROCESSABLE_ENTITY),
        ] {
            assert_eq!(
                call(&app, Method::POST, &start, AUTHED, body)
                    .await
                    .status(),
                status,
                "{body}"
            );
        }
        let missing = base.replace("/files/0", "/files/7");
        assert_eq!(
            call(&app, Method::POST, &format!("{missing}/hls"), AUTHED, "{}")
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        drop(app);
        engine.shutdown().await;
    }
}
