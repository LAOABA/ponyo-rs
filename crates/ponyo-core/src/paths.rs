//! 运行时路径。Windows 与 C# 版完全一致：%LOCALAPPDATA%\PonyoWallpaper\{data,cache,logs}。
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct AppPaths { pub root: PathBuf, pub cache: PathBuf }

impl AppPaths {
    pub fn detect(custom_cache: &str) -> Self {
        let root = Self::default_root();
        let cache = if custom_cache.trim().is_empty() { root.join("cache") } else { PathBuf::from(custom_cache.trim()) };
        Self { root, cache }
    }
    fn default_root() -> PathBuf {
        if let Ok(p) = std::env::var("PONYO_HOME") { return PathBuf::from(p); }
        #[cfg(windows)]
        { if let Ok(p) = std::env::var("LOCALAPPDATA") { return PathBuf::from(p).join("PonyoWallpaper"); } }
        #[cfg(target_os = "macos")]
        { if let Ok(h) = std::env::var("HOME") { return PathBuf::from(h).join("Library/Application Support/PonyoWallpaper"); } }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            if let Ok(x) = std::env::var("XDG_DATA_HOME") { return PathBuf::from(x).join("ponyowallpaper"); }
            if let Ok(h) = std::env::var("HOME") { return PathBuf::from(h).join(".local/share/ponyowallpaper"); }
        }
        std::env::temp_dir().join("PonyoWallpaper")
    }
    pub fn data(&self) -> PathBuf { self.root.join("data") }
    pub fn logs(&self) -> PathBuf { self.root.join("logs") }
    pub fn config_file(&self) -> PathBuf { self.data().join("config.json") }
    pub fn history_file(&self) -> PathBuf { self.data().join("history.db") }
    pub fn favorites_file(&self) -> PathBuf { self.data().join("favorites.json") }
    pub fn blacklist_file(&self) -> PathBuf { self.data().join("blacklist.json") }
    pub fn full_dir(&self) -> PathBuf { self.cache.join("full") }
    pub fn thumb_dir(&self) -> PathBuf { self.cache.join("thumb") }
    pub fn ensure(&self) {
        for d in [self.data(), self.logs(), self.full_dir(), self.thumb_dir()] { let _ = std::fs::create_dir_all(d); }
    }
}

/// 原子写：tmp → rename。
pub fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() { std::fs::create_dir_all(d)?; }
    let tmp = path.with_extension("tmp~");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}
