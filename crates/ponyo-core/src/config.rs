//! 配置（与 C# config.json 兼容）+ 迁移链（对齐 AppConfig.Load / SourceRegistry.NormalizeEnabled）。
use crate::channels;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const ALL_SOURCES: &[&str] = &["wallhaven", "qh360", "wallpapercave", "github"];
pub const DEFAULT_ENABLED: &[&str] = &["qh360", "wallpapercave", "github"];
pub const SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AppConfig {
    pub schema_version: u32,
    pub interval_minutes: u32,
    pub rotation_enabled: bool,
    pub resolution: String,
    pub sorting: String,
    pub fill_mode: String,
    pub monitors: String,
    pub target_monitors: Vec<String>,
    pub rotation_channels: Option<Vec<String>>,
    pub rotation_categories: Option<Vec<String>>,
    pub enabled_sources: Option<Vec<String>>,
    /// 壁纸源优先级顺序（拖动排序结果）；空 = 默认顺序。
    pub source_order: Option<Vec<String>>,
    /// 设置窗口上次位置 [x, y]（原生多视口）。
    pub settings_pos: Option<[f32; 2]>,
    pub browse_source: String,
    pub preferred_chain: String,
    pub start_minimized: bool,
    pub cache_limit_mb: u32,
    pub prefetch_minutes: u32,
    pub theme: i32,
    pub proxy_url: String,
    pub proxy_urls: Option<Vec<String>>,
    pub cf_proxy_url: String,
    pub cf_proxy_urls: Option<Vec<String>>,
    pub proxied_hosts: Option<Vec<String>>,
    pub proxy_user: String,
    #[serde(alias = "ProxyPass", alias = "proxy_pass")]
    pub proxy_password: String,
    pub manual_proxy: String,
    pub manual_proxy_locked: bool,
    pub sub: String,
    pub cache_dir_path: String,
    pub api_key: String,
    pub show_nsfw: bool,
    pub hidden_query: String,
    pub hidden_password_hash: String,
    /// 未知/废弃字段原样保留，回退 C# 版不丢配置。
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: 0, interval_minutes: 60, rotation_enabled: true,
            resolution: "2560x1440".into(), sorting: "random".into(), fill_mode: "fill".into(),
            monitors: "all".into(), target_monitors: vec![],
            rotation_channels: None, rotation_categories: None, enabled_sources: None,
            source_order: None, settings_pos: None,
            browse_source: String::new(), preferred_chain: String::new(), start_minimized: true,
            cache_limit_mb: 2048, prefetch_minutes: 10, theme: 0, proxy_url: String::new(),
            proxy_urls: None, cf_proxy_url: String::new(), cf_proxy_urls: None, proxied_hosts: None,
            proxy_user: String::new(), proxy_password: String::new(), manual_proxy: String::new(),
            manual_proxy_locked: false, sub: String::new(), cache_dir_path: String::new(),
            api_key: String::new(), show_nsfw: false, hidden_query: String::new(),
            hidden_password_hash: String::new(), extra: Default::default(),
        }
    }
}

const DROPPED: &[&str] = &["ProxySourceUrls", "ProxySourceFails", "PublicProxyUrls", "PublicProxyUpdatedAt",
    "ProxyScanMode", "HostsSourceUrls", "HostsSites", "HostsAccelUrls", "HostsSourceUrl"];

impl AppConfig {
    pub fn from_json(text: &str) -> Self {
        let t = text.trim_start_matches('\u{feff}');
        let mut c: AppConfig = serde_json::from_str(t).unwrap_or_default();
        c.migrate();
        c
    }

    /// 加载；首次从 C# 版迁移时先备份为 config.json.cs-backup。
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(t) => {
                let c = Self::from_json(&t);
                let was_cs = serde_json::from_str::<serde_json::Value>(t.trim_start_matches('\u{feff}')).ok()
                    .and_then(|v| v.get("SchemaVersion").and_then(|x| x.as_u64())).unwrap_or(0) < SCHEMA_VERSION as u64;
                if was_cs { let _ = std::fs::write(path.with_extension("json.cs-backup"), &t); c.save(path); }
                c
            }
            Err(_) => { let mut c = Self::default(); c.migrate(); c }
        }
    }

    pub fn save(&self, path: &Path) {
        if let Ok(s) = serde_json::to_string_pretty(self) { let _ = crate::paths::write_atomic(path, s.as_bytes()); }
    }

    /// 迁移链：顺序与 C# 一致。幂等。
    pub fn migrate(&mut self) {
        // 1. 轮换频道：旧分类码展开；空则全选
        if self.rotation_channels.as_ref().map_or(true, |v| v.is_empty()) {
            let mut ex = Vec::new();
            for code in self.rotation_categories.clone().unwrap_or_default() {
                if code == "nsfw" { ex.push("nsfw".to_string()) } else { ex.extend(channels::keys_of_category(&code).into_iter().map(String::from)) }
            }
            if ex.is_empty() { ex = channels::ALL.iter().map(|c| c.key.to_string()).collect(); }
            self.rotation_channels = Some(ex);
        }
        self.rotation_categories = None;
        // 2. BrowseSource → 只勾这一个源
        if !self.browse_source.is_empty() {
            self.enabled_sources = Some(vec![std::mem::take(&mut self.browse_source)]);
        }
        // 3/4. 单值 → 列表
        if self.proxy_urls.as_ref().map_or(true, |v| v.is_empty()) && !self.proxy_url.trim().is_empty() {
            self.proxy_urls = Some(vec![self.proxy_url.trim().to_string()]);
        }
        if self.cf_proxy_urls.as_ref().map_or(true, |v| v.is_empty()) && !self.cf_proxy_url.trim().is_empty() {
            self.cf_proxy_urls = Some(vec![self.cf_proxy_url.trim().to_string()]);
        }
        // 6. 源归一化
        self.enabled_sources = Some(normalize_enabled(self.enabled_sources.as_deref()));
        // 6b. 源排序归一化：保留用户顺序，丢弃未知项，补齐缺失项（按默认顺序）
        self.source_order = Some(normalize_order(self.source_order.as_deref()));
        // 7. 丢弃废弃字段
        for k in DROPPED { self.extra.remove(*k); }
        if self.interval_minutes < 5 { self.interval_minutes = 5 }
        if self.interval_minutes > 1440 { self.interval_minutes = 1440 }
        self.schema_version = SCHEMA_VERSION;
    }

    pub fn enabled(&self) -> Vec<String> { self.enabled_sources.clone().unwrap_or_else(|| normalize_enabled(None)) }
    pub fn order(&self) -> Vec<String> { self.source_order.clone().unwrap_or_else(|| ALL_SOURCES.iter().map(|s| s.to_string()).collect()) }
}

/// 源顺序归一化：保留已知项的原顺序，去掉重复/未知，补齐缺失项。
pub fn normalize_order(keys: Option<&[String]>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for k in keys.unwrap_or_default() {
        let k = k.trim();
        if let Some(known) = ALL_SOURCES.iter().find(|a| a.eq_ignore_ascii_case(k)) {
            if !out.iter().any(|x| x == known) { out.push(known.to_string()); }
        }
    }
    for d in ALL_SOURCES { if !out.iter().any(|x| x == d) { out.push(d.to_string()); } }
    out
}

/// 拖动排序的纯逻辑：把 `from` 移到 `to`，越界或原地移动返回 false。
pub fn move_order(order: &mut Vec<String>, from: usize, to: usize) -> bool {
    if from >= order.len() || to >= order.len() || from == to { return false; }
    let k = order.remove(from);
    order.insert(to, k);
    true
}

/// 对齐 SourceRegistry.NormalizeEnabled。
pub fn normalize_enabled(keys: Option<&[String]>) -> Vec<String> {
    let def = || DEFAULT_ENABLED.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let Some(keys) = keys.filter(|k| !k.is_empty()) else { return def() };
    let known = |k: &str| ALL_SOURCES.iter().any(|a| a.eq_ignore_ascii_case(k));
    let had_removed = keys.iter().any(|k| !known(k));
    let mut kept: Vec<String> = keys.iter().filter(|k| known(k)).cloned().collect();
    if kept.is_empty() { return def(); }
    if had_removed {
        for d in DEFAULT_ENABLED { if !kept.iter().any(|k| k.eq_ignore_ascii_case(d)) { kept.push(d.to_string()); } }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_gets_defaults() {
        let c = AppConfig::from_json("{}");
        assert_eq!(c.enabled(), vec!["qh360", "wallpapercave", "github"]);
        assert_eq!(c.rotation_channels.as_ref().unwrap().len(), channels::ALL.len());
        assert_eq!(c.schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn csharp_migration_chain() {
        let j = r#"{"IntervalMinutes":30,"RotationCategories":["010","nsfw"],"BrowseSource":"qh360",
            "ProxyUrl":" socks5://1.2.3.4:1080 ","CfProxyUrl":"https://m.example","HostsSites":["a"],
            "HiddenPasswordHash":"ABC","SomethingNew":1}"#;
        let c = AppConfig::from_json(j);
        assert_eq!(c.interval_minutes, 30);
        let rc = c.rotation_channels.clone().unwrap();
        assert!(rc.contains(&"anime_girls".to_string()) && rc.contains(&"nsfw".to_string()) && !rc.contains(&"nature_sea".to_string()));
        assert!(c.rotation_categories.is_none());
        assert_eq!(c.enabled(), vec!["qh360"]);
        assert!(c.browse_source.is_empty());
        assert_eq!(c.proxy_urls.unwrap(), vec!["socks5://1.2.3.4:1080"]);
        assert_eq!(c.cf_proxy_urls.unwrap(), vec!["https://m.example"]);
        assert!(!c.extra.contains_key("HostsSites"));
        assert!(c.extra.contains_key("SomethingNew"));
        assert_eq!(c.hidden_password_hash, "ABC");
    }

    #[test]
    fn removed_sources_get_defaults_appended() {
        let v: Vec<String> = ["wallhaven", "bing"].iter().map(|s| s.to_string()).collect();
        assert_eq!(normalize_enabled(Some(&v)), vec!["wallhaven", "qh360", "wallpapercave", "github"]);
        let v2: Vec<String> = ["pexels"].iter().map(|s| s.to_string()).collect();
        assert_eq!(normalize_enabled(Some(&v2)), vec!["qh360", "wallpapercave", "github"]);
        let v3: Vec<String> = ["github"].iter().map(|s| s.to_string()).collect();
        assert_eq!(normalize_enabled(Some(&v3)), vec!["github"]);
    }

    #[test]
    fn source_order_normalized_and_persisted() {
        let c = AppConfig::from_json(r#"{"SourceOrder":["wallhaven","bogus","github","wallhaven"]}"#);
        assert_eq!(c.order(), vec!["wallhaven", "github", "qh360", "wallpapercave"]);
        let s = serde_json::to_string(&c).unwrap();
        let c2 = AppConfig::from_json(&s);
        assert_eq!(c2.order(), c.order());
        assert_eq!(AppConfig::from_json("{}").order(), vec!["wallhaven", "qh360", "wallpapercave", "github"]);
    }

    #[test]
    fn source_order_move_and_roundtrip() {
        let mut v: Vec<String> = ["wallhaven", "qh360", "wallpapercave", "github"].iter().map(|s| s.to_string()).collect();
        assert!(move_order(&mut v, 3, 0));
        assert_eq!(v, vec!["github", "wallhaven", "qh360", "wallpapercave"]);
        assert!(!move_order(&mut v, 2, 2));
        assert!(!move_order(&mut v, 9, 0));
        let mut c = AppConfig::from_json("{}");
        c.source_order = Some(v.clone());
        let s = serde_json::to_string(&c).unwrap();
        assert_eq!(AppConfig::from_json(&s).order(), v);
    }

    #[test]
    fn rotation_channels_roundtrip_keeps_subcategories() {
        let mut c = AppConfig::from_json(r#"{"RotationChannels":["nature_sea","photo_city","fav"]}"#);
        assert_eq!(c.rotation_channels.clone().unwrap(), vec!["nature_sea", "photo_city", "fav"]);
        let s = serde_json::to_string(&c).unwrap();
        c = AppConfig::from_json(&s);
        assert_eq!(c.rotation_channels.unwrap(), vec!["nature_sea", "photo_city", "fav"]);
    }

    #[test]
    fn settings_position_roundtrip() {
        let mut c = AppConfig::from_json("{}");
        c.settings_pos = Some([120.0, 340.0]);
        let s = serde_json::to_string(&c).unwrap();
        assert_eq!(AppConfig::from_json(&s).settings_pos, Some([120.0, 340.0]));
    }

    #[test]
    fn roundtrip_stable() {
        let c = AppConfig::from_json(r#"{"Theme":2,"X":"y"}"#);
        let s = serde_json::to_string(&c).unwrap();
        let c2 = AppConfig::from_json(&s);
        assert_eq!(c2.theme, 2);
        assert_eq!(serde_json::to_string(&c2).unwrap(), s);
    }
}
