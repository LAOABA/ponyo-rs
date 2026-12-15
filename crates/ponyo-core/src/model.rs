use serde::{Deserialize, Serialize};

fn yes() -> bool { true }

/// 壁纸元数据（字段名与 C# System.Text.Json 默认 PascalCase 一致）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct WallpaperItem {
    pub source_key: String,
    pub id: String,
    pub path: String,
    pub thumb: String,
    pub thumb_fallback: String,
    pub resolution: String,
    pub category: String,
    pub purity: String,
    pub file_size: i64,
    pub page_url: String,
    #[serde(default = "yes")]
    pub landscape: bool,
}

impl WallpaperItem {
    /// 落盘键：必须与 C# `StoreId` 完全一致，否则旧缓存/收藏全部失效。
    pub fn store_id(&self) -> String {
        if self.source_key.is_empty() || self.source_key == "wallhaven" {
            self.id.clone()
        } else {
            format!("{}_{}", self.source_key, self.id)
        }
    }

    pub fn source_label(&self) -> &str {
        match self.source_key.as_str() {
            "wallhaven" | "" => "WH",
            "qh360" => "360",
            "wallpapercave" => "WCV",
            "github" => "GH",
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn it(src: &str, id: &str) -> WallpaperItem { WallpaperItem { source_key: src.into(), id: id.into(), ..Default::default() } }

    #[test]
    fn store_id_matches_csharp() {
        assert_eq!(it("wallhaven", "abc123").store_id(), "abc123");
        assert_eq!(it("qh360", "9876").store_id(), "qh360_9876");
        assert_eq!(it("wallpapercave", "wp1").store_id(), "wallpapercave_wp1");
        assert_eq!(it("github", "walls/a/b.jpg").store_id(), "github_walls/a/b.jpg");
    }

    #[test]
    fn deserialize_csharp_shape() {
        let j = r#"{"SourceKey":"qh360","Id":"1","Path":"https://x/1.jpg","Unknown":5}"#;
        let w: WallpaperItem = serde_json::from_str(j).unwrap();
        assert_eq!(w.store_id(), "qh360_1");
        assert!(w.landscape);
    }
}
