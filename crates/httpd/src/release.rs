//! What a torrent's name says, and the title shown for it: `Sintel (2010)` for
//! `Sintel.2010.1080p.BluRay.x264-GRP.mkv`, `Some Show S01E02` for an episode.
//! The console, the API (so the TV app and Lampa), DLNA and the poster search
//! all read names here, so they agree.

use std::borrow::Cow;

use seedpipe_engine::{TorrentCategory, TorrentDetails};

/// The title to show: the one saved, else what the name says for a film or a
/// series, else the name as it is. Without a category, only a name that is
/// clearly a video's is changed; music and the rest keep theirs.
pub(crate) fn display_title<'a>(details: &'a TorrentDetails, name: &'a str) -> Cow<'a, str> {
    if let Some(title) = &details.title {
        return Cow::Borrowed(title);
    }
    let film = match details.category {
        TorrentCategory::Movie => Some(true),
        TorrentCategory::Series => Some(false),
        TorrentCategory::None => None,
        TorrentCategory::Music | TorrentCategory::Other => return Cow::Borrowed(name),
    };
    let release = Release::parse(name, film, this_year());
    if film.is_none() && !release.video {
        return Cow::Borrowed(name);
    }
    release.title(film).map_or(Cow::Borrowed(name), Cow::Owned)
}

/// What a release name such as `Sintel.2010.1080p.BluRay.x264-GRP.mkv` or
/// `Синтел / Sintel (Colin Levy) [2010, BDRip]` says.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Release {
    /// The title, and the other languages' after a ` / `.
    pub titles: Vec<String>,
    /// The first title, with the brackets that belong to it: `The Office (US)`.
    shown: Option<String>,
    pub year: Option<u16>,
    pub series: bool,
    /// The season and episodes as `S02`, `S01E02` or `E05`, or a daily show's
    /// date; empty without any.
    pub mark: String,
    /// The same as the name spells it when that is English words, which a
    /// film's title may have too: `Season 2`.
    spelled: String,
    /// The year stands before the season: it tells two series apart.
    dated: bool,
    /// Only a video is named like this.
    video: bool,
}

/// Words that end a title and only name video. Not ones that also occur in titles
/// (web, dvd, cam).
const VIDEO_TAGS: [&str; 32] = [
    "bluray",
    "blu-ray",
    "bdrip",
    "brrip",
    "bdremux",
    "remux",
    "web-dl",
    "webdl",
    "webrip",
    "web-dlrip",
    "webdlrip",
    "hdtv",
    "hdtvrip",
    "hdrip",
    "dvdrip",
    "dvdscr",
    "dvd5",
    "dvd9",
    "camrip",
    "satrip",
    "tvrip",
    "x264",
    "x265",
    "h264",
    "h265",
    "h.264",
    "h.265",
    "hevc",
    "avc",
    "av1",
    "xvid",
    "divx",
];

/// Words that end a title but also name music, games or pictures.
const TAGS: [&str; 9] = [
    "4k", "uhd", "hdr", "hdr10", "aac", "ac3", "eac3", "dts", "10bit",
];

/// Words that end a title only when no year or season does: `The Proper Care… (2006)`.
const EDITIONS: [&str; 3] = ["proper", "repack", "remastered"];

/// Words that only name something else: a season's soundtrack is not a season.
const NOT_VIDEO: [&str; 7] = ["flac", "mp3", "ost", "soundtrack", "pdf", "epub", "fb2"];

const EXTENSIONS: [&str; 13] = [
    "torrent", "mkv", "mk3d", "mp4", "avi", "m4v", "mov", "webm", "wmv", "ts", "m2ts", "tp", "trp",
];

impl Release {
    /// `film` is what the category says, if anything: a film has no season,
    /// so `Open Season 2` stays whole.
    pub fn parse(name: &str, film: Option<bool>, this_year: u16) -> Self {
        let mut name = name.trim();
        let mut video = false;
        while let Some((rest, extension)) = name.rsplit_once('.')
            && EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
        {
            video |= !extension.eq_ignore_ascii_case("torrent");
            name = rest;
        }
        let name = split(ungrouped(name.trim()));
        let words: Vec<&str> = name.split_whitespace().collect();
        let bare: Vec<String> = words
            .iter()
            .map(|word| {
                word.trim_matches(|c: char| !c.is_alphanumeric())
                    .to_lowercase()
            })
            .collect();
        let first = |i: usize| bare[i].split('-').next().unwrap_or_default();
        let video_tag = |i: usize| {
            VIDEO_TAGS.contains(&bare[i].as_str())
                || VIDEO_TAGS.contains(&first(i))
                || resolution(first(i))
        };
        let tag = |i: usize| video_tag(i) || TAGS.contains(&first(i));
        let year_at = |i: usize| {
            let word = bare[i].split(['-', '–']).next().unwrap_or_default();
            (word.len() == 4 && digits(word))
                .then(|| word.parse::<u16>().ok())
                .flatten()
                .filter(|year| (1900..=this_year + 1).contains(year))
        };
        let mark = if film == Some(true) {
            Mark::default()
        } else {
            Mark::find(&words, &bare, tag, |i| year_at(i).is_some())
        };
        // The first word always belongs to the title.
        let marked = (!mark.at.is_empty()).then_some(mark.at.start);
        let end = (1..words.len())
            .find(|&i| Some(i) == marked || tag(i))
            .unwrap_or(words.len());
        video |= (end..words.len()).any(video_tag)
            || (mark.sure && !bare.iter().any(|word| NOT_VIDEO.contains(&word.as_str())));
        // The last one before the tags: `2012 2009 1080p`, `Blade Runner 2049 2017`.
        let before = (1..end).rev().find_map(|i| Some((i, year_at(i)?)));
        let year = before
            .map(|(_, year)| year)
            .or_else(|| (end.max(1)..words.len()).find_map(year_at));
        let mut end = before.map_or(end, |(i, _)| i);
        if before.is_none() && marked.is_none() {
            let edition = (1..end).find(|&i| EDITIONS.contains(&bare[i].as_str()));
            end = edition.unwrap_or(end);
        }
        let bracket = (1..end).find(|&i| words[i].starts_with(['(', '[']));
        let clean = |words: &[&str]| {
            words
                .join(" ")
                .split(" / ")
                .map(|title| {
                    title.trim_matches(|c: char| c.is_whitespace() || "-–—/|,:".contains(c))
                })
                .filter(|title| !title.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let titles = clean(&words[..bracket.unwrap_or(end)]);
        // `The Office (US) S01`, but not `Синтел (Колин Леви) [2010]`.
        let whole = words[..end].join(" ");
        let own = bracket.is_some()
            && whole.is_ascii()
            && !whole.contains(['[', '/'])
            && !words
                .get(end)
                .is_some_and(|word| word.starts_with(['(', '[']));
        let shown = if own {
            clean(&words[..end])
        } else {
            titles.clone()
        };
        let spelled = if mark.in_words() {
            words[mark.at.clone()]
                .join(" ")
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_owned()
        } else {
            String::new()
        };
        Self {
            titles,
            shown: shown.into_iter().next(),
            year,
            series: marked.is_some(),
            mark: mark.text(),
            spelled,
            dated: before.is_some(),
            video,
        }
    }

    /// The title for people: with the year for a film, the season and episode
    /// for a series.
    fn title(&self, film: Option<bool>) -> Option<String> {
        let title = self.shown.as_ref()?;
        let year = self.year.map(|year| format!(" ({year})"));
        let year = year.unwrap_or_default();
        Some(match (self.mark.as_str(), self.spelled.as_str()) {
            ("", _) if film == Some(false) && !self.dated => title.clone(),
            ("", _) => format!("{title}{year}"),
            // `Open Season 2 (2008)` may be a film, `Some Show (2005) S01` is not.
            (_, "") if self.dated => format!("{title}{year} {}", self.mark),
            (mark, "") => format!("{title} {mark}"),
            (_, spelled) if self.dated => format!("{title}{year} {spelled}"),
            (_, spelled) if film == Some(false) => format!("{title} {spelled}"),
            (_, spelled) => format!("{title} {spelled}{year}"),
        })
    }
}

/// The name without a leading `[Group]`; `Show [05]` for `[Group][Show][05]`.
fn ungrouped(name: &str) -> Cow<'_, str> {
    let mut name = name;
    while let Some((group, rest)) = name.strip_prefix('[').and_then(|name| name.split_once(']'))
        && !rest.trim().is_empty()
        // A film.
        && !group.eq_ignore_ascii_case("rec")
    {
        name = rest.trim_start_matches(|c: char| c.is_whitespace() || ".-_".contains(c));
        if name.starts_with('[')
            && outside(name).trim().is_empty()
            && let Some((title, tags)) = name[1..].split_once(']')
        {
            // `[Show][1080p]` has no group.
            let named = !tags.trim().is_empty() && title.chars().any(char::is_alphabetic);
            return Cow::Owned(if named && !resolution(title) {
                format!("{title} {tags}")
            } else {
                format!("{group} {name}")
            });
        }
    }
    Cow::Borrowed(name)
}

/// The name without what is in square brackets.
fn outside(name: &str) -> String {
    let mut depth = 0_usize;
    name.chars()
        .filter(|c| {
            depth += usize::from(*c == '[');
            let out = depth == 0;
            depth = depth.saturating_sub(usize::from(*c == ']'));
            out
        })
        .collect()
}

/// The name with spaces between its words.
fn split(name: Cow<'_, str>) -> String {
    // Dots separate words only in a name without spaces (not `Dr. No`).
    let spaced = outside(&name).trim().contains(' ');
    let bytes = name.as_bytes();
    let digit = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_digit);
    let edge = |i: usize| bytes.get(i).is_none_or(|b| *b == b'.');
    // `M3GAN.2.0.2025`.
    let version = |i: usize| i > 1 && digit(i - 1) && edge(i - 2) && digit(i + 1) && edge(i + 2);
    let mut words = String::with_capacity(name.len() + 8);
    for (i, c) in name.char_indices() {
        match c {
            '_' => words.push(' '),
            '.' if !spaced && !version(i) => words.push(' '),
            '[' => words.push_str(" ["),
            ']' => words.push_str("] "),
            _ => words.push(c),
        }
    }
    words
}

/// The first and the last of some seasons or episodes.
type Span = (u16, u16);

/// Which part of a series the torrent holds.
#[derive(Debug, Default)]
struct Mark {
    season: Option<Span>,
    episode: Option<Span>,
    /// `Part 2` of a season, or a daily show's date.
    more: String,
    /// The words that say so.
    at: std::ops::Range<usize>,
    /// The season is in English words, as in a film's title: `Season 2`.
    words: bool,
    /// Only a video is marked so (not `Volvo S60`, `Season 5`).
    sure: bool,
}

impl Mark {
    fn find(
        words: &[&str],
        bare: &[String],
        tag: impl Fn(usize) -> bool,
        year: impl Fn(usize) -> bool,
    ) -> Self {
        let mut mark = Self::default();
        let word = |i: usize| bare.get(i).map_or("", String::as_str);
        // Nothing else of the title comes from word `i` on.
        let over = |i: usize| i >= words.len() || words[i].starts_with(['(', '[']) || tag(i);
        // Between two seasons or episodes.
        let joins = |i: usize| {
            words
                .get(i)
                .is_some_and(|word| matches!(*word, "-" | "–" | "&" | "~" | "+"))
                || matches!(word(i), "and" | "to" | "по" | "и")
        };
        let mut i = 1;
        while i < words.len() {
            let (from, mut to) = (i, i + 1);
            let next_to = !mark.at.is_empty() && (mark.at.end..i).all(joins);
            if let Some((season, episode)) = compact(word(i)) {
                match (season, episode) {
                    (Some(season), Some(_)) if mark.episode.is_none() => {
                        (mark.season, mark.episode) = (Some(season), episode);
                        mark.words = false;
                        mark.sure |= !word(i).contains('x') || word(i).contains('-');
                    }
                    (None, Some(_)) if mark.episode.is_none() => mark.episode = episode,
                    (Some(season), None) if mark.season.is_none() => {
                        mark.season = Some(season);
                        mark.sure |= season.0 < 10;
                    }
                    // `S01 S02 S03`, `S01 - S05`.
                    (Some((_, last)), None) if next_to && mark.episode.is_none() => {
                        mark.season = mark.season.map(|(first, old)| (first, old.max(last)));
                    }
                    _ => {
                        i += 1;
                        continue;
                    }
                }
            } else if let Some((episodes, russian)) = kind(word(i)) {
                let most = if episodes { 4 } else { 2 };
                let known = if episodes { mark.episode } else { mark.season };
                let used = mark.at.contains(&(i - 1)) || i < 2;
                let before = span(word(i - 1), most).filter(|_| !used);
                let after = span(word(i + 1), most);
                // `2 сезон 5 серия`, but `Зона 51 Сезон 2`.
                let others = kind(word(i + 2)).is_some() && span(word(i + 3), 4).is_none();
                let first =
                    before.is_some() && (after.is_none() || (russian && (episodes || others)));
                // `120 серий` is how many, `Star Wars Episode 4 A New Hope` a film.
                let not = |(from, to): Span| {
                    known.is_some()
                        || (word(i) == "серий" && from == to)
                        || (episodes && !russian && mark.season.is_none() && !over(i + 2))
                };
                let Some(found) = (if first { before } else { after }).filter(|found| !not(*found))
                else {
                    i += 1;
                    continue;
                };
                let (mut found, from) = (found, if first { i - 1 } else { i });
                to = if first { i + 1 } else { i + 2 };
                // `Season 1 & 2`, `Seasons 1 - 5`, but `Season 2 - 05`.
                if joins(to)
                    && (words[to] != "-"
                        || matches!(word(i), "seasons" | "сезоны" | "episodes" | "серии"))
                    && let Some((_, last)) =
                        span(word(to + 1), most).filter(|(_, last)| *last > found.1)
                    && kind(word(to + 2)).is_none()
                {
                    found.1 = last;
                    to += 2;
                }
                if episodes {
                    mark.episode = Some(found);
                } else {
                    mark.season = Some(found);
                    mark.words = !russian;
                }
                mark.sure |= russian;
                mark.take(from, to);
                i = to;
                continue;
            } else if mark.episode.is_none()
                && let Some((episode, end)) = unnamed(words, bare, i, over)
            {
                mark.episode = Some(episode);
                to = end;
            } else if mark.at.is_empty()
                && year(i)
                && let Some((date, end)) = date(bare, i)
            {
                mark.more = date;
                to = end;
            } else if next_to
                && mark.episode.is_none()
                && mark.more.is_empty()
                && matches!(word(i), "part" | "vol" | "volume" | "часть")
                && let Some((part, _)) = span(word(i + 1), 2)
            {
                mark.more = format!(" {} {part}", words[i]);
                to = i + 2;
            } else {
                i += 1;
                continue;
            }
            mark.take(from, to);
            i = to;
        }
        mark
    }

    fn take(&mut self, from: usize, to: usize) {
        self.at = if self.at.is_empty() {
            from..to
        } else {
            self.at.start..to
        };
    }

    /// Only `Season 2`, as the name spells it.
    fn in_words(&self) -> bool {
        self.words && self.episode.is_none()
    }

    /// `S02`, `S01-S03`, `S01E02`, `S01E01-E08`, `E05`, `S04 Part 1`, `2024-05-13`.
    fn text(&self) -> String {
        let part = |letter: char, span: Option<Span>| match span {
            Some((first, last)) if last > first => format!("{letter}{first:02}-{letter}{last:02}"),
            Some((first, _)) => format!("{letter}{first:02}"),
            None => String::new(),
        };
        part('S', self.season) + &part('E', self.episode) + &self.more
    }
}

/// Whether the word counts episodes (else seasons), and whether it is Russian.
fn kind(word: &str) -> Option<(bool, bool)> {
    Some(match word {
        "season" | "seasons" => (false, false),
        "episode" | "episodes" | "ep" => (true, false),
        "сезон" | "сезоны" | "сезона" => (false, true),
        "серия" | "серии" | "серий" | "эпизод" | "выпуск" => {
            (true, true)
        }
        _ => return None,
    })
}

/// An episode without a word or letter: `Title - 01`, `Title - 01 ~ 12`,
/// `Title [05]`, `Title [01-08 из 10]`. Not `Bond - 007 - Goldfinger`.
fn unnamed(
    words: &[&str],
    bare: &[String],
    i: usize,
    over: impl Fn(usize) -> bool,
) -> Option<(Span, usize)> {
    let number = bare[i]
        .split_once('v')
        .map_or(bare[i].as_str(), |(number, _)| number);
    let count = number.bytes().take_while(u8::is_ascii_digit).count();
    let found = span(number, 3).filter(|_| count >= 2)?;
    let word = words[i];
    if words[i - 1] == "-" {
        let last = (bare.get(i + 1).is_some_and(String::is_empty) && over(i + 3))
            .then(|| span(bare.get(i + 2)?, 3))
            .flatten();
        return match last {
            Some((_, last)) if last > found.0 => Some(((found.0, last), i + 3)),
            _ => over(i + 1).then_some((found, i + 1)),
        };
    }
    let of = matches!(bare.get(i + 1).map(String::as_str), Some("из" | "of"));
    ((word.starts_with('[') && word.ends_with(']')) || (word.starts_with(['[', '(']) && of))
        .then_some((found, i + 1))
}

/// `2024-05-13` for `2024 05 13`, and the word after it.
fn date(bare: &[String], i: usize) -> Option<(String, usize)> {
    let mut parts = bare[i].split('-');
    let year = parts.next()?;
    let (month, day, end) = match (parts.next(), parts.next()) {
        (Some(month), Some(day)) => (month, day, i + 1),
        (None, _) => (bare.get(i + 1)?.as_str(), bare.get(i + 2)?.as_str(), i + 3),
        _ => return None,
    };
    let within = |text: &str, most: u8| {
        text.len() == 2 && digits(text) && (1..=most).contains(&text.parse().unwrap_or(0))
    };
    (within(month, 12) && within(day, 31)).then(|| (format!("{year}-{month}-{day}"), end))
}

/// The number `text` starts with, of at most `most` digits, and the rest.
fn number(text: &str, most: usize) -> Option<(u16, &str)> {
    let count = text.bytes().take_while(u8::is_ascii_digit).count();
    (1..=most)
        .contains(&count)
        .then(|| Some((text[..count].parse().ok()?, &text[count..])))?
}

/// `2`, `1-8`, `1-й`, `2nd`.
fn span(word: &str, most: usize) -> Option<Span> {
    let (first, rest) = number(word, most)?;
    match rest {
        "" | "-й" | "-я" | "й" | "я" | "st" | "nd" | "rd" | "th" => Some((first, first)),
        _ => {
            let (last, rest) = number(rest.strip_prefix(['-', '–'])?, most)?;
            (rest.is_empty() && last >= first).then_some((first, last))
        }
    }
}

/// `01`, `01-05`, `01-e05`, `01e02` with `letter` `e`, and the rest.
fn run<'a>(text: &'a str, letter: &str, most: usize) -> Option<(Span, &'a str)> {
    let (first, mut rest) = number(text, most)?;
    let mut last = first;
    loop {
        let after = rest.strip_prefix(['-', '–']).unwrap_or(rest);
        let after = after.strip_prefix(letter).unwrap_or(after);
        match number(after, most).filter(|_| after.len() < rest.len()) {
            // Not `S01E05-1080p`.
            Some((next, end)) if next >= last && !end.starts_with(['p', 'i']) => {
                (last, rest) = (next, end);
            }
            _ => return Some(((first, last), rest)),
        }
    }
}

/// The season and the episodes in one word: `s01`, `s01-s03`, `s01e02`,
/// `s01e01-e08`, `1x02`, `06x01-05`, `e05`, `ep05`.
fn compact(word: &str) -> Option<(Option<Span>, Option<Span>)> {
    let ends = |rest: &str| {
        rest.chars()
            .next()
            .is_none_or(|c| c == 'v' || !c.is_alphanumeric())
    };
    if let Some(rest) = word.strip_prefix('s') {
        let (season, rest) = run(rest, "s", 2)?;
        let episodes = rest.trim_start_matches(['-', '.']);
        let episodes = episodes.strip_prefix("ep").or(episodes.strip_prefix('e'));
        return match episodes.and_then(|text| run(text, "e", 4)) {
            Some((episode, rest)) if ends(rest) => Some((Some(season), Some(episode))),
            _ => ends(rest).then_some((Some(season), None)),
        };
    }
    if let Some((season, episodes)) = word.split_once('x') {
        let (first, rest) = number(season, 2)?;
        let two = episodes.bytes().take_while(u8::is_ascii_digit).count() >= 2;
        let (episode, end) = run(episodes, &word[..=season.len()], 3).filter(|_| two)?;
        return (rest.is_empty() && ends(end)).then_some((Some((first, first)), Some(episode)));
    }
    let rest = word.strip_prefix("ep").or_else(|| {
        let rest = word.strip_prefix('e')?;
        rest.as_bytes().get(1)?.is_ascii_digit().then_some(rest)
    })?;
    let (episode, rest) = run(rest, "e", 4)?;
    ends(rest).then_some((None, Some(episode)))
}

fn digits(word: &str) -> bool {
    !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit())
}

/// `1080p`, `576i`.
fn resolution(word: &str) -> bool {
    word.strip_suffix(['p', 'i'])
        .is_some_and(|lines| (3..=4).contains(&lines.len()) && digits(lines))
}

/// A shown or typed title without what [`display_title`] puts at its end:
/// `Sintel (2010)`, `Some Show (2005) S01`. The year and the season come apart.
#[cfg(feature = "web-ui")]
pub(crate) fn plain(title: &str) -> (&str, Option<u16>, &str) {
    let title = title.trim();
    match title.rsplit_once(' ') {
        Some((rest, mark))
            if compact(&mark.to_lowercase()).is_some() || date(&[mark.to_owned()], 0).is_some() =>
        {
            let (title, year) = without_year(rest);
            (title, year, mark)
        }
        _ => {
            let (title, year) = without_year(title);
            (title, year, "")
        }
    }
}

#[cfg(feature = "web-ui")]
fn without_year(title: &str) -> (&str, Option<u16>) {
    let title = title.trim();
    let year = title
        .strip_suffix([')', ']'])
        .and_then(|rest| rest.rsplit_once(['(', '[']))
        .and_then(|(rest, year)| {
            let digits = year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit());
            Some((rest.trim_end(), digits.then(|| year.parse().ok())??))
        });
    match year {
        Some((rest, year)) if !rest.is_empty() => (rest, Some(year)),
        _ => (title, None),
    }
}

/// This year, near enough: a year in a name may be the next one's.
pub(crate) fn this_year() -> u16 {
    let days = crate::auth::unix_seconds().unwrap_or_default() / 86_400;
    u16::try_from(1970 + days * 400 / 146_097).unwrap_or(u16::MAX - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(name: &str) -> (Vec<String>, Option<u16>, bool) {
        let release = Release::parse(name, None, 2026);
        (release.titles, release.year, release.series)
    }

    #[test]
    fn release_names_give_title_year_and_kind() {
        for (name, titles, year, series) in [
            (
                "Sintel.2010.1080p.BluRay.x264-GRP.mkv",
                &["Sintel"][..],
                Some(2010),
                false,
            ),
            ("Sintel (2010) [1080p]", &["Sintel"], Some(2010), false),
            ("Sintel", &["Sintel"], None, false),
            ("Sintel.mk3d", &["Sintel"], None, false),
            (
                "Big_Buck_Bunny_1080p.mp4.torrent",
                &["Big Buck Bunny"],
                None,
                false,
            ),
            // Numbers in titles.
            (
                "Blade.Runner.2049.2017.2160p.UHD.mkv",
                &["Blade Runner 2049"],
                Some(2017),
                false,
            ),
            (
                "Blade Runner 2049 1080p",
                &["Blade Runner 2049"],
                None,
                false,
            ),
            ("2012.2009.BDRip.avi", &["2012"], Some(2009), false),
            ("1917 (2019)", &["1917"], Some(2019), false),
            // Words that are tags elsewhere.
            (
                "Charlottes.Web.2006.DVDRip",
                &["Charlottes Web"],
                Some(2006),
                false,
            ),
            (
                "Open.Season.2006.1080p",
                &["Open Season"],
                Some(2006),
                false,
            ),
            ("Dr. No 1962 720p", &["Dr. No"], Some(1962), false),
            // Series.
            (
                "Some.Show.S01E02.1080p.WEB-DL.mkv",
                &["Some Show"],
                None,
                true,
            ),
            (
                "Some Show S01-S03 (2008-2011)",
                &["Some Show"],
                Some(2008),
                true,
            ),
            ("Some Show 1x02", &["Some Show"], None, true),
            ("Some Show Season 2 1080p", &["Some Show"], None, true),
            (
                "[Group] Some Anime - 01 [1080p].mkv",
                &["Some Anime"],
                None,
                true,
            ),
            // Russian trackers.
            (
                "Синтел / Sintel (Колин Леви / Colin Levy) [2010, Нидерланды, BDRip]",
                &["Синтел", "Sintel"],
                Some(2010),
                false,
            ),
            (
                "Некий сериал / Some Show / Сезон: 5 / Серии: 1-8 из 16 [2012, США, HDRip]",
                &["Некий сериал", "Some Show"],
                Some(2012),
                true,
            ),
            ("Некий сериал 2 сезон", &["Некий сериал"], None, true),
            ("", &[], None, false),
        ] {
            let expected = (titles.iter().map(|&t| t.to_owned()).collect(), year, series);
            assert_eq!(release(name), expected, "{name}");
        }
    }

    #[test]
    fn the_year_is_near_enough() {
        assert!((2026..2100).contains(&this_year()), "{}", this_year());
    }

    #[cfg(feature = "web-ui")]
    #[test]
    fn typed_titles_lose_their_year_and_season() {
        for (title, plain_title, year, mark) in [
            ("Sintel (2010)", "Sintel", Some(2010), ""),
            ("Some Show S01E02", "Some Show", None, "S01E02"),
            ("Some Show (2005) S01", "Some Show", Some(2005), "S01"),
            ("Some Show 2024-05-13", "Some Show", None, "2024-05-13"),
            ("Open Season 2", "Open Season 2", None, ""),
            ("(2010)", "(2010)", None, ""),
            ("Film (Cut)", "Film (Cut)", None, ""),
            ("S01", "S01", None, ""),
        ] {
            assert_eq!(plain(title), (plain_title, year, mark), "{title}");
        }
    }

    #[test]
    fn titles_are_shown_clean() {
        use TorrentCategory::{Movie, Music, None as Unset, Other, Series};
        for (category, name, title) in [
            (
                Unset,
                "Sintel.2010.1080p.BluRay.x264-GRP.mkv",
                "Sintel (2010)",
            ),
            (Unset, "Sintel (2010) [1080p]", "Sintel (2010)"),
            (Unset, "Big_Buck_Bunny_1080p.mp4", "Big Buck Bunny"),
            (
                Unset,
                "Blade.Runner.2049.2017.2160p.UHD.mkv",
                "Blade Runner 2049 (2017)",
            ),
            (Movie, "Sintel_2010", "Sintel (2010)"),
            (
                Unset,
                "Синтел / Sintel (Колин Леви / Colin Levy) [2010, Нидерланды, BDRip]",
                "Синтел (2010)",
            ),
            (
                Unset,
                "Синтел / Sintel / 2010 / ДБ / BDRip (1080p)",
                "Синтел (2010)",
            ),
            // Series keep what tells their torrents apart.
            (
                Unset,
                "Some.Show.S01E02.1080p.WEB-DL.mkv",
                "Some Show S01E02",
            ),
            (Unset, "Some.Show.s02.2019.1080p.WEB-DL", "Some Show S02"),
            (Unset, "Some Show S01-S03 (2008-2011)", "Some Show S01-S03"),
            (Unset, "Some.Show.2005.S01.720p", "Some Show (2005) S01"),
            (Series, "Some Show 1x02", "Some Show S01E02"),
            (Unset, "Some Show Season 2 1080p", "Some Show Season 2"),
            (
                Unset,
                "Some.Show.Season.2.Episode.5.720p",
                "Some Show S02E05",
            ),
            (
                Unset,
                "[Group] Some Anime - 01 [1080p].mkv",
                "Some Anime E01",
            ),
            (
                Unset,
                "[Group] Some Anime S2 - 05 [1080p].mkv",
                "Some Anime S02E05",
            ),
            (
                Unset,
                "Некий сериал / Some Show / Сезон: 5 / Серии: 1-8 из 16 [2012, США, HDRip]",
                "Некий сериал S05E01-E08",
            ),
            (
                Unset,
                "Некий сериал (1 сезон: 1-8 серии из 8) / Some Show / 2012 / WEB-DL (1080p)",
                "Некий сериал S01E01-E08",
            ),
            (Unset, "Некий сериал 2 сезон 5 серия", "Некий сериал S02E05"),
            (Unset, "Некий сериал Сезон 2 Серия 5", "Некий сериал S02E05"),
            // A film whose title has the word.
            (
                Movie,
                "Open.Season.2.2008.1080p.BluRay",
                "Open Season 2 (2008)",
            ),
            (
                Unset,
                "Open.Season.2.2008.1080p.BluRay",
                "Open Season 2 (2008)",
            ),
            // Not a video's name, or said not to be one.
            (
                Unset,
                "Artist - Album (2001) [FLAC]",
                "Artist - Album (2001) [FLAC]",
            ),
            (
                Unset,
                "Some.Album.Remastered.DTS",
                "Some.Album.Remastered.DTS",
            ),
            (Unset, "Artist - 01 - Song.mp3", "Artist - 01 - Song.mp3"),
            (Music, "Live.2010.1080p.BluRay", "Live.2010.1080p.BluRay"),
            (Other, "Clip.720p.mp4", "Clip.720p.mp4"),
            (
                Unset,
                "ubuntu-26.10-desktop-amd64.iso",
                "ubuntu-26.10-desktop-amd64.iso",
            ),
            (Movie, "", ""),
        ] {
            let mut details = TorrentDetails {
                category,
                ..TorrentDetails::default()
            };
            assert_eq!(display_title(&details, name), title, "{name}");
            details.title = Some("Mine.1080p".to_owned());
            assert_eq!(display_title(&details, name), "Mine.1080p");
        }
    }

    /// Names from many kinds of releases: each must keep what tells it from
    /// the others of its show.
    #[test]
    fn episodes_seasons_and_dates_stay_in_the_title() {
        for (name, title) in [
            // The season in words, the episode without.
            (
                "[Erai-raws] Some Show 2nd Season - 05 [1080p][Multiple Subtitle].mkv",
                "Some Show S02E05",
            ),
            ("Some Show Season 2 - 05 [1080p].mkv", "Some Show S02E05"),
            ("Some Show S01 Episode 5 1080p", "Some Show S01E05"),
            ("Some Show 24 Episode 5 1080p", "Some Show 24 E05"),
            (
                "Star Wars Episode 4 A New Hope 1977 1080p",
                "Star Wars Episode 4 A New Hope (1977)",
            ),
            (
                "Кухня (6 сезонов, 120 серий) (2012-2016) DVDRip",
                "Кухня (2012)",
            ),
            ("Название 2 сезон 10 серий из 10 WEB-DL", "Название S02"),
            ("M3GAN.2.0.2025.1080p.WEBRip.x265", "M3GAN 2.0 (2025)"),
            ("9-1-1.S07E01.1080p.WEB.h264-GRP", "9-1-1 S07E01"),
            (
                "[SubsPlease] Kaiju No. 8 - 15v2 (1080p) [ABCD1234].mkv",
                "Kaiju No. 8 E15",
            ),
            // Season and episode apart.
            ("Название.S01.E05.2012.WEB-DL.1080p.mkv", "Название S01E05"),
            ("Some Show S01 E05 1080p WEB-DL", "Some Show S01E05"),
            ("Some.Show.S01.Ep05.1080p", "Some Show S01E05"),
            ("Some.Show.S01.Ep.05.1080p", "Some Show S01E05"),
            ("Some Show Season 1 S01E05 1080p", "Some Show S01E05"),
            (
                "Stranger.Things.S04.Part.1.1080p.WEB-DL",
                "Stranger Things S04 Part 1",
            ),
            ("Some.Show.S01E05-1080p.mkv", "Some Show S01E05"),
            // Several episodes or seasons.
            ("Some.Show.S01E02E03.720p", "Some Show S01E02-E03"),
            ("Some.Show.S01E02-03.720p", "Some Show S01E02-E03"),
            (
                "Рик и Морти / Rick and Morty [06x01-05 из 10] (2022) WEB-DL 1080p",
                "Рик и Морти S06E01-E05",
            ),
            (
                "Название [01-08 из 10] (2012) WEB-DLRip",
                "Название E01-E08",
            ),
            ("Some.Show.S01.S02.S03.1080p", "Some Show S01-S03"),
            ("Some Show S01 - S05 1080p", "Some Show S01-S05"),
            ("Some Show Season 1 & 2 1080p", "Some Show Season 1 & 2"),
            ("Some Show Seasons 1 to 5 1080p", "Some Show Seasons 1 to 5"),
            ("[Group] Show - 01 ~ 12 [1080p]", "Show E01-E12"),
            ("Название 1-3 сезон WEB-DL", "Название S01-S03"),
            // Long series.
            ("Naruto Season 1 Episode 101 720p", "Naruto S01E101"),
            ("[Group] One Piece - 101 [1080p]", "One Piece E101"),
            ("Клон / 1-250 серии из 250 [2001, DVDRip]", "Клон E01-E250"),
            (
                "Клон / Сезон: 1 / Серии: 126-250 из 250 [2001, DVDRip]",
                "Клон S01E126-E250",
            ),
            ("Сериал 1 сезон 101 серия WEB-DL", "Сериал S01E101"),
            // Numbers in the title before the season.
            (
                "Беверли-Хиллз 90210 Сезон 1 (1990) DVDRip",
                "Беверли-Хиллз 90210 S01",
            ),
            ("Зона 51 Сезон 2 WEB-DL", "Зона 51 S02"),
            ("24 Сезон 1 DVDRip", "24 S01"),
            // Brackets.
            (
                "[Nekomoe kissaten][Show Name][05][1080p][JPSC].mp4",
                "Show Name E05",
            ),
            ("[Show Name][1080p].mp4", "Show Name"),
            (
                "[Sakurato] Show Name [05][AVC-8bit 1080p AAC][CHS].mp4",
                "Show Name E05",
            ),
            (
                "The Office (US) S01E01 1080p WEB-DL",
                "The Office (US) S01E01",
            ),
            (
                "Nymphomaniac (Vol. 1) 2013 1080p BluRay",
                "Nymphomaniac (Vol. 1) (2013)",
            ),
            (
                "Birdman or (The Unexpected Virtue of Ignorance) 2014 1080p",
                "Birdman or (The Unexpected Virtue of Ignorance) (2014)",
            ),
            ("[Group] Show.Name.S01E01.1080p.mkv", "Show Name S01E01"),
            (
                "[ Torrent911.com ] Movie.Name.2010.FRENCH.BRRip.x264-GRP.mkv",
                "Movie Name (2010)",
            ),
            (
                "Movie.Name.2010.1080p.BluRay.x264-GRP [TGx]",
                "Movie Name (2010)",
            ),
            ("[REC] (2007) 1080p BluRay", "[REC] (2007)"),
            ("[REC].2007.1080p.BluRay.mkv", "[REC] (2007)"),
            // A daily show has a date.
            (
                "The.Daily.Show.2024.05.13.Guest.720p.WEB.h264-GRP",
                "The Daily Show 2024-05-13",
            ),
            (
                "Last Week Tonight 2024-05-12 1080p.mkv",
                "Last Week Tonight 2024-05-12",
            ),
            // Numbered films, and words that are tags elsewhere.
            (
                "James Bond - 007 - Goldfinger (1964).mkv",
                "James Bond - 007 - Goldfinger (1964)",
            ),
            (
                "The.Proper.Care.and.Feeding.of.an.American.Messiah.2006.1080p.mkv",
                "The Proper Care and Feeding of an American Messiah (2006)",
            ),
            ("Some.Film.REMASTERED.1080p.BluRay", "Some Film"),
            // A season alone does not make a video.
            (
                "Game of Thrones Season 5 (Music from the HBO Series) FLAC",
                "Game of Thrones Season 5 (Music from the HBO Series) FLAC",
            ),
            (
                "Stranger.Things.S02.Soundtrack.2017.FLAC",
                "Stranger.Things.S02.Soundtrack.2017.FLAC",
            ),
            (
                "Volvo S60 2001-2009 Repair Manual.pdf",
                "Volvo S60 2001-2009 Repair Manual.pdf",
            ),
            (
                "Samsung.Galaxy.S10.Stock.Firmware.zip",
                "Samsung.Galaxy.S10.Stock.Firmware.zip",
            ),
            (
                "The.Walking.Dead.Season.2-RELOADED",
                "The.Walking.Dead.Season.2-RELOADED",
            ),
        ] {
            assert_eq!(
                display_title(&TorrentDetails::default(), name),
                title,
                "{name}"
            );
        }
        let film = TorrentDetails {
            category: TorrentCategory::Movie,
            ..TorrentDetails::default()
        };
        for (name, title) in [
            (
                "Star Wars - 04 - A New Hope (1977) 1080p.mkv",
                "Star Wars - 04 - A New Hope (1977)",
            ),
            ("Open Season 2 [2008]", "Open Season 2 (2008)"),
        ] {
            assert_eq!(display_title(&film, name), title, "{name}");
        }
    }

    /// Odd names must not panic, whatever they hold.
    #[test]
    fn odd_names_are_read_without_a_panic() {
        let parts = [
            "[",
            "]",
            "(",
            ")",
            "s",
            "S01",
            "e",
            "é",
            "ж",
            "x",
            "1x",
            "01",
            "-",
            "–",
            "~",
            ".",
            " ",
            "_",
            "2010",
            "сезон",
            "Season",
            "из",
            "1080p",
            "v",
            "05",
            "🎬",
            "ep",
            "/",
        ];
        let mut seed = 7_u32;
        for _ in 0..50_000 {
            let mut name = String::new();
            for _ in 0..8 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                name.push_str(parts[(seed >> 16) as usize % parts.len()]);
            }
            for category in [
                TorrentCategory::None,
                TorrentCategory::Movie,
                TorrentCategory::Series,
            ] {
                let details = TorrentDetails {
                    category,
                    ..TorrentDetails::default()
                };
                assert!(!display_title(&details, &name).is_empty(), "{name}");
            }
        }
    }
}
