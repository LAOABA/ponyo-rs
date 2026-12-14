//! 壁纸源抽象。Err = 本次失败（调用方跳过）；Ok(vec![]) = 没有更多。
use crate::model::WallpaperItem;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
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

/// 清理缓存目录里文件头非图片的残留（旧版本 HTML 错误页等）。返回 (删除数, 保留数)。
/// 只删普通文件、不动子目录；无法读取的按坏文件删除。供启动时调用。
pub fn clean_bad_cache(dir: &std::path::Path) -> (usize, usize) {
    let (mut removed, mut kept) = (0, 0);
    let Ok(rd) = std::fs::read_dir(dir) else { return (0, 0) };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(m) = e.metadata() else { continue };
        if !m.is_file() { continue; }
        // 跳过写入中的临时文件，避免误删正在落盘的内容。
        if p.extension().is_some_and(|x| x == "tmp~") { continue; }
        if cached_image_ok(&p) {
            kept += 1;
        } else if std::fs::remove_file(&p).is_ok() {
            removed += 1;
        }
    }
    (removed, kept)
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
        // 显式清空环境代理：宿主（DS Bot / 其他工具）会往进程里注入需要认证的
        // HTTP_PROXY/HTTPS_PROXY，命中就回 407，导致所有源都拉不下来。
        // 这里只影响网络层，用户自己配置的代理仍走 with_proxy()，语义不变。
        .proxy(proxy)
        .build()
        .into()
}

/// 代理回 407（需要认证）时的判定。宿主注入的代理必然 407，据此回退直连。
fn is_proxy_auth_required(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    e.contains("407") || e.contains("proxy authentication") || e.contains("proxy authorization")
}

/// 代理 407 回退直连的日志路径（由 app 启动时告知；未设置时不写——保证单测零落盘）。
static PROXY_FALLBACK_LOG: OnceLock<std::path::PathBuf> = OnceLock::new();

/// app 启动时调用，指定「代理 407，已回退直连」写进哪个日志文件。
pub fn set_proxy_log_path(path: std::path::PathBuf) {
    let _ = PROXY_FALLBACK_LOG.set(path);
}

/// 记录一次代理 407 回退。只写固定文案，**绝不打印代理 URL 或凭据**。
fn log_proxy_fallback() {
    let Some(path) = PROXY_FALLBACK_LOG.get() else { return };
    write_proxy_fallback_line(path);
}

/// 真正写盘：固定文案「<时间> 代理 407，已回退直连」。抽成独立函数便于单测，
/// 且从构造上保证文案里不含任何代理 URL / 凭据。
fn write_proxy_fallback_line(path: &std::path::Path) {
    if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); }
    let line = format!("{} 代理 407，已回退直连\n", crate::store::now_iso());
    let _ = std::fs::OpenOptions::new().create(true).append(true).open(path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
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
        match self.agent.get(url).call() {
            Ok(mut r) => r.body_mut().read_to_string().map_err(|e| e.to_string()),
            Err(e) => {
                let msg = e.to_string();
                if is_proxy_auth_required(&msg) { log_proxy_fallback(); return direct_string(url); }
                Err(msg)
            }
        }
    }
    fn get_bytes(&self, url: &str) -> Result<Vec<u8>, String> {
        match self.agent.get(url).call() {
            Ok(mut r) => r.body_mut().with_config().limit(64 << 20).read_to_vec().map_err(|e| e.to_string()),
            Err(e) => {
                let msg = e.to_string();
                if is_proxy_auth_required(&msg) { log_proxy_fallback(); return direct_bytes(url); }
                Err(msg)
            }
        }
    }
    fn get_string_via(&self, spec: &crate::net::proxy::ProxySpec, url: &str) -> Result<String, String> {
        let agent = self.with_proxy(spec)?;
        match agent.get(url).call() {
            Ok(mut r) => r.body_mut().read_to_string().map_err(|e| e.to_string()),
            Err(e) => {
                let msg = e.to_string();
                if is_proxy_auth_required(&msg) { log_proxy_fallback(); return direct_string(url); }
                Err(msg)
            }
        }
    }
}

/// 绕开所有代理直连（宿主注入的代理 407 时的兜底）。不缓存失败，避免污染正常链路。
fn direct_agent() -> ureq::Agent {
    agent(None)
}

fn direct_string(url: &str) -> Result<String, String> {
    direct_agent().get(url).call().map_err(|e| e.to_string())?
        .body_mut().read_to_string().map_err(|e| e.to_string())
}

fn direct_bytes(url: &str) -> Result<Vec<u8>, String> {
    direct_agent().get(url).call().map_err(|e| e.to_string())?
        .body_mut().with_config().limit(64 << 20).read_to_vec().map_err(|e| e.to_string())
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
    fn injected_proxy_auth_errors_fall_back_to_direct() {
        // 宿主注入的 HTTP_PROXY 一律 407；这些形态都必须被识别为「代理认证」。
        assert!(is_proxy_auth_required("http status: 407"));
        assert!(is_proxy_auth_required("Proxy Authentication Required"));
        assert!(is_proxy_auth_required("HTTP/1.1 407 Proxy Authorization Required"));
        // 普通网络错误不能误判成代理认证，否则会白白多打一次直连。
        assert!(!is_proxy_auth_required("timeout: global"));
        assert!(!is_proxy_auth_required("native-tls: unknown issuer"));
        assert!(!is_proxy_auth_required("dns error: os error 11001"));
    }

    #[test]
    fn proxy_fallback_log_line_is_fixed_text_without_url_or_creds() {
        // DEF-6：回退日志必须是固定文案，绝不掺代理 URL / 凭据。
        let d = std::env::temp_dir().join(format!("ponyo-proxylog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join("ponyo.log");
        write_proxy_fallback_line(&p);
        write_proxy_fallback_line(&p);
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(text.matches("代理 407，已回退直连").count(), 2, "每次回退写一行");
        assert!(!text.contains("http://") && !text.contains("https://"), "不得打印代理 URL");
        assert!(!text.to_ascii_lowercase().contains("socks"), "不得打印 socks 代理地址");
        assert!(!text.contains('@'), "不得打印凭据（user@host 形态）");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn default_agent_ignores_environment_proxy() {
        // 默认 Agent 必须显式 proxy(None)：否则 ureq 会自动读取 HTTP_PROXY/HTTPS_PROXY，
        // 被宿主注入的需要认证代理挡住，表现为「源列表全部拉不下来」。
        let a = UreqHttp::new();
        assert!(a.agent().config().proxy().is_none(), "default agent must not inherit env proxy");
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

    #[test]
    fn clean_bad_cache_removes_non_image_files() {
        let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-data")
            .join(format!("ponyo-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // 正常图片（JPEG/PNG/WebP 头）+ 两个坏文件（HTML、过短）+ 一个进行中的 tmp。
        std::fs::write(d.join("ok.jpg"), [0xFF, 0xD8, 0xFF, 0xE0, 0, 0, 0, 0]).unwrap();
        std::fs::write(d.join("ok.png"), b"\x89PNG\r\n\x1a\n0000").unwrap();
        std::fs::write(d.join("ok.webp"), b"RIFF\0\0\0\0WEBPVP8 ").unwrap();
        std::fs::write(d.join("bad.html"), b"<html><body>403 Forbidden</body></html>").unwrap();
        std::fs::write(d.join("short.jpg"), b"xx").unwrap();
        std::fs::write(d.join("inflight.jpg.tmp~"), b"partial").unwrap();
        let (removed, kept) = clean_bad_cache(&d);
        assert_eq!(removed, 2, "两个坏文件应被删除");
        assert_eq!(kept, 3, "三张正常图片应保留");
        assert!(!d.join("bad.html").exists());
        assert!(!d.join("short.jpg").exists());
        assert!(d.join("ok.jpg").exists() && d.join("ok.png").exists() && d.join("ok.webp").exists());
        assert!(d.join("inflight.jpg.tmp~").exists(), "临时文件不应被误删");
        let _ = std::fs::remove_dir_all(&d);
    }
}
