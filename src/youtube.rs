//! YouTube Music par son API interne (InnerTube) : recherche, pages, radio. Les téléchargements
//! passent par yt-dlp (tools.rs). Même lecture que MeloKit (YouTube/Parsers.swift).

use crate::model::*;
use serde_json::{json, Value};
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind { Song, Video, Album, Artist, Playlist, Mood }

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: Kind,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub thumb: String,
    pub song: Option<Song>,
    pub params: Option<String>,
    pub year: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct Shelf {
    pub title: String,
    pub items: Vec<Item>,
    pub more_id: Option<String>,
    pub more_params: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Page {
    pub title: String,
    pub subtitle: String,
    pub second_subtitle: String,
    pub description: String,
    pub thumb: String,
    pub songs: Vec<Song>,
    pub shelves: Vec<Shelf>,
    pub playlist_id: Option<String>,
    pub artist_id: Option<String>,
    pub artist_name: Option<String>,
    pub year: Option<i64>,
    pub radio_id: Option<String>,
    pub continuation: Option<String>,
}

const WEB_REMIX_VERSION: &str = "1.20251201.01.00";
const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";

/// Un seul client : la connexion à YouTube reste ouverte d'une requête à l'autre (`ureq::post` en rouvre une à chaque fois).
/// Délais fixés : sans eux, une connexion coupée (réveil du Mac, Wi-Fi perdu) laissait la page tourner sans fin.
pub static AGENT: std::sync::LazyLock<ureq::Agent> = std::sync::LazyLock::new(|| {
    let s = std::time::Duration::from_secs;
    ureq::Agent::config_builder().timeout_connect(Some(s(10))).timeout_global(Some(s(30))).build().into()
});
static VISITOR: Mutex<Option<String>> = Mutex::new(None);

fn lang() -> (String, String) {
    let l = std::env::var("LANG").unwrap_or_default();
    let code = l.split(['_', '.']).next().filter(|s| s.len() == 2).unwrap_or("fr").to_string();
    let region = l.split(['_', '.']).nth(1).filter(|s| s.len() == 2).unwrap_or("FR").to_string();
    (code, region)
}

pub fn call(endpoint: &str, mut body: Value) -> anyhow::Result<Value> {
    let (hl, gl) = lang();
    let mut client = json!({"clientName": "WEB_REMIX", "clientVersion": WEB_REMIX_VERSION, "hl": hl, "gl": gl});
    let visitor = VISITOR.lock().unwrap().clone();
    if let Some(v) = &visitor { client["visitorData"] = json!(v) }
    body["context"] = json!({"client": client});
    let payload = serde_json::to_vec(&body)?;
    // YouTube répond parfois 5xx/429 ou coupe la connexion un instant : deux nouvelles tentatives
    let mut attempt = 0;
    let mut resp = loop {
        let mut req = AGENT.post(format!("https://music.youtube.com/youtubei/v1/{endpoint}?prettyPrint=false"))
            .header("Content-Type", "application/json").header("User-Agent", UA)
            .header("Origin", "https://music.youtube.com").header("Referer", "https://music.youtube.com/")
            .header("X-Youtube-Client-Name", "67").header("X-Youtube-Client-Version", WEB_REMIX_VERSION);
        if let Some(v) = &visitor { req = req.header("X-Goog-Visitor-Id", v) }
        match req.send(&payload[..]) {
            Ok(r) => break r,
            Err(ureq::Error::StatusCode(c)) if attempt < 2 && (c >= 500 || c == 429) => {}
            Err(ureq::Error::StatusCode(c)) => anyhow::bail!("YouTube a répondu {c}"),
            Err(e) if attempt < 2 && !matches!(e, ureq::Error::StatusCode(_)) => {}
            Err(e) => return Err(e.into()),
        }
        attempt += 1;
        std::thread::sleep(std::time::Duration::from_millis(600 * attempt));
    };
    let v: Value = serde_json::from_str(&resp.body_mut().with_config().limit(64 << 20).read_to_string()?)?;
    if visitor.is_none() && let Some(vd) = v["responseContext"]["visitorData"].as_str() {
        *VISITOR.lock().unwrap() = Some(vd.to_string());
    }
    Ok(v)
}

// ───────────── Outils de lecture ─────────────

fn text(v: &Value) -> Option<String> {
    if let Some(s) = v["simpleText"].as_str() { return Some(s.to_string()) }
    let runs = v["runs"].as_array()?;
    if runs.is_empty() { return None }
    Some(runs.iter().filter_map(|r| r["text"].as_str()).collect())
}

fn find<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => {
            if let Some(x) = m.get(key) { return Some(x) }
            m.values().find_map(|x| find(x, key))
        }
        Value::Array(a) => a.iter().find_map(|x| find(x, key)),
        _ => None,
    }
}

fn find_all<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            if let Some(x) = m.get(key) { out.push(x) }
            for (k, x) in m { if k != key { find_all(x, key, out) } }
        }
        Value::Array(a) => a.iter().for_each(|x| find_all(x, key, out)),
        _ => {}
    }
}

fn at<'a>(v: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(v, |cur, k| match k.parse::<usize>() { Ok(i) => &cur[i], Err(_) => &cur[k] })
}

pub fn upscale(url: &str) -> String {
    let mut u = if url.starts_with("//") { format!("https:{url}") } else { url.to_string() };
    if let Ok(re) = regex::Regex::new(r"=w\d+-h\d+") { u = re.replace(&u, "=w544-h544").into_owned() }
    u
}

fn thumb(v: &Value) -> String {
    find(v, "thumbnails").and_then(|t| t.as_array()).and_then(|a| a.last()).and_then(|t| t["url"].as_str()).map(upscale).unwrap_or_default()
}

pub fn clean_artist(a: &str) -> String {
    a.trim_end_matches(" - Topic").trim_end_matches("VEVO").trim().to_string()
}

fn year_in(s: &str) -> Option<i64> {
    regex::Regex::new(r"\b(19|20)\d{2}\b").ok()?.find(s).and_then(|m| m.as_str().parse().ok())
}

fn is_label(s: &str) -> bool {
    ["titre", "vidéo", "video", "song", "album", "single", "ep", "artiste", "artist", "playlist", "épisode", "episode", "podcast", "profil", "profile"]
        .contains(&s.to_lowercase().as_str())
}

fn is_count(s: &str) -> bool {
    let l = s.to_lowercase();
    ["vues", "views", "lectures", "plays", "abonnés", "subscribers", "titres"].iter().any(|w| l.ends_with(w)) || l.contains("auditeurs")
}

/// Artistes, album, durée d'une ligne « Artiste • Album • 3:21 ».
fn runs_meta(runs: &[Value]) -> (Vec<(String, String)>, Option<(String, String)>, Option<i64>) {
    let mut artists = vec![];
    let mut album = None;
    let mut dur = None;
    let mut plain = String::new();
    for r in runs {
        let t = r["text"].as_str().unwrap_or("").to_string();
        let b = &r["navigationEndpoint"]["browseEndpoint"];
        let pt = at(b, "browseEndpointContextSupportedConfigs.browseEndpointContextMusicConfig.pageType").as_str().unwrap_or("");
        if let Some(id) = b["browseId"].as_str() {
            if pt == "MUSIC_PAGE_TYPE_ALBUM" || id.starts_with("MPRE") { album = Some((t, id.to_string())); continue }
            if pt.contains("ARTIST") || pt == "MUSIC_PAGE_TYPE_USER_CHANNEL" || id.starts_with("UC") { artists.push((t, id.to_string())); continue }
        }
        if let Some(d) = parse_duration(&t) { dur = Some(d); continue }
        plain.push_str(&t);
    }
    if artists.is_empty() && let Some(name) = plain.split(" • ").map(str::trim).find(|p| !p.is_empty() && !is_label(p) && parse_duration(p).is_none() && !is_count(p)) {
        artists.push((name.to_string(), String::new()));
    }
    (artists, album, dur)
}

fn kind_of(page_type: &str, id: &str) -> Kind {
    match page_type {
        "MUSIC_PAGE_TYPE_ALBUM" | "MUSIC_PAGE_TYPE_AUDIOBOOK" => Kind::Album,
        "MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL" | "MUSIC_PAGE_TYPE_LIBRARY_ARTIST" => Kind::Artist,
        "MUSIC_PAGE_TYPE_PLAYLIST" => Kind::Playlist,
        _ if id.starts_with("MPRE") => Kind::Album,
        _ if id.starts_with("UC") => Kind::Artist,
        _ => Kind::Playlist,
    }
}

fn song_from(id: &str, title: &str, runs: &[Value], dur_fallback: Option<i64>, th: &str, fallback_artist: Option<(&str, &str)>, album: Option<(&str, &str)>) -> Song {
    let (artists, alb, dur) = runs_meta(runs);
    let mut artist = artists.iter().map(|a| a.0.clone()).collect::<Vec<_>>().join(", ");
    let mut artist_id = artists.first().map(|a| a.1.clone()).unwrap_or_default();
    if artist.is_empty() && let Some((a, i)) = fallback_artist { artist = a.to_string(); artist_id = i.to_string(); }
    let (album_name, album_id) = alb.map(|a| (a.0, a.1)).or(album.map(|a| (a.0.to_string(), a.1.to_string()))).unwrap_or_default();
    Song { id: id.to_string(), title: title.to_string(), artist: clean_artist(&artist), dur: dur_fallback.or(dur).unwrap_or(0), thumb: th.to_string(),
           album: album_name, album_id, artist_id }
}

pub fn responsive_item(r: &Value, fallback_artist: Option<(&str, &str)>, fallback_thumb: Option<&str>, album: Option<(&str, &str)>) -> Option<Item> {
    let cols: Vec<&Value> = r["flexColumns"].as_array()?.iter().map(|c| &c["musicResponsiveListItemFlexColumnRenderer"]["text"]).collect();
    let title_col = cols.first()?;
    let title = text(title_col).filter(|t| !t.is_empty())?;
    let mut th = thumb(&r["thumbnail"]);
    if th.is_empty() { th = fallback_thumb.unwrap_or("").to_string() }
    let empty = vec![];
    let sub_runs = cols.get(1).and_then(|c| c["runs"].as_array()).unwrap_or(&empty);
    let subtitle: String = sub_runs.iter().filter_map(|x| x["text"].as_str()).collect();
    let fixed: Option<i64> = r["fixedColumns"].as_array().and_then(|f| f.iter().filter_map(|c| text(&c["musicResponsiveListItemFixedColumnRenderer"]["text"])).find_map(|t| parse_duration(&t)));
    let video_id = at(r, "playlistItemData.videoId").as_str()
        .or_else(|| at(title_col, "runs.0.navigationEndpoint.watchEndpoint.videoId").as_str())
        .or_else(|| find(r, "playNavigationEndpoint").and_then(|p| at(p, "watchEndpoint.videoId").as_str()));
    if let Some(vid) = video_id {
        let ty = find(r, "musicVideoType").and_then(|t| t.as_str()).unwrap_or("");
        let song = song_from(vid, &title, sub_runs, fixed, &th, fallback_artist, album);
        let video = ty == "MUSIC_VIDEO_TYPE_UGC" || (ty == "MUSIC_VIDEO_TYPE_OMV" && song.album.is_empty());
        return Some(Item { kind: if video { Kind::Video } else { Kind::Song }, id: vid.to_string(), title, subtitle, thumb: th, song: Some(song), params: None, year: None });
    }
    let b = &r["navigationEndpoint"]["browseEndpoint"];
    let id = b["browseId"].as_str()?;
    let pt = at(b, "browseEndpointContextSupportedConfigs.browseEndpointContextMusicConfig.pageType").as_str().unwrap_or("");
    Some(Item { kind: kind_of(pt, id), id: id.to_string(), year: year_in(&subtitle), title, subtitle, thumb: th, song: None, params: None })
}

pub fn two_row_item(r: &Value) -> Option<Item> {
    let title = text(&r["title"])?;
    let subtitle = text(&r["subtitle"]).unwrap_or_default();
    let th = thumb(&r["thumbnailRenderer"]);
    let nav = &r["navigationEndpoint"];
    if let Some(vid) = at(nav, "watchEndpoint.videoId").as_str() {
        let ty = at(nav, "watchEndpoint.watchEndpointMusicSupportedConfigs.watchEndpointMusicConfig.musicVideoType").as_str().unwrap_or("");
        let empty = vec![];
        let song = song_from(vid, &title, r["subtitle"]["runs"].as_array().unwrap_or(&empty), None, &th, None, None);
        return Some(Item { kind: if ty == "MUSIC_VIDEO_TYPE_ATV" { Kind::Song } else { Kind::Video }, id: vid.into(), title, subtitle, thumb: th, song: Some(song), params: None, year: None });
    }
    if let Some(id) = at(nav, "browseEndpoint.browseId").as_str() {
        let pt = at(nav, "browseEndpoint.browseEndpointContextSupportedConfigs.browseEndpointContextMusicConfig.pageType").as_str().unwrap_or("");
        return Some(Item { kind: kind_of(pt, id), id: id.into(), year: year_in(&subtitle), title, subtitle, thumb: th, song: None, params: None });
    }
    let pid = at(nav, "watchPlaylistEndpoint.playlistId").as_str()?;
    Some(Item { kind: Kind::Playlist, id: format!("VL{pid}"), title, subtitle, thumb: th, song: None, params: None, year: None })
}

fn panel_video(r: &Value) -> Option<Song> {
    let vid = r["videoId"].as_str()?;
    let title = text(&r["title"])?;
    let empty = vec![];
    let runs = r["longBylineText"]["runs"].as_array().or(r["shortBylineText"]["runs"].as_array()).unwrap_or(&empty);
    let mut s = song_from(vid, &title, runs, text(&r["lengthText"]).and_then(|t| parse_duration(&t)), &thumb(&r["thumbnail"]), None, None);
    if s.artist.is_empty() { s.artist = text(&r["shortBylineText"]).unwrap_or_default() }
    Some(s)
}

pub fn any_item(j: &Value) -> Option<Item> {
    if j.get("musicResponsiveListItemRenderer").is_some() { return responsive_item(&j["musicResponsiveListItemRenderer"], None, None, None) }
    if j.get("musicTwoRowItemRenderer").is_some() { return two_row_item(&j["musicTwoRowItemRenderer"]) }
    if let Some(b) = j.get("musicNavigationButtonRenderer") {
        return Some(Item { kind: Kind::Mood, id: at(b, "clickCommand.browseEndpoint.browseId").as_str()?.into(), title: text(&b["buttonText"])?,
                           subtitle: String::new(), thumb: String::new(), song: None, params: at(b, "clickCommand.browseEndpoint.params").as_str().map(String::from), year: None });
    }
    if let Some(p) = j.get("playlistPanelVideoRenderer") {
        let s = panel_video(p)?;
        return Some(Item { kind: Kind::Song, id: s.id.clone(), title: s.title.clone(), subtitle: s.artist.clone(), thumb: s.thumb.clone(), song: Some(s), params: None, year: None });
    }
    None
}

fn items(list: &Value) -> Vec<Item> {
    list.as_array().map(|a| a.iter().filter_map(any_item).collect()).unwrap_or_default()
}

pub fn shelves(contents: &[Value]) -> Vec<Shelf> {
    contents.iter().filter_map(|s| {
        if let Some(c) = s.get("musicCarouselShelfRenderer") {
            let h = at(c, "header.musicCarouselShelfBasicHeaderRenderer");
            let more = at(h, "moreContentButton.buttonRenderer.navigationEndpoint.browseEndpoint");
            let it = items(&c["contents"]);
            return (!it.is_empty()).then(|| Shelf { title: text(&h["title"]).unwrap_or_default(), items: it, more_id: more["browseId"].as_str().map(String::from), more_params: more["params"].as_str().map(String::from) });
        }
        if let Some(c) = s.get("musicShelfRenderer") {
            let more = at(c, "bottomEndpoint.browseEndpoint");
            let it = items(&c["contents"]);
            return (!it.is_empty()).then(|| Shelf { title: text(&c["title"]).unwrap_or_default(), items: it, more_id: more["browseId"].as_str().map(String::from), more_params: more["params"].as_str().map(String::from) });
        }
        if let Some(g) = s.get("gridRenderer") {
            let it = items(&g["items"]);
            return (!it.is_empty()).then(|| Shelf { title: text(at(g, "header.gridHeaderRenderer.title")).unwrap_or_default(), items: it, ..Default::default() });
        }
        if let Some(p) = s.get("musicPlaylistShelfRenderer") {
            let it = items(&p["contents"]);
            return (!it.is_empty()).then(|| Shelf { items: it, ..Default::default() });
        }
        None
    }).collect()
}

fn dedupe(v: Vec<Item>) -> Vec<Item> {
    let mut seen = std::collections::HashSet::new();
    v.into_iter().filter(|i| seen.insert(i.id.clone())).collect()
}

// ───────────── Requêtes ─────────────

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Filter { Songs, Videos, Albums, Artists, Playlists, All }

impl Filter {
    fn params(self) -> Option<&'static str> {
        match self {
            Filter::Songs => Some("EgWKAQIIAWoKEAkQBRAKEAMQBA=="),
            Filter::Videos => Some("EgWKAQIQAWoKEAkQChAFEAMQBA=="),
            Filter::Albums => Some("EgWKAQIYAWoKEAkQChAFEAMQBA=="),
            Filter::Artists => Some("EgWKAQIgAWoKEAkQChAFEAMQBA=="),
            Filter::Playlists => Some("EgeKAQQoAEABagoQAxAEEAoQCRAF"),
            Filter::All => None,
        }
    }
}

pub fn search(q: &str, filter: Filter) -> anyhow::Result<(Vec<Item>, Option<String>)> {
    let mut body = json!({"query": q});
    if let Some(p) = filter.params() { body["params"] = json!(p) }
    let v = call("search", body)?;
    let mut out = vec![];
    let mut cont = None;
    for s in at(&v, "contents.tabbedSearchResultsRenderer.tabs.0.tabRenderer.content.sectionListRenderer.contents").as_array().cloned().unwrap_or_default() {
        if let Some(sh) = s.get("musicShelfRenderer") {
            out.extend(items(&sh["contents"]));
            if cont.is_none() { cont = at(sh, "continuations.0.nextContinuationData.continuation").as_str().map(String::from) }
        } else if let Some(card) = s.get("musicCardShelfRenderer") {
            out.extend(items(&card["contents"]));
        }
    }
    Ok((dedupe(out), cont))
}

pub fn search_more(c: &str) -> anyhow::Result<(Vec<Item>, Option<String>)> {
    let v = call("search", json!({"continuation": c}))?;
    let sh = at(&v, "continuationContents.musicShelfContinuation");
    Ok((dedupe(items(&sh["contents"])), at(sh, "continuations.0.nextContinuationData.continuation").as_str().map(String::from)))
}

pub fn suggestions(input: &str) -> Vec<String> {
    if input.trim().is_empty() { return vec![] }
    let Ok(v) = call("music/get_search_suggestions", json!({"input": input})) else { return vec![] };
    let mut all = vec![];
    find_all(&v, "searchSuggestionRenderer", &mut all);
    all.into_iter().filter_map(|s| text(&s["suggestion"])).take(8).collect()
}

pub fn browse(id: &str, params: Option<&str>) -> anyhow::Result<Value> {
    let mut body = json!({"browseId": id});
    if let Some(p) = params { body["params"] = json!(p) }
    call("browse", body)
}

/// Page d'album ou de playlist.
pub fn collection(v: &Value) -> Page {
    let mut p = Page::default();
    let h = find(v, "musicResponsiveHeaderRenderer").or_else(|| find(v, "musicDetailHeaderRenderer"));
    if let Some(h) = h {
        p.title = text(&h["title"]).unwrap_or_default();
        p.subtitle = text(&h["subtitle"]).unwrap_or_default();
        p.second_subtitle = text(&h["secondSubtitle"]).unwrap_or_default();
        p.thumb = thumb(&h["thumbnail"]);
        p.description = find(h, "description").and_then(|d| find(d, "description").and_then(text).or_else(|| text(d))).unwrap_or_default();
        p.artist_name = text(&h["straplineTextOne"]);
        p.artist_id = at(&h["straplineTextOne"], "runs.0.navigationEndpoint.browseEndpoint.browseId").as_str().map(String::from);
        p.year = year_in(&p.subtitle);
        p.playlist_id = find(h, "watchPlaylistEndpoint").and_then(|w| w["playlistId"].as_str()).map(String::from);
    }
    if p.playlist_id.is_none() {
        p.playlist_id = at(v, "microformat.microformatDataRenderer.urlCanonical").as_str().and_then(|u| u.split("list=").nth(1)).map(|s| s.split('&').next().unwrap_or(s).to_string());
    }
    let is_album = p.playlist_id.as_deref().is_some_and(|i| i.starts_with("OLAK"));
    let contents = at(v, "contents.twoColumnBrowseResultsRenderer.secondaryContents.sectionListRenderer.contents").as_array().cloned().unwrap_or_default();
    let artist = p.artist_name.clone().unwrap_or_default();
    let artist_id = p.artist_id.clone().unwrap_or_default();
    let (title, th) = (p.title.clone(), p.thumb.clone());
    for s in &contents {
        let mut rows = vec![];
        for key in ["musicShelfRenderer", "musicPlaylistShelfRenderer"] {
            if let Some(a) = s[key]["contents"].as_array() { rows.extend(a.iter().cloned()) }
        }
        for row in rows {
            if let Some(r) = row.get("musicResponsiveListItemRenderer") {
                if let Some(mut song) = responsive_item(r, Some((&artist, &artist_id)), is_album.then_some(th.as_str()), is_album.then_some((title.as_str(), ""))).and_then(|i| i.song) {
                    if is_album && song.thumb.is_empty() { song.thumb = th.clone() }
                    p.songs.push(song);
                }
            } else if let Some(t) = find(&row, "continuationCommand").and_then(|c| c["token"].as_str()) {
                p.continuation = Some(t.to_string());
            }
        }
    }
    p.shelves = shelves(&contents.into_iter().filter(|c| c.get("musicCarouselShelfRenderer").is_some()).collect::<Vec<_>>());
    p
}

pub fn album(id: &str) -> anyhow::Result<Page> {
    Ok(collection(&browse(id, None)?))
}

/// Playlist YouTube complète (toutes ses pages).
pub fn playlist(id: &str) -> anyhow::Result<Page> {
    let bid = if id.starts_with("VL") { id.to_string() } else { format!("VL{id}") };
    let mut p = collection(&browse(&bid, None)?);
    if p.playlist_id.is_none() { p.playlist_id = Some(bid[2..].to_string()) }
    let mut token = p.continuation.take();
    let mut n = 0;
    while let Some(t) = token.take() {
        n += 1;
        if n > 200 || p.songs.len() > 5000 { break }
        let v = call("browse", json!({"continuation": t}))?;
        let mut acts = vec![];
        find_all(&v, "appendContinuationItemsAction", &mut acts);
        let list = acts.first().and_then(|a| a["continuationItems"].as_array().cloned()).unwrap_or_default();
        if list.is_empty() { break }
        for row in list {
            if let Some(r) = row.get("musicResponsiveListItemRenderer") {
                if let Some(s) = responsive_item(r, None, None, None).and_then(|i| i.song) { p.songs.push(s) }
            } else if let Some(t) = find(&row, "continuationCommand").and_then(|c| c["token"].as_str()) {
                token = Some(t.to_string());
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    p.songs.retain(|s| seen.insert(s.id.clone()));
    Ok(p)
}

pub fn artist(id: &str) -> anyhow::Result<Page> {
    let v = browse(id, None)?;
    let h = v["header"].get("musicImmersiveHeaderRenderer").or(v["header"].get("musicVisualHeaderRenderer")).cloned().unwrap_or(Value::Null);
    let mut p = Page {
        title: text(&h["title"]).unwrap_or_default(),
        description: text(&h["description"]).unwrap_or_default(),
        subtitle: text(&h["monthlyListenerCount"]).unwrap_or_default(),
        thumb: thumb(&h["thumbnail"]),
        ..Default::default()
    };
    p.radio_id = at(&h, "startRadioButton.buttonRenderer.navigationEndpoint.watchEndpoint.playlistId").as_str()
        .or(at(&h, "startRadioButton.buttonRenderer.navigationEndpoint.watchPlaylistEndpoint.playlistId").as_str()).map(String::from);
    p.shelves = shelves(at(&v, "contents.singleColumnBrowseResultsRenderer.tabs.0.tabRenderer.content.sectionListRenderer.contents").as_array().map(|a| a.as_slice()).unwrap_or(&[]));
    Ok(p)
}

/// Accueil, humeurs, classements, page d'une humeur, page « Plus ».
pub fn page(id: &str, params: Option<&str>) -> anyhow::Result<Page> {
    let v = browse(id, params)?;
    if id.starts_with("VL") { return Ok(collection(&v)) }
    let mut p = Page { title: find(&v, "musicHeaderRenderer").and_then(|h| text(&h["title"])).unwrap_or_default(), ..Default::default() };
    p.shelves = shelves(at(&v, "contents.singleColumnBrowseResultsRenderer.tabs.0.tabRenderer.content.sectionListRenderer.contents").as_array().map(|a| a.as_slice()).unwrap_or(&[]));
    if p.shelves.is_empty() { return Ok(collection(&v)) }
    Ok(p)
}

/// Radio d'un morceau (« Dans le même esprit ») ou contenu d'une playlist à lire.
pub fn next(video_id: Option<&str>, playlist_id: Option<&str>) -> anyhow::Result<(Vec<Song>, Option<String>)> {
    let mut body = json!({"isAudioOnly": true, "enablePersistentPlaylistPanel": true, "tunerSettingValue": "AUTOMIX_SETTING_NORMAL"});
    if let Some(v) = video_id { body["videoId"] = json!(v) }
    body["playlistId"] = json!(playlist_id.map(String::from).or(video_id.map(|v| format!("RDAMVM{v}"))));
    let v = call("next", body)?;
    let panel = find(&v, "playlistPanelRenderer").cloned().unwrap_or(Value::Null);
    let songs = panel["contents"].as_array().map(|a| a.iter().filter_map(|i| i.get("playlistPanelVideoRenderer").and_then(panel_video)).collect()).unwrap_or_default();
    Ok((songs, at(&panel, "continuations.0.nextRadioContinuationData.continuation").as_str().map(String::from)))
}

/// Ce qu'un lien YouTube désigne.
#[derive(Debug, PartialEq)]
pub enum Link { Video(String), Playlist(String), Album(String), Artist(String) }

pub fn parse_link(text: &str) -> Option<Link> {
    let url = text.split_whitespace().find(|w| w.starts_with("http"))?;
    let (rest, query) = url.split_once('?').unwrap_or((url, ""));
    let host_path = rest.split_once("://")?.1;
    let (host, path) = host_path.split_once('/').map(|(h, p)| (h.to_lowercase(), format!("/{p}"))).unwrap_or((host_path.to_lowercase(), "/".into()));
    if !(host.ends_with("youtube.com") || host == "youtu.be") { return None }
    let q = |k: &str| query.split('&').find_map(|kv| kv.split_once('=').filter(|(a, _)| *a == k).map(|(_, v)| v.to_string()));
    if host == "youtu.be" { return (path.len() > 1).then(|| Link::Video(path[1..].to_string())) }
    if let Some(a) = path.strip_prefix("/browse/MPRE") { return Some(Link::Album(format!("MPRE{a}"))) }
    if let Some(a) = path.strip_prefix("/channel/") { return Some(Link::Artist(a.to_string())) }
    if path == "/playlist" { return q("list").map(Link::Playlist) }
    if let Some(v) = q("v").filter(|v| !v.is_empty()) { return Some(Link::Video(v)) }
    if path.starts_with("/shorts/") || path.starts_with("/embed/") { return path.rsplit('/').next().map(|s| Link::Video(s.to_string())) }
    q("list").map(Link::Playlist)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links() {
        assert_eq!(parse_link("https://music.youtube.com/watch?v=abc&list=RD"), Some(Link::Video("abc".into())));
        assert_eq!(parse_link("https://youtu.be/xyz"), Some(Link::Video("xyz".into())));
        assert_eq!(parse_link("https://www.youtube.com/playlist?list=PL1"), Some(Link::Playlist("PL1".into())));
        assert_eq!(upscale("https://x/a=w60-h60-l90"), "https://x/a=w544-h544-l90");
    }

    #[test]
    #[ignore]
    fn live() {
        let (items, cont) = search("daft punk one more time", Filter::Songs).unwrap();
        let s = items[0].song.clone().unwrap();
        println!("{s:?}");
        assert_eq!(s.artist, "Daft Punk");
        assert!(!s.album_id.is_empty());
        assert!(cont.is_some());
        let a = album("MPREb_uWQeJO6Z53u").unwrap();
        assert_eq!(a.year, Some(2000));
        assert!(!a.songs.is_empty());
        let ar = artist("UCRr1xG_2WIDs18a6cIiCxeA").unwrap();
        assert_eq!(ar.title, "Daft Punk");
        assert!(ar.shelves.len() > 3);
        assert!(!page("FEmusic_home", None).unwrap().shelves.is_empty());
        assert!(next(Some("wU26xVT_vBU"), None).unwrap().0.len() > 10);
        assert!(!suggestions("daft pu").is_empty());
    }
}
