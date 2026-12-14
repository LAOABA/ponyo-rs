//! 平台抽象：设壁纸 / 显示器枚举 / 能力声明。#[cfg] 分派。
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillMode { Fill, Fit, Stretch, Tile, Center, Span }

impl FillMode {
    pub const ALL: [FillMode; 6] = [FillMode::Fill, FillMode::Fit, FillMode::Stretch, FillMode::Tile, FillMode::Center, FillMode::Span];
    pub fn parse(s: &str) -> Self {
        match s { "fit" => Self::Fit, "stretch" => Self::Stretch, "tile" => Self::Tile, "center" => Self::Center, "span" => Self::Span, _ => Self::Fill }
    }
    pub fn key(self) -> &'static str {
        match self { Self::Fill => "fill", Self::Fit => "fit", Self::Stretch => "stretch", Self::Tile => "tile", Self::Center => "center", Self::Span => "span" }
    }
    pub fn label(self) -> &'static str {
        match self { Self::Fill => "填充", Self::Fit => "适应", Self::Stretch => "拉伸", Self::Tile => "平铺", Self::Center => "居中", Self::Span => "跨屏" }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MonitorId(pub String);

#[derive(Clone, Debug)]
pub struct Capabilities { pub per_monitor: bool, pub fill_modes: &'static [FillMode], pub global_hotkey: bool }

pub trait WallpaperSetter: Send + Sync {
    fn capabilities(&self) -> Capabilities;
    fn monitors(&self) -> Result<Vec<MonitorId>, String>;
    fn set_all(&self, path: &Path, mode: FillMode) -> Result<(), String>;
    fn set_per_monitor(&self, map: &[(MonitorId, PathBuf)], mode: FillMode) -> Result<(), String> {
        let first = map.first().ok_or("empty")?;
        self.set_all(&first.1, mode)
    }
}

#[cfg(windows)]
mod windows_impl;
#[cfg(windows)]
pub fn default_setter() -> Box<dyn WallpaperSetter> { Box::new(windows_impl::ComSetter::start()) }

#[cfg(not(windows))]
pub fn default_setter() -> Box<dyn WallpaperSetter> { Box::new(Unsupported) }
#[cfg(not(windows))]
struct Unsupported;
#[cfg(not(windows))]
impl WallpaperSetter for Unsupported {
    fn capabilities(&self) -> Capabilities { Capabilities { per_monitor: false, fill_modes: &[FillMode::Fill], global_hotkey: false } }
    fn monitors(&self) -> Result<Vec<MonitorId>, String> { Ok(vec![MonitorId("all".into())]) }
    fn set_all(&self, _p: &Path, _m: FillMode) -> Result<(), String> { Err("平台二期实现".into()) }
}
