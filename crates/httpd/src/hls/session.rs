//! The conversion sessions behind desktop HLS. The worker can read only the
//! torrent file assigned to it, through a separate loopback listener with a
//! per-session capability.

use std::{
    collections::HashMap,
    io,
    net::{Ipv4Addr, SocketAddr},
    path::{Path as FsPath, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    task::Poll,
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use futures::StreamExt as _;
use ring::{hmac, rand::SystemRandom};
use seedpipe_engine::Engine;
use serde::Deserialize;
use tokio::{
    fs,
    net::TcpListener,
    process::Command,
    sync::{Semaphore, watch},
    task::JoinHandle,
};
use tokio_util::io::ReaderStream;

use super::{Refusal, Status};

const MAX_SESSIONS: usize = 2;
/// How long GStreamer may take to load. Its first start after an install or
/// an upgrade scans every plugin, and macOS checks each new library online
/// meanwhile: about 40 s for Homebrew's 270 plugins, longer on a slow link. A
/// scan that is killed saves nothing, so it must fit in one attempt.
const LOADING: Duration = Duration::from_secs(180);
/// How long a conversion may take to publish once GStreamer has loaded.
const STARTUP: Duration = Duration::from_secs(50);
const IDLE: Duration = Duration::from_secs(45);
/// How long a worker may neither publish nor read on, once it has published and
/// the film's data is there. Only a stuck one does: between two distant keyframes
/// it publishes nothing for minutes, but reads at the pace of the film.
const STUCK: Duration = Duration::from_secs(180);
const DISK_LIMIT: u64 = 256 << 20;
const MAX_START_MS: u64 = 30 * 24 * 60 * 60 * 1000;
const MAX_TEXT: u64 = 4 << 20;
const STARTING: u8 = 0;
const COMPLETE: u8 = 1;
const FAILED: u8 = 2;
const UNSUPPORTED: u8 = 3;
const SEEK_FAILED: u8 = 4;
const MANIFEST: &str = "index.m3u8";
const ENDLIST: &str = "#EXT-X-ENDLIST";
/// The file a worker creates once GStreamer has loaded.
const LOADED: &str = "loaded";

/// Desktop HLS: converts MKV files to HLS on demand with
/// `seedpipe-hls-worker`, for the console and the API. Build one with
/// [`Hls::start`], then give it to [`crate::with_hls`] and the console.
#[derive(Clone)]
pub struct Hls(Arc<Manager>);

struct Manager {
    worker: PathBuf,
    engine: Engine,
    source: SocketAddr,
    listener: JoinHandle<()>,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    slots: Arc<Semaphore>,
    /// Signs media paths ([`Hls::media_path`]); new each start, like the
    /// sessions it signs for.
    key: hmac::Key,
}

struct Session {
    source_key: String,
    hash: seedpipe_wire::Id20,
    file: u32,
    directory: tempfile::TempDir,
    ended: AtomicU8,
    touched: Mutex<Instant>,
    /// When the worker last published or took a part of the film.
    moved: Mutex<Instant>,
    /// The worker waits for the torrent, or its source is closed: it has read
    /// the whole film, or is about to ask again.
    waiting: AtomicBool,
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

    fn progress(&self) {
        *self.moved.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    }

    /// Whether the worker is [`STUCK`]. Not the player's doing: a paused one does
    /// not hold the worker back.
    fn stuck(&self) -> bool {
        if self.waiting.load(Ordering::Acquire) {
            self.progress();
        }
        self.moved
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .elapsed()
            >= STUCK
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

#[derive(Deserialize)]
struct Timing {
    start_ms: u64,
    duration_ms: u64,
    audio: Option<String>,
}

impl Hls {
    /// Find `worker` (the bare name `seedpipe-hls-worker` is looked up beside
    /// this executable, in its Homebrew keg's `libexec`, then on `PATH`) and
    /// check its GStreamer plugins with `--check`. Fails when either is
    /// missing, saying how to install GStreamer. Normally instant, but it may
    /// take minutes while GStreamer scans its plugins; dropping the future
    /// stops the check.
    pub async fn start(engine: Engine, worker: PathBuf) -> io::Result<Self> {
        Self::start_within(engine, worker, LOADING).await
    }

    async fn start_within(engine: Engine, worker: PathBuf, limit: Duration) -> io::Result<Self> {
        let worker = resolve_worker(worker).await?;
        let mut probe = Command::new(&worker);
        probe.arg("--check").stdin(Stdio::null()).kill_on_drop(true);
        // Reads its stderr: the loader's own words for a missing library are
        // no help, and a plugin scan warns about plugins nobody asked for.
        let output = tokio::time::timeout(limit, probe.output())
            .await
            .map_err(|_| io::Error::other("GStreamer worker check timed out"))?
            .map_err(|error| cannot_run(&worker, &error))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            tracing::debug!(status = %output.status, %stderr, "HLS worker check failed");
            return Err(io::Error::other(check_failure(
                &worker,
                output.status,
                &stderr,
            )));
        }
        let key = hmac::Key::generate(hmac::HMAC_SHA256, &SystemRandom::new())
            .map_err(|_| io::Error::other("no randomness for the HLS signing key"))?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let source = listener.local_addr()?;
        Ok(Self(Arc::new_cyclic(|this| {
            let router = Router::new()
                .route("/source/{key}", get(source_file))
                .with_state(this.clone());
            let listener = tokio::spawn(async move {
                if let Err(error) = axum::serve(listener, router).await {
                    tracing::error!(%error, "HLS source listener failed");
                }
            });
            Manager {
                worker,
                engine,
                source,
                listener,
                sessions: Mutex::default(),
                slots: Arc::new(Semaphore::new(MAX_SESSIONS)),
                key,
            }
        })))
    }

    /// Start converting file `file` of torrent `ih` from `start_ms`, with
    /// Matroska audio track `audio` (the worker's choice without one).
    /// Returns the new session's id. The console closes its session soon after a
    /// pause and starts another to go on.
    pub(crate) async fn begin(
        &self,
        ih: &str,
        file: u32,
        start_ms: u64,
        audio: Option<&str>,
    ) -> Result<String, Refusal> {
        if start_ms > MAX_START_MS {
            return Err(Refusal::BadStart);
        }
        crate::bring_back(&self.0.engine, ih, file, crate::hls_candidate).await;
        let entry = crate::api::get_entry(&self.0.engine, ih).map_err(|_| Refusal::NotFound)?;
        if !entry.file(file).is_some_and(|file| {
            !file.padding
                && file.len > 0
                && file
                    .path
                    .last()
                    .is_some_and(|name| crate::hls_candidate(name))
        }) {
            return Err(Refusal::NotFound);
        }
        let audio = audio
            .map(|value| {
                value
                    .parse::<u64>()
                    .ok()
                    .filter(|&id| id > 0)
                    .ok_or(Refusal::BadAudio)
            })
            .transpose()?;
        self.0.launch(entry.info_hash(), file, start_ms, audio)
    }

    /// The state of session `id`, which counts as activity; `None` if no
    /// such session is open.
    pub(crate) async fn status(&self, id: &str) -> Option<Status> {
        let session = self.0.get(id)?;
        let ended = session.ended.load(Ordering::Acquire);
        // A failed one goes even if its status is polled on: it takes a slot.
        if matches!(ended, STARTING | COMPLETE) {
            session.touch();
        }
        Some(match ended {
            FAILED => Status::Failed("conversion"),
            UNSUPPORTED => Status::Failed("unsupported"),
            SEEK_FAILED => Status::Failed("seek"),
            _ => match session.timing().await {
                Some(timing) if session.manifest().await.is_some() => Status::Ready {
                    start_ms: timing.start_ms,
                    duration_ms: timing.duration_ms,
                    audio: timing.audio,
                },
                _ if ended == COMPLETE => Status::Failed("conversion"),
                _ => Status::Starting,
            },
        })
    }

    /// Stop session `id` and remove its files; nothing if it is not open.
    pub(crate) async fn close(&self, id: &str) {
        self.0.close(id).await;
    }

    /// Set session `id`'s pace to `percent` of real time (50 to 200).
    pub(crate) async fn rate(&self, id: &str, percent: u16) -> Result<(), Refusal> {
        if !(50..=200).contains(&percent) {
            return Err(Refusal::BadRate);
        }
        let session = self.0.get(id).ok_or(Refusal::NoSession)?;
        fs::write(session.directory.path().join("rate"), percent.to_string())
            .await
            .map_err(|_| Refusal::Unavailable)?;
        session.touch();
        Ok(())
    }

    /// The signed path prefix (`/hls/{id}/{expires}/{signature}`) under
    /// which session `id`'s media is served without a token, valid for 12
    /// hours from now: each call signs anew, so a session polled for longer
    /// than that still gets a working path.
    pub(crate) fn media_path(&self, id: &str) -> Option<String> {
        self.0.get(id)?;
        let expires = crate::auth::unix_seconds()? + crate::MAX_PLAYBACK_TTL_SECS;
        Some(format!(
            "/hls/{id}/{expires}/{}",
            sign(&self.0.key, id, expires)
        ))
    }

    /// Whether `expires` and `signature` (from a media path) are this
    /// server's, for session `id`, and not expired.
    pub(crate) fn verify(&self, id: &str, expires: &str, signature: &str) -> bool {
        let Ok(at) = expires.parse::<u64>() else {
            return false;
        };
        let mut tag = [0u8; 32];
        crate::auth::unix_seconds().is_some_and(|now| now < at)
            && expires == at.to_string()
            && hex::decode_to_slice(signature, &mut tag).is_ok()
            && hmac::verify(&self.0.key, signed_data(id, at).as_bytes(), &tag).is_ok()
    }

    /// The signature of session `id`'s media paths expiring at `expires`.
    #[cfg(all(test, unix))]
    pub(super) fn sign(&self, id: &str, expires: u64) -> String {
        sign(&self.0.key, id, expires)
    }

    /// Make session `id` look unused for [`IDLE`].
    #[cfg(all(test, unix))]
    pub(super) fn abandon(&self, id: &str) {
        if let Some(session) = self.0.get(id) {
            let mut touched = session.touched.lock().unwrap_or_else(|e| e.into_inner());
            *touched = touched.checked_sub(IDLE).unwrap_or(*touched);
        }
    }

    /// Make session `id`'s worker look [`STUCK`].
    #[cfg(all(test, unix))]
    pub(super) fn stall(&self, id: &str) {
        if let Some(session) = self.0.get(id) {
            let mut moved = session.moved.lock().unwrap_or_else(|e| e.into_inner());
            *moved = moved.checked_sub(STUCK).unwrap_or(*moved);
        }
    }

    /// Subtitle `file` (`{track}.vtt`) of session `id`: `204` until the
    /// worker has written a cue.
    pub(crate) async fn subtitle(&self, id: &str, file: &str) -> Result<Response, StatusCode> {
        use tokio::io::AsyncReadExt as _;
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
        let session = self.0.get(id).ok_or(StatusCode::NOT_FOUND)?;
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

    /// The manifest or a segment of session `id`.
    pub(crate) async fn asset(&self, id: &str, file: &str) -> Result<Response, StatusCode> {
        let session = self.0.get(id).ok_or(StatusCode::NOT_FOUND)?;
        if file == MANIFEST {
            // Read before the file, so that a conversion failing meanwhile
            // still counts as running below.
            let ended = session.ended.load(Ordering::Acquire);
            // No segment will follow: a playlist that never grows would freeze
            // the player without an error.
            if !matches!(ended, STARTING | COMPLETE) {
                return Err(StatusCode::NOT_FOUND);
            }
            let mut manifest = session.manifest().await.ok_or(StatusCode::NOT_FOUND)?;
            // The worker also writes the end just before it exits with an
            // error, and a player would take that for the end of the film.
            if ended != COMPLETE
                && let Some(end) = manifest.rfind(ENDLIST)
            {
                manifest.truncate(end);
            }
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
        let (index, width) = segment_index(file).ok_or(StatusCode::NOT_FOUND)?;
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
}

fn sign(key: &hmac::Key, id: &str, expires: u64) -> String {
    hex::encode(hmac::sign(key, signed_data(id, expires).as_bytes()).as_ref())
}

fn signed_data(id: &str, expires: u64) -> String {
    format!("seedpipe-hls-v1\n{id}\n{expires}")
}

impl Manager {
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
    ) -> Result<String, Refusal> {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if sessions.len() >= MAX_SESSIONS {
            return Err(Refusal::Busy);
        }
        let permit = self
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| Refusal::Busy)?;
        let id = crate::random_secret()
            .map(hex::encode)
            .ok_or(Refusal::Unavailable)?;
        let source_key = crate::random_secret()
            .map(hex::encode)
            .ok_or(Refusal::Unavailable)?;
        let directory = tempfile::Builder::new()
            .prefix("seedpipe-hls-")
            .tempdir()
            .map_err(|error| {
                tracing::error!(%error, "cannot create HLS directory");
                Refusal::Unavailable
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
            moved: Mutex::new(Instant::now()),
            waiting: AtomicBool::new(false),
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

impl Drop for Manager {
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
    let own = std::env::current_exe().map_or_else(|_| Vec::new(), |exe| own_dirs(&exe));
    for directory in own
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
        "seedpipe-hls-worker is missing beside seedpipe and on PATH; keep it next to seedpipe, \
         as in the release archives for macOS, Windows, and Linux on x86_64 and aarch64",
    ))
}

/// Where the worker that came with `exe` may be: beside it, or beside the file
/// a link to it leads to. Homebrew links `bin/seedpipe` from the keg and has
/// the worker in the keg's `libexec`, off `PATH`.
fn own_dirs(exe: &FsPath) -> Vec<PathBuf> {
    let real = exe.canonicalize().ok();
    let beside = [Some(exe), real.as_deref()].map(|exe| exe.and_then(FsPath::parent));
    let libexec = beside[1]
        .and_then(FsPath::parent)
        .map(|keg| keg.join("libexec"));
    beside
        .into_iter()
        .flatten()
        .map(FsPath::to_path_buf)
        .chain(libexec)
        .collect()
}

fn cannot_run(worker: &FsPath, error: &io::Error) -> io::Error {
    // The file is there, so what is missing is the loader it names: this is
    // a system without glibc, such as Alpine.
    let reason = if cfg!(target_os = "linux") && error.kind() == io::ErrorKind::NotFound {
        NEEDS_GLIBC.to_string()
    } else {
        error.to_string()
    };
    io::Error::new(
        error.kind(),
        format!("cannot run {}: {reason}", worker.display()),
    )
}

const NEEDS_GLIBC: &str = "the prebuilt worker needs glibc 2.39 or later; \
    build it on this system (see packaging/hls/README.md in the seedpipe repository)";

/// Why `worker --check` failed and what to do about it, from its exit status
/// and stderr.
fn check_failure(worker: &FsPath, status: std::process::ExitStatus, stderr: &str) -> String {
    if stderr.contains("GLIBC_") && stderr.contains("not found") {
        return NEEDS_GLIBC.into();
    }
    // STATUS_DLL_NOT_FOUND, STATUS_ENTRYPOINT_NOT_FOUND: Windows says nothing
    // on stderr.
    let dll = cfg!(windows) && matches!(status.code(), Some(-1073741515 | -1073741511));
    let reason = if let Some(element) = stderr
        .lines()
        .find_map(|line| line.strip_prefix("missing GStreamer element: "))
    {
        format!("GStreamer lacks a plugin that HLS needs ({element})")
    } else if dll
        || stderr.contains("Library not loaded")
        || stderr.contains("error while loading shared libraries")
    {
        "GStreamer is not installed, or the worker cannot find it".into()
    } else {
        format!("the GStreamer check failed ({status})")
    };
    let hint = install_hint(worker);
    // Neither Scoop's GStreamer nor an unprivileged install brings the runtime.
    let runtime = if dll { VC_RUNTIME } else { "" };
    format!("{reason}. {hint}, then start seedpipe again{runtime}")
}

const VC_RUNTIME: &str = if cfg!(target_arch = "aarch64") {
    ". If GStreamer is installed already, install the Microsoft Visual C++ runtime: \
     https://aka.ms/vc14/vc_redist.arm64.exe"
} else {
    ". If GStreamer is installed already, install the Microsoft Visual C++ runtime: \
     https://aka.ms/vc14/vc_redist.x64.exe"
};

/// How to install GStreamer where the worker at `worker` looks for it.
fn install_hint(worker: &FsPath) -> &'static str {
    let within = |name: &str| {
        worker
            .components()
            .any(|part| part.as_os_str().eq_ignore_ascii_case(name))
    };
    if cfg!(unix) && within("Cellar") {
        "Run `brew install gstreamer`"
    } else if cfg!(windows) && within("scoop") {
        "Run `scoop bucket add extras` and `scoop install extras/gstreamer`, open a new terminal"
    } else if cfg!(windows) {
        "Install the MSVC runtime from https://gstreamer.freedesktop.org/download/, \
         add its bin directory to PATH"
    } else if cfg!(target_os = "macos") {
        "Install the runtime from https://gstreamer.freedesktop.org/download/"
    } else {
        "Install your distribution's packages (on Debian and Ubuntu: \
         `sudo apt install gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
         gstreamer1.0-plugins-bad gstreamer1.0-libav`)"
    }
}

async fn source_file(
    State(manager): State<Weak<Manager>>,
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
        .cloned();
    let Some(session) = media else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let engine = manager.engine.clone();
    drop(manager);
    let response = crate::serve_media_range(
        engine,
        &session.hash.as_string(),
        &session.file.to_string(),
        &method,
        &headers,
        true,
    )
    .await;
    let mut film = response.into_parts();
    let mut body = film.1.into_data_stream();
    let source = Source(session);
    film.1 = Body::from_stream(futures::stream::poll_fn(move |cx| {
        let next = body.poll_next_unpin(cx);
        source.0.waiting.store(next.is_pending(), Ordering::Release);
        if let Poll::Ready(Some(Ok(_))) = next {
            source.0.progress();
        }
        next
    }));
    Response::from_parts(film.0, film.1)
}

/// The body of a worker's request, which is over once this drops.
struct Source(Arc<Session>);

impl Drop for Source {
    fn drop(&mut self) {
        self.0.waiting.store(true, Ordering::Release);
    }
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

/// Log why a conversion failed. Not the source URL, which opens the film.
fn failed(reason: impl std::fmt::Display) -> u8 {
    tracing::warn!(%reason, "HLS conversion stopped");
    FAILED
}

/// Whether the worker was told to stop: Ctrl-C and a service manager send the
/// daemon's signal to the worker too, which is no failure.
fn told_to_stop(status: std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        // SIGHUP, SIGINT, SIGTERM
        matches!(status.signal(), Some(1 | 2 | 15))
    }
    #[cfg(not(unix))]
    {
        // STATUS_CONTROL_C_EXIT
        status.code() == Some(-1073741510)
    }
}

async fn convert(session: &Session, mut command: Command, mut stop: watch::Receiver<bool>) {
    if *stop.borrow_and_update() {
        return;
    }
    let born = Instant::now();
    match command.spawn() {
        Ok(mut child) => {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            let mut loaded = None;
            let mut published = false;
            let mut playlist = None;
            let ended = loop {
                tokio::select! {
                    _ = stop.changed() => {
                        let _ = child.kill().await;
                        return;
                    }
                    result = child.wait() => {
                        break match result {
                            Ok(status) => match status.code() {
                                Some(0) if session.manifest().await.is_some() => COMPLETE,
                                Some(3) => {
                                    // An answer about the file, unless it
                                    // played already.
                                    if session.manifest().await.is_some() {
                                        failed(format_args!("the worker failed ({status})"));
                                    }
                                    UNSUPPORTED
                                }
                                Some(4) => SEEK_FAILED,
                                _ if told_to_stop(status) => FAILED,
                                _ => failed(format_args!("the worker failed ({status})")),
                            },
                            Err(error) => failed(format_args!("the worker failed ({error})")),
                        };
                    }
                    _ = tick.tick() => {
                        if session.idle() {
                            let _ = child.kill().await;
                            break FAILED;
                        }
                        if disk_limit_exceeded(session.directory.path()).await {
                            let _ = child.kill().await;
                            break failed("its files outgrew the limit");
                        }
                        if !published {
                            published = session.manifest().await.is_some() && session.timing().await.is_some();
                            if loaded.is_none()
                                && fs::try_exists(session.directory.path().join(LOADED))
                                    .await
                                    .unwrap_or(false)
                            {
                                loaded = Some(Instant::now());
                            }
                            if !published && start_overdue(born, loaded, Instant::now()) {
                                let _ = child.kill().await;
                                break failed("it published nothing in time");
                            }
                        }
                        let latest = session.manifest().await;
                        if latest != playlist {
                            playlist = latest;
                            session.progress();
                        } else if published && session.stuck() {
                            let _ = child.kill().await;
                            break failed("it got stuck");
                        }
                    }
                }
            };
            session.ended.store(ended, Ordering::Release);
        }
        Err(error) => {
            tracing::error!(%error, "could not launch HLS worker");
            session.ended.store(FAILED, Ordering::Release);
        }
    }
}

/// Whether a worker spawned at `born`, seen past GStreamer's loading at
/// `loaded`, should have published by `now`.
fn start_overdue(born: Instant, loaded: Option<Instant>, now: Instant) -> bool {
    match loaded {
        Some(loaded) => now.duration_since(loaded) >= STARTUP,
        None => now.duration_since(born) >= LOADING,
    }
}

async fn expire(
    manager: Weak<Manager>,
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_plugin_scan_does_not_use_up_the_time_to_publish() {
        let born = Instant::now();
        let at = |seconds| born + Duration::from_secs(seconds);
        assert!(!start_overdue(born, None, at(179)));
        assert!(start_overdue(born, None, at(180)));
        assert!(!start_overdue(born, Some(at(41)), at(90)));
        assert!(start_overdue(born, Some(at(41)), at(91)));
        assert!(start_overdue(born, Some(at(1)), at(51)));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_worker_check_is_stopped_at_its_limit() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("test directory");
        let path = dir.path().join("slow-worker");
        std::fs::write(&path, "#!/bin/sh\nexec sleep 30\n").expect("write worker");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
            .expect("executable worker");
        let engine = Engine::start(seedpipe_engine::EngineConfig {
            dht: false,
            upnp: false,
            listen: None,
            ..Default::default()
        })
        .await;
        let error = Hls::start_within(engine.clone(), path, Duration::from_millis(200))
            .await
            .err()
            .expect("the check is over its limit");
        assert!(error.to_string().contains("timed out"), "{error}");
        engine.shutdown().await;
    }

    #[cfg(unix)]
    #[test]
    fn the_worker_of_a_homebrew_keg_is_found_through_the_link() {
        let dir = tempfile::tempdir().expect("test directory");
        let prefix = dir.path().canonicalize().expect("canonical directory");
        let keg = prefix.join("Cellar/seedpipe/1.2.3");
        std::fs::create_dir_all(keg.join("bin")).expect("keg");
        std::fs::create_dir_all(prefix.join("bin")).expect("prefix");
        std::fs::write(keg.join("bin/seedpipe"), "").expect("daemon");
        let link = prefix.join("bin/seedpipe");
        std::os::unix::fs::symlink(keg.join("bin/seedpipe"), &link).expect("link");
        assert_eq!(
            own_dirs(&link),
            [prefix.join("bin"), keg.join("bin"), keg.join("libexec")]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_check_says_how_to_install_gstreamer() {
        use std::os::unix::process::ExitStatusExt;
        let status = std::process::ExitStatus::from_raw(1 << 8);
        let brewed = FsPath::new("/opt/homebrew/Cellar/seedpipe/1.2.3/libexec/seedpipe-hls-worker");
        for (stderr, reason) in [
            (
                "dyld[1]: Library not loaded: @rpath/libgstreamer-1.0.0.dylib\n  Reason: tried",
                "GStreamer is not installed",
            ),
            (
                "w: error while loading shared libraries: libgstreamer-1.0.so.0: cannot open",
                "GStreamer is not installed",
            ),
            (
                "a warning\nmissing GStreamer element: avdec_ac3\n",
                "lacks a plugin that HLS needs (avdec_ac3)",
            ),
            ("", "check failed (exit status: 1)"),
        ] {
            let message = check_failure(brewed, status, stderr);
            assert!(message.contains(reason), "{message}");
            assert!(message.contains("`brew install gstreamer`"), "{message}");
            let unpacked = check_failure(FsPath::new("/srv/seedpipe-hls-worker"), status, stderr);
            assert!(!unpacked.contains("brew"), "{unpacked}");
        }
        // GStreamer would not help a worker the system's libc is too old for.
        let old = "libc.so.6: version `GLIBC_2.39' not found (required by ./seedpipe-hls-worker)";
        let message = check_failure(brewed, status, old);
        assert!(message.contains("glibc 2.39"), "{message}");
        assert!(!message.contains("brew"), "{message}");
    }

    #[cfg(windows)]
    #[test]
    fn a_missing_dll_names_gstreamer_and_the_c_runtime() {
        use std::os::windows::process::ExitStatusExt;
        let worker =
            FsPath::new(r"C:\Users\me\scoop\apps\seedpipe\current\seedpipe-hls-worker.exe");
        let status = std::process::ExitStatus::from_raw(0xC000_0135);
        let message = check_failure(worker, status, "");
        assert!(message.contains("extras/gstreamer"), "{message}");
        assert!(message.contains("https://aka.ms/vc14/"), "{message}");
        let other = check_failure(worker, std::process::ExitStatus::from_raw(1), "");
        assert!(!other.contains("aka.ms"), "{other}");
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
