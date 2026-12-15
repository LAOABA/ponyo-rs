//! 收藏 / 历史 / 缓存（对齐 C# ListStore、HistoryStore、CacheManager）。字段 PascalCase。
use crate::model::WallpaperItem;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct FavRecord { pub id: String, pub source_key: String, pub added_at: String, pub resolution: String, pub page_url: String, pub path: String, pub thumb: String }

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct HistoryRecord { pub id: String, pub applied_at: String, pub channel: String, pub resolution: String, pub purity: String, pub page_url: String, pub local_path: String, pub file_size: i64 }

const MAX_HISTORY: usize = 500;

/// 当前时间 ISO-8601（UTC，无外部依赖）。
pub fn now_iso() -> String {
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (days, sec) = (s.div_euclid(86400), s.rem_euclid(86400));
    let z = days + 719468; let era = z.div_euclid(146097); let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153; let d = doy - (153 * mp + 2) / 5 + 1; let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", sec / 3600, sec % 3600 / 60, sec % 60)
}

impl FavRecord {
    pub fn from_item(it: &WallpaperItem) -> Self { Self { id: it.id.clone(), source_key: if it.source_key.is_empty() { "wallhaven".into() } else { it.source_key.clone() }, added_at: now_iso(), resolution: it.resolution.clone(), page_url: it.page_url.clone(), path: it.path.clone(), thumb: it.thumb.clone() } }
    pub fn store_id(&self) -> String { WallpaperItem { source_key: self.source_key.clone(), id: self.id.clone(), ..Default::default() }.store_id() }
    pub fn to_item(&self) -> WallpaperItem { WallpaperItem { source_key: self.source_key.clone(), id: self.id.clone(), path: self.path.clone(), thumb: self.thumb.clone(), resolution: self.resolution.clone(), page_url: self.page_url.clone(), purity: "sfw".into(), landscape: true, ..Default::default() } }
}

pub fn load_list(p: &Path) -> Vec<FavRecord> {
    std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok()).unwrap_or_default()
}
pub fn save_list(p: &Path, v: &[FavRecord]) -> std::io::Result<()> {
    if let Some(d) = p.parent() { std::fs::create_dir_all(d)?; }
    crate::paths::write_atomic(p, serde_json::to_string_pretty(v).unwrap_or_else(|_| "[]".into()).as_bytes())
}
/// 切换收藏；返回切换后是否已收藏。
pub fn toggle(list: &mut Vec<FavRecord>, it: &WallpaperItem) -> bool {
    let sid = it.store_id();
    if let Some(i) = list.iter().position(|f| f.store_id() == sid) { list.remove(i); false } else { list.push(FavRecord::from_item(it)); true }
}

pub fn load_history(p: &Path) -> Vec<HistoryRecord> {
    std::fs::read_to_string(p).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l.trim_start_matches('\u{feff}')).ok()).collect()
}
/// 追加一条；超过 500 行时截断为最新 500 行（原子重写）。
pub fn history_append(p: &Path, r: &HistoryRecord) -> std::io::Result<()> {
    let mut v = load_history(p);
    v.push(r.clone());
    let start = v.len().saturating_sub(MAX_HISTORY);
    let body: String = v[start..].iter().filter_map(|x| serde_json::to_string(x).ok()).map(|s| s + "\n").collect();
    if let Some(d) = p.parent() { std::fs::create_dir_all(d)?; }
    crate::paths::write_atomic(p, body.as_bytes())
}

/// LRU 淘汰：目录总大小超过 limit 字节时，按修改时间从旧到新删除，跳过 keep 中的文件。返回删除的字节数。
pub fn trim_cache(dir: &Path, limit: u64, keep: &[std::path::PathBuf]) -> u64 {
    let mut files: Vec<(std::time::SystemTime, u64, std::path::PathBuf)> = std::fs::read_dir(dir).into_iter().flatten().flatten()
        .filter_map(|e| { let m = e.metadata().ok()?; m.is_file().then(|| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), e.path())) }).collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort_by_key(|f| f.0);
    let mut freed = 0;
    for (_, len, p) in files { if total <= limit { break; } if keep.contains(&p) { continue; } if std::fs::remove_file(&p).is_ok() { total -= len; freed += len; } }
    freed
}

pub fn dir_size(dir: &Path) -> u64 { std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum() }

/// 收藏记录的候选壁纸：旧记录无直链时按 wallhaven 规则推导，推不出则跳过。
pub fn fav_candidates(list: &[FavRecord]) -> Vec<WallpaperItem> {
    let mut out = Vec::new();
    for rec in list {
        let (src, raw) = split_store_id(&rec.store_id(), &rec.source_key);
        let path = if !rec.path.is_empty() {
            rec.path.clone()
        } else if src == "wallhaven" && raw.len() >= 2 {
            format!("https://w.wallhaven.cc/full/{}/wallhaven-{raw}.jpg", &raw[..2])
        } else {
            continue;
        };
        out.push(WallpaperItem { source_key: src, id: raw, path, thumb: rec.thumb.clone(), resolution: rec.resolution.clone(), page_url: rec.page_url.clone(), purity: "sfw".into(), landscape: true, ..Default::default() });
    }
    out
}

/// 落盘键拆回 (源, 原始 id)：wallhaven 为裸 id，其余为 "源_原始id"。
pub fn split_store_id(store_id: &str, source_key: &str) -> (String, String) {
    let src = if source_key.trim().is_empty() { "wallhaven" } else { source_key.trim() };
    if src == "wallhaven" { return ("wallhaven".into(), store_id.to_string()); }
    let prefix = format!("{src}_");
    match store_id.strip_prefix(&prefix) { Some(rest) => (src.into(), rest.into()), None => (src.into(), store_id.into()) }
}

/// 随机取一张收藏；`avoid` 为上次已用的落盘键，候选中还有别的就不重复它。
pub fn pick_favorite(list: &[FavRecord], avoid: Option<&str>, seed: u64) -> Option<WallpaperItem> {
    let all = fav_candidates(list);
    if all.is_empty() { return None; }
    if all.len() == 1 { return Some(all[0].clone()); }
    let pool: Vec<WallpaperItem> = match avoid {
        Some(a) if all.iter().any(|it| it.store_id() != a) => all.into_iter().filter(|it| it.store_id() != a).collect(),
        _ => all,
    };
    Some(pool[(seed % pool.len() as u64) as usize].clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tmp(n: &str) -> std::path::PathBuf { let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-data").join(format!("ponyo-test-{n}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d }
    #[test] fn iso_format() { let s = now_iso(); assert_eq!(s.len(), 20); assert!(s.starts_with("20") && s.ends_with('Z')); }
    #[test] fn fav_roundtrip_csharp_shape() {
        let d = tmp("fav"); let p = d.join("favorites.json");
        std::fs::write(&p, "\u{feff}[{\"Id\":\"ab12\",\"SourceKey\":\"wallhaven\",\"AddedAt\":\"2026-09-20T10:00:00\",\"Path\":\"https://w/x.jpg\"}]").unwrap();
        let mut v = load_list(&p); assert_eq!(v.len(), 1); assert_eq!(v[0].store_id(), "ab12");
        let it = WallpaperItem { source_key: "qh360".into(), id: "9".into(), ..Default::default() };
        assert!(toggle(&mut v, &it)); assert_eq!(v.len(), 2);
        save_list(&p, &v).unwrap(); assert_eq!(load_list(&p), v);
        assert!(!toggle(&mut v, &it)); assert_eq!(v.len(), 1);
    }
    #[test] fn history_caps_at_500() {
        let d = tmp("hist"); let p = d.join("history.db");
        for i in 0..505 { history_append(&p, &HistoryRecord { id: i.to_string(), ..Default::default() }).unwrap(); }
        let v = load_history(&p); assert_eq!(v.len(), 500); assert_eq!(v[0].id, "5"); assert_eq!(v[499].id, "504");
    }
    #[test] fn lru_trim_keeps_newest_and_pinned() {
        let d = tmp("lru");
        for i in 0..5 { std::fs::write(d.join(format!("{i}.jpg")), vec![0u8; 1000]).unwrap(); std::thread::sleep(std::time::Duration::from_millis(20)); }
        let keep = vec![d.join("0.jpg")];
        let freed = trim_cache(&d, 2500, &keep);
        assert_eq!(freed, 3000);
        assert!(d.join("0.jpg").exists() && d.join("4.jpg").exists() && !d.join("1.jpg").exists());
        assert_eq!(dir_size(&d), 2000);
    }
    #[test] fn pick_favorite_avoids_previous_when_possible() {
        let rec = |id: &str| FavRecord { id: id.into(), source_key: "wallhaven".into(), path: format!("https://w/{id}.jpg"), added_at: String::new(), resolution: String::new(), page_url: String::new(), thumb: String::new() };
        let list = vec![rec("aa1"), rec("bb2"), rec("cc3")];
        let prev = list[0].store_id();
        for seed in 0..20 {
            let picked = pick_favorite(&list, Some(&prev), seed).unwrap();
            assert_ne!(picked.store_id(), prev);
        }
        let one = vec![rec("solo")];
        assert_eq!(pick_favorite(&one, Some("solo"), 7).unwrap().store_id(), "solo");
        assert!(pick_favorite(&[], None, 1).is_none());
    }
}
