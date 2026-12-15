//! 代理地址解析（对齐 C# WallhavenClient.ParseProxyCredentials + ProxyFactory）。

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxySpec {
    /// 规范化后的 URL（不含账密）。socks5/socks → socks5h（远端解析 DNS，与 C# 一致）。
    pub url: String,
    pub user: Option<String>,
    pub pass: Option<String>,
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() + 0 && i + 2 <= b.len() - 1 {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) { out.push(v); i += 3; continue; }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 取最后一个 `@` 前、`://` 后为 userinfo，按第一个 `:` 拆分并 URL 反转义；显式 user/pass 优先。
pub fn parse_credentials(raw: &str, user: Option<&str>, pass: Option<&str>) -> (String, Option<String>, Option<String>) {
    let mut url = raw.trim().to_string();
    if url.is_empty() { return (String::new(), None, None); }
    let (mut u, mut p) = (None, None);
    if let (Some(se), Some(at)) = (url.find("://"), url.rfind('@')) {
        if at > se + 3 {
            let info = url[se + 3..at].to_string();
            url = format!("{}{}", &url[..se + 3], &url[at + 1..]);
            match info.find(':') {
                Some(c) => { u = Some(unescape(&info[..c])); p = Some(unescape(&info[c + 1..])); }
                None => u = Some(unescape(&info)),
            }
        }
    }
    if let Some(x) = user.filter(|s| !s.trim().is_empty()) { u = Some(x.trim().to_string()); }
    if let Some(x) = pass.filter(|s| !s.is_empty()) { p = Some(x.to_string()); }
    (url, u, p)
}

/// 解析为可交给 reqwest 的规格；无效返回 None。
pub fn parse(raw: &str, fallback_user: Option<&str>, fallback_pass: Option<&str>) -> Option<ProxySpec> {
    let (url, u, p) = parse_credentials(raw, None, None);
    if url.is_empty() { return None; }
    let (scheme, host) = match url.find("://") { Some(i) => (url[..i].to_ascii_lowercase(), &url[i + 3..]), None => ("http".to_string(), url.as_str()) };
    let host = host.trim_start_matches(['/', '\\']).trim_end_matches('/');
    if host.is_empty() { return None; }
    let scheme = match scheme.as_str() { "socks5" | "socks" | "socks5h" => "socks5h", "https" => "https", _ => "http" };
    let host = if scheme == "socks5h" && !has_port(host) { format!("{host}:1080") } else { host.to_string() };
    let user = u.or_else(|| fallback_user.filter(|s| !s.trim().is_empty()).map(|s| s.trim().to_string()));
    let pass = p.or_else(|| fallback_pass.filter(|s| !s.is_empty()).map(String::from));
    Some(ProxySpec { url: format!("{scheme}://{host}"), user, pass })
}

fn has_port(h: &str) -> bool {
    match h.rfind(':') { Some(i) => !h[i + 1..].contains(']') && h[i + 1..].parse::<u16>().is_ok(), None => false }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn creds_inline_and_escape() {
        let (u, a, b) = parse_credentials("socks5://us%40er:p@ss:w@1.2.3.4:1080", None, None);
        assert_eq!(u, "socks5://1.2.3.4:1080");
        assert_eq!(a.as_deref(), Some("us@er"));
        assert_eq!(b.as_deref(), Some("p@ss:w"));
    }
    #[test]
    fn creds_user_only_and_explicit_wins() {
        let (_, a, b) = parse_credentials("http://bob@h:8080", None, None);
        assert_eq!((a.as_deref(), b), (Some("bob"), None));
        let (_, a, b) = parse_credentials("http://bob:x@h:8080", Some("alice"), Some("y"));
        assert_eq!((a.as_deref(), b.as_deref()), (Some("alice"), Some("y")));
    }
    #[test]
    fn socks_rewritten_to_socks5h_with_default_port() {
        assert_eq!(parse("socks5://127.0.0.1:7890", None, None).unwrap().url, "socks5h://127.0.0.1:7890");
        assert_eq!(parse("socks://h", None, None).unwrap().url, "socks5h://h:1080");
        assert_eq!(parse("127.0.0.1:8080", None, None).unwrap().url, "http://127.0.0.1:8080");
        assert!(parse("  ", None, None).is_none());
        assert!(parse("socks5://", None, None).is_none());
    }
    #[test]
    fn fallback_global_creds() {
        let s = parse("http://h:1", Some("g"), Some("pw")).unwrap();
        assert_eq!((s.user.as_deref(), s.pass.as_deref()), (Some("g"), Some("pw")));
        let s = parse("http://me:1@h:1", Some("g"), Some("pw")).unwrap();
        assert_eq!((s.user.as_deref(), s.pass.as_deref()), (Some("me"), Some("1")));
    }
}
