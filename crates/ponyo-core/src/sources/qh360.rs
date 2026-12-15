//! 360 壁纸源（对齐 C# Qh360Source.cs）。
use super::{FetchRequest, Http, WallpaperSource};
use crate::model::WallpaperItem;
use serde::Deserialize;

const CID_NAMES: &[(&str, &str)] = &[
    ("5", "游戏壁纸"), ("6", "美女模特"), ("7", "影视剧照"), ("9", "风景大片"), ("10", "炫酷时尚"),
    ("11", "明星风尚"), ("12", "汽车天下"), ("13", "节日美图"), ("14", "萌宠动物"), ("15", "小清新"),
    ("16", "劲爆体育"), ("18", "BABY秀"), ("22", "军事天地"), ("26", "动漫卡通"), ("29", "月历壁纸"),
    ("30", "爱情美图"), ("35", "文字控"), ("36", "4K专区"),
];

const CHANNEL_CID: &[(&str, &str)] = &[
    ("nature_landscape", "9"), ("nature_sea", "9"), ("nature_mountain", "9"), ("nature_flower", "15"),
    ("nature_sunset", "9"), ("nature_snow", "9"), ("photo_animals", "14"), ("photo_cars", "12"),
    ("people_portrait", "6"), ("people_fashion", "11"), ("people_sports", "16"), ("people_movies", "7"),
    ("anime_girls", "26"), ("anime_shonen", "26"), ("anime_mecha", "5"), ("anime_games", "5"),
    ("anime_scenery", "26"), ("anime_animals", "26"),
];

fn lookup<'a>(t: &'a [(&str, &str)], k: &str) -> Option<&'a str> { t.iter().find(|(a, _)| *a == k).map(|(_, b)| *b) }

#[derive(Deserialize)]
struct Resp { data: Option<Vec<Item>> }
#[derive(Deserialize)]
struct Item {
    id: Option<String>, resolution: Option<String>, url: Option<String>,
    url_thumb: Option<String>, url_mid: Option<String>, img_1600_900: Option<String>,
}

fn normalize(u: Option<&str>) -> Option<String> {
    let s = u?.trim().replace("\\/", "/");
    if s.is_empty() { return None; }
    let s = if s.to_ascii_lowercase().starts_with("http://") { format!("https://{}", &s[7..]) } else { s };
    s.to_ascii_lowercase().starts_with("https://").then_some(s)
}

fn parse_res(r: &str) -> (u32, u32) {
    let p: Vec<&str> = r.split(['x', 'X', '×']).collect();
    if p.len() == 2 { if let (Ok(w), Ok(h)) = (p[0].trim().parse(), p[1].trim().parse()) { if w > 0 && h > 0 { return (w, h); } } }
    (2560, 1440)
}

pub struct Qh360;

impl Qh360 {
    pub fn parse(json: &str, cat: &str, resolution: &str) -> Result<Vec<WallpaperItem>, String> {
        let r: Resp = serde_json::from_str(json).map_err(|e| format!("360 JSON: {e}"))?;
        let (w, h) = parse_res(resolution);
        let hi = w >= 2560 || h >= 1440;
        Ok(r.data.unwrap_or_default().into_iter().filter_map(|it| {
            let full = if hi { normalize(it.url.as_deref().or(it.img_1600_900.as_deref())) } else { normalize(it.img_1600_900.as_deref().or(it.url.as_deref())) }?;
            let id = it.id.filter(|s| !s.is_empty())?;
            let thumb = normalize(it.url_thumb.as_deref().or(it.url_mid.as_deref())).unwrap_or_else(|| full.clone());
            Some(WallpaperItem {
                source_key: "qh360".into(), id, path: full, thumb,
                resolution: it.resolution.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "1920x1080".into()),
                category: cat.into(), purity: "sfw".into(), page_url: "https://wallpaper.360.cn/".into(),
                landscape: true, ..Default::default()
            })
        }).collect())
    }
}

impl WallpaperSource for Qh360 {
    fn key(&self) -> &'static str { "qh360" }
    fn display_name(&self) -> &'static str { "360 壁纸" }
    fn supported_channels(&self) -> Vec<(String, String)> {
        let mut v: Vec<_> = CID_NAMES.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        v.sort_by_key(|(a, _)| a.parse::<u32>().unwrap_or(999));
        v
    }
    fn fetch(&self, http: &dyn Http, req: &FetchRequest) -> Result<Vec<WallpaperItem>, String> {
        let limit = req.per_page.clamp(1, 30);
        let start = (req.page.max(1) - 1) * limit;
        let cid = if let Some(_) = lookup(CID_NAMES, &req.local_channel_id) { req.local_channel_id.clone() } else {
            let key = if req.group_keys.is_empty() { req.channel_key.clone() } else { req.group_keys[((req.page.max(1) - 1) as usize) % req.group_keys.len()].clone() };
            match lookup(CHANNEL_CID, &key) { Some(c) => c.to_string(), None => return Ok(vec![]) }
        };
        let cat = lookup(CID_NAMES, &cid).unwrap_or("360 壁纸");
        let url = format!("http://wallpaper.apc.360.cn/index.php?c=WallPaper&a=getAppsByCategory&cid={cid}&start={start}&count={limit}&from=360chrome");
        let json = http.get_string(&url)?;
        Self::parse(&json, cat, &req.resolution)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake(String);
    impl Http for Fake { fn get_string(&self, _u: &str) -> Result<String, String> { Ok(self.0.clone()) } }
    const J: &str = r#"{"errno":"0","data":[{"id":"42","resolution":"3840x2160","url":"http:\/\/p.qhimg.com\/a.jpg","img_1600_900":"http://p.qhimg.com/b.jpg","url_thumb":"http://p.qhimg.com/t.jpg"},{"id":"","url":"http://x/y.jpg"}]}"#;

    #[test] fn parse_hi_and_lo_res() {
        let hi = Qh360::parse(J, "风景大片", "2560x1440").unwrap();
        assert_eq!(hi.len(), 1);
        assert_eq!(hi[0].path, "https://p.qhimg.com/a.jpg");
        assert_eq!(hi[0].thumb, "https://p.qhimg.com/t.jpg");
        assert_eq!(hi[0].store_id(), "qh360_42");
        let lo = Qh360::parse(J, "x", "1920x1080").unwrap();
        assert_eq!(lo[0].path, "https://p.qhimg.com/b.jpg");
    }
    #[test] fn unmapped_channel_yields_empty() {
        let r = Qh360.fetch(&Fake(J.into()), &FetchRequest { page: 1, per_page: 24, channel_key: "photo_space".into(), ..Default::default() }).unwrap();
        assert!(r.is_empty());
    }
    #[test] fn mapped_channel_fetches() {
        let r = Qh360.fetch(&Fake(J.into()), &FetchRequest { page: 1, per_page: 24, channel_key: "nature_landscape".into(), resolution: "3840x2160".into(), ..Default::default() }).unwrap();
        assert_eq!(r[0].category, "风景大片");
    }
}
