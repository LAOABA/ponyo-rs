//! wallhaven 链路状态机（对齐 C# WallhavenClient 的 RebuildChain / RotateProxy / TierKey / ApplyPreferredChain）。
//! 与 HTTP 实现解耦，便于单测。
use super::{mirror, proxy::{self, ProxySpec}};
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    Direct,
    /// rank = 内置默认反代序号
    DefaultMirror { url: String, rank: usize },
    Mirror(String),
    Proxy(ProxySpec),
}

impl Link {
    pub fn tier_key(&self) -> String {
        match self {
            Link::Direct => "direct".into(),
            Link::DefaultMirror { rank, .. } => format!("mirror:default:{rank}"),
            Link::Mirror(u) => format!("mirror:{u}"),
            Link::Proxy(p) => format!("proxy:{}", p.url),
        }
    }
    /// 日志/界面安全名称：默认反代不出地址。
    pub fn display(&self) -> String {
        match self {
            Link::Direct => "直连".into(),
            Link::DefaultMirror { rank, .. } => mirror::display_name(*rank),
            Link::Mirror(u) => format!("{u}（反代直连）"),
            Link::Proxy(p) => p.url.clone(),
        }
    }
    pub fn mirror_base(&self) -> Option<&str> {
        match self { Link::DefaultMirror { url, .. } | Link::Mirror(url) => Some(url), _ => None }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ChainInput {
    pub mirrors: Vec<String>,
    pub proxies: Vec<String>,
    pub proxy_user: String,
    pub proxy_pass: String,
    pub manual_proxy: String,
    pub manual_locked: bool,
    pub preferred: String,
}

#[derive(Debug)]
struct State { links: Vec<Link>, idx: usize, direct_dead: bool, preferred: String, input: ChainInput }

#[derive(Debug)]
pub struct Chain { st: Mutex<State> }

fn build(input: &ChainInput, direct_dead: bool) -> Vec<Link> {
    let (fu, fp) = (Some(input.proxy_user.as_str()), Some(input.proxy_pass.as_str()));
    let manual = input.manual_proxy.trim();
    if input.manual_locked && !manual.is_empty() {
        return vec![proxy::parse(manual, fu, fp).map(Link::Proxy).unwrap_or(Link::Direct)];
    }
    let mut v = Vec::new();
    if !direct_dead { v.push(Link::Direct); }
    let user_m: Vec<String> = input.mirrors.iter().map(|s| s.trim().trim_end_matches('/').to_string()).filter(|s| !s.is_empty()).collect();
    let ms: Vec<String> = if user_m.is_empty() { mirror::urls().to_vec() } else { user_m };
    for m in ms {
        match mirror::rank(&m) { Some(rank) => v.push(Link::DefaultMirror { url: m, rank }), None => v.push(Link::Mirror(m)) }
    }
    for line in &input.proxies { if let Some(p) = proxy::parse(line, fu, fp) { v.push(Link::Proxy(p)); } }
    if v.is_empty() { v.push(Link::Direct); }
    v
}

impl Chain {
    pub fn new(input: ChainInput) -> Self {
        let links = build(&input, false);
        let c = Chain { st: Mutex::new(State { links, idx: 0, direct_dead: false, preferred: input.preferred.clone(), input }) };
        c.apply_preferred();
        c
    }

    pub fn rebuild(&self, input: ChainInput) {
        let mut s = self.st.lock().unwrap();
        s.links = build(&input, s.direct_dead);
        if !input.preferred.is_empty() { s.preferred = input.preferred.clone(); }
        s.input = input;
        if s.idx >= s.links.len() { s.idx = 0; }
        drop(s);
        self.apply_preferred();
    }

    pub fn current(&self) -> Link { let s = self.st.lock().unwrap(); s.links[s.idx.min(s.links.len() - 1)].clone() }
    pub fn len(&self) -> usize { self.st.lock().unwrap().links.len() }
    pub fn links(&self) -> Vec<Link> { self.st.lock().unwrap().links.clone() }
    pub fn preferred(&self) -> String { self.st.lock().unwrap().preferred.clone() }

    /// 把指针移到上次有效的链路（兼容无序号的 `mirror:default` = 主）。
    pub fn apply_preferred(&self) {
        let mut s = self.st.lock().unwrap();
        if s.preferred.is_empty() { return; }
        let p = s.preferred.clone();
        let mut idx = s.links.iter().position(|l| l.tier_key() == p);
        if idx.is_none() && p == "mirror:default" { idx = s.links.iter().position(|l| matches!(l, Link::DefaultMirror { .. })); }
        if let Some(i) = idx { s.idx = i; }
    }

    /// 失败推进：只有当前仍是我失败时用的那条才推进（防并发横跳）。返回是否推进。
    pub fn fail(&self, used: &Link) -> bool {
        let mut s = self.st.lock().unwrap();
        let cur = s.links[s.idx.min(s.links.len() - 1)].clone();
        if &cur != used { return false; }
        if cur == Link::Direct && !(s.input.manual_locked && !s.input.manual_proxy.trim().is_empty()) {
            s.direct_dead = true;
        }
        if s.links.len() <= 1 { return false; }
        s.idx = (s.idx + 1) % s.links.len();
        true
    }

    /// 成功：记住链路；若变化返回新 key（调用方落盘 PreferredChain）。
    pub fn succeed(&self, used: &Link) -> Option<String> {
        let mut s = self.st.lock().unwrap();
        let k = used.tier_key();
        if k == s.preferred { return None; }
        s.preferred = k.clone();
        Some(k)
    }

    pub fn direct_dead(&self) -> bool { self.st.lock().unwrap().direct_dead }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> ChainInput { ChainInput { proxies: vec!["socks5://127.0.0.1:7890".into()], ..Default::default() } }

    #[test]
    fn order_direct_default_mirrors_then_proxy() {
        let c = Chain::new(base());
        let l = c.links();
        assert_eq!(l.len(), 4);
        assert_eq!(l[0], Link::Direct);
        assert!(matches!(l[1], Link::DefaultMirror { rank: 0, .. }));
        assert!(matches!(l[2], Link::DefaultMirror { rank: 1, .. }));
        assert!(matches!(&l[3], Link::Proxy(p) if p.url == "socks5h://127.0.0.1:7890"));
        assert_eq!(l[1].display(), "默认代理");
        assert_eq!(l[2].display(), "默认代理（备1）");
        assert_eq!(l[2].tier_key(), "mirror:default:1");
        for x in &l { assert!(!x.display().contains("kdns") && !x.tier_key().contains("kdns")); }
    }

    #[test]
    fn user_mirrors_replace_default() {
        let c = Chain::new(ChainInput { mirrors: vec!["https://my.mirror/".into()], ..Default::default() });
        assert_eq!(c.links(), vec![Link::Direct, Link::Mirror("https://my.mirror".into())]);
    }

    #[test]
    fn failover_sequence_and_direct_dead() {
        let c = Chain::new(base());
        let d = c.current();
        assert!(c.fail(&d));
        assert!(c.direct_dead());
        assert!(matches!(c.current(), Link::DefaultMirror { rank: 0, .. }));
        let m0 = c.current(); c.fail(&m0);
        assert!(matches!(c.current(), Link::DefaultMirror { rank: 1, .. }));
        let m1 = c.current(); c.fail(&m1);
        assert!(matches!(c.current(), Link::Proxy(_)));
        let p = c.current(); c.fail(&p);
        assert_eq!(c.current(), Link::Direct, "wraps around");
        c.rebuild(base());
        assert!(!c.links().contains(&Link::Direct), "dead direct excluded after rebuild");
    }

    #[test]
    fn concurrent_failures_advance_once() {
        let c = std::sync::Arc::new(Chain::new(base()));
        let used = c.current();
        let hs: Vec<_> = (0..20).map(|_| { let c = c.clone(); let u = used.clone(); std::thread::spawn(move || c.fail(&u)) }).collect();
        let advanced = hs.into_iter().map(|h| h.join().unwrap()).filter(|b| *b).count();
        assert_eq!(advanced, 1);
        assert!(matches!(c.current(), Link::DefaultMirror { rank: 0, .. }));
    }

    #[test]
    fn preferred_sticky_and_legacy_key() {
        let c = Chain::new(ChainInput { preferred: "mirror:default:1".into(), ..base() });
        assert!(matches!(c.current(), Link::DefaultMirror { rank: 1, .. }));
        let c = Chain::new(ChainInput { preferred: "mirror:default".into(), ..base() });
        assert!(matches!(c.current(), Link::DefaultMirror { rank: 0, .. }));
        let cur = c.current();
        assert_eq!(c.succeed(&cur), Some("mirror:default:0".into()));
        assert_eq!(c.succeed(&cur), None);
    }

    #[test]
    fn manual_locked_single_link() {
        let c = Chain::new(ChainInput { manual_proxy: "http://u:p@h:1".into(), manual_locked: true, ..base() });
        let l = c.links();
        assert_eq!(l.len(), 1);
        assert!(matches!(&l[0], Link::Proxy(p) if p.user.as_deref() == Some("u")));
        assert!(!c.fail(&l[0]));
    }
}
