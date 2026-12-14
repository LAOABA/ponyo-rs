//! 内置通用频道（对齐 C# Channels.cs）。
pub struct Channel { pub key: &'static str, pub name: &'static str, pub category: &'static str, pub query: &'static str }

macro_rules! ch { ($k:expr,$n:expr,$c:expr,$q:expr) => { Channel { key: $k, name: $n, category: $c, query: $q } }; }

pub static ALL: &[Channel] = &[
    ch!("nature_landscape", "自然风光", "100", "+landscape +nature"),
    ch!("nature_sea", "海洋沙滩", "100", "+sea +beach"),
    ch!("nature_mountain", "山林瀑布", "100", "+mountains +forest"),
    ch!("nature_flower", "花卉植物", "100", "+flowers +plants"),
    ch!("nature_sunset", "日落晚霞", "100", "+sunset +sky"),
    ch!("nature_snow", "雪景冰川", "100", "+winter +snow"),
    ch!("photo_city", "城市建筑", "100", "+city +architecture"),
    ch!("photo_space", "星空宇宙", "100", "+space +stars"),
    ch!("photo_minimalism", "极简抽象", "100", "+minimalism"),
    ch!("photo_animals", "动物生灵", "100", "+animals +wildlife"),
    ch!("photo_cars", "汽车机械", "100", "+cars +vehicles"),
    ch!("people_portrait", "人像写真", "001", "+portrait +people"),
    ch!("people_fashion", "时尚美妆", "001", "+fashion +model"),
    ch!("people_sports", "运动竞技", "001", "+sports +athlete"),
    ch!("people_movies", "影视剧照", "001", "+movies +actor"),
    ch!("people_street", "街头纪实", "001", "+street +photo"),
    ch!("people_art", "艺术人体", "001", "+art +people"),
    ch!("anime_girls", "二次元少女", "010", "+anime +girls"),
    ch!("anime_shonen", "热血少年", "010", "+anime +shonen"),
    ch!("anime_mecha", "机甲科幻", "010", "+mecha +scifi"),
    ch!("anime_games", "游戏世界", "010", "+games +anime"),
    ch!("anime_scenery", "动漫风景", "010", "+anime +scenery"),
    ch!("anime_animals", "萌宠拟人", "010", "+anime +animals"),
];

pub static TREE_GROUPS: &[(&str, &str, &[&str])] = &[
    ("风景", "100", &["nature_landscape", "nature_sea", "nature_mountain", "nature_flower", "nature_sunset", "nature_snow"]),
    ("摄影", "100", &["photo_city", "photo_space", "photo_minimalism", "photo_animals", "photo_cars"]),
    ("人物", "001", &["people_portrait", "people_fashion", "people_sports", "people_movies", "people_street", "people_art"]),
    ("动漫", "010", &["anime_girls", "anime_shonen", "anime_mecha", "anime_games", "anime_scenery", "anime_animals"]),
];

pub fn find(key: &str) -> Option<&'static Channel> { ALL.iter().find(|c| c.key == key) }
pub fn keys_of_category(code: &str) -> Vec<&'static str> { ALL.iter().filter(|c| c.category == code).map(|c| c.key).collect() }
/// 频道所属一级大类名（用于范围面板与选中态）。
pub fn group_of(key: &str) -> Option<&'static str> { TREE_GROUPS.iter().find(|(_, _, keys)| keys.contains(&key)).map(|(n, _, _)| *n) }
/// 大类勾选 → 该大类全部频道 key。
pub fn group_channels(group: &str) -> Vec<&'static str> {
    TREE_GROUPS.iter().find(|(n, _, _)| *n == group).map(|(_, _, keys)| keys.to_vec()).unwrap_or_default()
}

/// 自动更换范围：所选大类展开为频道，`fav` 表示追加收藏。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RotationScope { pub channels: Vec<String>, pub include_favorites: bool }

impl RotationScope {
    /// 从多选状态构造；没有任何频道时回退全部频道（不含收藏）。
    pub fn from_groups(groups: &[bool], include_favorites: bool) -> Self {
        let mut channels: Vec<String> = TREE_GROUPS.iter().zip(groups).filter(|(_, on)| **on)
            .flat_map(|((_, _, keys), _)| keys.iter().map(|k| k.to_string())).collect();
        if channels.is_empty() { channels = ALL.iter().map(|c| c.key.to_string()).collect(); }
        Self { channels, include_favorites }
    }

    pub fn is_empty(&self) -> bool { self.channels.is_empty() && !self.include_favorites }
}

/// 二级分类轮换：从勾选的频道里随机取一个（避开上一轮，候选多于 1 时）。
/// `seed` 由调用方传入（时间/计数），便于单测。
pub fn pick_rotation_channel(channels: &[String], avoid: Option<&str>, seed: u64) -> Option<String> {
    let all: Vec<&String> = channels.iter().filter(|k| find(k).is_some() || k.as_str() == "nsfw").collect();
    if all.is_empty() { return None; }
    if all.len() == 1 { return Some(all[0].clone()); }
    let pool: Vec<&String> = match avoid {
        Some(a) if all.iter().any(|k| k.as_str() != a) => all.into_iter().filter(|k| k.as_str() != a).collect(),
        _ => all,
    };
    Some(pool[(seed % pool.len() as u64) as usize].clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_expands_selected_groups_and_favorites() {
        let s = RotationScope::from_groups(&[true, false, false, false], true);
        assert!(s.include_favorites);
        assert_eq!(s.channels, group_channels("风景"));
        assert!(!s.channels.contains(&"anime_girls".to_string()));
        let s = RotationScope::from_groups(&[true, false, false, true], false);
        assert_eq!(s.channels.len(), group_channels("风景").len() + group_channels("动漫").len());
        let all = RotationScope::from_groups(&[false, false, false, false], false);
        assert_eq!(all.channels.len(), ALL.len());
        assert!(!all.include_favorites);
    }

    #[test]
    fn pick_rotation_avoids_previous_and_keeps_single() {
        let ch: Vec<String> = vec!["nature_sea".into(), "anime_girls".into(), "photo_city".into()];
        for seed in 0..12 { assert_ne!(pick_rotation_channel(&ch, Some("nature_sea"), seed).unwrap(), "nature_sea"); }
        assert_eq!(pick_rotation_channel(&["nature_sea".into()], Some("nature_sea"), 3).unwrap(), "nature_sea");
        assert!(pick_rotation_channel(&["bogus".into()], None, 1).is_none());
        assert_eq!(group_of("anime_girls"), Some("动漫"));
    }
}
