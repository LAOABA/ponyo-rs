//! WallpaperCave 源（对齐 C# WallpaperCaveSource.cs）：搜索专辑 → 专辑页解析，仅横屏。
use super::{FetchRequest, Http, WallpaperSource};
use crate::model::WallpaperItem;
use regex::Regex;
use std::sync::LazyLock;

const BASE: &str = "https://wallpapercave.com";
const PORTRAIT: &[&str] = &["phone", "mobile", "vertical", "tablet", "iphone", "android", "watch", "square", "dual-monitor-vertical", "tall"];
const TERMS: &[(&str, &str)] = &[
    ("nature_landscape", "landscape"), ("nature_sea", "beach"), ("nature_mountain", "mountain"), ("nature_flower", "flowers"),
    ("nature_sunset", "sunset"), ("nature_snow", "snow"), ("photo_city", "city"), ("photo_space", "space"),
    ("photo_minimalism", "minimalist"), ("photo_animals", "animals"), ("photo_cars", "car"), ("people_portrait", "portrait"),
    ("people_fashion", "fashion"), ("people_sports", "sports"), ("people_movies", "movie"), ("people_street", "street"),
    ("people_art", "art"), ("anime_girls", "anime girl"), ("anime_shonen", "shonen"), ("anime_mecha", "mecha"),
    ("anime_games", "game"), ("anime_scenery", "anime landscape"), ("anime_animals", "cute animal"),
];

static ALBUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<a href="(/[a-z0-9\-]+)" title="(\d+) wallpapers in ([^"]+)""#).unwrap());
static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<div class="wallpaper" id="(wp\d+)">"#).unwrap());
static IMG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<img src="(/wp/[A-Za-z0-9]+\.jpg)" width="(\d+)" height="(\d+)" alt="([^"]*)""#).unwrap());

fn term_of(k: &str) -> Option<&'static str> { TERMS.iter().find(|(a, _)| a.eq_ignore_ascii_case(k)).map(|(_, b)| *b) }

fn enc(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }

pub fn parse_albums(html: &str) -> Vec<(String, String)> {
    let mut seen = std::collections::HashSet::new();
    ALBUM.captures_iter(html).filter_map(|c| {
        let slug = c[1].to_string(); let title = c[3].to_string();
        let probe = format!("{slug} {title}").to_lowercase();
        if PORTRAIT.iter().any(|p| probe.contains(p)) || !seen.insert(slug.to_lowercase()) { return None; }
        Some((slug, title))
    }).collect()
}

pub fn parse_album(html: &str, slug: &str, title: &str) -> Vec<WallpaperItem> {
    let marks: Vec<usize> = MARK.find_iter(html).map(|m| m.start()).collect();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (i, &st) in marks.iter().enumerate() {
        let end = marks.get(i + 1).copied().unwrap_or((st + 4000).min(html.len()));
        let Some(block) = html.get(st..end) else { continue };
        let Some(c) = IMG.captures(block) else { continue };
        let rel = &c[1];
        let (w, h): (u32, u32) = (c[2].parse().unwrap_or(0), c[3].parse().unwrap_or(0));
        let id = rel.trim_start_matches("/wp/").trim_end_matches(".jpg").to_string();
        if !seen.insert(id.clone()) { continue; }
        let alt = c[4].trim();
        out.push(WallpaperItem {
            source_key: "wallpapercave".into(), thumb: format!("{BASE}/wpt1x/{id}.jpg"), path: format!("{BASE}{rel}"), id,
            resolution: format!("{w}x{h}"), category: if alt.is_empty() { title.into() } else { alt.into() },
            purity: "sfw".into(), page_url: format!("{BASE}{slug}"), landscape: w > h, ..Default::default()
        });
    }
    out
}

pub struct WallpaperCave;

impl WallpaperSource for WallpaperCave {
    fn key(&self) -> &'static str { "wallpapercave" }
    fn display_name(&self) -> &'static str { "WallpaperCave" }
    fn supported_channels(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = Vec::new();
        for (k, t) in TERMS { if !v.iter().any(|(a, _)| a == t) { v.push((t.to_string(), crate::channels::find(k).map(|c| c.name.to_string()).unwrap_or_else(|| t.to_string()))); } }
        v
    }
    fn fetch(&self, http: &dyn Http, req: &FetchRequest) -> Result<Vec<WallpaperItem>, String> {
        let page = req.page.max(1) as usize;
        let term = if !req.local_channel_id.is_empty() { req.local_channel_id.clone() } else {
            let g = (!req.group_keys.is_empty()).then(|| req.group_keys[(page - 1) % req.group_keys.len()].as_str()).and_then(term_of);
            match g.or_else(|| term_of(&req.channel_key)) { Some(t) => t.to_string(), None => return Ok(vec![]) }
        };
        let albums = parse_albums(&http.get_string(&format!("{BASE}/search?q={}", enc(&term)))?);
        if albums.is_empty() { return Ok(vec![]); }
        let (slug, title) = &albums[(page - 1) % albums.len()];
        let land: Vec<_> = parse_album(&http.get_string(&format!("{BASE}{slug}"))?, slug, title).into_iter().filter(|i| i.landscape).collect();
        let per = req.per_page.clamp(1, 60) as usize;
        let skip = ((page - 1) / albums.len()) * per;
        let slice: Vec<_> = land.iter().skip(skip).take(per).cloned().collect();
        Ok(if slice.is_empty() { land.into_iter().take(per).collect() } else { slice })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const S: &str = r#"<a href="/golden-nature-wallpapers" title="40 wallpapers in Golden Nature"></a><a href="/nature-phone-wallpapers" title="9 wallpapers in Nature Phone"></a><a href="/golden-nature-wallpapers" title="40 wallpapers in Golden Nature"></a>"#;
    const A: &str = r#"<div class="wallpaper" id="wp1"><img src="/wp/wp1.jpg" width="1920" height="1080" alt="Lake"></div><div class="wallpaper" id="wp2"><img src="/wp/wp2.jpg" width="1080" height="1920" alt=""></div>"#;
    #[test] fn albums_skip_portrait_and_dupes() { assert_eq!(parse_albums(S), vec![("/golden-nature-wallpapers".to_string(), "Golden Nature".to_string())]); }
    #[test] fn album_items() {
        let v = parse_album(A, "/x", "T");
        assert_eq!(v.len(), 2);
        assert!(v[0].landscape && !v[1].landscape);
        assert_eq!(v[0].store_id(), "wallpapercave_wp1");
        assert_eq!(v[0].thumb, "https://wallpapercave.com/wpt1x/wp1.jpg");
        assert_eq!(v[1].category, "T");
    }
    struct F; impl Http for F { fn get_string(&self, u: &str) -> Result<String, String> { Ok(if u.contains("search") { S.into() } else { A.into() }) } }
    #[test] fn fetch_landscape_only() {
        let r = WallpaperCave.fetch(&F, &FetchRequest { page: 1, per_page: 24, channel_key: "nature_landscape".into(), ..Default::default() }).unwrap();
        assert_eq!(r.len(), 1);
    }
}
