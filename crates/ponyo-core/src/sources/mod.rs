//! 壁纸源抽象。Err = 本次失败（调用方跳过）；Ok(vec![]) = 没有更多。
use crate::model::WallpaperItem;
use std::collections::HashMap;
use std::sync::Mutex;
pub mod qh360;
pub mod wallpapercave;
pub mod github;
pub mod wallhaven;

#[derive(Debug, Clone, Default)]
pub struct FetchRequest {
    pub page: u32,
    pub per_page: u32,
    pub channel_key: String,
    pub local_channel_id: String,
    pub group_keys: Vec<String>,
    pub resolution: String,
    pub sorting: String,
}

pub trait WallpaperSource: Send + Sync {
    fn key(&self) -> &'static str;
    fn display_name(&self) -> &'static str;
    fn supported_channels(&self) -> Vec<(String, String)>;
    fn fetch(&self, http: &dyn Http, req: &FetchRequest) -> Result<Vec<WallpaperItem>, String>;
}

/// HTTP 抽象：便于单测注入假响应。
pub trait Http: Send + Sync {
    fn get_string(&self, url: &str) -> Result<String, String>;
    fn get_bytes(&self, url: &str) -> Result<Vec<u8>, String> { self.get_string(url).map(String::into_bytes) }
    /// 走指定代理发请求；默认实现不支持代理（单测假客户端无需关心）。
    fn get_string_via(&self, _spec: &crate::net::proxy::ProxySpec, _url: &str) -> Result<String, String> {
        Err("该 HTTP 客户端不支持代理".into())
    }
}

/// 下载到文件：按候选链路逐条尝试（GitHub 展开 CDN 镜像），原子写入。
pub fn download_to(http: &dyn Http, urls: &[String], dest: &std::path::Path) -> Result<(), String> {
    let mut last = String::from("no url");
    for u in urls {
        for cand in expand_cdn(u) {
            match http.get_bytes(&cand) {
                Ok(b) if b.len() > 1024 && is_image_bytes(&b) => {
                    if let Some(d) = dest.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
                    let r = crate::paths::write_atomic(dest, &b).map_err(|e| e.to_string());
                    if r.is_ok() { remember_mirror(u, &cand); }
                    return r;
                }
                Ok(b) if b.len() <= 1024 => last = format!("{}: too small ({})", display_cand(&cand), b.len()),
                Ok(b) => last = format!("{}: not an image ({} bytes, magic {:02X?})", display_cand(&cand), b.len(), &b[..b.len().min(4)]),
                Err(e) => last = format!("{}: {e}", display_cand(&cand)),
            }
        }
    }
    Err(last)
}

/// 只接受 JPEG / PNG / WebP（以及 GIF 兜底），HTML 错误页不得进缓存。
pub fn is_image_bytes(b: &[u8]) -> bool {
    b.starts_with(&[0xFF, 0xD8, 0xFF])
        || b.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
        || (b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP")
        || b.starts_with(b"GIF8")
}

/// 命中缓存时校验文件头；坏文件删掉重下。
pub fn cached_image_ok(path: &std::path::Path) -> bool {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let mut head = [0u8; 16];
    let n = f.read(&mut head).unwrap_or(0);
    is_image_bytes(&head[..n])
}

fn display_cand(cand: &str) -> String {
    crate::sources::github::mirror_parts(cand).map(|(r, b, p)| format!("{r}@{b}/{p}")).unwrap_or_else(|| cand.to_string())
}

/// 展开 GitHub 系 URL 为候选链路；成功过的镜像排到前面（进程内记忆）。
pub fn expand_cdn(url: &str) -> Vec<String> {
    let mut v = crate::sources::github::cdn_candidates(url);
    if v.len() > 1 {
        let key = crate::sources::github::mirror_parts(url).map(|(r, b, p)| format!("{r}@{b}/{p}")).unwrap_or_else(|| url.to_string());
        if let Some(pref) = MIRROR_PREF.lock().unwrap().get(&key).cloned() {
            if let Some(i) = v.iter().position(|x| x == &pref) { let x = v.remove(i); v.insert(0, x); }
        }
    }
    v
}

static MIRROR_PREF: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, String>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

fn remember_mirror(original: &str, used: &str) {
    let key = crate::sources::github::mirror_parts(original).map(|(r, b, p)| format!("{r}@{b}/{p}")).unwrap_or_else(|| original.to_string());
    MIRROR_PREF.lock().unwrap().insert(key, used.to_string());
}

fn agent(proxy: Option<ureq::Proxy>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(15)))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) PonyoWallpaper/2")
        .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .proxy(proxy)
        .build()
        .into()
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

pub struct UreqHttp { agent: ureq::Agent, proxies: Mutex<HashMap<String, ureq::Agent>> }
impl UreqHttp {
    pub fn new() -> Self {
        Self { agent: agent(None), proxies: Mutex::new(HashMap::new()) }
    }

    pub fn agent(&self) -> &ureq::Agent { &self.agent }

    /// 按代理规格取客户端（同一代理复用 Agent/连接池）。
    pub fn with_proxy(&self, spec: &crate::net::proxy::ProxySpec) -> Result<ureq::Agent, String> {
        if let Some(a) = self.proxies.lock().unwrap().get(&spec.url) {
            return Ok(a.clone());
        }
        let (scheme, host) = spec.url.split_once("://").ok_or_else(|| "无效的代理地址".to_string())?;
        if host.is_empty() || !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https" | "socks4" | "socks4a" | "socks5" | "socks5h") {
            return Err("不支持的代理协议".into());
        }
        let mut url = spec.url.clone();
        if let Some(u) = spec.user.as_deref().filter(|s| !s.is_empty()) {
            let auth = match spec.pass.as_deref() { Some(p) => format!("{}:{}", enc(u), enc(p)), None => enc(u) };
            url = format!("{scheme}://{auth}@{host}");
        }
        let proxy = ureq::Proxy::new(&url).map_err(|_| "无效的代理地址".to_string())?;
        let a = agent(Some(proxy));
        self.proxies.lock().unwrap().insert(spec.url.clone(), a.clone());
        Ok(a)
    }
}
impl Default for UreqHttp { fn default() -> Self { Self::new() } }
impl Http for UreqHttp {
    fn get_string(&self, url: &str) -> Result<String, String> {
        self.agent.get(url).call().map_err(|e| e.to_string())?
            .body_mut().read_to_string().map_err(|e| e.to_string())
    }
    fn get_bytes(&self, url: &str) -> Result<Vec<u8>, String> {
        self.agent.get(url).call().map_err(|e| e.to_string())?
            .body_mut().with_config().limit(64 << 20).read_to_vec().map_err(|e| e.to_string())
    }
    fn get_string_via(&self, spec: &crate::net::proxy::ProxySpec, url: &str) -> Result<String, String> {
        self.with_proxy(spec)?.get(url).call().map_err(|e| e.to_string())?
            .body_mut().read_to_string().map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::proxy::parse;

    #[test]
    fn proxy_http_with_credentials() {
        let h = UreqHttp::new();
        let spec = parse("http://u%40ser:p%3Ass@127.0.0.1:8080", None, None).unwrap();
        let a = h.with_proxy(&spec).unwrap();
        let p = a.config().proxy().expect("proxy configured");
        assert_eq!(p.host(), "127.0.0.1");
        assert_eq!(p.port(), 8080);
        assert_eq!(p.username(), Some("u@ser"));
        assert_eq!(p.password(), Some("p:ss"));
    }

    #[test]
    fn proxy_socks5h_keeps_remote_resolution() {
        let h = UreqHttp::new();
        let spec = parse("socks5://127.0.0.1:7890", None, None).unwrap();
        assert_eq!(spec.url, "socks5h://127.0.0.1:7890");
        let a = h.with_proxy(&spec).unwrap();
        let p = a.config().proxy().expect("proxy configured");
        assert!(!p.resolve_target());
    }

    #[test]
    fn proxy_invalid_url_is_rejected() {
        let h = UreqHttp::new();
        let spec = crate::net::proxy::ProxySpec { url: "nonsense".into(), user: None, pass: None };
        assert!(h.with_proxy(&spec).is_err());
    }

    #[test]
    fn cdn_expand_and_mirror_memory() {
        let raw = "https://raw.githubusercontent.com/o/r/main/dir/a b.jpg";
        let v = expand_cdn(raw);
        assert!(v.len() > 1);
        assert_eq!(v[0], raw);
        remember_mirror(raw, &v[2]);
        let v2 = expand_cdn(raw);
        assert_eq!(v2[0], v[2], "successful mirror is tried first next time");
        assert_eq!(expand_cdn("https://wallpapercave.com/wpt1x/wp1.jpg"), vec!["https://wallpapercave.com/wpt1x/wp1.jpg"]);
    }

    #[test]
    fn image_header_gate_rejects_html() {
        assert!(is_image_bytes(&[0xFF, 0xD8, 0xFF, 0xE0]));
        assert!(is_image_bytes(b"\x89PNG\r\n\x1a\n0000"));
        assert!(is_image_bytes(b"RIFF\0\0\0\0WEBPVP8 "));
        assert!(!is_image_bytes(b"<html><head><title>415</title></head></html>"));
        assert!(!is_image_bytes(b"Source image is too small"));
    }
}
