//! GitHub 图库源（对齐 C# GitHubWallsSource.cs + CdnMirror.cs）。
use super::{FetchRequest, Http, WallpaperSource};
use crate::model::WallpaperItem;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

const REPOS: &[(&str, &str)] = &[
    ("Tcode-Motion/os-wallpapers", "main"), ("dharmx/walls", "main"), ("Joao2Pereira1/Wallpapers", "main"),
    ("D3Ext/aesthetic-wallpapers", "main"), ("vimlinuz/wall-archive", "main"),
];
const MAX_BLOB: u64 = 1024 * 1024;
const TTL_SECS: u64 = 24 * 3600;

const MAP: &[(&str, &[&str])] = &[
    ("nature_landscape", &["landscape", "nature", "scenery"]), ("nature_sea", &["sea", "ocean", "beach", "water"]),
    ("nature_mountain", &["mountain", "forest"]), ("nature_flower", &["flower", "flowers", "macro"]),
    ("nature_sunset", &["sunset", "sunrise", "sky", "aurora"]), ("nature_snow", &["snow", "winter", "ice"]),
    ("photo_city", &["city", "architecture", "urban"]), ("photo_space", &["space", "galaxy", "star", "cosmic", "sci-fi"]),
    ("photo_minimalism", &["minimal", "abstract", "nord", "centered"]), ("photo_animals", &["animal", "cat", "bird"]),
    ("photo_cars", &["cars", "car", "vehicle"]), ("people_portrait", &["portrait", "people", "girl", "waifu"]),
    ("people_fashion", &["fashion", "model"]), ("people_sports", &["sport", "athlet"]),
    ("people_movies", &["marvel", "movie", "cinema", "film"]), ("people_street", &["street", "urban", "city"]),
    ("people_art", &["art", "abstract", "surreal", "fantasy"]), ("anime_girls", &["anime", "animes", "waifu", "cyberpunk_girl", "girl"]),
    ("anime_shonen", &["anime", "animes", "marvel"]), ("anime_mecha", &["robot", "mecha", "sci-fi", "cyberpunk"]),
    ("anime_games", &["game", "coding", "anime"]), ("anime_scenery", &["anime", "scenery", "aurora", "fantasy"]),
    ("anime_animals", &["anime", "animal", "cat"]),
];

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GhFile { #[serde(rename = "p")] pub path: String, #[serde(rename = "s")] pub size: u64 }
#[derive(Deserialize)] struct Tree { tree: Option<Vec<Entry>> }
#[derive(Deserialize)] struct Entry { path: Option<String>, #[serde(rename = "type")] kind: Option<String>, #[serde(default)] size: u64 }

/// GitHub raw 地址展开为等价多链路（raw → ghproxy → jsDelivr → fastly → gh-proxy）。非 GitHub 原样单条。
pub fn cdn_candidates(url: &str) -> Vec<String> {
    let mut u = url.trim();
    for w in ["https://ghproxy.net/", "https://ghproxy.cc/", "https://gh-proxy.com/", "https://ghfast.top/"] { if let Some(r) = u.strip_prefix(w) { u = r; break; } }
    let Some(rest) = u.strip_prefix("https://raw.githubusercontent.com/") else { return vec![url.to_string()] };
    let p: Vec<&str> = rest.splitn(4, '/').collect();
    if p.len() < 4 || p.iter().any(|s| s.is_empty()) { return vec![url.to_string()]; }
    let (repo, br, path) = (format!("{}/{}", p[0], p[1]), p[2], p[3]);
    let raw = format!("https://raw.githubusercontent.com/{repo}/{br}/{path}");
    let enc: String = path.split('/').map(|s| s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>()).collect::<Vec<_>>().join("/");
    vec![raw.clone(), format!("https://ghproxy.net/{raw}"), format!("https://cdn.jsdelivr.net/gh/{repo}@{br}/{enc}"), format!("https://fastly.jsdelivr.net/gh/{repo}@{br}/{enc}"), format!("https://gh-proxy.com/{raw}")]
}

/// 可镜像的 GitHub raw / jsDelivr 地址解析为 (repo, branch, path)。
pub fn mirror_parts(url: &str) -> Option<(String, String, String)> {
    let mut u = url.trim();
    for w in ["https://ghproxy.net/", "https://ghproxy.cc/", "https://gh-proxy.com/", "https://ghfast.top/"] { if let Some(r) = u.strip_prefix(w) { u = r; break; } }
    if let Some(rest) = u.strip_prefix("https://raw.githubusercontent.com/") {
        let p: Vec<&str> = rest.splitn(4, '/').collect();
        if p.len() == 4 && p.iter().all(|s| !s.is_empty()) { return Some((format!("{}/{}", p[0], p[1]), p[2].into(), p[3].into())); }
    }
    for host in ["https://cdn.jsdelivr.net/gh/", "https://fastly.jsdelivr.net/gh/", "https://gcore.jsdelivr.net/gh/", "https://testingcf.jsdelivr.net/gh/"] {
        if let Some(rest) = u.strip_prefix(host) {
            let at = rest.find('@')?;
            let (repo, tail) = (&rest[..at], &rest[at + 1..]);
            let (br, path) = tail.split_once('/')?;
            if !repo.is_empty() && !br.is_empty() && !path.is_empty() { return Some((repo.into(), br.into(), unescape(path))); }
        }
    }
    None
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) { out.push(v); i += 3; continue; }
        }
        out.push(b[i]); i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn wallhaven_thumb(path: &str) -> Option<String> {
    let name = path.rsplit('/').next()?.to_ascii_lowercase();
    let stem = name.strip_prefix("wallhaven-")?;
    let id = stem.rsplit_once('.').filter(|(_, e)| ["jpg", "jpeg", "png"].contains(e))?.0;
    (id.len() >= 2 && id.chars().all(|c| c.is_ascii_alphanumeric())).then(|| format!("https://th.wallhaven.cc/small/{}/{id}.jpg", &id[..2]))
}

fn stable_hash(s: &str) -> i32 { let mut h: i32 = 17; for c in s.encode_utf16() { h = h.wrapping_mul(31).wrapping_add(c as i32); } h }

pub fn parse_tree(json: &str) -> Result<Vec<GhFile>, String> {
    let t: Tree = serde_json::from_str(json).map_err(|e| format!("github tree: {e}"))?;
    Ok(t.tree.unwrap_or_default().into_iter().filter(|e| e.kind.as_deref().is_some_and(|k| k.eq_ignore_ascii_case("blob")))
        .filter_map(|e| e.path.filter(|p| !p.is_empty()).map(|p| GhFile { path: p, size: e.size })).collect())
}

pub struct GitHub { cache_dir: Option<PathBuf>, mem: Mutex<HashMap<String, Vec<GhFile>>> }

impl GitHub {
    pub fn new(cache_dir: Option<PathBuf>) -> Self { Self { cache_dir, mem: Mutex::new(HashMap::new()) } }
    pub fn preload(&self, repo: &str, files: Vec<GhFile>) { self.mem.lock().unwrap().insert(repo.to_string(), files); }

    fn manifest(&self, http: &dyn Http, repo: &str, br: &str) -> Option<Vec<GhFile>> {
        if let Some(v) = self.mem.lock().unwrap().get(repo) { return Some(v.clone()); }
        let file = self.cache_dir.as_ref().map(|d| d.join(format!("gh2-{}.json", repo.replace('/', "_"))));
        if let Some(f) = &file {
            let fresh = std::fs::metadata(f).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_secs() < TTL_SECS);
            if fresh { if let Some(v) = std::fs::read_to_string(f).ok().and_then(|s| serde_json::from_str::<Vec<GhFile>>(s.trim_start_matches('\u{feff}')).ok()).filter(|v| !v.is_empty()) {
                self.preload(repo, v.clone()); return Some(v);
            } }
        }
        let files = parse_tree(&http.get_string(&format!("https://api.github.com/repos/{repo}/git/trees/{br}?recursive=1")).ok()?).ok()?;
        if !files.is_empty() {
            if let Some(f) = &file { let _ = crate::paths::write_atomic(f, serde_json::to_string(&files).unwrap_or_default().as_bytes()); }
            self.preload(repo, files.clone());
        }
        Some(files)
    }

    fn keywords(req: &FetchRequest) -> Vec<String> {
        if !req.local_channel_id.is_empty() { return vec![req.local_channel_id.clone()]; }
        let get = |k: &str| MAP.iter().find(|(a, _)| a.eq_ignore_ascii_case(k)).map(|(_, v)| *v);
        if let Some(v) = get(&req.channel_key) { return v.iter().map(|s| s.to_string()).collect(); }
        let mut u: Vec<String> = Vec::new();
        for g in &req.group_keys { if let Some(v) = get(g) { for s in v { if !u.iter().any(|x| x.eq_ignore_ascii_case(s)) { u.push(s.to_string()); } } } }
        u
    }
}

impl WallpaperSource for GitHub {
    fn key(&self) -> &'static str { "github" }
    fn display_name(&self) -> &'static str { "GitHub 图库" }
    fn supported_channels(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = Vec::new();
        for (k, kw) in MAP { let id = kw[0].to_string(); let name = crate::channels::find(k).map(|c| c.name.to_string()).unwrap_or_else(|| k.to_string()); if !v.iter().any(|(a, b)| *a == id && *b == name) { v.push((id, name)); } }
        v
    }
    fn fetch(&self, http: &dyn Http, req: &FetchRequest) -> Result<Vec<WallpaperItem>, String> {
        let kws = Self::keywords(req);
        let (mut pool, mut all) = (Vec::new(), Vec::new());
        for (repo, br) in REPOS {
            let Some(files) = self.manifest(http, repo, br) else { continue };
            for f in files.iter().filter(|f| { let l = f.path.to_ascii_lowercase(); l.ends_with(".jpg") || l.ends_with(".jpeg") || l.ends_with(".png") }).take(3000) {
                let dir = f.path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
                let e = (repo.to_string(), br.to_string(), f.path.clone(), dir);
                if f.size <= MAX_BLOB { pool.push(e.clone()); }
                all.push(e);
            }
        }
        if pool.is_empty() { pool = all; }
        if pool.is_empty() { return Err("github: 清单不可用（可能触及 API 限流 60/h）".into()); }
        if !kws.is_empty() {
            pool.retain(|x| { let d = x.3.to_ascii_lowercase(); kws.iter().any(|k| d.contains(&k.to_ascii_lowercase())) });
            if pool.is_empty() { return Ok(vec![]); }
        }
        let seed = "gh";
        pool.sort_by_key(|x| stable_hash(&format!("{}{}{seed}", x.0, x.2)));
        let per = req.per_page.clamp(1, 60) as usize;
        let skip = (req.page.max(1) as usize - 1) * per;
        Ok(pool.into_iter().skip(skip).take(per).map(|(repo, br, path, dir)| {
            let url = format!("https://raw.githubusercontent.com/{repo}/{br}/{path}");
            let wt = wallhaven_thumb(&path);
            WallpaperItem {
                source_key: "github".into(), id: format!("{}/{path}", repo.split('/').nth(1).unwrap_or("")),
                thumb: wt.clone().unwrap_or_else(|| url.clone()), thumb_fallback: if wt.is_some() { url.clone() } else { String::new() },
                path: url, category: dir, purity: "sfw".into(), page_url: format!("https://github.com/{repo}"), landscape: true, ..Default::default()
            }
        }).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn cdn_expands_raw_and_unwraps() {
        let c = cdn_candidates("https://ghproxy.net/https://raw.githubusercontent.com/a/b/main/x y/1.jpg");
        assert_eq!(c.len(), 5);
        assert_eq!(c[0], "https://raw.githubusercontent.com/a/b/main/x y/1.jpg");
        assert_eq!(c[2], "https://cdn.jsdelivr.net/gh/a/b@main/x%20y/1.jpg");
        assert_eq!(cdn_candidates("https://p.qhimg.com/a.jpg"), vec!["https://p.qhimg.com/a.jpg"]);
    }
    #[test] fn mirror_parts_parses_raw_and_jsdelivr() {
        assert_eq!(mirror_parts("https://raw.githubusercontent.com/o/r/main/a b/x.jpg"), Some(("o/r".into(), "main".into(), "a b/x.jpg".into())));
        assert_eq!(mirror_parts("https://fastly.jsdelivr.net/gh/o/r@main/a%20b/x.jpg"), Some(("o/r".into(), "main".into(), "a b/x.jpg".into())));
        assert_eq!(mirror_parts("https://ghproxy.net/https://raw.githubusercontent.com/o/r/main/x.jpg"), Some(("o/r".into(), "main".into(), "x.jpg".into())));
        assert!(mirror_parts("https://wallpapercave.com/wpt1x/wp1.jpg").is_none());
    }
    #[test] fn wh_thumb() {
        assert_eq!(wallhaven_thumb("a/wallhaven-21zryg.png").as_deref(), Some("https://th.wallhaven.cc/small/21/21zryg.jpg"));
        assert!(wallhaven_thumb("a/b.jpg").is_none());
    }
    #[test] fn csharp_stable_hash() { assert_eq!(stable_hash(""), 17); assert_eq!(stable_hash("a"), 17 * 31 + 97); }
    struct No; impl Http for No { fn get_string(&self, _: &str) -> Result<String, String> { Err("offline".into()) } }
    #[test] fn fetch_filters_dir_and_size() {
        let g = GitHub::new(None);
        g.preload("dharmx/walls", vec![GhFile { path: "flowers/wallhaven-ab12.jpg".into(), size: 10 }, GhFile { path: "anime/x.png".into(), size: 10 }, GhFile { path: "flowers/big.jpg".into(), size: 5 << 20 }, GhFile { path: "flowers/a.webp".into(), size: 1 }]);
        let r = g.fetch(&No, &FetchRequest { page: 1, per_page: 10, channel_key: "nature_flower".into(), ..Default::default() }).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].store_id(), "github_walls/flowers/wallhaven-ab12.jpg");
        assert_eq!(r[0].thumb, "https://th.wallhaven.cc/small/ab/ab12.jpg");
        assert!(g.fetch(&No, &FetchRequest { page: 1, per_page: 10, channel_key: "photo_cars".into(), ..Default::default() }).unwrap().is_empty());
    }
}
