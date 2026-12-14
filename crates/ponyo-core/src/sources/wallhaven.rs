//! wallhaven 源（对齐 C# WallhavenClient.SearchAsync + RewriteWith）。
use super::{FetchRequest, Http, WallpaperSource};
use crate::model::WallpaperItem;
use crate::net::chain::{Chain, Link};
use crate::net::proxy::ProxySpec;
use serde::Deserialize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 把 wallhaven 地址改写到反代（与 C# RewriteWith 一致）。
pub fn rewrite_with(url: &str, mirror: &str) -> String {
    let m = mirror.trim_end_matches('/');
    if let Some(r) = url.strip_prefix("https://th.wallhaven.cc/") { return format!("{m}/th/{r}"); }
    if let Some(r) = url.strip_prefix("https://w.wallhaven.cc/") { return format!("{m}/w/{r}"); }
    if let Some(r) = url.strip_prefix("https://wallhaven.cc/") { return format!("{m}/{r}"); }
    url.to_string()
}

fn enc(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }

#[derive(Debug, Clone, Default)]
pub struct WhQuery { pub categories: String, pub purity: String, pub sorting: String, pub query: String, pub atleast: String, pub page: u32, pub seed: String, pub api_key: String }

pub fn search_url(q: &WhQuery) -> String {
    let mut v = vec![format!("categories={}", q.categories), format!("purity={}", q.purity), format!("sorting={}", q.sorting), "order=desc".into(), format!("page={}", q.page.max(1))];
    if !q.atleast.trim().is_empty() { v.push(format!("atleast={}", q.atleast)); }
    if !q.query.trim().is_empty() { v.push(format!("q={}", enc(&q.query))); }
    if !q.seed.trim().is_empty() { v.push(format!("seed={}", enc(&q.seed))); }
    if !q.api_key.is_empty() { v.push(format!("apikey={}", enc(&q.api_key))); }
    format!("https://wallhaven.cc/api/v1/search?{}", v.join("&"))
}

#[derive(Deserialize)] struct Resp { data: Option<Vec<Item>> }
#[derive(Deserialize)] struct Item { id: Option<String>, url: Option<String>, path: Option<String>, thumbs: Option<Thumbs>, resolution: Option<String>, category: Option<String>, purity: Option<String>, #[serde(default)] file_size: i64 }
#[derive(Deserialize)] struct Thumbs { small: Option<String> }

pub fn parse(json: &str) -> Result<Vec<WallpaperItem>, String> {
    let r: Resp = serde_json::from_str(json).map_err(|e| format!("wallhaven JSON: {e}"))?;
    Ok(r.data.unwrap_or_default().into_iter().map(|d| WallpaperItem {
        source_key: "wallhaven".into(), id: d.id.unwrap_or_default(), path: d.path.unwrap_or_default(),
        thumb: d.thumbs.and_then(|t| t.small).unwrap_or_default(), resolution: d.resolution.unwrap_or_default(),
        category: d.category.unwrap_or_default(), purity: d.purity.unwrap_or_else(|| "sfw".into()), file_size: d.file_size,
        page_url: d.url.unwrap_or_default(), landscape: true, ..Default::default()
    }).collect())
}

pub struct Wallhaven { pub chain: Arc<Chain>, pub api_key: String, last: Mutex<Option<Instant>> }

impl Wallhaven {
    pub fn new(chain: Arc<Chain>, api_key: String) -> Self { Self { chain, api_key, last: Mutex::new(None) } }
    /// 串行限流：两次请求间隔 ≥1.5s。
    fn throttle(&self) {
        let mut g = self.last.lock().unwrap();
        if let Some(t) = *g { let e = t.elapsed(); if e < Duration::from_millis(1500) { std::thread::sleep(Duration::from_millis(1500) - e); } }
        *g = Some(Instant::now());
    }
    /// 按当前链路决定请求地址与请求方式：反代改写 URL，代理走对应客户端，直连原样请求。
    pub fn prepare(link: &Link, raw: &str) -> Option<(String, Option<ProxySpec>)> {
        match link {
            Link::Direct => Some((raw.to_string(), None)),
            Link::DefaultMirror { url, .. } | Link::Mirror(url) => Some((rewrite_with(raw, url), None)),
            Link::Proxy(p) => Some((raw.to_string(), Some(p.clone()))),
        }
    }
}

/// 甩掉 URL 里的账号密码与查询参数，避免日志泄露。
fn safe_url(url: &str) -> String {
    let no_query = url.split('?').next().unwrap_or(url);
    match (no_query.find("://"), no_query.rfind('@')) {
        (Some(s), Some(a)) if a > s + 3 => format!("{}{}", &no_query[..s + 3], &no_query[a + 1..]),
        _ => no_query.to_string(),
    }
}

fn proxy_error(p: &ProxySpec, e: &str) -> String {
    format!("代理 {} 失败：{e}", safe_url(&p.url))
}

fn redact(e: &str, url: &str, label: &str) -> String {
    e.replace(url, label)
}

impl WallpaperSource for Wallhaven {
    fn key(&self) -> &'static str { "wallhaven" }
    fn display_name(&self) -> &'static str { "Wallhaven" }
    fn supported_channels(&self) -> Vec<(String, String)> { crate::channels::ALL.iter().map(|c| (c.key.to_string(), c.name.to_string())).collect() }
    fn fetch(&self, http: &dyn Http, req: &FetchRequest) -> Result<Vec<WallpaperItem>, String> {
        let key = if req.local_channel_id.is_empty() { &req.channel_key } else { &req.local_channel_id };
        let ch = crate::channels::find(key);
        let nsfw = key == "nsfw";
        let q = WhQuery {
            categories: if nsfw { "111".into() } else { ch.map(|c| c.category).unwrap_or("111").into() },
            purity: if nsfw { "111".into() } else { "100".into() },
            sorting: if req.sorting.trim().is_empty() { "toplist".into() } else { req.sorting.clone() },
            query: ch.map(|c| c.query).unwrap_or("").into(), atleast: req.resolution.clone(), page: req.page, api_key: self.api_key.clone(), ..Default::default()
        };
        let raw = search_url(&q);
        let mut last_err = String::from("no link");
        for _ in 0..self.chain.len().max(1).min(4) {
            let used = self.chain.current();
            let Some((url, proxy)) = Self::prepare(&used, &raw) else { self.chain.fail(&used); continue };
            self.throttle();
            let body = match proxy {
                Some(p) => http.get_string_via(&p, &url).map_err(|e| proxy_error(&p, &safe_url(&e))),
                None => http.get_string(&url),
            };
            match body.and_then(|s| parse(&s)) {
                Ok(v) => { self.chain.succeed(&used); return Ok(v); }
                Err(e) => {
                    last_err = match &used {
                        Link::Proxy(_) => e.clone(),
                        Link::DefaultMirror { .. } => format!("{}: {}", used.display(), redact(&e, &url, &used.display())),
                        _ => format!("{}: {e}", used.display()),
                    };
                    self.chain.fail(&used);
                }
            }
        }
        Err(format!("wallhaven 全链路失败（{last_err}）"))
    }
}

/// 设置页「当前链路」摘要：默认反代只显示代称，绝不暴露地址。
pub fn chain_summary(chain: &Chain) -> String {
    let l = chain.current();
    match l {
        Link::Direct => "直连".into(),
        Link::DefaultMirror { .. } => l.display(),
        Link::Mirror(u) => format!("自定义反代：{u}"),
        Link::Proxy(p) => format!("代理：{}", safe_url(&p.url)),
    }
}

/// 用一次轻量搜索请求实测当前链路延迟（毫秒）；不可达返回 Err。
pub fn measure_latency(http: &dyn Http, link: &Link) -> Result<u64, String> {
    let raw = "https://wallhaven.cc/api/v1/search?q=cat&purity=100&page=1";
    let (url, proxy) = Wallhaven::prepare(link, raw).ok_or_else(|| "链路不可用".to_string())?;
    let t = Instant::now();
    let r = match proxy {
        Some(p) => http.get_string_via(&p, &url),
        None => http.get_string(&url),
    };
    match r {
        Ok(_) => Ok(t.elapsed().as_millis() as u64),
        Err(e) => Err(format!("不可达：{}", safe_url(&e))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn rewrite() {
        assert_eq!(rewrite_with("https://th.wallhaven.cc/small/ab/abcd.jpg", "https://m.x/"), "https://m.x/th/small/ab/abcd.jpg");
        assert_eq!(rewrite_with("https://w.wallhaven.cc/full/ab/a.jpg", "https://m.x"), "https://m.x/w/full/ab/a.jpg");
        assert_eq!(rewrite_with("https://wallhaven.cc/api/v1/search?q=1", "https://m.x"), "https://m.x/api/v1/search?q=1");
        assert_eq!(rewrite_with("https://other/x", "https://m.x"), "https://other/x");
    }
    #[test] fn url_and_parse() {
        let u = search_url(&WhQuery { categories: "100".into(), purity: "100".into(), sorting: "toplist".into(), query: "+sea +beach".into(), atleast: "2560x1440".into(), page: 2, ..Default::default() });
        assert_eq!(u, "https://wallhaven.cc/api/v1/search?categories=100&purity=100&sorting=toplist&order=desc&page=2&atleast=2560x1440&q=%2Bsea%20%2Bbeach");
        let u = search_url(&WhQuery { categories: "100".into(), purity: "100".into(), sorting: "random".into(), page: 1, ..Default::default() });
        assert!(u.contains("sorting=random"));
        let v = parse(r#"{"data":[{"id":"ab12","url":"https://wallhaven.cc/w/ab12","path":"https://w.wallhaven.cc/full/ab/wallhaven-ab12.jpg","thumbs":{"small":"https://th.wallhaven.cc/small/ab/ab12.jpg"},"resolution":"3840x2160","category":"general","purity":"sfw","file_size":123}]}"#).unwrap();
        assert_eq!(v[0].store_id(), "ab12");
        assert_eq!(v[0].file_size, 123);
    }

    #[test] fn prepare_routes_proxy_and_mirror() {
        let raw = "https://wallhaven.cc/api/v1/search?q=1";
        let (u, p) = Wallhaven::prepare(&Link::Direct, raw).unwrap();
        assert_eq!(u, raw);
        assert!(p.is_none());

        let (u, p) = Wallhaven::prepare(&Link::Mirror("https://my.mirror".into()), raw).unwrap();
        assert_eq!(u, "https://my.mirror/api/v1/search?q=1");
        assert!(p.is_none());

        let spec = crate::net::proxy::parse("socks5://u:pw@127.0.0.1:7890", None, None).unwrap();
        let (u, p) = Wallhaven::prepare(&Link::Proxy(spec.clone()), raw).unwrap();
        assert_eq!(u, raw);
        assert_eq!(p.as_ref(), Some(&spec));
    }

    #[test] fn proxy_error_hides_credentials_and_query() {
        let spec = crate::net::proxy::parse("http://alice:%40secret@proxy.local:8080", None, None).unwrap();
        let msg = proxy_error(&spec, "connect failed");
        assert_eq!(msg, "代理 http://proxy.local:8080 失败：connect failed");
        assert!(!msg.contains("alice") && !msg.contains("secret"));
    }
}
