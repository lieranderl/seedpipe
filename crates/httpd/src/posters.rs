//! Poster search on TMDB (The Movie Database), for the console's Add and Edit
//! dialogs and for the TV app through `GET /api/v1/torrents/{ih}/posters`.
//!
//! Off until there is a TMDB key: one given at launch (`--tmdb-key`,
//! `SEEDPIPE_TMDB_KEY` or `tmdb_key` in the config file), which wins, or one
//! saved on the console's Settings page. seedpipe ships no key of its own.
//!
//! TMDB is asked only when someone selects **Find poster and title**, and by the server:
//! the key never reaches the browser or the app, and the request leaves through
//! the engine's HTTP client, so only as its egress allows. It carries the title,
//! the year, the client's language and the key. The images are loaded from TMDB
//! by whatever shows them, as every poster is.

use std::{
    sync::{Arc, Mutex, PoisonError, RwLock},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::Path,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use futures::future::BoxFuture;
use seedpipe_engine::{Engine, Entry, MetaStore};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Authenticator, api,
    i18n::Lang,
    problem::Problem,
    release::{Release, plain, this_year},
};

/// Store key of the saved TMDB key (a JSON string or `null`).
const STORE_KEY: &str = "tmdb_key_v1";
const API: &str = "https://api.themoviedb.org/3";
pub(crate) const IMAGES: &str = "https://image.tmdb.org/t/p";
/// How long one search may take, all its requests together.
const TIMEOUT: Duration = Duration::from_secs(15);
/// The most of an answer read; a page of 20 results is about 15 KiB.
const MAX_BODY: usize = 1 << 20;
/// Titles tried until one has posters.
const MAX_TITLES: usize = 3;
const MAX_POSTERS: usize = 12;
/// The longest title searched for, in characters.
const MAX_TITLE: usize = 120;

pub(crate) const BAD_KEY: &str =
    "Enter a TMDB API key (32 characters) or an API Read Access Token.";
pub(crate) const NO_KEY: &str = "Add a TMDB key in Settings first.";
pub(crate) const NO_TITLE: &str = "Enter a title to search for.";
pub(crate) const NOTHING: &str =
    "TMDB has no poster for this title. Change the title and try again.";
pub(crate) const REFUSED: &str = "TMDB refused the key. Check it in Settings.";
/// [`REFUSED`] for the API's clients, whose own Settings do not hold the key.
const REFUSED_API: &str = "TMDB refused the key. Check it in the web console’s Settings.";
pub(crate) const BUSY: &str = "TMDB has had too many requests. Try again in a minute.";
pub(crate) const UNREACHABLE: &str = "TMDB could not be reached. Try again later.";
pub(crate) const FAILED: &str = "TMDB answered with an error. Try again later.";

/// Checks a TMDB key: an API key (32 hex digits) or an API Read Access Token
/// (a JWT). The error never repeats the key.
pub fn parse_tmdb_key(input: &str) -> Result<String, String> {
    let key = input.trim();
    let token = || {
        key.len() <= 1024
            && key.split('.').count() == 3
            && key.split('.').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
    };
    if is_api_key(key) || token() {
        Ok(key.to_owned())
    } else {
        Err(BAD_KEY.to_owned())
    }
}

fn is_api_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The TMDB key in use and the search it allows.
#[derive(Clone)]
pub struct PosterSearch {
    key: Arc<RwLock<Option<String>>>,
    /// Given at launch, so Settings cannot change it.
    pub(crate) fixed: bool,
    store: Option<Arc<dyn MetaStore>>,
    /// One save at a time, so the store and `key` agree.
    saving: Arc<Mutex<()>>,
    api: Arc<str>,
}

impl PosterSearch {
    /// `launch` is the key given at launch, if any; else the saved one is used.
    pub async fn load(launch: Option<String>, store: Option<Arc<dyn MetaStore>>) -> Self {
        let posters = Self {
            fixed: launch.is_some(),
            key: Arc::new(RwLock::new(launch)),
            store,
            saving: Arc::default(),
            api: Arc::from(API),
        };
        if !posters.fixed {
            let read = |posters: &Self, _| {
                let key = posters.store.as_deref().and_then(saved_key);
                *posters.key.write().unwrap_or_else(PoisonError::into_inner) = key;
                Ok(())
            };
            if let Err(error) = posters.blocking(read, None).await {
                tracing::error!(%error, "could not read the saved TMDB key");
            }
        }
        posters
    }

    fn key(&self) -> Option<String> {
        self.key
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Whether there is a key, so the dialogs offer the search.
    pub fn enabled(&self) -> bool {
        self.key().is_some()
    }

    /// Save `key`, or forget the saved one. It applies at once.
    pub(crate) async fn save(&self, key: Option<String>) -> Result<(), String> {
        let write = |posters: &Self, key| {
            let _saving = posters
                .saving
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(store) = &posters.store {
                let bytes = serde_json::to_vec(&key).map_err(|error| error.to_string())?;
                store
                    .put_value(STORE_KEY, &bytes)
                    .map_err(|error| error.to_string())?;
            }
            *posters.key.write().unwrap_or_else(PoisonError::into_inner) = key;
            Ok(())
        };
        self.blocking(write, key).await
    }

    /// Runs `work`, which uses the store, off the runtime. Once started it
    /// finishes, whether or not the request stays open. A function pointer, so
    /// reading and saving share one task type in the binary.
    async fn blocking(
        &self,
        work: fn(&Self, Option<String>) -> Result<(), String>,
        key: Option<String>,
    ) -> Result<(), String> {
        let posters = self.clone();
        tokio::task::spawn_blocking(move || work(&posters, key))
            .await
            .map_err(|error| error.to_string())?
    }

    /// Posters for `wanted`, best match first; an error is text for people.
    /// Boxed, so the console and the API share one copy of it in the binary.
    pub(crate) fn find<'a>(
        &'a self,
        engine: &'a Engine,
        wanted: &'a Wanted,
        lang: Lang,
    ) -> BoxFuture<'a, Result<Vec<Poster>, &'static str>> {
        Box::pin(self.search(engine, wanted, lang))
    }

    async fn search(
        &self,
        engine: &Engine,
        wanted: &Wanted,
        lang: Lang,
    ) -> Result<Vec<Poster>, &'static str> {
        let key = self.key().ok_or(NO_KEY)?;
        if wanted.titles.is_empty() {
            return Err(NO_TITLE);
        }
        let client = engine.http_client().map_err(|error| {
            tracing::warn!(%error, "no HTTP client for the poster search");
            UNREACHABLE
        })?;
        let search = async {
            for title in &wanted.titles {
                // A release may carry another year than TMDB does, so a year
                // that finds nothing is dropped.
                let years = [wanted.year, None];
                let years = if wanted.year.is_some() && wanted.kind != Kind::Any {
                    &years[..]
                } else {
                    &years[1..]
                };
                for &year in years {
                    let url = search_url(&self.api, &key, title, wanted.kind, year, lang)?;
                    let found = ask(client, url, &key).await?;
                    if !found.is_empty() {
                        // The year's first, in TMDB's order within each group.
                        let (mut first, others): (Vec<_>, Vec<_>) =
                            found.into_iter().partition(|poster| {
                                wanted.year.is_none() || poster.year == wanted.year
                            });
                        first.extend(others);
                        first.truncate(MAX_POSTERS);
                        return Ok(first);
                    }
                }
            }
            Err(NOTHING)
        };
        tokio::time::timeout(TIMEOUT, search)
            .await
            .unwrap_or(Err(UNREACHABLE))
    }
}

fn saved_key(store: &dyn MetaStore) -> Option<String> {
    let bytes = match store.get_value(STORE_KEY) {
        Ok(bytes) => bytes?,
        Err(error) => {
            tracing::error!(%error, "could not read the saved TMDB key");
            return None;
        }
    };
    let key: Option<String> = serde_json::from_slice(&bytes).ok()?;
    parse_tmdb_key(&key?).ok()
}

// ---------------------------------------------------------------- the request

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Movie,
    Series,
    Any,
}

fn search_url(
    api: &str,
    key: &str,
    title: &str,
    kind: Kind,
    year: Option<u16>,
    lang: Lang,
) -> Result<url::Url, &'static str> {
    let path = match kind {
        Kind::Movie => "movie",
        Kind::Series => "tv",
        Kind::Any => "multi",
    };
    let language = match lang {
        Lang::En => "en-US",
        Lang::Ru => "ru-RU",
        Lang::Uk => "uk-UA",
        Lang::Be => "be-BY",
        Lang::Fr => "fr-FR",
        Lang::Zh => "zh-CN",
    };
    let mut url = url::Url::parse(&format!("{api}/search/{path}")).map_err(|_| FAILED)?;
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("query", title)
            .append_pair("language", language)
            .append_pair("include_adult", "false");
        // For a series this counts every episode's year, so a season's works.
        if let Some(year) = year {
            query.append_pair("year", &year.to_string());
        }
        if is_api_key(key) {
            query.append_pair("api_key", key);
        }
    }
    Ok(url)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Poster {
    pub title: String,
    pub year: Option<u16>,
    pub series: bool,
    /// `/name.jpg`, below an image size.
    pub path: String,
}

/// The posters in TMDB's answer; None when it is not one.
fn posters_in(body: &[u8]) -> Option<Vec<Poster>> {
    let answer: Value = serde_json::from_slice(body).ok()?;
    let results = answer.get("results")?.as_array()?;
    Some(results.iter().filter_map(poster_in).collect())
}

/// The poster of a film or series; None for a person or one without.
fn poster_in(found: &Value) -> Option<Poster> {
    let text = |name: &str| found.get(name).and_then(Value::as_str);
    if !matches!(text("media_type"), None | Some("movie" | "tv")) {
        return None;
    }
    let path = text("poster_path").filter(|path| {
        path.strip_prefix('/').is_some_and(|name| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
    })?;
    let date = text("release_date").or_else(|| text("first_air_date"));
    Some(Poster {
        title: text("title")
            .or_else(|| text("name"))
            .unwrap_or_default()
            .to_owned(),
        year: date.and_then(|date| date.get(..4)?.parse().ok()),
        // Only a film's is called `title`.
        series: text("title").is_none(),
        path: path.to_owned(),
    })
}

/// One search. The key may be in the URL, so errors are logged without it.
async fn ask(
    client: &reqwest::Client,
    url: url::Url,
    key: &str,
) -> Result<Vec<Poster>, &'static str> {
    let mut request = client.get(url).header(header::ACCEPT, "application/json");
    if !is_api_key(key) {
        request = request.bearer_auth(key);
    }
    let unreachable = |error: reqwest::Error| {
        tracing::info!(error = %error.without_url(), "poster search failed");
        UNREACHABLE
    };
    let mut response = request.send().await.map_err(unreachable)?;
    match response.status() {
        status if status.is_success() => {}
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(REFUSED),
        StatusCode::TOO_MANY_REQUESTS => return Err(BUSY),
        status => {
            tracing::info!(%status, "poster search failed");
            return Err(FAILED);
        }
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(unreachable)? {
        if body.len() + chunk.len() > MAX_BODY {
            return Err(FAILED);
        }
        body.extend_from_slice(&chunk);
    }
    posters_in(&body).ok_or(FAILED)
}

// ------------------------------------------------------------ what to look for

/// What to search for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Wanted {
    /// Tried in order until one has posters.
    titles: Vec<String>,
    year: Option<u16>,
    kind: Kind,
    /// The season and episodes the torrent holds ([`Release::mark`]).
    mark: String,
}

/// The dialog's fields the search reads; the others are ignored. A chosen
/// `.torrent` file comes as its name.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Fields {
    pub link: String,
    pub torrent: String,
    pub title: String,
    pub original_title: String,
    pub category: String,
}

impl Wanted {
    /// The titles entered first, then what the release `name` says.
    pub fn of(fields: &Fields, name: &str, this_year: u16) -> Self {
        let kind = match fields.category.as_str() {
            "movie" => Kind::Movie,
            "series" => Kind::Series,
            _ => Kind::Any,
        };
        let release = Release::parse(name, (kind == Kind::Movie).then_some(true), this_year);
        let (title, title_year, mark) = plain(&fields.title);
        let (original, original_year, _) = plain(&fields.original_title);
        let mut titles: Vec<String> = Vec::new();
        for title in [title, original]
            .into_iter()
            .chain(release.titles.iter().map(String::as_str))
        {
            let title: String = title.trim().chars().take(MAX_TITLE).collect();
            let known = titles
                .iter()
                .any(|known| known.to_lowercase() == title.to_lowercase());
            if !title.is_empty() && !known && titles.len() < MAX_TITLES {
                titles.push(title);
            }
        }
        Self {
            titles,
            year: title_year.or(original_year).or(release.year),
            kind: if kind == Kind::Any && release.series {
                Kind::Series
            } else {
                kind
            },
            mark: if release.mark.is_empty() {
                mark.to_uppercase()
            } else {
                release.mark
            },
        }
    }

    /// The torrent's title if it is what `poster` belongs to, as
    /// [`crate::release::display_title`] writes one: with a film's year or the
    /// season the torrent holds.
    pub fn title_from(&self, poster: &Poster) -> String {
        let name = &poster.title;
        match poster.year {
            _ if name.is_empty() => String::new(),
            _ if poster.series => format!("{name} {}", self.mark).trim_end().to_owned(),
            Some(year) => format!("{name} ({year})"),
            None => name.clone(),
        }
    }
}

/// The torrent name a link gives away: a magnet's `dn`, or the file name of a
/// `.torrent` address. Empty for an info hash and other addresses.
pub(crate) fn link_name(link: &str) -> String {
    let Ok(url) = url::Url::parse(link.trim()) else {
        return String::new();
    };
    if url.scheme() == "magnet" {
        return url
            .query_pairs()
            .find(|(name, _)| name == "dn")
            .map(|(_, value)| value.into_owned())
            .unwrap_or_default();
    }
    let file = url
        .path_segments()
        .and_then(|mut parts| parts.next_back())
        .unwrap_or_default();
    // `name=` decodes like a query value; a plus in a path stays a plus.
    let pair = format!("name={}", file.replace('+', "%2B"));
    let name = url::form_urlencoded::parse(pair.as_bytes())
        .next()
        .map(|(_, value)| value.into_owned())
        .unwrap_or_default();
    if name.to_ascii_lowercase().ends_with(".torrent") {
        name
    } else {
        String::new()
    }
}

// ---------------------------------------------------------------------- the API

/// Mount `GET /api/v1/torrents/{ih}/posters`. Give the console the same
/// `posters` ([`crate::WebUiOptions::posters`]), so a key saved there counts
/// here at once.
pub fn with_posters_api(
    router: Router,
    engine: Engine,
    auth: Arc<dyn Authenticator>,
    posters: PosterSearch,
) -> Router {
    // Captured rather than a state of their own, which would compile the
    // router and its middleware once more.
    let list = move |Path(ih): Path<String>, headers: HeaderMap| {
        let (engine, posters) = (engine.clone(), posters.clone());
        async move { list(&engine, &posters, &ih, &headers).await }
    };
    let routes = Router::new().route("/api/v1/torrents/{ih}/posters", get(list));
    router.merge(crate::protect(routes, auth))
}

/// One poster as the API gives it.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Choice {
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    year: Option<u16>,
    /// What to save as the torrent's `title`.
    suggested_title: String,
    /// What to save as the torrent's `poster_url`.
    poster_url: String,
    /// The same picture, smaller, to choose from.
    thumbnail_url: String,
}

/// Posters for a torrent's saved title, original title and category, or what
/// its name says. An empty list when TMDB has none.
async fn list(engine: &Engine, posters: &PosterSearch, ih: &str, headers: &HeaderMap) -> Response {
    let entry = match api::get_entry(engine, ih) {
        Ok(entry) => entry,
        Err(error) => return error.into_response(),
    };
    let wanted = Wanted::of(&saved_fields(&entry), entry.name(), this_year());
    let found = match posters.find(engine, &wanted, Lang::accepted(headers)).await {
        Ok(found) => found,
        Err(NOTHING | NO_TITLE) => Vec::new(),
        Err(text) => return refused(text).into_response(),
    };
    let choices: Vec<Choice> = found
        .into_iter()
        .map(|poster| Choice {
            suggested_title: wanted.title_from(&poster),
            title: poster.title,
            year: poster.year,
            poster_url: format!("{IMAGES}/w500{}", poster.path),
            thumbnail_url: format!("{IMAGES}/w342{}", poster.path),
        })
        .collect();
    let mut response = Json(choices).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// The Edit dialog's fields as the torrent has them saved.
fn saved_fields(entry: &Entry) -> Fields {
    let details = entry.details();
    Fields {
        title: details.title.unwrap_or_default(),
        original_title: details.original_title.unwrap_or_default(),
        category: details.category.as_str().to_owned(),
        ..Fields::default()
    }
}

fn refused(text: &'static str) -> Problem {
    match text {
        NO_KEY => Problem::new(StatusCode::CONFLICT, "poster-search-off", text),
        BUSY => {
            Problem::new(StatusCode::SERVICE_UNAVAILABLE, "tmdb-busy", text).with_retry_after("60")
        }
        REFUSED => Problem::new(StatusCode::BAD_GATEWAY, "tmdb-failed", REFUSED_API),
        _ => Problem::new(StatusCode::BAD_GATEWAY, "tmdb-failed", text),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const KEY: &str = "0123456789abcdef0123456789ABCDEF";

    #[test]
    fn keys_are_checked_and_never_repeated() {
        assert_eq!(parse_tmdb_key(&format!(" {KEY}\n")).as_deref(), Ok(KEY));
        assert!(parse_tmdb_key("eyJhbGciOi.eyJhdWQ_-x.c2ln").is_ok());
        for bad in [
            "",
            "secret",
            &KEY[1..],
            "a..b",
            "a.b",
            "a.b.c d",
            "a.b.c\u{e9}",
        ] {
            assert_eq!(parse_tmdb_key(bad), Err(BAD_KEY.to_owned()), "{bad}");
        }
    }

    #[test]
    fn typed_titles_come_first_and_are_not_cut() {
        let fields = |title: &str, original: &str, category: &str| Fields {
            title: title.to_owned(),
            original_title: original.to_owned(),
            category: category.to_owned(),
            ..Fields::default()
        };
        let name = "Open.Season.2.2008.1080p.mkv";
        let wanted = Wanted::of(&fields("Open Season 2", "", "movie"), name, 2026);
        assert_eq!(wanted.titles[0], "Open Season 2");
        assert_eq!(wanted.kind, Kind::Movie);
        // A year typed after the title wins over the name's.
        let wanted = Wanted::of(&fields("Синтел (2010)", "Sintel", ""), "x.1999.720p", 2026);
        assert_eq!(wanted.titles, ["Синтел", "Sintel", "x"]);
        assert_eq!((wanted.year, wanted.kind), (Some(2010), Kind::Any));
        // The same title in another case is searched for once.
        let wanted = Wanted::of(&fields("sintel", "SINTEL", "series"), "Sintel.mkv", 2026);
        assert_eq!(wanted.titles, ["sintel"]);
        assert_eq!(wanted.kind, Kind::Series);
        assert_eq!(
            Wanted::of(&Fields::default(), "Show.S02", 2026).kind,
            Kind::Series
        );
    }

    #[test]
    fn links_name_their_torrent() {
        let hash = "0123456789abcdef0123456789abcdef01234567";
        for (link, name) in [
            (
                format!("magnet:?xt=urn:btih:{hash}&dn=Sintel+%282010%29"),
                "Sintel (2010)",
            ),
            (format!("magnet:?xt=urn:btih:{hash}"), ""),
            (hash.to_owned(), ""),
            (
                "https://example.org/dl/Big%20Buck+Bunny.torrent?k=1".to_owned(),
                "Big Buck+Bunny.torrent",
            ),
            ("https://example.org/download.php?id=5".to_owned(), ""),
        ] {
            assert_eq!(link_name(&link), name, "{link}");
        }
    }

    /// As a torrent without a saved title is shown.
    #[test]
    fn suggested_titles_keep_the_season() {
        let suggest = |name: &str, title: &str, series| {
            Wanted::of(&Fields::default(), name, 2026).title_from(&Poster {
                title: title.to_owned(),
                year: Some(2010),
                series,
                path: String::new(),
            })
        };
        let season = "Show.S02.1080p.WEB-DL";
        assert_eq!(suggest(season, "Сериал", true), "Сериал S02");
        assert_eq!(suggest(season, "Film", false), "Film (2010)");
        assert_eq!(suggest("Show.2010.1080p", "Show", true), "Show");
        assert_eq!(suggest(season, "", true), "");
        // The link says nothing: the season is the one entered.
        let fields = Fields {
            title: "Some Show s02".to_owned(),
            ..Fields::default()
        };
        let wanted = Wanted::of(&fields, "", 2026);
        assert_eq!(
            (wanted.titles[0].as_str(), wanted.mark.as_str()),
            ("Some Show", "S02")
        );
        // A film has no season, whatever its title says.
        let fields = Fields {
            category: "movie".to_owned(),
            ..Fields::default()
        };
        let wanted = Wanted::of(&fields, "Open.Season.2.2008.1080p", 2026);
        assert_eq!(
            (wanted.titles[0].as_str(), wanted.mark.as_str()),
            ("Open Season 2", "")
        );
    }

    /// The key goes in the URL only when it is an API key; a token goes in a
    /// header. The year is sent for films and series.
    #[test]
    fn search_urls() {
        let url = |key, kind, year, lang| {
            search_url(API, key, "Tom & Jerry", kind, year, lang)
                .map(String::from)
                .unwrap_or_default()
        };
        assert_eq!(
            url(KEY, Kind::Movie, Some(2021), Lang::Ru),
            format!(
                "https://api.themoviedb.org/3/search/movie?query=Tom+%26+Jerry&language=ru-RU&include_adult=false&year=2021&api_key={KEY}"
            )
        );
        assert_eq!(
            url("a.b.c", Kind::Any, None, Lang::En),
            "https://api.themoviedb.org/3/search/multi?query=Tom+%26+Jerry&language=en-US&include_adult=false"
        );
    }

    /// People and entries without a usable image are left out.
    #[test]
    fn answers_keep_films_and_series_with_posters() {
        let found = posters_in(
            br#"{"page":1,"results":[
                {"media_type":"person","name":"A","poster_path":"/p.jpg"},
                {"media_type":"movie","title":"Sintel","poster_path":"/a-B_1.jpg","release_date":"2010-09-27"},
                {"media_type":"tv","name":"Show","poster_path":"/s.jpg","first_air_date":""},
                {"title":"None","poster_path":null},
                {"title":"Bad","poster_path":"/../x\" onerror=1"}
            ]}"#,
        )
        .expect("an answer");
        let poster = |title: &str, year, series, path: &str| Poster {
            title: title.to_owned(),
            year,
            series,
            path: path.to_owned(),
        };
        assert_eq!(
            found,
            [
                poster("Sintel", Some(2010), false, "/a-B_1.jpg"),
                poster("Show", None, true, "/s.jpg")
            ]
        );
        assert_eq!(posters_in(br#"{"results":[]}"#), Some(Vec::new()));
        for bad in [&b"<html>"[..], b"{}", b"[]", br#"{"results":7}"#] {
            assert_eq!(posters_in(bad), None);
        }
    }

    /// A stand-in for TMDB that finds `results` only without a year, and notes
    /// what it was asked.
    pub(crate) async fn tmdb(
        status: u16,
        results: &'static str,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut head = Vec::new();
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    let mut buf = [0; 1024];
                    match stream.read(&mut buf).await {
                        Ok(n) if n > 0 => head.extend_from_slice(&buf[..n]),
                        _ => break,
                    }
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let body = if head.contains("&year=") { "" } else { results };
                let body = format!(r#"{{"results":[{body}]}}"#);
                log.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(head);
                let answer = format!(
                    "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(answer.as_bytes()).await;
            }
        });
        (format!("http://{address}/3"), asked)
    }

    /// A search with a key that asks the server at `api`.
    pub(crate) async fn asking(api: String) -> PosterSearch {
        let mut posters = PosterSearch::load(Some(KEY.into()), None).await;
        posters.api = api.into();
        posters
    }

    #[tokio::test]
    async fn a_search_asks_tmdb_and_falls_back() {
        let engine = Engine::start(seedpipe_engine::EngineConfig {
            // The stand-in is on loopback.
            fetch_private: true,
            ..seedpipe_engine::EngineConfig::default()
        })
        .await;
        let wanted = Wanted::of(&Fields::default(), "Sintel.S01.2011.720p", 2026);
        assert_eq!(wanted.year, Some(2011));

        let (api, asked) = tmdb(
            200,
            r#"{"name":"Other","poster_path":"/o.jpg","first_air_date":"2001-01-01"},{"name":"Sintel","poster_path":"/s.jpg","first_air_date":"2011-01-01"}"#,
        )
        .await;
        let mut posters = PosterSearch::load(Some("a.b.c".into()), None).await;
        posters.api = api.into();
        let found = posters
            .find(&engine, &wanted, Lang::Fr)
            .await
            .expect("found");
        let titles: Vec<&str> = found.iter().map(|p| p.title.as_str()).collect();
        assert_eq!(
            titles,
            ["Sintel", "Other"],
            "the year asked for comes first"
        );
        let asked = asked.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(asked.len(), 2, "with the year, then without");
        for head in &asked {
            assert!(
                head.starts_with("GET /3/search/tv?query=Sintel&language=fr-FR&"),
                "{head}"
            );
            assert!(
                head.to_ascii_lowercase()
                    .contains("authorization: bearer a.b.c"),
                "{head}"
            );
        }

        for (status, text) in [(401, REFUSED), (429, BUSY), (500, FAILED), (200, NOTHING)] {
            posters.api = tmdb(status, "").await.0.into();
            assert_eq!(posters.find(&engine, &wanted, Lang::En).await, Err(text));
        }
        let nothing = Wanted::of(&Fields::default(), "", 2026);
        assert_eq!(
            posters.find(&engine, &nothing, Lang::En).await,
            Err(NO_TITLE)
        );
        let off = PosterSearch::load(None, None).await;
        assert_eq!(off.find(&engine, &wanted, Lang::En).await, Err(NO_KEY));
        engine.shutdown().await;
    }

    /// A saved key outlives a restart; one given at launch wins over it.
    #[tokio::test]
    async fn keys_are_kept_and_a_launch_key_wins() {
        let store: Arc<dyn MetaStore> = Arc::new(seedpipe_engine::MemStore::default());
        let load = |launch: Option<&str>| {
            PosterSearch::load(launch.map(str::to_owned), Some(store.clone()))
        };
        let posters = load(None).await;
        assert!(!posters.enabled());
        posters.save(Some(KEY.into())).await.expect("saved");
        assert!(posters.enabled());
        assert_eq!(load(None).await.key().as_deref(), Some(KEY));
        let launched = load(Some("a.b.c")).await;
        assert_eq!(
            (launched.key().as_deref(), launched.fixed),
            (Some("a.b.c"), true)
        );
        posters.save(None).await.expect("removed");
        assert!(!posters.enabled() && !load(None).await.enabled());
    }

    /// The TV app's search: by the saved details, with every outcome a client
    /// can tell apart, and never with the key.
    #[tokio::test]
    async fn the_api_searches_for_a_torrent() {
        use tower::ServiceExt;
        let engine = Engine::start(seedpipe_engine::EngineConfig {
            // The stand-in is on loopback.
            fetch_private: true,
            ..seedpipe_engine::EngineConfig::default()
        })
        .await;
        let mut torrent = b"d4:infod6:lengthi1048576e4:name20:Sintel.2010.720p.mkv12:piece lengthi262144e6:pieces80:".to_vec();
        torrent.extend_from_slice(&[7; 80]);
        torrent.extend_from_slice(b"ee");
        let meta = seedpipe_engine::Meta::from_torrent(&torrent).expect("valid torrent");
        let entry = engine
            .add(meta, seedpipe_engine::AddOptions::default())
            .expect("added");
        engine
            .edit_details(entry.info_hash(), |details| {
                details.category = seedpipe_engine::TorrentCategory::Movie;
                details.title = Some("Синтел".to_owned());
            })
            .await
            .expect("edited");
        let ih = entry.info_hash().as_string();
        let ask = |posters: PosterSearch, ih: &str, token: &str| {
            let router = with_posters_api(
                Router::new(),
                engine.clone(),
                Arc::new(crate::TokenAuth::new("secret")),
                posters,
            )
            .layer(axum::middleware::from_fn(crate::i18n::localize_problems));
            let request = axum::http::Request::get(format!("/api/v1/torrents/{ih}/posters"))
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::ACCEPT_LANGUAGE, "ru")
                .body(axum::body::Body::empty())
                .expect("request");
            async move {
                let response = router.oneshot(request).await.expect("infallible");
                let (parts, body) = response.into_parts();
                let body = axum::body::to_bytes(body, 1 << 20).await.expect("body");
                let json: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
                assert!(!json.to_string().contains(KEY), "{json}");
                (parts.status.as_u16(), parts.headers, json)
            }
        };
        let (api, asked) = tmdb(
            200,
            r#"{"title":"Синтел","poster_path":"/s.jpg","release_date":"2010-09-27"},{"title":"Other","poster_path":"/o.jpg"}"#,
        )
        .await;
        let (status, headers, json) = ask(asking(api).await, &ih, "secret").await;
        assert_eq!(status, 200);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            json,
            serde_json::json!([
                {
                    "title": "Синтел",
                    "year": 2010,
                    "suggested_title": "Синтел (2010)",
                    "poster_url": "https://image.tmdb.org/t/p/w500/s.jpg",
                    "thumbnail_url": "https://image.tmdb.org/t/p/w342/s.jpg",
                },
                {
                    "title": "Other",
                    "suggested_title": "Other",
                    "poster_url": "https://image.tmdb.org/t/p/w500/o.jpg",
                    "thumbnail_url": "https://image.tmdb.org/t/p/w342/o.jpg",
                },
            ])
        );
        let first = asked.lock().unwrap_or_else(PoisonError::into_inner)[0].clone();
        assert!(
            first.starts_with(
                "GET /3/search/movie?query=%D0%A1%D0%B8%D0%BD%D1%82%D0%B5%D0%BB&language=ru-RU&"
            ),
            "the saved title and category, in the client's language: {first}"
        );

        let (status, _, json) = ask(asking(tmdb(200, "").await.0).await, &ih, "secret").await;
        assert_eq!((status, json), (200, serde_json::json!([])));
        let off = PosterSearch::load(None, None).await;
        for (posters, status, kind) in [
            (off, 409, "poster-search-off"),
            (asking(tmdb(401, "").await.0).await, 502, "tmdb-failed"),
            (asking(tmdb(429, "").await.0).await, 503, "tmdb-busy"),
            (asking(tmdb(500, "").await.0).await, 502, "tmdb-failed"),
        ] {
            let (got, headers, json) = ask(posters, &ih, "secret").await;
            assert_eq!(got, status, "{json}");
            assert_eq!(json["type"], format!("urn:seedpipe:problem:{kind}"));
            let detail = json["detail"].as_str().unwrap_or_default();
            assert!(detail.contains("TMDB"), "{json}");
            assert!(
                detail.chars().any(|c| ('а'..='я').contains(&c)),
                "not in Russian: {json}"
            );
            assert_eq!(headers.contains_key(header::RETRY_AFTER), status == 503);
        }
        let on = asking(tmdb(200, "").await.0).await;
        assert_eq!(ask(on.clone(), &"0".repeat(40), "secret").await.0, 404);
        assert_eq!(ask(on, &ih, "wrong").await.0, 401);
        engine.shutdown().await;
    }
}
