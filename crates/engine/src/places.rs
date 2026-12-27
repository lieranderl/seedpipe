//! Where in a film's file a time is, from the film's own seek index: MKV/WebM
//! `Cues`, or the sample tables in the `moov` of an MP4/MOV. A player that opens
//! a film at a saved time reads this index and starts at the place it names, so
//! that is the place to have in memory before the player comes (DESIGN §9). The
//! time scaled by the duration can be minutes away from it: films do not have an
//! even bitrate.
//!
//! The index is found while a film's head is probed ([`SeekIndex::locate`]) and
//! read once its bytes are in memory ([`SeekIndex::read`]): a few hundred KiB for
//! most films, at the end of the file for many. What is kept of it is one place a
//! second at most ([`Places`]).
//!
//! The input is untrusted: every read is bounded, every loop consumes input,
//! arithmetic is checked, and malformed structure answers [`Stop::Absent`].

use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, Mutex},
};

use seedpipe_types::FileIdx;

use crate::container::{
    self, INFO, MAX_MS, ProbedTracks, Src, Stop, TrackKind, ebml_id, ebml_size, ebml_uint,
    pop_element,
};
use crate::probe;

const CUES: u32 = 0x1C53_BB6B;
const CUE_POINT: u32 = 0xBB;
const CUE_TIME: u32 = 0xB3;
const CUE_TRACK_POSITIONS: u32 = 0xB7;
const CUE_TRACK: u32 = 0xF7;
const CUE_CLUSTER_POSITION: u32 = 0xF1;

/// Bytes of the index looked at together, and the longest cue read.
const WINDOW: usize = 64 << 10;
/// Boxes walked at one level of a `moov`.
const MAX_BOXES: usize = 256;
/// Places kept this far apart at least, and this many at most: past that every
/// other one goes.
const STEP_MS: u64 = 1000;
const MAX_PLACES: usize = 8192;
/// The sound and the subtitles of a moment may be stored before its picture. An
/// MKV cue names the start of the cluster with all of them; in an MP4 each has
/// chunks of its own, a second of media or less apart.
const MP4_BEFORE: u64 = 1 << 20;
/// A player may start a little earlier than asked (it keeps whole seconds, say).
/// If that is on the other side of a place, the one before is meant when it is
/// near: [`Places::at`].
const EARLIER_MS: u64 = 500;
const NEAR: u64 = 4 << 20;

/// Copies bytes of the file from an offset on, as far as they are in memory, and
/// returns how many.
pub type Read<'a> = &'a dyn Fn(u64, &mut [u8]) -> usize;

/// Where a file's seek index is, and what its head says about reading it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeekIndex {
    /// The index in the file, its end at most [`probe::MAX_INDEX`] further.
    pub range: Range<u64>,
    kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    Matroska {
        /// Where the Segment's data starts: positions count from there.
        data: u64,
        /// Nanoseconds per unit of time.
        scale: u64,
        /// The video track: a player seeks by its cues.
        video: Option<u64>,
    },
    Mp4,
}

/// The places of a torrent's files streamed lately: `None` for a file without an
/// index to read. The torrent's actor fills it.
pub(crate) type Shared = Arc<Mutex<HashMap<FileIdx, Option<Arc<Places>>>>>;

/// Places in a file by time, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Places {
    places: Box<[(u32, u64)]>,
    /// What a player may want before each ([`MP4_BEFORE`]).
    before: u64,
}

/// Where a player starts when it opens a file at some time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    /// The first byte it may want.
    pub start: u64,
    /// How much further what it plays first is, at most.
    pub lead: u64,
}

impl Places {
    /// Where a player starts when it opens the file at `ms`: at the last place it
    /// can start from that is not later. The start of the file before the first.
    pub fn at(&self, ms: u64) -> Place {
        let last = |ms: u64| {
            let after = self.places.partition_point(|&(at, _)| u64::from(at) <= ms);
            after.checked_sub(1).map_or(0, |i| self.places[i].1)
        };
        let (byte, earlier) = (last(ms), last(ms.saturating_sub(EARLIER_MS)));
        let first = if byte.saturating_sub(earlier) <= NEAR {
            earlier.min(byte)
        } else {
            byte
        };
        let start = first.saturating_sub(self.before);
        Place {
            start,
            lead: byte - start,
        }
    }
}

/// Collects places, thinned out.
struct Builder {
    before: u64,
    step: u64,
    places: Vec<(u32, u64)>,
}

impl Builder {
    fn new(before: u64) -> Self {
        Self {
            before,
            step: STEP_MS,
            places: Vec::new(),
        }
    }

    /// A place at `ms`, unless it is too close after the last one (or before it).
    fn push(&mut self, ms: u64, byte: u64) {
        let next = self
            .places
            .last()
            .map_or(0, |&(at, _)| u64::from(at) + self.step);
        let Some(at) = u32::try_from(ms)
            .ok()
            .filter(|_| (next..=MAX_MS).contains(&ms))
        else {
            return;
        };
        if self.places.len() == MAX_PLACES {
            let mut i = 0;
            self.places.retain(|_| {
                i += 1;
                i % 2 == 1
            });
            self.step *= 2;
        }
        self.places.push((at, byte));
    }

    fn finish(self) -> Result<Places, Stop> {
        if self.places.is_empty() {
            return Err(Stop::Absent);
        }
        Ok(Places {
            places: self.places.into_boxed_slice(),
            before: self.before,
        })
    }
}

impl SeekIndex {
    /// The index of a file of `len` bytes, from `bytes`, which hold it from `from`
    /// on: its head, or for an MP4 the box after its media data. `None` when they
    /// do not say.
    pub fn locate(bytes: &[u8], from: u64, len: u64) -> Option<Self> {
        let range = probe::index_range(bytes, len.checked_sub(from)?)?;
        let range = from.checked_add(range.start)?..from.checked_add(range.end)?;
        let kind = if from == 0 && bytes.starts_with(&container::EBML.to_be_bytes()) {
            matroska_head(bytes, len)?
        } else {
            Kind::Mp4
        };
        Some(Self { range, kind })
    }

    /// The places this index names in a file of `len` bytes. [`Stop::Later`] while
    /// some of it is not in memory, [`Stop::Absent`] when it names none.
    pub fn read(&self, len: u64, read: Read<'_>) -> Result<Places, Stop> {
        let mut index = Window::new(read, self.range.end.min(len));
        match self.kind {
            Kind::Matroska { data, scale, video } => {
                let cues = cues_body(&mut index, self.range.start)?;
                index.has(cues.end)?;
                let mut places =
                    |video| matroska_places(&mut index, cues.clone(), len, data, scale, video);
                match places(video) {
                    // Cues for other tracks: they name the same clusters. A cover
                    // picture may be a video track too, with a cue of its own.
                    Err(Stop::Absent) if video.is_some() => places(None),
                    Ok(found) if video.is_some() && found.places.len() == 1 => {
                        places(None).or(Ok(found))
                    }
                    found => found,
                }
            }
            Kind::Mp4 => {
                let (kind, body, end) = mp4_box(&mut index, self.range.start, self.range.end)?;
                if &kind != b"moov" {
                    return Err(Stop::Absent);
                }
                index.has(end)?;
                mp4_places(&mut index, body..end, len)
            }
        }
    }
}

/// A run of the index at a time.
struct Window<'a> {
    read: Read<'a>,
    /// Where the index ends: nothing past it is read.
    end: u64,
    at: u64,
    buf: Vec<u8>,
}

impl<'a> Window<'a> {
    fn new(read: Read<'a>, end: u64) -> Self {
        Self {
            read,
            end,
            at: 0,
            buf: Vec::new(),
        }
    }

    /// Another run of the same index.
    fn another(&self) -> Self {
        Self::new(self.read, self.end)
    }

    /// Whether the last byte before `end` is in memory: worth asking before
    /// reading all of an index whose rest is still coming.
    fn has(&self, end: u64) -> Result<(), Stop> {
        let last = end.checked_sub(1).ok_or(Stop::Absent)?;
        if end > self.end {
            return Err(Stop::Absent);
        }
        match (self.read)(last, &mut [0]) {
            0 => Err(Stop::Later),
            _ => Ok(()),
        }
    }

    /// At least one byte from `off` on, and up to `n` (at most [`WINDOW`]) of them:
    /// fewer only at the end of the index.
    fn upto(&mut self, off: u64, n: usize) -> Result<&[u8], Stop> {
        let rest = self.end.checked_sub(off).filter(|&rest| rest > 0);
        let rest = usize::try_from(rest.ok_or(Stop::Absent)?).unwrap_or(usize::MAX);
        let n = n.min(WINDOW).min(rest);
        let held = |at: u64, len: usize| {
            let from = usize::try_from(off.checked_sub(at)?).ok()?;
            (from.checked_add(n)? <= len).then_some(from)
        };
        let from = match held(self.at, self.buf.len()) {
            Some(from) => from,
            None => {
                self.buf.resize(WINDOW.min(rest), 0);
                let got = (self.read)(off, &mut self.buf).min(self.buf.len());
                self.buf.truncate(got);
                self.at = off;
                if got < n {
                    return Err(Stop::Later);
                }
                0
            }
        };
        self.buf.get(from..from + n).ok_or(Stop::Absent)
    }

    fn exact<const N: usize>(&mut self, off: u64) -> Result<[u8; N], Stop> {
        self.upto(off, N)?.try_into().map_err(|_| Stop::Absent)
    }

    fn be32(&mut self, off: u64) -> Result<u64, Stop> {
        Ok(u64::from(u32::from_be_bytes(self.exact(off)?)))
    }

    fn be64(&mut self, off: u64) -> Result<u64, Stop> {
        Ok(u64::from_be_bytes(self.exact(off)?))
    }
}

// --- Matroska / WebM ---------------------------------------------------------

/// What reading the cues takes, from the file's head.
fn matroska_head(head: &[u8], len: u64) -> Option<Kind> {
    let mut read = |off: u64, buf: &mut [u8]| {
        let from = usize::try_from(off).unwrap_or(usize::MAX);
        let there = head.get(from..).unwrap_or_default();
        let n = there.len().min(buf.len());
        buf[..n].copy_from_slice(&there[..n]);
        n
    };
    let video = match container::matroska_playback_tracks(len, &mut read) {
        ProbedTracks::Found(tracks) => tracks
            .iter()
            .find(|track| track.kind == TrackKind::Video)
            .map(|track| track.number),
        ProbedTracks::Absent | ProbedTracks::Later => None,
    };
    let mut src = Src::new(len, &mut read);
    let (data, _) = container::segment_bounds(&mut src).ok()?;
    let info = container::matroska_child(&mut src, INFO).ok()?;
    let scale = container::timecode_scale(&info).ok()?;
    Some(Kind::Matroska { data, scale, video })
}

/// The body of the `Cues` element at `at`.
fn cues_body(index: &mut Window<'_>, at: u64) -> Result<Range<u64>, Stop> {
    let (id, size, header) = element(index.upto(at, 12)?)?;
    let body = at.checked_add(header).ok_or(Stop::Absent)?;
    let end = body.checked_add(size).ok_or(Stop::Absent)?;
    if id != CUES || end > index.end {
        return Err(Stop::Absent);
    }
    Ok(body..end)
}

/// An element's ID, size and header length.
fn element(bytes: &[u8]) -> Result<(u32, u64, u64), Stop> {
    let (id, a) = ebml_id(bytes).ok_or(Stop::Absent)?;
    let (size, b) = ebml_size(&bytes[a..]).ok_or(Stop::Absent)?;
    Ok((id, size.ok_or(Stop::Absent)?, (a + b) as u64))
}

/// The clusters the cues of track `video` name (of any track without one).
fn matroska_places(
    index: &mut Window<'_>,
    cues: Range<u64>,
    len: u64,
    data: u64,
    scale: u64,
    video: Option<u64>,
) -> Result<Places, Stop> {
    let mut places = Builder::new(0);
    let mut at = cues.start;
    while at < cues.end {
        let (id, size, header) = element(index.upto(at, 12)?)?;
        let body = at + header;
        at = body
            .checked_add(size)
            .filter(|&next| next <= cues.end)
            .ok_or(Stop::Absent)?;
        if id != CUE_POINT || size > WINDOW as u64 {
            continue;
        }
        let Some((time, cluster)) = cue(index.upto(body, size as usize)?, video)? else {
            continue;
        };
        let ms = u128::from(time) * u128::from(scale) / 1_000_000;
        let byte = data.checked_add(cluster).filter(|&byte| byte < len);
        if let (Ok(ms), Some(byte)) = (u64::try_from(ms), byte) {
            places.push(ms, byte);
        }
    }
    places.finish()
}

/// A cue's time and where its cluster is, if it has one for track `video`.
fn cue(mut fields: &[u8], video: Option<u64>) -> Result<Option<(u64, u64)>, Stop> {
    let (mut time, mut cluster) = (None, None);
    while let Some((id, mut body)) = pop_element(&mut fields)? {
        match id {
            CUE_TIME => time = Some(ebml_uint(body)?),
            CUE_TRACK_POSITIONS => {
                let (mut track, mut at) = (None, None);
                while let Some((id, value)) = pop_element(&mut body)? {
                    match id {
                        CUE_TRACK => track = Some(ebml_uint(value)?),
                        CUE_CLUSTER_POSITION => at = Some(ebml_uint(value)?),
                        _ => {}
                    }
                }
                if video.is_none() || track == video {
                    cluster = cluster.or(at);
                }
            }
            _ => {}
        }
    }
    Ok(time.zip(cluster))
}

// --- MP4 / MOV ---------------------------------------------------------------

/// The box at `at` inside one that ends at `end`: its type, and its body.
fn mp4_box(index: &mut Window<'_>, at: u64, end: u64) -> Result<([u8; 4], u64, u64), Stop> {
    let head: [u8; 8] = index.exact(at)?;
    let (size, kind) = head.split_at(4);
    let kind = kind.try_into().map_err(|_| Stop::Absent)?;
    let (size, header) = match u32::from_be_bytes(size.try_into().map_err(|_| Stop::Absent)?) {
        0 => (end.checked_sub(at).ok_or(Stop::Absent)?, 8),
        1 => (index.be64(at + 8)?, 16),
        n => (u64::from(n), 8),
    };
    let next = at.checked_add(size).filter(|&next| next <= end);
    match next {
        Some(next) if size >= header => Ok((kind, at + header, next)),
        _ => Err(Stop::Absent),
    }
}

/// The bodies of the boxes of type `wanted` in `parent`.
fn children(
    index: &mut Window<'_>,
    parent: Range<u64>,
    wanted: &[u8; 4],
) -> Result<Vec<Range<u64>>, Stop> {
    let mut found = Vec::new();
    let mut at = parent.start;
    for _ in 0..MAX_BOXES {
        if at >= parent.end {
            break;
        }
        let (kind, body, next) = mp4_box(index, at, parent.end)?;
        if &kind == wanted {
            found.push(body..next);
        }
        at = next;
    }
    Ok(found)
}

fn child(
    index: &mut Window<'_>,
    parent: &Range<u64>,
    wanted: &[u8; 4],
) -> Result<Range<u64>, Stop> {
    let mut found = children(index, parent.clone(), wanted)?;
    if found.is_empty() {
        return Err(Stop::Absent);
    }
    Ok(found.swap_remove(0))
}

/// A sample table: entries of a fixed size after a count.
struct Table<'a> {
    index: Window<'a>,
    at: u64,
    len: u64,
    entry: u64,
}

impl<'a> Table<'a> {
    /// The table in the box `name` of `tables`.
    fn of(
        index: &mut Window<'a>,
        tables: &Range<u64>,
        name: &[u8; 4],
        entry: u64,
    ) -> Result<Self, Stop> {
        let body = child(index, tables, name)?;
        let mut index = index.another();
        // Version and flags, then the count.
        let len = index.be32(body.start + 4)?;
        let at = body.start + 8;
        if at.checked_add(len * entry).is_none_or(|end| end > body.end) {
            return Err(Stop::Absent);
        }
        Ok(Self {
            index,
            at,
            len,
            entry,
        })
    }

    /// Field `field` (32 bits each) of entry `i`; `None` past the last.
    fn get(&mut self, i: u64, field: u64) -> Result<Option<u64>, Stop> {
        if i >= self.len {
            return Ok(None);
        }
        self.index
            .be32(self.at + i * self.entry + 4 * field)
            .map(Some)
    }
}

/// When samples play, from `stts`: runs of samples of one length. Asked in order.
struct Times<'a> {
    table: Table<'a>,
    entry: u64,
    /// The first sample of the run, and when it plays.
    first: u64,
    at: u64,
}

impl Times<'_> {
    fn of(&mut self, sample: u64) -> Result<Option<u64>, Stop> {
        loop {
            let (Some(count), Some(each)) = (
                self.table.get(self.entry, 0)?,
                self.table.get(self.entry, 1)?,
            ) else {
                return Ok(None);
            };
            if sample < self.first + count {
                let since = sample.saturating_sub(self.first);
                return Ok(self.at.checked_add(since * each));
            }
            self.entry += 1;
            self.first += count;
            self.at = self.at.checked_add(count * each).ok_or(Stop::Absent)?;
        }
    }
}

/// Which chunk samples are in, from `stsc`: runs of chunks with as many samples
/// each. Asked in order.
struct Chunks<'a> {
    table: Table<'a>,
    entry: u64,
    /// The first sample of the run.
    first: u64,
}

impl Chunks<'_> {
    /// The chunk (from 0) of `sample`, and the first sample of the next one.
    fn of(&mut self, sample: u64) -> Result<Option<(u64, u64)>, Stop> {
        loop {
            let (Some(chunk), Some(each)) = (
                self.table.get(self.entry, 0)?,
                self.table.get(self.entry, 1)?,
            ) else {
                return Ok(None);
            };
            if chunk == 0 || each == 0 {
                return Err(Stop::Absent);
            }
            let next = self.table.get(self.entry + 1, 0)?;
            let samples = match next {
                Some(next) => next.checked_sub(chunk).ok_or(Stop::Absent)? * each,
                None => u64::MAX - self.first,
            };
            let since = sample.saturating_sub(self.first);
            if since < samples {
                let chunks = since / each;
                return Ok(Some((
                    chunk - 1 + chunks,
                    self.first.saturating_add((chunks + 1).saturating_mul(each)),
                )));
            }
            self.entry += 1;
            self.first = self.first.checked_add(samples).ok_or(Stop::Absent)?;
        }
    }
}

/// The places of the first video track that is more than a picture (a cover): its
/// sync samples, or the start of each chunk when every sample is one. A chunk's
/// start stands for all of it. A fragmented film has its tables in the fragments.
fn mp4_places(index: &mut Window<'_>, moov: Range<u64>, len: u64) -> Result<Places, Stop> {
    if !children(index, moov.clone(), b"mvex")?.is_empty() {
        return Err(Stop::Absent);
    }
    let mut picture = Err(Stop::Absent);
    for track in children(index, moov, b"trak")? {
        let media = child(index, &track, b"mdia")?;
        let handler = child(index, &media, b"hdlr")?;
        if &index.exact::<4>(handler.start + 8)? != b"vide" {
            continue;
        }
        let header = child(index, &media, b"mdhd")?;
        let scale = match index.exact::<1>(header.start)? {
            [0] => index.be32(header.start + 12)?,
            [1] => index.be32(header.start + 20)?,
            _ => return Err(Stop::Absent),
        };
        if scale == 0 {
            return Err(Stop::Absent);
        }
        let information = child(index, &media, b"minf")?;
        let tables = child(index, &information, b"stbl")?;
        match track_places(index, &tables, scale, len) {
            Ok(found) if found.places.len() > 1 => return Ok(found),
            Err(Stop::Later) => return Err(Stop::Later),
            one => picture = picture.or(one),
        }
    }
    picture
}

fn track_places(
    index: &mut Window<'_>,
    tables: &Range<u64>,
    scale: u64,
    len: u64,
) -> Result<Places, Stop> {
    let mut times = Times {
        table: Table::of(index, tables, b"stts", 8)?,
        entry: 0,
        first: 0,
        at: 0,
    };
    let mut chunks = Chunks {
        table: Table::of(index, tables, b"stsc", 12)?,
        entry: 0,
        first: 0,
    };
    let (mut offsets, wide) = match Table::of(index, tables, b"stco", 4) {
        Err(Stop::Absent) => (Table::of(index, tables, b"co64", 8)?, true),
        found => (found?, false),
    };
    let mut sync = match Table::of(index, tables, b"stss", 4) {
        Err(Stop::Absent) => None,
        found => Some(found?),
    };
    let mut places = Builder::new(MP4_BEFORE);
    let (mut i, mut next, mut before) = (0, 0, 0);
    loop {
        let sample = match &mut sync {
            Some(sync) => match sync.get(i, 0)? {
                Some(number) => number.checked_sub(1).ok_or(Stop::Absent)?,
                None => break,
            },
            None => next,
        };
        i += 1;
        // The tables are read forward only.
        if sample < before {
            return Err(Stop::Absent);
        }
        before = sample;
        let (Some(time), Some((chunk, after))) = (times.of(sample)?, chunks.of(sample)?) else {
            break;
        };
        next = after;
        let Some(mut byte) = offsets.get(chunk, 0)? else {
            break;
        };
        if wide {
            byte = byte << 32 | offsets.get(chunk, 1)?.ok_or(Stop::Absent)?;
        }
        let ms = u128::from(time) * 1000 / u128::from(scale);
        if let Ok(ms) = u64::try_from(ms)
            && byte < len
        {
            places.push(ms, byte);
        }
    }
    places.finish()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// The places in `file`, with only the bytes `there` in memory.
    fn places_with(file: &[u8], there: impl Fn(u64) -> bool) -> Result<Places, Stop> {
        let len = file.len() as u64;
        let head = &file[..file.len().min(600)];
        let index = SeekIndex::locate(head, 0, len)
            .or_else(|| {
                let at = probe::mp4_tail_offset(head)?;
                SeekIndex::locate(file.get(at as usize..)?, at, len)
            })
            .ok_or(Stop::Absent)?;
        index.read(len, &|off, buf| {
            let mut n = 0;
            while n < buf.len() && there(off + n as u64) {
                let Some(&byte) = file.get(off as usize + n) else {
                    break;
                };
                buf[n] = byte;
                n += 1;
            }
            n
        })
    }

    fn places(file: &[u8]) -> Result<Places, Stop> {
        places_with(file, |_| true)
    }

    fn of(places: &[(u32, u64)]) -> Result<Places, Stop> {
        Ok(Places {
            places: places.into(),
            before: 0,
        })
    }

    /// Those of an MP4 by where a player starts, all as far before the place.
    fn starts(places: &[(u32, u64)]) -> Result<Places, Stop> {
        let there = |&(ms, start): &(u32, u64)| (ms, start + MP4_BEFORE);
        Ok(Places {
            places: places.iter().map(there).collect(),
            before: MP4_BEFORE,
        })
    }

    fn el(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut v = id.to_vec();
        v.push(0x01);
        v.extend_from_slice(&(body.len() as u64).to_be_bytes()[1..]);
        v.extend_from_slice(body);
        v
    }

    fn uint(id: &[u8], n: u64) -> Vec<u8> {
        el(id, &n.to_be_bytes())
    }

    /// A film with its cues at the end: `(time, [(track, cluster position)])`,
    /// track 1 the sound and track 2 the picture. Returns where its Segment's data
    /// starts too, and its cues.
    fn mkv(scale: Option<u64>, cues: &[(u64, &[(u64, u64)])]) -> (Vec<u8>, u64, Range<u64>) {
        let ebml = el(&[0x1A, 0x45, 0xDF, 0xA3], &[]);
        let mut info = el(&[0x44, 0x89], &5400e3f64.to_be_bytes());
        if let Some(scale) = scale {
            info.extend(uint(&[0x2A, 0xD7, 0xB1], scale));
        }
        let info = el(&[0x15, 0x49, 0xA9, 0x66], &info);
        let track = |number, kind| {
            let codec = el(&[0x86], b"X_CODEC");
            el(
                &[0xAE],
                &[uint(&[0xD7], number), uint(&[0x83], kind), codec].concat(),
            )
        };
        let tracks = el(
            &[0x16, 0x54, 0xAE, 0x6B],
            &[track(1, 2), track(2, 1)].concat(),
        );
        let seek_head = |at: u64| {
            let seek = [
                el(&[0x53, 0xAB], &CUES.to_be_bytes()),
                uint(&[0x53, 0xAC], at),
            ];
            el(
                &[0x11, 0x4D, 0x9B, 0x74],
                &el(&[0x4D, 0xBB], &seek.concat()),
            )
        };
        let cluster = el(&[0x1F, 0x43, 0xB6, 0x75], &[7; 9000]);
        let before = [info, tracks, cluster].concat();
        let cues_at = (seek_head(0).len() + before.len()) as u64;
        let points: Vec<u8> = cues
            .iter()
            .flat_map(|(time, tracks)| {
                let mut point = uint(&[0xB3], *time);
                for (track, at) in *tracks {
                    let positions = [uint(&[0xF7], *track), uint(&[0xF1], *at)];
                    point.extend(el(&[0xB7], &positions.concat()));
                }
                el(&[0xBB], &point)
            })
            .collect();
        let body = [seek_head(cues_at), before, el(&CUES.to_be_bytes(), &points)].concat();
        let segment = el(&[0x18, 0x53, 0x80, 0x67], &body);
        let file = [ebml, segment].concat();
        let data = (file.len() - body.len()) as u64;
        let range = data + cues_at..file.len() as u64;
        (file, data, range)
    }

    #[test]
    fn mkv_cues_of_the_video_track() {
        let (file, data, _) = mkv(
            None,
            &[
                (0, &[(1, 100), (2, 110)]),
                (5_000, &[(1, 2_000)]),
                (10_000, &[(2, 4_000)]),
                (20_000, &[(2, 8_000)]),
                (30_000, &[(2, u64::MAX)]),
                (40_000, &[(2, 1 << 40)]),
            ],
        );
        let found = places(&file);
        assert_eq!(
            found,
            of(&[
                (0, data + 110),
                (10_000, data + 4_000),
                (20_000, data + 8_000)
            ]),
            "the sound's cues and those outside the file are left out"
        );
        // Another unit of time, and no cue for the picture.
        let (file, data, _) = mkv(Some(500_000), &[(20_000, &[(1, 4_000)])]);
        assert_eq!(places(&file), of(&[(10_000, data + 4_000)]));
        let (file, ..) = mkv(Some(0), &[(20_000, &[(2, 4_000)])]);
        assert_eq!(places(&file), Err(Stop::Absent));
        let (file, ..) = mkv(None, &[]);
        assert_eq!(places(&file), Err(Stop::Absent), "no cues in it");
        // One cue for the first video track: a cover, or a film as short.
        let (file, data, _) = mkv(None, &[(0, &[(2, 110)]), (10_000, &[(1, 4_000)])]);
        assert_eq!(
            places(&file),
            of(&[(0, data + 110), (10_000, data + 4_000)])
        );
    }

    #[test]
    fn an_index_not_all_in_memory_is_read_later() {
        let cues: Vec<_> = (0..4000).map(|i| (i * 2000, [(2, i)])).collect();
        let cues: Vec<_> = cues.iter().map(|(time, at)| (*time, &at[..])).collect();
        let (file, _, index) = mkv(None, &cues);
        assert!(index.end - index.start > 2 * WINDOW as u64);
        let whole = places(&file);
        assert_eq!(whole.as_ref().map(|found| found.places.len()), Ok(4000));
        for missing in [index.start, index.start + 90_000, index.end - 1] {
            assert_eq!(places_with(&file, |at| at != missing), Err(Stop::Later));
        }
        // Nothing else of the file is asked for.
        assert_eq!(places_with(&file, |at| index.contains(&at)), whole);
    }

    #[test]
    fn a_time_starts_at_the_place_before_it() {
        let far = 100 << 20;
        let mut found = of(&[(0, 1000), (10_000, far), (20_000, far + 5000)]).unwrap();
        assert_eq!(found.at(0).start, 1000);
        assert_eq!(found.at(9_999).start, 1000);
        // A little past a place: the player may start before it, but all of what
        // is between is too much to have ready for that.
        assert_eq!(found.at(10_000).start, far);
        assert_eq!(found.at(19_999).start, far);
        assert_eq!(found.at(20_300).start, far, "the place before is near");
        assert_eq!(found.at(20_500).start, far + 5000);
        assert_eq!(found.at(u64::MAX).start, far + 5000);
        // What is to be there is counted from the place itself.
        let place = |start, lead| Place { start, lead };
        assert_eq!(found.at(20_300), place(far, 5000));
        found.before = 2000;
        assert_eq!(found.at(15_000), place(far - 2000, 2000));
        assert_eq!(found.at(20_300), place(far - 2000, 7000));
        assert_eq!(found.at(500), place(0, 1000));
        let late = of(&[(5000, 1000)]).unwrap();
        assert_eq!(late.at(4000), Place::default());
    }

    #[test]
    fn places_are_thinned_out() {
        let mut all = Builder::new(0);
        for i in 0..40_000u64 {
            all.push(i * 400, i);
        }
        all.push(100, 7);
        all.push(MAX_MS + 1, 7);
        let places = all.finish().unwrap();
        assert!((MAX_PLACES / 2..=MAX_PLACES).contains(&places.places.len()));
        assert!(places.places.windows(2).all(|w| w[0].0 + 1000 <= w[1].0));
        for ms in (0..16_000_000).step_by(777_777) {
            let at = places.at(ms).start * 400;
            assert!(at <= ms && ms - at < 5_000, "{ms}: {at}");
        }
    }

    fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = (body.len() as u32 + 8).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(body);
        v
    }

    fn table(kind: &[u8; 4], entry: usize, fields: &[u32]) -> Vec<u8> {
        let mut body = vec![0; 4];
        body.extend(((fields.len() / entry) as u32).to_be_bytes());
        body.extend(fields.iter().flat_map(|n| n.to_be_bytes()));
        bx(kind, &body)
    }

    /// A track of `kind` with these tables, 1000 units of time a second.
    fn trak(kind: &[u8; 4], tables: &[Vec<u8>]) -> Vec<u8> {
        let mut mdhd = [0; 24];
        mdhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
        let mut hdlr = [0; 24];
        hdlr[8..12].copy_from_slice(kind);
        let minf = bx(b"minf", &bx(b"stbl", &tables.concat()));
        let mdia = [bx(b"mdhd", &mdhd), bx(b"hdlr", &hdlr), minf].concat();
        bx(
            b"trak",
            &[bx(b"tkhd", &[0; 84]), bx(b"mdia", &mdia)].concat(),
        )
    }

    /// A film with its `moov` after 20 MiB of media (not all of it here), read as
    /// if it were.
    fn mp4(tracks: &[Vec<u8>]) -> Result<Places, Stop> {
        let moov = bx(b"moov", &[bx(b"mvhd", &[0; 100]), tracks.concat()].concat());
        let from = 20 << 20;
        let len = from + moov.len() as u64;
        let index = SeekIndex::locate(&moov, from, len).ok_or(Stop::Absent)?;
        assert_eq!(index.range, from..len);
        index.read(len, &|off, buf| {
            let there = moov.get((off - from) as usize..).unwrap_or_default();
            let n = there.len().min(buf.len());
            buf[..n].copy_from_slice(&there[..n]);
            n
        })
    }

    const M: u32 = 1 << 20;

    #[test]
    fn mp4_sync_samples_and_their_chunks() {
        let sound = trak(
            b"soun",
            &[
                table(b"stts", 2, &[100, 1000]),
                table(b"stsc", 3, &[1, 1, 1]),
                table(b"stco", 1, &[1]),
            ],
        );
        // 40 samples of half a second, then 20 of two: chunks of 4 samples, from
        // the sixth chunk on of 10.
        let times = table(b"stts", 2, &[40, 500, 20, 2000]);
        let chunks = table(b"stsc", 3, &[1, 4, 1, 6, 10, 1]);
        let offsets = [1, 2, 3, 4, 5, 6, 10, 14, 18].map(|n| n * M);
        let sync = table(b"stss", 1, &[1, 2, 13, 21, 45, 60]);
        let picture = |offsets| {
            trak(
                b"vide",
                &[times.clone(), chunks.clone(), offsets, sync.clone()],
            )
        };
        let found = starts(&[
            (0, 0),
            // Sample 2 is half a second after it.
            (6_000, 3 << 20),
            (10_000, 5 << 20),
            (28_000, 13 << 20),
            (58_000, 17 << 20),
        ]);
        let narrow = table(b"stco", 1, &offsets);
        assert_eq!(mp4(&[sound.clone(), picture(narrow)]), found);
        let wide = table(b"co64", 2, &offsets.map(|n| [0, n]).concat());
        assert_eq!(mp4(&[picture(wide)]), found);
        // Fewer chunks than the samples need: as far as they go.
        let short = table(b"stco", 1, &offsets[..4]);
        assert_eq!(mp4(&[picture(short)]), starts(&[(0, 0), (6_000, 3 << 20)]));
        assert_eq!(mp4(&[sound]), Err(Stop::Absent), "no picture");
        // A cover is a video track of one picture.
        let cover = trak(
            b"vide",
            &[
                table(b"stts", 2, &[1, 1000]),
                table(b"stsc", 3, &[1, 1, 1]),
                table(b"stco", 1, &[19 * M]),
            ],
        );
        let narrow = table(b"stco", 1, &offsets);
        assert_eq!(mp4(&[cover.clone(), picture(narrow.clone())]), found);
        assert_eq!(mp4(&[cover]), Ok(one(19 << 20)), "nothing else to go by");
        // A fragmented film: its first tables are not all of it.
        let fragments = bx(b"mvex", &bx(b"trex", &[0; 24]));
        assert_eq!(mp4(&[picture(narrow), fragments]), Err(Stop::Absent));
    }

    fn one(byte: u64) -> Places {
        Places {
            places: [(0, byte)].into(),
            before: MP4_BEFORE,
        }
    }

    #[test]
    fn mp4_without_sync_samples_starts_at_any_chunk() {
        let track = trak(
            b"vide",
            &[
                table(b"stts", 2, &[100, 1000]),
                table(b"stsc", 3, &[1, 2, 1, 3, 5, 1]),
                table(b"stco", 1, &[2 * M, 4 * M, 6 * M, 8 * M]),
            ],
        );
        assert_eq!(
            mp4(&[track]),
            starts(&[
                (0, 1 << 20),
                (2_000, 3 << 20),
                (4_000, 5 << 20),
                (9_000, 7 << 20)
            ])
        );
    }

    #[test]
    fn mp4_tables_that_say_nothing_or_nonsense() {
        let times = table(b"stts", 2, &[100, 1000]);
        let chunks = table(b"stsc", 3, &[1, 2, 1]);
        let offsets = table(b"stco", 1, &[M, 2 * M]);
        let mut long = offsets.clone();
        long[15] = 200; // more entries than the box holds
        for tables in [
            vec![],
            vec![times.clone(), chunks.clone()],
            vec![times.clone(), chunks.clone(), long],
            vec![
                times.clone(),
                table(b"stsc", 3, &[1, 0, 1]),
                offsets.clone(),
            ],
            vec![
                times.clone(),
                table(b"stsc", 3, &[5, 1, 1, 1, 1, 1]),
                offsets.clone(),
            ],
            vec![table(b"stts", 2, &[]), chunks.clone(), offsets.clone()],
            vec![times, chunks, table(b"stss", 1, &[3, 1]), offsets],
        ] {
            assert_eq!(
                mp4(&[trak(b"vide", &tables)]),
                Err(Stop::Absent),
                "{tables:?}"
            );
        }
    }

    proptest! {
        /// Damaged input ends in an answer, and places stay in the file.
        #[test]
        fn damaged_files_do_not_panic(
            is_mkv: bool,
            damage in prop::collection::vec((0usize..2000, any::<u8>()), 0..12),
            cut in 0usize..2000,
        ) {
            let mut file = if is_mkv {
                let cues: Vec<_> = (0..20u64).map(|i| (i * 3000, [(2, i * 400)])).collect();
                let cues: Vec<_> = cues.iter().map(|(time, at)| (*time, &at[..])).collect();
                let (mut file, _, index) = mkv(None, &cues);
                // Most of the damage where it matters.
                let index = index.start as usize;
                for (at, byte) in &damage {
                    if let Some(b) = file.get_mut(index + at / 2) {
                        *b = *byte;
                    }
                }
                file
            } else {
                let track = trak(b"vide", &[
                    table(b"stts", 2, &[100, 1000]),
                    table(b"stsc", 3, &[1, 2, 1]),
                    table(b"stss", 1, &[1, 21, 41]),
                    table(b"stco", 1, &(1..50).collect::<Vec<_>>()),
                ]);
                [bx(b"ftyp", b"isom"), bx(b"moov", &track)].concat()
            };
            for (at, byte) in damage {
                if let Some(b) = file.get_mut(at) {
                    *b = byte;
                }
            }
            file.truncate(file.len().saturating_sub(cut / 4));
            if let Ok(found) = places(&file) {
                prop_assert!(found.places.iter().all(|&(_, byte)| byte < file.len() as u64));
            }
        }
    }
}
