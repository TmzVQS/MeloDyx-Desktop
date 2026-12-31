//! Paroles (LRCLIB), imports de playlists (Spotify, Deezer, Apple Music, liste) et récap d'écoute.

use crate::model::*;
use crate::youtube;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

const BROWSER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";

fn get(url: &str) -> anyhow::Result<String> {
    let mut r = youtube::AGENT.get(url).header("User-Agent", BROWSER_UA).call()?;
    Ok(r.body_mut().with_config().limit(32 << 20).read_to_string()?)
}

// ───────────── Paroles ─────────────

#[derive(Clone, Debug, Default)]
pub struct Lyrics {
    pub synced: Vec<(i64, String)>,
    pub plain: String,
}

impl Lyrics {
    pub fn is_empty(&self) -> bool { self.synced.is_empty() && self.plain.trim().is_empty() }
    pub fn index_at(&self, ms: i64) -> Option<usize> { self.synced.iter().rposition(|l| l.0 <= ms) }
}

pub fn parse_lrc(lrc: &str) -> Vec<(i64, String)> {
    let re = regex::Regex::new(r"\[(\d+):(\d+)(?:[.:](\d+))?\]").unwrap();
    let mut out = vec![];
    for line in lrc.lines() {
        let caps: Vec<regex::Captures> = re.captures_iter(line).collect();
        let Some(last) = caps.last() else { continue };
        let text = line[last.get(0).unwrap().end()..].trim().to_string();
        for c in &caps {
            let m: i64 = c[1].parse().unwrap_or(0);
            let s: i64 = c[2].parse().unwrap_or(0);
            let f: i64 = c.get(3).map(|x| format!("{:0<3}", x.as_str())[..3].parse().unwrap_or(0)).unwrap_or(0);
            out.push((m * 60_000 + s * 1000 + f, text.clone()));
        }
    }
    out.sort_by_key(|l| l.0);
    out
}

pub fn clean_title(t: &str) -> String {
    let re = regex::Regex::new(r"(?i)\s*[(\[][^)\]]*(edit|remaster|version|video|clip|audio|lyrics?|live|feat|ft\.)[^)\]]*[)\]]").unwrap();
    let t = re.replace_all(t, "");
    let re2 = regex::Regex::new(r"(?i)\s+(feat\.|ft\.|featuring)\s+.*$").unwrap();
    re2.replace(&t, "").trim().to_string()
}

/// Paroles d'un titre (gardées sur le disque pour l'écoute hors ligne).
pub fn lyrics(cache: &Path, title: &str, artist: &str, dur: i64) -> Option<Lyrics> {
    let key = hex::encode(&<sha2::Sha256 as sha2::Digest>::digest(format!("{}|{}", norm(&clean_title(title)), norm(&main_artist(artist))).as_bytes())[..12]);
    let _ = std::fs::create_dir_all(cache);
    let file = cache.join(format!("{key}.json"));
    if let Ok(text) = std::fs::read_to_string(&file) {
        let v: Value = serde_json::from_str(&text).ok()?;
        return Some(Lyrics { synced: parse_lrc(v["synced"].as_str().unwrap_or("")), plain: v["plain"].as_str().unwrap_or("").into() });
    }
    let (t, a) = (clean_title(title), main_artist(artist));
    let enc = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    let mut found: Option<Value> = None;
    if !a.is_empty() && let Ok(text) = get(&format!("https://lrclib.net/api/get?track_name={}&artist_name={}{}", enc(&t), enc(&a), if dur > 0 { format!("&duration={dur}") } else { String::new() })) {
        found = serde_json::from_str(&text).ok();
    }
    if found.as_ref().is_none_or(|v| v["syncedLyrics"].is_null() && v["plainLyrics"].is_null()) {
        let text = get(&format!("https://lrclib.net/api/search?q={}", enc(&format!("{a} {t}")))).ok()?;
        let list: Vec<Value> = serde_json::from_str(&text).ok()?;
        let mut cands: Vec<&Value> = list.iter().filter(|v| dur <= 0 || (v["duration"].as_f64().unwrap_or(0.0) - dur as f64).abs() < 8.0).collect();
        cands.sort_by_key(|v| if v["syncedLyrics"].as_str().is_some_and(|s| !s.is_empty()) { 0 } else { 1 });
        found = cands.first().map(|v| (*v).clone());
    }
    let v = found.unwrap_or(Value::Null);
    let synced = v["syncedLyrics"].as_str().unwrap_or("").to_string();
    let plain = v["plainLyrics"].as_str().unwrap_or("").to_string();
    let _ = std::fs::write(&file, serde_json::json!({"synced": synced, "plain": plain}).to_string());
    Some(Lyrics { synced: parse_lrc(&synced), plain })
}

// ───────────── Imports ─────────────

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SongRef { pub title: String, pub artist: String }

pub struct Imported { pub name: String, pub songs: Vec<SongRef>, pub truncated: bool }

pub fn source_of(link: &str) -> Option<&'static str> {
    let host = link.trim().split("://").nth(1)?.split('/').next()?.to_lowercase();
    let m = |d: &str| host == d || host.ends_with(&format!(".{d}"));
    if m("music.apple.com") { Some("apple") }
    else if m("open.spotify.com") || m("spotify.link") { Some("spotify") }
    else if m("deezer.com") || m("deezer.page.link") || m("link.deezer.com") || m("dzr.page.link") { Some("deezer") }
    else { None }
}

/// Le lien sans ce qui change d'un partage à l'autre (« ?si=… », « /intl-fr/ », « / » final) ; le titre d'un album Apple
/// Music (« ?i=… ») est gardé. Le même lien partagé deux fois donnait deux playlists.
pub fn source_key(link: &str) -> String {
    let t = link.trim();
    if source_of(t).is_none() { return t.to_string() }
    let t = t.split('#').next().unwrap_or(t);
    let (base, query) = t.split_once('?').unwrap_or((t, ""));
    let base = regex::Regex::new(r"(?i)^(https?://[^/]+)/intl-[a-z-]+/").unwrap().replace(base, "$1/").into_owned();
    let base = base.trim_end_matches('/');
    match query.split('&').find(|q| q.starts_with("i=")) { Some(q) => format!("{base}?{q}"), None => base.to_string() }
}

/// L'adresse d'arrivée d'un lien court (spotify.link, link.deezer.com…).
fn final_url(url: &str) -> String {
    use ureq::ResponseExt;
    youtube::AGENT.get(url.trim()).header("User-Agent", BROWSER_UA).call().ok().map(|r| r.get_uri().to_string()).unwrap_or_else(|| url.trim().to_string())
}

fn kind_and_id(url: &str) -> Option<(String, String)> {
    let path = url.split("://").nth(1)?.split_once('/')?.1.split('?').next()?;
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let i = parts.iter().position(|p| ["playlist", "album", "track"].contains(p))?;
    Some((parts[i].to_string(), parts.get(i + 1)?.to_string()))
}

fn script_json(html: &str, marker: &str) -> Option<Value> {
    let start = html.find(marker)?;
    let open = html[start..].find('>')? + start + 1;
    let close = html[open..].find("</script>")? + open;
    serde_json::from_str(&html[open..close]).ok()
}

fn dedupe(v: Vec<SongRef>) -> Vec<SongRef> { let mut s = std::collections::HashSet::new(); v.into_iter().filter(|x| s.insert(x.clone())).collect() }

pub fn from_link(link: &str) -> anyhow::Result<Imported> {
    match source_of(link) {
        Some("spotify") => {
            let url = if link.contains("spotify.link") { final_url(link) } else { link.trim().to_string() };
            let (kind, id) = kind_and_id(&url).ok_or_else(|| anyhow::anyhow!("Lien Spotify illisible"))?;
            let html = get(&format!("https://open.spotify.com/embed/{kind}/{id}"))?;
            let data = script_json(&html, r#"id="__NEXT_DATA__""#).ok_or_else(|| anyhow::anyhow!("Page Spotify illisible"))?;
            let e = &data["props"]["pageProps"]["state"]["data"]["entity"];
            let name = e["name"].as_str().or(e["title"].as_str()).unwrap_or("").to_string();
            let mut songs: Vec<SongRef> = e["trackList"].as_array().map(|a| a.iter().filter_map(|t| Some(SongRef {
                title: t["title"].as_str()?.to_string(), artist: t["subtitle"].as_str().unwrap_or("").replace('\u{a0}', " ").trim().to_string() })).collect()).unwrap_or_default();
            if songs.is_empty() && kind == "track" && !name.is_empty() {
                let artist = e["artists"].as_array().map(|a| a.iter().filter_map(|x| x["name"].as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
                songs.push(SongRef { title: name.clone(), artist });
            }
            anyhow::ensure!(!songs.is_empty(), "Aucun titre trouvé");
            let truncated = kind == "playlist" && songs.len() >= 100;
            Ok(Imported { name: if kind == "track" { String::new() } else { name }, songs: dedupe(songs), truncated })
        }
        Some("deezer") => {
            let url = if link.contains("deezer.com/") && !link.contains("link.deezer") { link.trim().to_string() } else { final_url(link) };
            let (kind, id) = kind_and_id(&url).ok_or_else(|| anyhow::anyhow!("Lien Deezer illisible"))?;
            let api = |p: &str| -> anyhow::Result<Value> { Ok(serde_json::from_str(&get(&format!("https://api.deezer.com{p}"))?)?) };
            let song = |o: &Value| Some(SongRef { title: o["title"].as_str()?.to_string(), artist: o["artist"]["name"].as_str().unwrap_or("").to_string() });
            if kind == "track" { return Ok(Imported { name: String::new(), songs: song(&api(&format!("/track/{id}"))?).into_iter().collect(), truncated: false }) }
            let head = api(&format!("/{kind}/{id}"))?;
            let mut out = vec![];
            let mut next = Some(format!("/{kind}/{id}/tracks?limit=100&index=0"));
            while let Some(n) = next.take() {
                let page = api(&n)?;
                let data = page["data"].as_array().cloned().unwrap_or_default();
                if data.is_empty() || out.len() > 5000 { break }
                out.extend(data.iter().filter_map(song));
                next = page["next"].as_str().and_then(|s| s.strip_prefix("https://api.deezer.com")).map(String::from);
            }
            anyhow::ensure!(!out.is_empty(), "Aucun titre trouvé");
            Ok(Imported { name: head["title"].as_str().unwrap_or("").into(), songs: dedupe(out), truncated: false })
        }
        Some("apple") => {
            anyhow::ensure!(!link.contains("/library/"), "Lien de bibliothèque Apple Music (privé) : partage plutôt la playlist.");
            let html = get(link.trim())?;
            let mut name = regex::Regex::new(r#"<meta property="og:title" content="([^"]*)""#).unwrap().captures(&html).map(|c| c[1].to_string()).unwrap_or_default();
            name = regex::Regex::new(r"(?i)\s+(sur|on|en|auf|su)\s+Apple Music$").unwrap().replace(&name, "").to_string();
            if let Some(i) = name.find(" - ") { name.truncate(i) }
            let mut songs = vec![];
            fn collect(v: &Value, out: &mut Vec<SongRef>) {
                match v {
                    Value::Object(m) => {
                        if let (Some(t), Some(a)) = (m.get("title").and_then(|x| x.as_str()), m.get("artistName").and_then(|x| x.as_str())) && m.contains_key("duration") {
                            out.push(SongRef { title: t.into(), artist: a.into() });
                        }
                        m.values().for_each(|x| collect(x, out));
                    }
                    Value::Array(a) => a.iter().for_each(|x| collect(x, out)),
                    _ => {}
                }
            }
            if let Some(d) = script_json(&html, r#"id="serialized-server-data""#) { collect(&d, &mut songs) }
            anyhow::ensure!(!songs.is_empty(), "Aucun titre trouvé");
            Ok(Imported { name: name.replace("&amp;", "&").replace("&#39;", "'"), songs: dedupe(songs), truncated: false })
        }
        _ => anyhow::bail!("Lien non pris en charge"),
    }
}

/// Une ligne par titre : « Artiste - Titre ».
pub fn from_text(text: &str) -> Vec<SongRef> {
    dedupe(text.lines().filter_map(|l| {
        let l = l.trim().trim_start_matches(['-', '•', '*']).trim();
        if l.is_empty() { return None }
        for sep in [" - ", " – ", " — "] {
            if let Some((a, t)) = l.split_once(sep) { return Some(SongRef { title: t.trim().into(), artist: a.trim().into() }) }
        }
        Some(SongRef { title: l.into(), artist: String::new() })
    }).collect())
}

fn score(nt: &str, na: &str, st: &str, sa: &str) -> (i32, i32) {
    let title = if nt.is_empty() { 2 } else if st == nt { 4 } else if st.len().min(nt.len()) >= 3 && (st.contains(nt) || nt.contains(st)) { 2 } else {
        let a: std::collections::HashSet<&str> = nt.split(' ').filter(|w| w.len() > 1).collect();
        let b: std::collections::HashSet<&str> = st.split(' ').filter(|w| w.len() > 1).collect();
        if !a.is_empty() && a.iter().filter(|w| b.contains(*w)).count() * 10 >= a.len() * 6 { 2 } else { 0 }
    };
    let artist = if !na.is_empty() && !sa.is_empty() && (sa.contains(na) || na.contains(sa)) { 3 } else { 0 };
    (title, artist)
}

/// Version audio (YouTube Music) d'un titre dont la vidéo est bloquée (limite d'âge) : même titre, même
/// artiste, durée proche, autre identifiant. None plutôt qu'un morceau qui ne correspond pas.
pub fn audio_version(s: &Song) -> Option<Song> {
    if s.title.trim().is_empty() { return None }
    let q = [s.artist.as_str(), s.title.as_str()].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" ");
    // Une seconde tentative : un raté réseau passager ne doit pas faire échouer le titre
    let (items, _) = youtube::search(&q, youtube::Filter::Songs).or_else(|_| youtube::search(&q, youtube::Filter::Songs)).ok()?;
    let (nt, na) = (norm(&s.title), norm(&s.artist));
    items.into_iter().filter_map(|i| i.song).take(8)
        .filter(|x| x.id != s.id && (s.dur <= 0 || x.dur <= 0 || (x.dur - s.dur).abs() <= 10))
        .map(|x| { let sc = score(&nt, &na, &norm(&x.title), &norm(&x.artist)); (x, sc) })
        .filter(|(_, sc)| sc.0 >= 2 && sc.1 >= 3).max_by_key(|(_, sc)| sc.0).map(|(x, _)| x)
}

/// Le titre correspondant sur YouTube Music (None = introuvable plutôt qu'un titre sans rapport).
pub fn best_match(r: &SongRef) -> anyhow::Result<Option<Song>> {
    let q = [r.artist.as_str(), r.title.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" ");
    let (items, _) = youtube::search(&q, youtube::Filter::Songs)?;
    let (nt, na) = (norm(&r.title), norm(&r.artist));
    // À égalité, le premier résultat, comme sur l'iPhone : sinon chaque appareil ajoutait sa propre vidéo du même titre
    let mut best: Option<(Song, i32)> = None;
    for s in items.into_iter().filter_map(|i| i.song).take(5) {
        let sc = score(&nt, &na, &norm(&s.title), &norm(&s.artist));
        let total = (sc.0 + sc.1) as i32;
        if sc.0 >= 2 && best.as_ref().is_none_or(|b| total > b.1) { best = Some((s, total)) }
    }
    Ok(best.map(|(s, _)| s))
}

// ───────────── Récap ─────────────

#[derive(Default, Clone)]
pub struct Recap {
    pub listens: usize,
    pub minutes: i64,
    pub days: usize,
    pub tracks: usize,
    pub artists: Vec<(String, usize, i64)>,
    pub titles: Vec<(String, String, usize)>,
    pub hours: [usize; 24],
    pub weekdays: [usize; 7],
    pub months: Vec<(String, usize)>,
    pub streak: usize,
    pub new_artists: Vec<String>,
}

/// Récap depuis `from` (ms) ; mêmes règles que MeloDyx Android (20 min max par écoute, 3 min si inconnue,
/// doublons à moins de 10 s ignorés).
pub fn recap(listens: &[Listen], from: Millis) -> Recap {
    use chrono::{Datelike, TimeZone, Timelike};
    let mut clean: Vec<&Listen> = vec![];
    let mut last: HashMap<&str, i64> = HashMap::new();
    for l in listens {
        if last.get(l.id.as_str()).is_some_and(|p| l.at - p <= 10_000) { last.insert(&l.id, l.at); continue }
        last.insert(&l.id, l.at);
        clean.push(l);
    }
    let mut r = Recap::default();
    let mut artists: HashMap<String, (String, usize, i64)> = HashMap::new();
    let mut titles: HashMap<&str, (String, String, usize)> = HashMap::new();
    let mut days = std::collections::BTreeSet::new();
    let mut first_artist: HashMap<String, (String, i64)> = HashMap::new();
    for l in &clean {
        let a = main_artist(&l.artist);
        let k = norm(&a);
        first_artist.entry(k.clone()).and_modify(|e| if l.at < e.1 { *e = (a.clone(), l.at) }).or_insert((a.clone(), l.at));
        if l.at < from { continue }
        let secs = if l.dur > 0 { l.dur.min(1200) } else { 180 };
        r.listens += 1;
        r.minutes += secs;
        let e = artists.entry(k).or_insert((a, 0, 0));
        e.1 += 1; e.2 += secs;
        titles.entry(&l.id).or_insert((l.title.clone(), l.artist.clone(), 0)).2 += 1;
        if let Some(d) = chrono::Local.timestamp_millis_opt(l.at).single() {
            days.insert(d.date_naive());
            r.hours[d.hour() as usize] += 1;
            r.weekdays[d.weekday().num_days_from_monday() as usize] += 1;
        }
    }
    r.minutes /= 60;
    r.days = days.len();
    r.tracks = titles.len();
    let mut a: Vec<(String, usize, i64)> = artists.values().cloned().map(|(n, c, s)| (n, c, s / 60)).collect();
    // Ordre stable à égalité (sinon la liste change à chaque image, dès que la souris bouge)
    a.sort_by(|x, y| y.1.cmp(&x.1).then(y.2.cmp(&x.2)).then(x.0.cmp(&y.0)));
    r.artists = a.into_iter().take(10).collect();
    let mut t: Vec<(String, String, usize)> = titles.into_values().collect();
    t.sort_by(|x, y| y.2.cmp(&x.2).then(x.0.cmp(&y.0)).then(x.1.cmp(&y.1)));
    r.titles = t.into_iter().take(20).collect();
    let days: Vec<chrono::NaiveDate> = days.into_iter().collect();
    let (mut best, mut run) = (if days.is_empty() { 0 } else { 1 }, 1);
    for w in days.windows(2) { run = if (w[1] - w[0]).num_days() == 1 { run + 1 } else { 1 }; best = best.max(run) }
    r.streak = best;
    if from > 0 {
        let mut n: Vec<(String, i64)> = first_artist.into_values().filter(|(_, at)| *at >= from).collect();
        n.sort_by(|x, y| x.1.cmp(&y.1).then(x.0.cmp(&y.0)));
        r.new_artists = n.into_iter().map(|(n, _)| n).take(15).collect();
    }
    let now = chrono::Local::now();
    for back in (0..12).rev() {
        let m = (now.month0() as i32 - back).rem_euclid(12) as u32;
        let y = now.year() - if (now.month0() as i32 - back) < 0 { 1 } else { 0 };
        let n = clean.iter().filter(|l| chrono::Local.timestamp_millis_opt(l.at).single().is_some_and(|d| d.year() == y && d.month0() == m)).count();
        r.months.push((["janv", "févr", "mars", "avr", "mai", "juin", "juil", "août", "sept", "oct", "nov", "déc"][m as usize].into(), n));
    }
    r
}

#[cfg(test)]
mod version_audio {
    /// En direct (cargo test version_audio -- --ignored) : un clip soumis à une limite d'âge a bien une version
    /// audio distincte (Lloyd, « Dedication To My Ex », refusé sans compte par YouTube).
    #[test]
    #[ignore]
    fn version_audio_du_clip() {
        let clip = crate::model::Song { id: "6kLq3WMV1nU".into(), title: "Dedication To My Ex (Miss That)".into(), artist: "Lloyd".into(), dur: 236, ..Default::default() };
        let alt = super::audio_version(&clip).expect("version audio trouvée");
        println!("{} {} — {} ({} s)", alt.id, alt.title, alt.artist, alt.dur);
        assert_ne!(alt.id, clip.id);
        assert!(alt.artist.to_lowercase().contains("lloyd"));
        let rien = crate::model::Song { id: "x".into(), title: "zzqx titre inexistant 9471".into(), artist: "Personne Du Tout".into(), dur: 200, ..Default::default() };
        assert!(super::audio_version(&rien).is_none());
    }
}
