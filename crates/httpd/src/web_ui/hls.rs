//! On-demand desktop HLS. The worker can read only the torrent file assigned
//! to it, through a separate loopback listener with a per-session capability.

use std::{
    collections::HashMap,
    io,
    net::{Ipv4Addr, SocketAddr},
    path::{Path as FsPath, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use seedpipe_engine::Engine;
use serde::{Deserialize, Serialize};
use tokio::{
    fs,
    net::TcpListener,
    process::Command,
    sync::{Semaphore, watch},
    task::JoinHandle,
};
use tokio_util::io::ReaderStream;

use super::Ui;

const MAX_SESSIONS: usize = 2;
const STARTUP: Duration = Duration::from_secs(50);
const IDLE: Duration = Duration::from_secs(45);
const DISK_LIMIT: u64 = 256 << 20;
const MAX_START_MS: u64 = 30 * 24 * 60 * 60 * 1000;
const STARTING: u8 = 0;
const COMPLETE: u8 = 1;
const FAILED: u8 = 2;
const UNSUPPORTED: u8 = 3;
const SEEK_FAILED: u8 = 4;
const MANIFEST: &str = "index.m3u8";

pub(super) struct Hls {
    worker: PathBuf,
    engine: Engine,
    source: SocketAddr,
    listener: JoinHandle<()>,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    slots: Arc<Semaphore>,
}

struct Session {
    source_key: String,
    hash: seedpipe_wire::Id20,
    file: u32,
    directory: tempfile::TempDir,
    ended: AtomicU8,
    touched: Mutex<Instant>,
    stop: watch::Sender<bool>,
    stopped: watch::Sender<bool>,
}

impl Session {
    fn touch(&self) {
        *self.touched.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    }

    fn idle(&self) -> bool {
        self.touched
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .elapsed()
            >= IDLE
    }

    async fn manifest(&self) -> Option<String> {
        let text = fs::read_to_string(self.directory.path().join(MANIFEST))
            .await
            .ok()?;
        playable_manifest(text)
    }

    async fn timing(&self) -> Option<Timing> {
        serde_json::from_slice(
            &fs::read(self.directory.path().join("timing.json"))
                .await
                .ok()?,
        )
        .ok()
    }
}

impl Hls {
    pub(super) async fn new(engine: Engine, worker: PathBuf) -> io::Result<Arc<Self>> {
        let worker = resolve_worker(worker).await?;
        let mut probe = Command::new(&worker);
        probe
            .arg("--check")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .kill_on_drop(true);
        let status = tokio::time::timeout(Duration::from_secs(15), probe.status())
            .await
            .map_err(|_| io::Error::other("GStreamer worker check timed out"))??;
        if !status.success() {
            return Err(io::Error::other(
                "GStreamer worker or required plugins are unavailable",
            ));
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let source = listener.local_addr()?;
        Ok(Arc::new_cyclic(|this| {
            let router = Router::new()
                .route("/source/{key}", get(source_file))
                .with_state(this.clone());
            let listener = tokio::spawn(async move {
                if let Err(error) = axum::serve(listener, router).await {
                    tracing::warn!(%error, "HLS source listener failed");
                }
            });
            Self {
                worker,
                engine,
                source,
                listener,
                sessions: Mutex::default(),
                slots: Arc::new(Semaphore::new(MAX_SESSIONS)),
            }
        }))
    }

    fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
    }

    fn remove(&self, id: &str) -> Option<Arc<Session>> {
        let session = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id)?;
        session.stop.send_replace(true);
        Some(session)
    }

    async fn close(&self, id: &str) {
        if let Some(session) = self.remove(id) {
            let mut stopped = session.stopped.subscribe();
            let _ =
                tokio::time::timeout(Duration::from_secs(2), stopped.wait_for(|done| *done)).await;
        }
    }

    fn launch(
        self: &Arc<Self>,
        hash: seedpipe_wire::Id20,
        file: u32,
        start_ms: u64,
        audio: Option<u64>,
    ) -> Result<String, StatusCode> {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if sessions.len() >= MAX_SESSIONS {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        let permit = self
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
        let id = crate::random_secret()
            .map(hex::encode)
            .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
        let source_key = crate::random_secret()
            .map(hex::encode)
            .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
        let directory = tempfile::Builder::new()
            .prefix("seedpipe-hls-")
            .tempdir()
            .map_err(|error| {
                tracing::warn!(%error, "cannot create HLS directory");
                StatusCode::SERVICE_UNAVAILABLE
            })?;
        let (stop, rx) = watch::channel(false);
        let (stopped, _) = watch::channel(false);
        let session = Arc::new(Session {
            source_key,
            hash,
            file,
            directory,
            ended: AtomicU8::new(STARTING),
            touched: Mutex::new(Instant::now()),
            stop,
            stopped,
        });
        let mut command = Command::new(&self.worker);
        command
            .arg(format!(
                "http://{}/source/{}",
                self.source, session.source_key
            ))
            .arg(start_ms.to_string())
            .current_dir(session.directory.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            // This process only makes direct requests to its private listener.
            .env_remove("http_proxy")
            .env_remove("HTTP_PROXY")
            .env_remove("https_proxy")
            .env_remove("HTTPS_PROXY")
            .env_remove("all_proxy")
            .env_remove("ALL_PROXY");
        if let Some(track) = audio {
            command.arg("--audio").arg(track.to_string());
        }
        sessions.insert(id.clone(), session.clone());
        let manager = Arc::downgrade(self);
        let task_id = id.clone();
        tokio::spawn(async move {
            convert(&session, command, rx.clone()).await;
            drop(permit);
            session.stopped.send_replace(true);
            expire(manager, task_id, session, rx).await;
        });
        Ok(id)
    }
}

impl Drop for Hls {
    fn drop(&mut self) {
        self.listener.abort();
        for session in self
            .sessions
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .values()
        {
            session.stop.send_replace(true);
        }
    }
}

async fn resolve_worker(worker: PathBuf) -> io::Result<PathBuf> {
    if worker.as_os_str() != "seedpipe-hls-worker" {
        return fs::canonicalize(worker).await;
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let name = format!("seedpipe-hls-worker{}", std::env::consts::EXE_SUFFIX);
    let adjacent = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf));
    for directory in adjacent
        .into_iter()
        .chain(std::env::split_paths(&path))
        .filter(|dir| dir.is_absolute())
    {
        let candidate = directory.join(&name);
        if fs::metadata(&candidate)
            .await
            .is_ok_and(|meta| meta.is_file())
        {
            return fs::canonicalize(candidate).await;
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "seedpipe-hls-worker is missing beside seedpipe and on PATH",
    ))
}

async fn source_file(
    State(manager): State<Weak<Hls>>,
    Path(key): Path<String>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let Some(manager) = manager.upgrade() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let media = manager
        .sessions
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .find(|session| session.source_key == key)
        .map(|session| (session.hash, session.file));
    let Some((hash, file)) = media else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let engine = manager.engine.clone();
    drop(manager);
    crate::serve_media_range(
        engine,
        &hash.as_string(),
        &file.to_string(),
        &method,
        &headers,
        true,
    )
    .await
}

async fn disk_limit_exceeded(directory: &FsPath) -> bool {
    let Ok(mut entries) = fs::read_dir(directory).await else {
        return true;
    };
    let mut total = 0u64;
    let mut count = 0;
    while let Ok(Some(entry)) = entries.next_entry().await {
        count += 1;
        if let Ok(meta) = entry.metadata().await {
            total = total.saturating_add(meta.len());
        }
        if total > DISK_LIMIT || count > 96 {
            return true;
        }
    }
    false
}

async fn convert(session: &Session, mut command: Command, mut stop: watch::Receiver<bool>) {
    if *stop.borrow_and_update() {
        return;
    }
    let born = Instant::now();
    match command.spawn() {
        Ok(mut child) => {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            let mut published = false;
            let ended = loop {
                tokio::select! {
                    _ = stop.changed() => {
                        let _ = child.kill().await;
                        return;
                    }
                    result = child.wait() => {
                        break match result.map(|status| status.code()) {
                            Ok(Some(0)) if session.manifest().await.is_some() => COMPLETE,
                            Ok(Some(3)) => UNSUPPORTED,
                            Ok(Some(4)) => SEEK_FAILED,
                            _ => FAILED,
                        };
                    }
                    _ = tick.tick() => {
                        if session.idle() || disk_limit_exceeded(session.directory.path()).await {
                            let _ = child.kill().await;
                            break FAILED;
                        }
                        if !published {
                            published = session.manifest().await.is_some() && session.timing().await.is_some();
                            if !published && born.elapsed() >= STARTUP {
                                let _ = child.kill().await;
                                break FAILED;
                            }
                        }
                    }
                }
            };
            session.ended.store(ended, Ordering::Release);
        }
        Err(error) => {
            tracing::warn!(%error, "could not launch HLS worker");
            session.ended.store(FAILED, Ordering::Release);
        }
    }
}

async fn expire(
    manager: Weak<Hls>,
    id: String,
    session: Arc<Session>,
    mut stop: watch::Receiver<bool>,
) {
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    loop {
        tokio::select! {
            _ = stop.changed() => return,
            _ = tick.tick() => {
                if session.idle() {
                    if let Some(manager) = manager.upgrade() {
                        let _ = manager.remove(&id);
                    }
                    return;
                }
            }
        }
    }
}

pub(super) fn routes() -> Router<Ui> {
    Router::new()
        .route("/torrents/{ih}/hls", post(start))
        .route("/hls/{id}", get(session_status).delete(close))
        .route("/hls/{id}/rate", post(rate))
        .route("/hls/{id}/subs/{file}", get(subtitle))
        .route("/hls/{id}/{file}", get(asset))
}

fn manager(ui: &Ui) -> Result<&Arc<Hls>, StatusCode> {
    ui.hls.as_ref().ok_or(StatusCode::NOT_FOUND)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    file: u32,
    #[serde(default)]
    start_ms: u64,
    audio: Option<String>,
}

async fn start(
    State(ui): State<Ui>,
    Path(ih): Path<String>,
    Json(input): Json<Start>,
) -> Result<(StatusCode, Json<serde_json::Value>), StatusCode> {
    let manager = manager(&ui)?;
    if input.start_ms > MAX_START_MS {
        return Err(StatusCode::BAD_REQUEST);
    }
    let entry = super::super::api::get_entry(&ui.engine, &ih).map_err(|_| StatusCode::NOT_FOUND)?;
    if !entry.file(input.file).is_some_and(|file| {
        !file.padding
            && file.len > 0
            && file
                .path
                .last()
                .is_some_and(|name| super::views::hls_candidate(name))
    }) {
        return Err(StatusCode::NOT_FOUND);
    }
    let audio = input
        .audio
        .as_deref()
        .map(|value| {
            value
                .parse::<u64>()
                .ok()
                .filter(|&id| id > 0)
                .ok_or(StatusCode::BAD_REQUEST)
        })
        .transpose()?;
    let id = manager.launch(entry.info_hash(), input.file, input.start_ms, audio)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(serde_json::json!({ "url": format!("/ui/hls/{id}") })),
    ))
}

#[derive(Deserialize, Serialize)]
struct Timing {
    start_ms: u64,
    duration_ms: u64,
    audio: Option<String>,
}

async fn session_status(
    State(ui): State<Ui>,
    Path(id): Path<String>,
) -> Result<Response, StatusCode> {
    let session = manager(&ui)?.get(&id).ok_or(StatusCode::NOT_FOUND)?;
    session.touch();
    let ended = session.ended.load(Ordering::Acquire);
    let status = match ended {
        FAILED => serde_json::json!({"state": "failed", "error": "conversion"}),
        UNSUPPORTED => serde_json::json!({"state": "failed", "error": "unsupported"}),
        SEEK_FAILED => serde_json::json!({"state": "failed", "error": "seek"}),
        _ => match session.timing().await {
            Some(timing) if session.manifest().await.is_some() => serde_json::json!({
                "state": "ready", "stream": format!("/ui/hls/{id}/{MANIFEST}"),
                "start_ms": timing.start_ms, "duration_ms": timing.duration_ms, "audio": timing.audio,
            }),
            _ if ended == COMPLETE => serde_json::json!({"state": "failed", "error": "conversion"}),
            _ => serde_json::json!({"state": "starting"}),
        },
    };
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(status)).into_response())
}

async fn close(State(ui): State<Ui>, Path(id): Path<String>) -> Result<StatusCode, StatusCode> {
    manager(&ui)?.close(&id).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rate {
    percent: u16,
}

async fn rate(
    State(ui): State<Ui>,
    Path(id): Path<String>,
    Json(input): Json<Rate>,
) -> Result<StatusCode, StatusCode> {
    if !(50..=200).contains(&input.percent) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let session = manager(&ui)?.get(&id).ok_or(StatusCode::NOT_FOUND)?;
    fs::write(
        session.directory.path().join("rate"),
        input.percent.to_string(),
    )
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    session.touch();
    Ok(StatusCode::NO_CONTENT)
}

async fn subtitle(
    State(ui): State<Ui>,
    Path((id, file)): Path<(String, String)>,
) -> Result<Response, StatusCode> {
    use tokio::io::AsyncReadExt as _;
    const MAX_TEXT: u64 = 4 << 20;
    let pending = || {
        (
            [(header::CACHE_CONTROL, "no-store")],
            StatusCode::NO_CONTENT,
        )
            .into_response()
    };
    let track = file
        .strip_suffix(".vtt")
        .and_then(|name| name.parse::<u64>().ok())
        .filter(|&track| track > 0)
        .ok_or(StatusCode::NOT_FOUND)?;
    let session = manager(&ui)?.get(&id).ok_or(StatusCode::NOT_FOUND)?;
    let path = session.directory.path().join(format!("subs-{track}.vtt"));
    let data = match fs::File::open(path).await {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(pending());
        }
        Err(_) => return Err(StatusCode::NOT_FOUND),
    };
    let mut text = Vec::new();
    data.take(MAX_TEXT + 1)
        .read_to_end(&mut text)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    if b"WEBVTT".starts_with(&text) {
        return Ok(pending());
    }
    if text.len() as u64 > MAX_TEXT || !text.starts_with(b"WEBVTT") {
        return Err(StatusCode::NOT_FOUND);
    }
    session.touch();
    Ok((
        [
            (header::CONTENT_TYPE, "text/vtt; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        text,
    )
        .into_response())
}

/// A flushing seek can publish a zero-duration preroll fragment. Omit
/// those leading fragments so players start at the actual keyframe.
fn playable_manifest(text: String) -> Option<String> {
    const ENTRY: &str = "#EXTINF:";
    const SEQUENCE: &str = "#EXT-X-MEDIA-SEQUENCE:";
    if !text.starts_with("#EXTM3U\n")
        || !(text.ends_with('\n') || text.ends_with("\n#EXT-X-ENDLIST"))
    {
        return None;
    }
    let (header, mut entries) = text.split_once(ENTRY)?;
    let mut skipped = 0u64;
    loop {
        let (duration, tail) = entries.split_once('\n')?;
        let file = tail.lines().next()?;
        if !is_segment(file) {
            return None;
        }
        let seconds = duration.split_once(',')?.0.parse::<f64>().ok()?;
        if seconds > 0.0 && seconds.is_finite() {
            if skipped == 0 {
                return Some(text);
            }
            let line = header.lines().find(|line| line.starts_with(SEQUENCE))?;
            let first = line.strip_prefix(SEQUENCE)?.parse::<u64>().ok()?;
            let header = header.replacen(
                line,
                &format!("{SEQUENCE}{}", first.checked_add(skipped)?),
                1,
            );
            return Some(format!("{header}{ENTRY}{entries}"));
        }
        if seconds != 0.0 {
            return None;
        }
        skipped += 1;
        entries = tail.split_once('\n')?.1.strip_prefix(ENTRY)?;
    }
}

fn is_segment(file: &str) -> bool {
    segment_index(file).is_some()
}

/// The index and zero-padded width of a generated segment name.
fn segment_index(file: &str) -> Option<(u64, usize)> {
    let n = file.strip_prefix("segment")?.strip_suffix(".ts")?;
    if !(5..=10).contains(&n.len()) || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((n.parse().ok()?, n.len()))
}

async fn asset(
    State(ui): State<Ui>,
    Path((id, file)): Path<(String, String)>,
) -> Result<Response, StatusCode> {
    let session = manager(&ui)?.get(&id).ok_or(StatusCode::NOT_FOUND)?;
    if file == MANIFEST {
        let manifest = session.manifest().await.ok_or(StatusCode::NOT_FOUND)?;
        session.touch();
        return Ok((
            [
                (header::CONTENT_TYPE, "application/vnd.apple.mpegurl"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            manifest,
        )
            .into_response());
    }
    // Rebuilt from the parsed index, so no request text reaches the path.
    let (index, width) = segment_index(&file).ok_or(StatusCode::NOT_FOUND)?;
    let name = format!("segment{index:0width$}.ts");
    let data = fs::File::open(session.directory.path().join(name))
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    let length = data
        .metadata()
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?
        .len();
    if length == 0 || length > DISK_LIMIT {
        return Err(StatusCode::NOT_FOUND);
    }
    session.touch();
    Ok((
        [
            (header::CONTENT_TYPE, "video/mp2t"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        [(header::CONTENT_LENGTH, length.to_string())],
        Body::from_stream(ReaderStream::new(data)),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn private_routes_enforce_origin_capacity_and_session_lifetime() {
        use axum::{Extension, body::to_bytes, http::Request};
        use std::os::unix::fs::PermissionsExt;
        use tower::ServiceExt;

        let dir = tempfile::tempdir().expect("test directory");
        let worker = dir.path().join("test-worker");
        std::fs::write(
            &worker,
            r#"#!/bin/sh
if [ "$1" = "--check" ]; then exit 0; fi
printf '{"start_ms":150000,"duration_ms":300000}' > timing.json
printf 'segment' > segment00000.ts
printf 'WEBVTT\n\n00:00:02.000 --> 00:00:03.000\nExample\n' > subs-4.vtt
: > subs-5.vtt
printf '#EXTM3U\n#EXTINF:2,\nsegment00000.ts\n' > index.m3u8
exec sleep 30
"#,
        )
        .expect("write worker");
        std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o700))
            .expect("executable worker");
        let engine = Engine::start(seedpipe_engine::EngineConfig {
            dht: false,
            upnp: false,
            listen: None,
            ..Default::default()
        })
        .await;
        let mut metainfo =
            b"d4:infod6:lengthi1048576e4:name9:movie.mkv12:piece lengthi262144e6:pieces80:"
                .to_vec();
        metainfo.extend_from_slice(&[7; 80]);
        metainfo.extend_from_slice(b"ee");
        let meta = seedpipe_engine::Meta::from_torrent(&metainfo).expect("valid fixture");
        let torrent = engine
            .add(meta, seedpipe_engine::AddOptions::default())
            .expect("register fixture");
        let base = format!("/ui/torrents/{}", torrent.info_hash().as_string());
        let app = super::super::with_web_ui(
            Router::new(),
            engine.clone(),
            Arc::new(crate::NoAuth),
            super::super::WebUiOptions {
                hls_worker: Some(worker),
                ..Default::default()
            },
        )
        .await
        .expect("worker check")
        .layer(Extension(crate::auth::LoopbackPeer(true)));
        let request = |method: Method, path: String, origin: &'static str, body: &'static str| {
            let app = app.clone();
            async move {
                app.oneshot(
                    Request::builder()
                        .method(method)
                        .uri(path)
                        .header(header::HOST, "127.0.0.1:7373")
                        .header(header::ORIGIN, origin)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(body))
                        .expect("build request"),
                )
                .await
                .expect("response")
            }
        };
        let local = "http://127.0.0.1:7373";
        let playable = request(Method::GET, format!("{base}/watch?file=0"), local, "").await;
        assert_eq!(playable.status(), StatusCode::OK);
        let html = to_bytes(playable.into_body(), 128 << 10)
            .await
            .expect("page");
        assert!(String::from_utf8_lossy(&html).contains("data-hls-start"));

        let create = || {
            request(
                Method::POST,
                format!("{base}/hls"),
                local,
                r#"{"file":0,"start_ms":151000}"#,
            )
        };
        let cross_site = request(
            Method::POST,
            format!("{base}/hls"),
            "https://example.com",
            r#"{"file":0}"#,
        )
        .await;
        assert_eq!(cross_site.status(), StatusCode::FORBIDDEN);
        let created = create().await;
        assert_eq!(created.status(), StatusCode::ACCEPTED);
        let json = to_bytes(created.into_body(), 4096)
            .await
            .expect("session JSON");
        let json: serde_json::Value = serde_json::from_slice(&json).expect("valid session JSON");
        let session = json["url"].as_str().expect("session URL");
        let wait_for_worker = async {
            loop {
                let ready = request(Method::GET, session.to_owned(), local, "").await;
                let json = to_bytes(ready.into_body(), 4096)
                    .await
                    .expect("status JSON");
                let json: serde_json::Value =
                    serde_json::from_slice(&json).expect("valid status JSON");
                if json["state"] == "ready" {
                    assert_eq!(json["start_ms"], 150000);
                    assert_eq!(json["duration_ms"], 300000);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(3), wait_for_worker)
            .await
            .expect("test worker completed");
        let manifest = request(Method::GET, format!("{session}/index.m3u8"), local, "").await;
        assert_eq!(manifest.status(), StatusCode::OK);
        assert_eq!(
            manifest.headers()[header::CONTENT_TYPE],
            "application/vnd.apple.mpegurl"
        );
        let segment = request(Method::GET, format!("{session}/segment00000.ts"), local, "").await;
        assert_eq!(
            to_bytes(segment.into_body(), 4096).await.expect("asset"),
            "segment"
        );
        let subtitle_url = |id| format!("{session}/subs/{id}.vtt");
        let subtitle = request(Method::GET, subtitle_url(4), local, "").await;
        assert_eq!(subtitle.status(), StatusCode::OK);
        assert_eq!(
            subtitle.headers()[header::CONTENT_TYPE],
            "text/vtt; charset=utf-8"
        );
        assert!(
            to_bytes(subtitle.into_body(), 4096)
                .await
                .expect("subtitle")
                .starts_with(b"WEBVTT")
        );
        for missing in [5, 6] {
            assert_eq!(
                request(Method::GET, subtitle_url(missing), local, "")
                    .await
                    .status(),
                StatusCode::NO_CONTENT
            );
        }
        for (origin, body, status) in [
            (local, r#"{"percent":201}"#, StatusCode::BAD_REQUEST),
            (
                "https://example.com",
                r#"{"percent":150}"#,
                StatusCode::FORBIDDEN,
            ),
            (local, r#"{"percent":150}"#, StatusCode::NO_CONTENT),
        ] {
            assert_eq!(
                request(Method::POST, format!("{session}/rate"), origin, body)
                    .await
                    .status(),
                status
            );
        }
        let internal = request(Method::GET, format!("{session}/timing.json"), local, "").await;
        assert_eq!(internal.status(), StatusCode::NOT_FOUND);
        assert_eq!(create().await.status(), StatusCode::ACCEPTED);
        assert_eq!(create().await.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(
            request(Method::DELETE, session.to_owned(), local, "")
                .await
                .status(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            request(Method::GET, session.to_owned(), local, "")
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(create().await.status(), StatusCode::ACCEPTED);
        drop(app);
        engine.shutdown().await;
    }

    #[test]
    fn a_seek_playlist_omits_empty_preroll_and_keeps_its_media_sequence() {
        let pending = "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:0\n#EXTINF:0,\nsegment00000.ts\n";
        assert!(playable_manifest(pending.into()).is_none());
        let published = format!("{pending}#EXTINF:2,\nsegment00001.ts\n#EXT-X-ENDLIST");
        let playlist = playable_manifest(published).expect("playable segment");
        assert_eq!(
            playlist,
            "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:1\n#EXTINF:2,\nsegment00001.ts\n#EXT-X-ENDLIST"
        );
    }

    #[test]
    fn only_generated_segment_names_are_public() {
        assert!(is_segment("segment00000.ts"));
        assert!(!is_segment("segment00000.ts.tmp"));
        assert!(!is_segment("segment../index.ts"));
        assert!(!is_segment("timing.json"));
        assert!(!is_segment("segment+0001.ts"));
        assert_eq!(segment_index("segment00042.ts"), Some((42, 5)));
        assert_eq!(segment_index("segment0000000007.ts"), Some((7, 10)));
    }
}
