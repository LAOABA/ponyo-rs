//! 内置默认反代（对齐 C# DefaultMirror）。地址以「XOR 0x5B → 逆序 → Base64，切两段」存放；
//! 任何日志/界面只允许显示 `默认代理` 代称。
use std::sync::OnceLock;

const KEY: u8 = 0x5B;
const PARTS: &[(&str, &str)] = &[
    ("KT11KDU/MHU1Pi06Mz", "c3Oix0dGEoKy8vMw=="),
    ("KT11KDU/MHU1Pi06Mzc3Oix1aS", "x0dGEoKy8vMw=="),
];

fn b64(s: &str) -> Vec<u8> {
    let val = |c: u8| -> Option<u32> { Some(match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' => 62, b'/' => 63, _ => return None } as u32) };
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for &c in s.as_bytes() { if let Some(v) = val(c) { acc = (acc << 6) | v; bits += 6; if bits >= 8 { bits -= 8; out.push((acc >> bits) as u8); } } }
    out
}

fn decode(a: &str, b: &str) -> String {
    let mut v = b64(&format!("{a}{b}"));
    v.reverse();
    for x in v.iter_mut() { *x ^= KEY; }
    String::from_utf8_lossy(&v).into_owned()
}

/// 按优先级排列（主、备…），不含结尾斜杠。仅供链路构造使用。
pub fn urls() -> &'static [String] {
    static U: OnceLock<Vec<String>> = OnceLock::new();
    U.get_or_init(|| PARTS.iter().map(|(a, b)| decode(a, b)).collect())
}

pub fn rank(url: &str) -> Option<usize> {
    let n = url.trim().trim_end_matches('/');
    urls().iter().position(|u| u.eq_ignore_ascii_case(n))
}

pub fn is_default(url: &str) -> bool { rank(url).is_some() }

/// 日志/提示脱敏：把内置默认反代地址替换为代称，避免任何出口泄露。
pub fn redact(text: &str) -> String {
    let mut out = text.to_string();
    for u in urls() {
        out = out.replace(u.as_str(), "默认代理");
        let trimmed = u.trim_end_matches('/');
        if trimmed != u { out = out.replace(trimmed, "默认代理"); }
    }
    out
}

/// 界面/日志文案：0 → 默认代理；N → 默认代理（备N）。
pub fn display_name(rank: usize) -> String { if rank == 0 { "默认代理".into() } else { format!("默认代理（备{rank}）") } }

/// wallhaven 系 URL 改写到反代。
pub fn rewrite(url: &str, mirror: &str) -> String {
    let m = mirror.trim_end_matches('/');
    for (p, seg) in [("https://th.wallhaven.cc/", "/th/"), ("https://w.wallhaven.cc/", "/w/"), ("https://wallhaven.cc/", "/")] {
        if let Some(rest) = url.strip_prefix(p) { return format!("{m}{seg}{rest}"); }
    }
    url.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decodes_two_https_urls() {
        let u = urls();
        assert_eq!(u.len(), 2);
        assert!(u.iter().all(|x| x.starts_with("https://") && !x.ends_with('/')));
        assert_ne!(u[0], u[1]);
        assert_eq!(rank(&format!("{}/", u[1].to_uppercase())), Some(1));
    }
    #[test]
    fn rewrite_rules() {
        assert_eq!(rewrite("https://th.wallhaven.cc/small/ab/abc.jpg", "https://m/"), "https://m/th/small/ab/abc.jpg");
        assert_eq!(rewrite("https://w.wallhaven.cc/full/ab/x.jpg", "https://m"), "https://m/w/full/ab/x.jpg");
        assert_eq!(rewrite("https://wallhaven.cc/api/v1/search?q=a", "https://m"), "https://m/api/v1/search?q=a");
        assert_eq!(rewrite("https://example.com/a", "https://m"), "https://example.com/a");
    }
    #[test]
    fn redact_hides_builtin_mirror() {
        let u = &urls()[0];
        let text = format!("下载失败 {u}/w/full/a.jpg 与 {u}");
        let out = redact(&text);
        assert!(!out.contains(u.as_str()));
        assert!(out.contains("默认代理"));
    }
}
