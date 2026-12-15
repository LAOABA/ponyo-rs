//! 隐藏面板密码（与 C# HiddenAuth 兼容）。
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};

const SALT: &str = "PonyoWallpaper.Hidden.v1";
static UNLOCKED: AtomicBool = AtomicBool::new(false);

/// `HEX_UPPER(SHA256(UTF8(SALT + plain)))`
pub fn hash(plain: &str) -> String {
    let d = Sha256::digest(format!("{SALT}{plain}").as_bytes());
    d.iter().map(|b| format!("{b:02X}")).collect()
}

pub fn verify(plain: &str, stored: &str) -> bool {
    !stored.is_empty() && hash(plain).eq_ignore_ascii_case(stored)
}

pub fn has_password(stored: &str) -> bool { !stored.is_empty() }
pub fn unlocked() -> bool { UNLOCKED.load(Ordering::Relaxed) }
pub fn unlock() { UNLOCKED.store(true, Ordering::Relaxed) }
pub fn lock() { UNLOCKED.store(false, Ordering::Relaxed) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hash_is_upper_hex_64() {
        let h = hash("abc");
        assert_eq!(h.len(), 64);
        assert!(h.chars().all(|c| c.is_ascii_digit() || c.is_ascii_uppercase()));
    }
    #[test]
    fn known_vector() {
        // SHA256("PonyoWallpaper.Hidden.v1") 的独立算式：与 C# 逻辑一致即 salt+plain 拼接
        let expect: String = Sha256::digest(b"PonyoWallpaper.Hidden.v1").iter().map(|b| format!("{b:02X}")).collect();
        assert_eq!(hash(""), expect);
    }
    #[test]
    fn verify_case_insensitive_and_empty() {
        let h = hash("密码123");
        assert!(verify("密码123", &h.to_lowercase()));
        assert!(!verify("x", &h));
        assert!(!verify("", ""));
    }
}
