#![windows_subsystem = "windows"]
//! 骨架阶段：--probe 自检（四源各拉一页 + 列显示器），否则显示简单窗口。
use eframe::egui;
use ponyo_core::net::chain::{Chain, ChainInput};
use ponyo_core::sources::{github::GitHub, qh360::Qh360, wallhaven::Wallhaven, wallpapercave::WallpaperCave, FetchRequest, UreqHttp, WallpaperSource};
use std::sync::Arc;
mod app;
mod theme;

fn probe() -> String {
    let mut out = String::new();
    out += &format!("monitors: {:?}\n", ponyo_platform::default_setter().monitors());
    let http = UreqHttp::new();
    let srcs: Vec<Box<dyn WallpaperSource>> = vec![
        Box::new(Qh360), Box::new(WallpaperCave), Box::new(GitHub::new(None)),
        Box::new(Wallhaven::new(Arc::new(Chain::new(ChainInput::default())), String::new())),
    ];
    let req = FetchRequest { page: 1, per_page: 5, channel_key: "nature_landscape".into(), resolution: "2560x1440".into(), ..Default::default() };
    let mut first: Option<ponyo_core::model::WallpaperItem> = None;
    for s in &srcs {
        let t = std::time::Instant::now();
        match s.fetch(&http, &req) {
            Ok(v) => { if first.is_none() { first = v.first().cloned(); } out += &format!("{}: {} items ({:?}) {}\n", s.key(), v.len(), t.elapsed(), v.first().map(|i| i.store_id()).unwrap_or_default()) }
            Err(e) => out += &format!("{} ERR ({:?}): {e}\n", s.key(), t.elapsed()),
        }
    }
    if std::env::args().any(|a| a == "--set") {
        if let Some(it) = first {
            let dest = std::env::temp_dir().join(format!("ponyo-probe-{}.jpg", it.store_id().replace('/', "_")));
            let urls = ponyo_core::sources::github::cdn_candidates(&it.path);
            match ponyo_core::sources::download_to(&http, &urls, &dest) {
                Ok(()) => out += &format!("download ok {} bytes\nset_all: {:?}\n", std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0), ponyo_platform::default_setter().set_all(&dest, ponyo_platform::FillMode::Fill)),
                Err(e) => out += &format!("download ERR {e}\n"),
            }
        }
    }
    out
}

fn main() -> eframe::Result {
    if std::env::args().any(|a| a == "--probe") {
        std::fs::write("probe.txt", probe()).ok();
        return Ok(());
    }
    let _guard = match std::net::TcpListener::bind("127.0.0.1:47851") { Ok(l) => l, Err(_) => return Ok(()) };
    let info = format!("{:?}", ponyo_platform::default_setter().monitors());
    let _ = info; eframe::run_native("Ponyo 壁纸", eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 800.0]), ..Default::default() }, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
