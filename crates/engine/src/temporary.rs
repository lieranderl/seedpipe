//! Temporary torrents ([`crate::AddOptions::temporary`]): added to play and
//! never stored, they are removed once idle for
//! [`crate::EngineConfig::temporary_linger`]. One that was played comes back
//! when its player asks for more ([`Engine::torrent_to_play`]).

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Weak, atomic::Ordering},
    time::{Duration, Instant},
};

use seedpipe_wire::Id20;
use tokio_util::sync::CancellationToken;

use crate::{
    AddOptions, Engine, EngineError, EngineInner, FileIdx, Meta, StoredFile, TorrentDetails,
    TorrentHandle, lock, persist::Idle,
};

/// How often the temporary torrents are looked at: a few atomics and locks each.
const CHECK_EVERY: Duration = Duration::from_secs(5);
/// How long a removed torrent can come back: as long as the longest playback
/// link lives.
const PLAYABLE_FOR: Duration = Duration::from_secs(12 * 60 * 60);
/// Most removed torrents that can come back, and most metadata held for them
/// (the newest may be larger by itself).
const MAX_REMOVED: usize = 8;
const MAX_REMOVED_BYTES: usize = 8 << 20;

/// Temporary torrents that were played and then removed while idle, oldest
/// first. A player paused for long may close its connection (many do when the
/// screen goes off) and ask for the rest hours later, by the link it has.
#[derive(Default)]
pub(crate) struct Removed(VecDeque<RemovedTorrent>);

struct RemovedTorrent {
    meta: Arc<Meta>,
    details: TorrentDetails,
    at: Instant,
}

impl Removed {
    fn push(&mut self, meta: Arc<Meta>, details: TorrentDetails, now: Instant) {
        self.forget(&meta.info_hash);
        self.0.push_back(RemovedTorrent {
            meta,
            details,
            at: now,
        });
        self.trim(now);
    }

    fn trim(&mut self, now: Instant) {
        self.0
            .retain(|t| now.saturating_duration_since(t.at) < PLAYABLE_FOR);
        let mut bytes: usize = self.0.iter().map(|t| t.meta.info_bytes.len()).sum();
        while self.0.len() > MAX_REMOVED || (bytes > MAX_REMOVED_BYTES && self.0.len() > 1) {
            let Some(oldest) = self.0.pop_front() else {
                return;
            };
            bytes -= oldest.meta.info_bytes.len();
        }
    }

    fn get(&self, info_hash: &Id20, now: Instant) -> Option<(Arc<Meta>, TorrentDetails)> {
        self.0
            .iter()
            .find(|t| {
                t.meta.info_hash == *info_hash && now.saturating_duration_since(t.at) < PLAYABLE_FOR
            })
            .map(|t| (t.meta.clone(), t.details.clone()))
    }

    pub(crate) fn forget(&mut self, info_hash: &Id20) {
        self.0.retain(|t| t.meta.info_hash != *info_hash);
    }
}

impl Engine {
    /// [`Engine::torrent`] for a player. A temporary torrent that was played and
    /// then removed while idle is added again as it was, for the player whose
    /// link outlived it. One the user removed stays removed.
    pub async fn torrent_to_play(&self, info_hash: &Id20) -> Result<TorrentHandle, EngineError> {
        match self.torrent(info_hash).await {
            Err(EngineError::NotFound) => {}
            found => return found,
        }
        // Detached, as other adds: a player that hangs up must not leave it half done.
        let engine = self.clone();
        let ih = *info_hash;
        tokio::spawn(async move { engine.bring_back(&ih).await })
            .await
            .map_err(|_| EngineError::Busy)?
    }

    /// A file of a temporary torrent that [`Engine::torrent_to_play`] would bring back.
    pub fn removed_file(&self, info_hash: &Id20, index: u32) -> Option<StoredFile> {
        let (meta, _) = lock(&self.inner.removed).get(info_hash, Instant::now())?;
        meta.file(FileIdx(index)).map(StoredFile::from)
    }

    async fn bring_back(&self, info_hash: &Id20) -> Result<TorrentHandle, EngineError> {
        // One at a time, and not while the old one still stops: the player's
        // next request, or another's, finds the torrent back.
        let _lifecycle = self.inner.wake.lock().await;
        if let Some(t) = self.get(info_hash) {
            return Ok(t);
        }
        let removed = lock(&self.inner.removed).get(info_hash, Instant::now());
        let Some((meta, details)) = removed else {
            return Err(EngineError::NotFound);
        };
        let mut opts = AddOptions {
            temporary: true,
            ..AddOptions::default()
        };
        opts.sources = self.sources(&meta.trackers, &opts, meta.private).await;
        let t = match self.add_with_details(meta, opts, details) {
            // Added meanwhile.
            Err(EngineError::Exists) => return self.get(info_hash).ok_or(EngineError::Busy),
            added => added?,
        };
        // Its player may hang up before it opens the file, and ask again later.
        t.inner.played.store(true, Ordering::Relaxed);
        lock(&self.inner.removed).forget(info_hash);
        tracing::info!(torrent = %t.meta().name, "temporary torrent back for its player");
        Ok(t)
    }

    /// Remove the temporary torrents unused ([`unused`]) for `temporary_linger`. `idle` is when each was first seen idle.
    async fn drop_idle_temporary(&self, idle: &mut HashMap<Id20, Idle>) {
        let after = self.inner.cfg.temporary_linger;
        let now = Instant::now();
        lock(&self.inner.removed).trim(now);
        let temporary: Vec<_> = self
            .list()
            .into_iter()
            .filter(|t| t.is_temporary())
            .collect();
        idle.retain(|ih, _| temporary.iter().any(|t| t.info_hash() == *ih));
        let mut due = Vec::new();
        for t in temporary {
            let ih = t.info_hash();
            if !unused(&t) {
                idle.remove(&ih);
                continue;
            }
            let opened = t.opened();
            let seen = idle.entry(ih).or_insert(Idle { since: now, opened });
            if seen.opened != opened {
                *seen = Idle { since: now, opened };
            }
            if now.duration_since(seen.since) >= after {
                due.push((ih, opened));
            }
        }
        for (ih, opened) in due {
            idle.remove(&ih);
            self.drop_temporary(&ih, opened).await;
        }
    }

    /// Remove a temporary torrent unless it was kept or used since it was
    /// found idle (`opened` streams then), as [`Engine::remove`] would.
    async fn drop_temporary(&self, ih: &Id20, opened: u64) {
        let _lifecycle = self.inner.wake.lock().await;
        let handle = {
            let mut registry = self.registry_mut();
            let Some(t) = registry.get(ih) else { return };
            if !t.is_temporary() || !unused(t) || t.opened() != opened {
                return;
            }
            // Refuse new streams first, then look again for one that took its
            // reader id before seeing `closing` (as an idle unload does).
            t.inner.closing.store(true, Ordering::SeqCst);
            if t.opened() != opened {
                t.inner.closing.store(false, Ordering::SeqCst);
                return;
            }
            let handle = registry.remove(ih);
            if let Some(t) = &handle
                && t.inner.played.load(Ordering::Relaxed)
                && t.failure().is_none()
            {
                let details = lock(&t.inner.details).clone();
                lock(&self.inner.removed).push(t.meta().clone(), details, Instant::now());
            }
            self.payload_cap(&registry, 0);
            handle
        };
        let Some(handle) = handle else { return };
        tracing::info!(torrent = %handle.meta().name, "idle temporary torrent removed");
        handle.stop().await;
    }
}

/// Idle ([`TorrentHandle::is_idle`]), or failed: a failed torrent serves
/// nothing, and a temporary one is not kept for someone to remove.
fn unused(t: &TorrentHandle) -> bool {
    t.is_idle() || t.failure().is_some()
}

/// Looks for idle temporary torrents until the engine stops.
pub(crate) async fn run(inner: Weak<EngineInner>, cancel: CancellationToken) {
    let mut every = tokio::time::interval(CHECK_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut idle = HashMap::new();
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            _ = every.tick() => {}
        }
        let Some(inner) = inner.upgrade() else { return };
        let engine = Engine {
            inner: Arc::clone(&inner),
        };
        drop(inner);
        engine.drop_idle_temporary(&mut idle).await;
    }
}
