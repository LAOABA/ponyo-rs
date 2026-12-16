//! 主窗口：左侧分类+源，顶部工具栏（轮换 / 显示弹出面板），瀑布流卡片墙，状态栏。
use eframe::egui;
use ponyo_core::model::WallpaperItem;
use crate::theme;
use eframe::egui::Color32;
use ponyo_core::sources::{github::{cdn_candidates, GitHub}, qh360::Qh360, wallhaven::{self, Wallhaven}, wallpapercave::WallpaperCave, download_to, FetchRequest, UreqHttp, WallpaperSource};
use ponyo_core::net::chain::{Chain, ChainInput};
use ponyo_platform::{FillMode, WallpaperSetter};
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

enum Msg { Page(u64, Vec<WallpaperItem>, String), Thumb(String, PathBuf), ThumbFail(String), Status(String), Notify(String), Rotate(WallpaperItem), RotateMulti(Vec<WallpaperItem>) }
#[derive(Clone)]
enum Choice { Channel(String), Favorite }

pub struct Shared { pub srcs: Vec<Box<dyn WallpaperSource>>, pub http: UreqHttp, pub setter: Box<dyn WallpaperSetter>, pub thumb_dir: PathBuf, pub full_dir: PathBuf, pub log_path: PathBuf }

/// 第二实例 → 主实例的「显示主窗口」信号。单实例接受线程收到连接即置位，
/// 主循环每帧消费并清位。用原子布尔而非通道，便于跨线程且无需拆分发送/接收端。
static RESTORE_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 主实例的 egui 上下文；置位后用它 `request_repaint`，即使窗口隐藏也能触发 `logic`。
static RESTORE_CTX: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();

/// 接受线程收到第二实例连接时调用，请求主实例唤回窗口。
pub(crate) fn signal_restore() {
    RESTORE_REQUESTED.store(true, std::sync::atomic::Ordering::SeqCst);
    // 窗口隐藏时 eframe 不跑 ui()，需要靠 request_repaint 唤醒 logic() 消费请求。
    if let Some(ctx) = RESTORE_CTX.get() { ctx.request_repaint(); }
}

/// 主循环每帧调用：消费「唤回」请求，返回本次是否需要恢复主窗口。
fn take_restore_request() -> bool {
    RESTORE_REQUESTED.swap(false, std::sync::atomic::Ordering::SeqCst)
}

/// 启动时是否隐藏到托盘：只认启动参数 `--minimized`（开机自启项也带这个参数）。
/// 配置项 `StartMinimized` 只用于生成自启命令行，**不**参与手动启动的可见性判定：
/// C# 迁移过来的配置默认是 true，若拿它判定，用户正常双击 exe 就会创建隐藏窗口
/// （visible=false），看起来像「点了没反应」（测试第 4 轮 DEF-1）。
fn should_start_hidden(arg_minimized: bool) -> bool {
    arg_minimized
}

enum NetMsg { Chain(String), Latency(String) }

pub struct App {
    sh: Arc<Shared>, tx: mpsc::Sender<Msg>, rx: mpsc::Receiver<Msg>,
    items: Vec<WallpaperItem>, thumbs: std::collections::HashMap<String, PathBuf>, thumb_uv: std::collections::HashMap<String, egui::Rect>,
    enabled: Vec<bool>, channel: String, page: u32, generation: u64, loading: bool, status: String,
    source_order: Vec<String>, group: Option<String>, favorites_view: bool, empty_note: Option<String>,
    auto: bool, interval: u32, scope: Vec<bool>, scope_fav: bool, next_at: Instant, rot_idx: usize,
    fill: FillMode, per_monitor: bool, preview: Option<WallpaperItem>, favs: Vec<ponyo_core::store::FavRecord>, fav_path: PathBuf, hist_path: PathBuf,
    sys: Option<SysHooks>, cfg: ponyo_core::config::AppConfig, cfg_path: PathBuf, autostart: bool,
    chain: Arc<Chain>, net_tx: mpsc::Sender<NetMsg>, net_rx: mpsc::Receiver<NetMsg>, net_chain: String, net_latency: String,
    start_hidden: bool, first_frame: bool, quitting: bool, scope_cursor: usize, settings_measured: bool, last_rot: Option<String>,
    settings_open: bool, settings_first: bool, confirm_clean: bool, wipe_step: u8,
    advanced_pwd: String, advanced_msg: String, cache_dir_edit: String, settings_msg: String,
    show_api_key: bool, tray_click: TrayClickState,
}

fn autostart_get() -> bool { std::process::Command::new("reg").args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "PonyoWallpaper"]).output().map(|o| o.status.success()).unwrap_or(false) }
fn autostart_set(on: bool, hidden: bool) {
    let k = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let exe = std::env::current_exe().map(|p| if hidden { format!("\"{}\" --minimized", p.display()) } else { format!("\"{}\"", p.display()) }).unwrap_or_default();
    let _ = if on { std::process::Command::new("reg").args(["add", k, "/v", "PonyoWallpaper", "/d", &exe, "/f"]).output() } else { std::process::Command::new("reg").args(["delete", k, "/v", "PonyoWallpaper", "/f"]).output() };
}

fn log_failure(path: &std::path::Path, msg: &str) {
    log_line(path, msg);
}

fn log_line(path: &std::path::Path, msg: &str) {
    let line = format!("{} {}", ponyo_core::store::now_iso(), ponyo_core::net::mirror::redact(msg));
    let _ = std::fs::OpenOptions::new().create(true).append(true).open(path).and_then(|mut f| std::io::Write::write_all(&mut f, format!("{line}\n").as_bytes()));
}

/// egui 的 FileLoader 要求 `file:///C:/...`：去掉 `file://` 后必须是 `/C:/...`，
/// 否则会被当成 UNC 主机名 `C:`，Windows 上直接 os error 5。
fn file_uri(path: &std::path::Path) -> String {
    let p = path.display().to_string().replace('\\', "/");
    format!("file:///{}", p.trim_start_matches('/'))
}

/// 运行时才会出现的本地化错误文案（系统/native-tls/网络栈），源码里的字面量收不到，
/// 这里显式列出，供 build.rs 收集字形与完整性测试使用。
#[cfg(test)]
const RUNTIME_TEXT: &str = "安全包中没有可用的凭证证书门槛金点费连接超时拒绝访问权限网络无法解析失败地址文件不存在已存在磁盘空间内存参数错误状态服务不可用初始化设备资源繁忙锁定管道中断取消操作不支持未知异常系统配置注册表进程线程句柄无效格式数据长度范围越界溢出下溢除零算术断言索引空值指针类型转换编码解码字符字节平台调用返回重试主机端口代理链吊销过期握手套接字名称域名路由网关防火墙安全提供程序函数不正确句柄无效磁盘已满设备未就绪网络不可达连接被重置远程主机强迫关闭了一个现有的连接由于目标计算机积极拒绝无法连接套接字操作遇到了错误一个非阻塞套接字操作无法立即完成正在处理中";

pub struct SysHooks { _tray: tray_icon::TrayIcon, tray_id: tray_icon::TrayIconId, _hk: global_hotkey::GlobalHotKeyManager, next_id: u32, prev_id: u32, m_next: tray_icon::menu::MenuId, m_prev: tray_icon::menu::MenuId, m_show: tray_icon::menu::MenuId, m_quit: tray_icon::menu::MenuId }

/// 托盘左键去重：单击/双击都唤回窗口，但双击会产生连续的 Click/DoubleClick，500ms 内只处理一次。
#[derive(Default)]
struct TrayClickState { last_show: Option<Instant> }

impl TrayClickState {
    fn should_show(&mut self, button: tray_icon::MouseButton, state: tray_icon::MouseButtonState, double: bool, now: Instant) -> bool {
        if button != tray_icon::MouseButton::Left { return false; }
        if !double && state != tray_icon::MouseButtonState::Up { return false; }
        if self.last_show.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(500)) { return false; }
        self.last_show = Some(now);
        true
    }
}

fn restore_main_window(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
}

fn sys_hooks() -> Option<SysHooks> {
    use global_hotkey::hotkey::{Code, HotKey, Modifiers};
    use tray_icon::menu::{Menu, MenuItem};
    let mut px = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32u32 { for x in 0..32u32 { let d = ((x as i32 - 16).pow(2) + (y as i32 - 16).pow(2)) as f32; px.extend_from_slice(&[40, (120 + y * 3) as u8, 230, if d < 225.0 { 255 } else { 0 }]); } }
    let menu = Menu::new();
    let (n, p, sh, q) = (MenuItem::new("下一张", true, None), MenuItem::new("上一张", true, None), MenuItem::new("显示主窗口", true, None), MenuItem::new("退出", true, None));
    menu.append_items(&[&n, &p, &sh, &q]).ok()?;
    let tray = tray_icon::TrayIconBuilder::new().with_menu(Box::new(menu)).with_menu_on_left_click(false)
        .with_tooltip("Ponyo 壁纸").with_icon(tray_icon::Icon::from_rgba(px, 32, 32).ok()?).build().ok()?;
    let hk = global_hotkey::GlobalHotKeyManager::new().ok()?;
    let (hn, hp) = (HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyN), HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyP));
    let _ = hk.register(hn); let _ = hk.register(hp);
    Some(SysHooks { tray_id: tray.id().clone(), _tray: tray, _hk: hk, next_id: hn.id(), prev_id: hp.id(), m_next: n.id().clone(), m_prev: p.id().clone(), m_show: sh.id().clone(), m_quit: q.id().clone() })
}

const GROUPS: &[(&str, &str)] = &[("风景", "100n"), ("摄影", "100p"), ("人物", "001"), ("动漫", "010")];

/// 当前浏览要请求的二级频道：一级类目 = 该类全部频道，二级频道 = 单个频道。
fn fetch_channels(group: Option<&str>, channel: &str) -> Vec<String> {
    match group {
        Some(g) => ponyo_core::channels::group_channels(g).into_iter().map(String::from).collect(),
        None => vec![channel.to_string()],
    }
}

/// 缩略图候选：源缩略图 → 回退缩略图 → 原图（GitHub 等源可能只有原图直链）。
fn thumb_urls(it: &WallpaperItem) -> Vec<String> {
    let mut v = vec![it.thumb.clone()];
    if !it.thumb_fallback.is_empty() { v.push(it.thumb_fallback.clone()); }
    if !it.path.is_empty() { v.push(it.path.clone()); }
    let mut out = Vec::new();
    for u in v.into_iter().filter(|s| !s.trim().is_empty()) {
        if !out.contains(&u) { out.push(u); }
    }
    out
}

fn thumb_dest(sh: &Shared, it: &WallpaperItem) -> PathBuf {
    sh.thumb_dir.join(format!("{}.jpg", it.store_id().replace(['/', '\\', ':'], "_")))
}

/// 16:9 center-crop 的 UV：只显示图片中间能填满卡片的那部分，避免拉伸变形。
fn crop_uv(size: (u32, u32)) -> egui::Rect {
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let target = 16.0 / 9.0;
    if w / h > target {
        let f = (h * target) / w;
        egui::Rect::from_min_max(egui::pos2((1.0 - f) * 0.5, 0.0), egui::pos2((1.0 + f) * 0.5, 1.0))
    } else {
        let f = w / (h * target);
        egui::Rect::from_min_max(egui::pos2(0.0, (1.0 - f) * 0.5), egui::pos2(1.0, (1.0 + f) * 0.5))
    }
}

/// 图墙网格：按当前可用宽度重算列数、卡片宽度和水平间距，保证最右列不溢出。
fn grid_layout(available: f32) -> (usize, f32, f32) {
    let available = available.max(1.0);
    let gap = 10.0;
    let cols = ((available + gap) / 250.0).floor().max(2.0).min(6.0) as usize;
    let card_w = ((available - gap * (cols as f32 - 1.0)) / cols as f32).max(1.0);
    (cols, card_w, gap)
}

/// 顶栏宽度预算：右侧「设置」永远保留固定宽度，左侧内容只能使用剩余空间。
fn top_bar_widths(full: f32) -> (f32, f32, f32) {
    let right = 76.0;
    let gap = 8.0;
    ((full - right - gap).max(0.0), right, gap)
}

/// 分辨率档位（对齐 C# `MainForm.ResTiers`：v1.2.0 由 3 档 → 6 档）。
const RESOLUTION_TIERS: &[(&str, &str)] = &[
    ("1080p", "1920x1080"),
    ("2K", "2560x1440"),
    ("4K", "3840x2160"),
    ("5K", "5120x2880"),
    ("8K", "7680x4320"),
    ("10K", "10240x4320"),
];

/// 目标显示器筛选（R-4 边界）：
/// - `targets` 为空 → 全部显示器；
/// - 非空 → 只保留 `targets` 里且当前仍连接着的（保持显示器枚举顺序，重复目标自然去重）；
/// - 若筛选结果为空（目标全不在线）→ 回退为全部，保证不返回空集让上层除零。
fn select_target_monitors(monitors: &[ponyo_platform::MonitorId], targets: &[String]) -> Vec<ponyo_platform::MonitorId> {
    if targets.is_empty() {
        return monitors.iter().map(|m| m.clone()).collect();
    }
    let picked: Vec<_> = monitors
        .iter()
        .filter(|m| targets.iter().any(|t| t.as_str() == m.0.as_str()))
        .map(|m| m.clone())
        .collect();
    if picked.is_empty() {
        monitors.iter().map(|m| m.clone()).collect()
    } else {
        picked
    }
}

/// 每屏独立取图的下标（R-4）：第 i 块屏取 `batch[(offset + i) % batch_len]`。
/// `batch_len == 0` 或 `monitor_count == 0` 返回空（不除零）；屏幕数超过批次大小回绕。
fn per_monitor_picks(batch_len: usize, monitor_count: usize, offset: u64) -> Vec<usize> {
    if batch_len == 0 || monitor_count == 0 {
        return Vec::new();
    }
    let base = (offset % batch_len as u64) as usize;
    (0..monitor_count).map(|i| (base + i) % batch_len).collect()
}

/// DPI 缩放：逻辑尺寸（点）按 `pixels_per_point` 换成物理像素。
/// 非正 DPI 回退 1.0（不缩放）；clamp 到 0.5–4.0 避免缩放比例异常把控件撑爆。
fn dpi_px(points: f32, pixels_per_point: f32) -> f32 {
    let s = if pixels_per_point > 0.0 { pixels_per_point.clamp(0.5, 4.0) } else { 1.0 };
    (points * s).max(1.0)
}

/// 角标（卡片左上角源标签徽章）DP I 缩放几何：返回 `(inset, pad_x, pad_y, radius_px)`。
fn corner_mark_size(pixels_per_point: f32) -> (f32, f32, f32, f32) {
    (
        dpi_px(6.0, pixels_per_point),
        dpi_px(6.0, pixels_per_point),
        dpi_px(2.0, pixels_per_point),
        dpi_px(6.0, pixels_per_point),
    )
}

/// 菜单箭头 DPI 缩放尺寸：返回 `(宽, 高)`。
fn arrow_size(pixels_per_point: f32) -> (f32, f32) {
    (dpi_px(10.0, pixels_per_point), dpi_px(6.0, pixels_per_point))
}

fn menu_button<'a>(ui: &mut egui::Ui, text: &'a str, add: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    let resp = egui::containers::menu::MenuButton::from_button(egui::Button::new(text)).ui(ui, add).0;
    paint_menu_arrow(ui, resp.rect);
    resp
}

/// 菜单箭头：尺寸按 `ui.ctx().pixels_per_point()` 缩放（高 DPI 下不缩成小点）。
fn paint_menu_arrow(ui: &egui::Ui, rect: egui::Rect) {
    let (w, h) = arrow_size(ui.ctx().pixels_per_point());
    let r = egui::Rect::from_center_size(rect.right_center() - egui::vec2(w * 1.2, 0.0), egui::vec2(w, h));
    ui.painter().add(egui::Shape::convex_polygon(
        vec![r.left_top(), r.right_top(), r.center_bottom()],
        theme::text(ui.ctx()),
        egui::Stroke::new(1.0, theme::border(ui.ctx())),
    ));
}

fn ensure_thumb(sh: &Shared, tx: &mpsc::Sender<Msg>, it: &WallpaperItem) {
    let id = it.store_id();
    let dest = thumb_dest(sh, it);
    if dest.exists() && ponyo_core::sources::cached_image_ok(&dest) {
        let _ = tx.send(Msg::Thumb(id, dest));
        return;
    }
    if dest.exists() { let _ = std::fs::remove_file(&dest); }
    match download_to(&sh.http, &thumb_urls(it), &dest) {
        Ok(()) => { let _ = tx.send(Msg::Thumb(id, dest)); }
        Err(e) => {
            let msg = format!("缩略图失败 {id}：{}", ponyo_core::net::mirror::redact(&e));
            log_failure(&sh.log_path, &msg);
            let _ = tx.send(Msg::ThumbFail(id));
        }
    }
}

fn open_proxy_guide(data_dir: &std::path::Path) -> Result<PathBuf, String> {
    let path = data_dir.join("代理指引.txt");
    let text = "PonyoWallpaper 代理填写指南\n\n\
1. 配置文件位置：%LOCALAPPDATA%\\PonyoWallpaper\\data\\config.json\n\
2. ProxyUrls / ManualProxy 支持：\n\
   - http://127.0.0.1:7890\n\
   - socks5h://127.0.0.1:1080\n\
   - 可在主机前内嵌账号口令（用 @ 分隔），支持 http 与 socks5h。\n\
3. CfProxyUrls 可填写自建反代地址，多个地址按顺序尝试。\n\
4. ManualProxyLocked=true 时只使用 ManualProxy，不自动切换。\n\
5. 本程序不会把默认反代地址写入日志或错误信息。\n";
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    std::process::Command::new("explorer").arg(&path).spawn().map_err(|e| e.to_string())?;
    Ok(path)
}

fn chain_input(cfg: &ponyo_core::config::AppConfig) -> ChainInput {
    ChainInput {
        mirrors: cfg.cf_proxy_urls.clone().unwrap_or_default(),
        proxies: cfg.proxy_urls.clone().unwrap_or_default(),
        proxy_user: cfg.proxy_user.clone(),
        proxy_pass: cfg.proxy_password.clone(),
        manual_proxy: cfg.manual_proxy.clone(),
        manual_locked: cfg.manual_proxy_locked,
        preferred: cfg.preferred_chain.clone(),
    }
}

fn scope_flags(keys: &[String]) -> (Vec<bool>, bool) {
    let flags = GROUPS.iter().map(|(name, _)| {
        let chans = ponyo_core::channels::group_channels(name);
        !chans.is_empty() && chans.iter().any(|k| keys.iter().any(|s| s == k))
    }).collect();
    (flags, keys.iter().any(|k| k == "fav"))
}

fn group_selected(keys: &[String], group: &str) -> bool {
    ponyo_core::channels::group_channels(group).iter().any(|k| keys.iter().any(|s| s == k))
}

fn channel_selected(keys: &[String], key: &str) -> bool { keys.iter().any(|k| k == key) }

impl App {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        install_cjk_font(&cc.egui_ctx);
        let _ = RESTORE_CTX.set(cc.egui_ctx.clone());
        let base = ponyo_core::paths::AppPaths::detect("");
        // 首次运行（尚无配置文件）时默认显示窗口：C# 迁移默认 StartMinimized=true，
        // 新装用户双击 exe 若直接隐藏到托盘子会以为「没反应」。之后按用户设置走。
        let first_run = !base.config_file().exists();
        let mut cfg = ponyo_core::config::AppConfig::load(&base.config_file());
        cfg.migrate();
        if first_run { cfg.start_minimized = false; }
        let paths = ponyo_core::paths::AppPaths::detect(&cfg.cache_dir_path);
        paths.ensure();
        // DEF-6：把「代理 407，已回退直连」写进同一份 ponyo.log（不打印代理 URL/凭据）。
        ponyo_core::sources::set_proxy_log_path(paths.logs().join("ponyo.log"));
        // 启动清理旧版本残留的坏缓存（HTML 错误页等），避免灰块/红框。仅删非图片头文件。
        let (bad_full, _) = ponyo_core::sources::clean_bad_cache(&paths.full_dir());
        let (bad_thumb, _) = ponyo_core::sources::clean_bad_cache(&paths.thumb_dir());
        if bad_full + bad_thumb > 0 {
            log_line(&paths.logs().join("ponyo.log"), &format!("启动清理坏缓存：原图 {bad_full} 个，缩略图 {bad_thumb} 个"));
        }
        let chain = Arc::new(Chain::new(chain_input(&cfg)));
        theme::apply(&cc.egui_ctx, cfg.theme);
        let sh = Arc::new(Shared {
            srcs: vec![Box::new(Qh360), Box::new(WallpaperCave), Box::new(GitHub::new(Some(paths.data()))), Box::new(Wallhaven::new(chain.clone(), cfg.api_key.clone()))],
            http: UreqHttp::new(), setter: ponyo_platform::default_setter(), thumb_dir: paths.thumb_dir(), full_dir: paths.full_dir(), log_path: paths.logs().join("ponyo.log"),
        });
        let (tx, rx) = mpsc::channel();
        let (net_tx, net_rx) = mpsc::channel();
        let start_hidden = should_start_hidden(std::env::args().any(|a| a == "--minimized"));
        let mut a = App { sh, tx, rx, items: vec![], thumbs: Default::default(), thumb_uv: Default::default(), enabled: vec![true, true, true, false], channel: "nature_landscape".into(), page: 0, generation: 0, loading: false, status: "就绪".into(),
            source_order: cfg.order(), group: None, favorites_view: false, empty_note: None,
            auto: true, interval: 30, scope: vec![true, true, false, false], scope_fav: false, next_at: Instant::now() + Duration::from_secs(1800), rot_idx: 0, fill: FillMode::Fill, per_monitor: false, preview: None, favs: ponyo_core::store::load_list(&paths.favorites_file()), fav_path: paths.favorites_file(), hist_path: paths.history_file(), sys: sys_hooks(),
            chain: chain.clone(), net_tx, net_rx, net_chain: wallhaven::chain_summary(&chain), net_latency: "未测".into(), cfg, cfg_path: paths.config_file(), autostart: autostart_get(), start_hidden, first_frame: true, quitting: false, scope_cursor: 0, settings_measured: false, last_rot: None, settings_open: false, settings_first: true,
            confirm_clean: false, wipe_step: 0, advanced_pwd: String::new(), advanced_msg: String::new(), cache_dir_edit: String::new(), settings_msg: String::new(), show_api_key: false, tray_click: TrayClickState::default() };
        a.cache_dir_edit = a.cfg.cache_dir_path.clone();
        a.interval = a.cfg.interval_minutes.max(5); a.auto = a.cfg.rotation_enabled; a.fill = FillMode::parse(&a.cfg.fill_mode); a.per_monitor = a.cfg.monitors == "independent";
        let (flags, fav) = scope_flags(a.cfg.rotation_channels.as_deref().unwrap_or_default());
        a.scope = flags; a.scope_fav = fav;
        let en = a.cfg.enabled(); for (i, k) in ["qh360", "wallpapercave", "github", "wallhaven"].iter().enumerate() { a.enabled[i] = en.iter().any(|e| e == k); }
        a.reorder_sources();
        if a.enabled.iter().all(|b| !*b) { a.enabled[0] = true; }
        a.next_at = Instant::now() + Duration::from_secs(a.interval as u64 * 60);
        // 启动即写一条日志，确保 ponyo.log 能反映每次启动（隐藏到托盘时也有记录）。
        log_line(&a.sh.log_path, &format!(
            "=== 启动 v{} start_hidden={} cache={} 源={} 轮换={}分 ===",
            env!("CARGO_PKG_VERSION"), a.start_hidden, a.sh.full_dir.display(),
            a.source_order.join(","), a.interval));
        let saved_view = a.cfg.sub.clone();
        match saved_view.as_str() {
            "fav" => a.show_favorites(),
            s if s.starts_with("grp:") => a.select_group(&s[4..]),
            s if ponyo_core::channels::find(s).is_some() => { a.channel = s.to_string(); a.reload(); }
            _ => a.reload(),
        }
        a
    }

    fn reload(&mut self) { self.favorites_view = false; self.generation += 1; self.items.clear(); self.page = 0; self.loading = false; self.more(); }

    /// 切到收藏视图：直接渲染本地收藏，不再请求网络。
    fn show_favorites(&mut self) {
        self.favorites_view = true;
        self.group = None;
        self.generation += 1;
        self.items = ponyo_core::store::fav_candidates(&self.favs);
        for it in self.items.clone() {
            if self.thumbs.contains_key(&it.store_id()) { continue; }
            let (sh, tx) = (self.sh.clone(), self.tx.clone());
            std::thread::spawn(move || ensure_thumb(&sh, &tx, &it));
        }
        self.page = 1;
        self.loading = false;
        self.empty_note = self.items.is_empty().then(|| "收藏夹为空：浏览时点卡片上的「收藏」即可加入".to_string());
        self.status = if self.items.is_empty() { "收藏夹为空".into() } else { format!("收藏 {} 张", self.items.len()) };
        self.cfg.sub = "fav".into();
        self.cfg.save(&self.cfg_path);
    }

    /// 一级分类整体选中：取该类目全部二级频道，并进入浏览视图。
    fn select_group(&mut self, group: &str) {
        self.favorites_view = false;
        self.group = Some(group.to_string());
        self.empty_note = None;
        self.cfg.sub = format!("grp:{group}");
        self.cfg.save(&self.cfg_path);
        self.reload();
    }

    fn toggle_scope_channel(&mut self, key: &str) {
        let mut keys = ponyo_core::channels::RotationScope::from_groups(&self.scope, self.scope_fav).channels;
        if let Some(i) = keys.iter().position(|k| k == key) { keys.remove(i); } else { keys.push(key.to_string()); }
        if keys.is_empty() { keys = ponyo_core::channels::ALL.iter().map(|c| c.key.to_string()).collect(); }
        self.cfg.rotation_channels = Some(keys);
        let (flags, fav) = scope_flags(self.cfg.rotation_channels.as_deref().unwrap_or_default());
        self.scope = flags; self.scope_fav = fav;
        self.cfg.save(&self.cfg_path);
    }

    /// 按 source_order 重排源列表（拖动排序后调用）。
    fn reorder_sources(&mut self) {
        let keys: Vec<&'static str> = self.sh.srcs.iter().map(|s| s.key()).collect();
        self.source_order = ponyo_core::config::normalize_order(Some(&self.source_order));
        self.source_order.retain(|k| keys.contains(&k.as_str()));
        for k in keys { if !self.source_order.iter().any(|x| x == k) { self.source_order.push(k.to_string()); } }
    }

    /// 启用且按用户排序的源下标。
    fn enabled_indices(&self) -> Vec<usize> {
        self.source_order.iter().filter_map(|k| self.sh.srcs.iter().position(|s| s.key() == k))
            .filter(|i| self.enabled.get(*i).copied().unwrap_or(false)).collect()
    }

    fn more(&mut self) {
        if self.loading { return; }
        self.loading = true; self.page += 1;
        let (sh, tx, gn, page, ch) = (self.sh.clone(), self.tx.clone(), self.generation, self.page, self.channel.clone());
        let resolution = self.cfg.resolution.clone();
        let sorting = self.cfg.sorting.clone();
        let group = self.group.clone();
        let en = self.enabled_indices();
        std::thread::spawn(move || {
            let scope_desc = group.as_deref().map(|g| format!("类目:{g}")).unwrap_or_else(|| format!("频道:{ch}"));
            log_line(&sh.log_path, &format!("拉取开始 第{page}页 {scope_desc} 源={:?}", en.iter().map(|i| sh.srcs[*i].key()).collect::<Vec<_>>()));
            let mut all = vec![]; let mut used = vec![]; let mut seen = std::collections::HashSet::new();
            for ch in fetch_channels(group.as_deref(), &ch) {
                let req = FetchRequest { page: if group.is_some() { 1 } else { page }, per_page: if group.is_some() { 4 } else { 12 }, channel_key: ch, resolution: resolution.clone(), sorting: sorting.clone(), ..Default::default() };
                for i in &en {
                    match sh.srcs[*i].fetch(&sh.http, &req) {
                        Ok(v) if !v.is_empty() => {
                            log_line(&sh.log_path, &format!("源 {}: {} 条", sh.srcs[*i].key(), v.len()));
                            if !used.contains(&sh.srcs[*i].key()) { used.push(sh.srcs[*i].key()); }
                            for it in v { if seen.insert(it.store_id()) { all.push(it); } }
                        }
                        Ok(_) => log_line(&sh.log_path, &format!("源 {}: 0 条", sh.srcs[*i].key())),
                        Err(e) => log_line(&sh.log_path, &format!("源 {} 失败: {}", sh.srcs[*i].key(), ponyo_core::net::mirror::redact(&e))),
                    }
                }
            }
            let note = if all.is_empty() { format!("第 {page} 页，没有取到图片") } else { format!("第 {page} 页，来源 {}", used.join("/")) };
            let _ = tx.send(Msg::Page(gn, all.clone(), note));
            for it in all {
                ensure_thumb(&sh, &tx, &it);
            }
        });
    }

    fn apply(&self, it: &WallpaperItem) {
        let (sh, tx, it, fill, hp, ch, lim) = (self.sh.clone(), self.tx.clone(), it.clone(), self.fill, self.hist_path.clone(), self.channel.clone(), self.cfg.cache_limit_mb as u64 * 1024 * 1024);
        let _ = tx.send(Msg::Status(format!("正在下载 {}...", it.store_id())));
        std::thread::spawn(move || {
            let dest = sh.full_dir.join(format!("{}.jpg", it.store_id().replace(['/', '\\', ':'], "_")));
            let r = if dest.exists() && ponyo_core::sources::cached_image_ok(&dest) { Ok(()) } else {
                if dest.exists() { let _ = std::fs::remove_file(&dest); log_line(&sh.log_path, &format!("缓存损坏，已删除重下: {}", it.store_id())); }
                download_to(&sh.http, &cdn_candidates(&it.path), &dest)
            };
            let s = match r.and_then(|_| sh.setter.set_all(&dest, fill)) {
                Ok(()) => {
                    let _ = ponyo_core::store::history_append(&hp, &ponyo_core::store::HistoryRecord { id: it.store_id(), applied_at: ponyo_core::store::now_iso(), channel: ch, resolution: it.resolution.clone(), purity: it.purity.clone(), page_url: it.page_url.clone(), local_path: dest.display().to_string(), file_size: std::fs::metadata(&dest).map(|m| m.len() as i64).unwrap_or(0) });
                    ponyo_core::store::trim_cache(&sh.full_dir, lim, &[dest.clone()]);
                    format!("已设为壁纸：{}", it.store_id())
                }
                Err(e) => {
                    let msg = format!("设置失败 {}：{}", it.store_id(), ponyo_core::net::mirror::redact(&e));
                    log_failure(&sh.log_path, &msg);
                    let _ = tx.send(Msg::Notify(msg.clone()));
                    msg
                }
            };
            let _ = tx.send(Msg::Status(s));
        });
    }

    /// 每屏独立：按显示器数量取连续 N 张，分别设置。
    fn apply_multi(&self, its: Vec<WallpaperItem>) {
        let (sh, tx, fill) = (self.sh.clone(), self.tx.clone(), self.fill);
        let targets = self.cfg.target_monitors.clone();
        std::thread::spawn(move || {
            if its.is_empty() {
            let _ = tx.send(Msg::Status("没有可分配的壁纸".into()));
            return;
        }
        let mons = match sh.setter.monitors() {
                Ok(m) if !m.is_empty() => select_target_monitors(&m, &targets),
                _ => {
                    let msg = "读取显示器失败".to_string();
                    log_failure(&sh.log_path, &msg);
                    let _ = tx.send(Msg::Notify(msg.clone()));
                    let _ = tx.send(Msg::Status(msg));
                    return;
                }
            };
            let mut map = Vec::new();
            for (i, m) in mons.iter().enumerate() {
                let it = &its[i % its.len()];
                let dest = sh.full_dir.join(format!("{}.jpg", it.store_id().replace(['/', '\\', ':'], "_")));
                if !(dest.exists() && ponyo_core::sources::cached_image_ok(&dest)) {
                    if dest.exists() { let _ = std::fs::remove_file(&dest); }
                    if let Err(e) = download_to(&sh.http, &cdn_candidates(&it.path), &dest) {
                        let msg = format!("下载失败 {}：{}", it.store_id(), ponyo_core::net::mirror::redact(&e));
                        log_failure(&sh.log_path, &msg);
                        let _ = tx.send(Msg::Notify(msg.clone()));
                        let _ = tx.send(Msg::Status(msg));
                        return;
                    }
                }
                map.push((m.clone(), dest));
            }
            let s = match sh.setter.set_per_monitor(&map, fill) {
                Ok(()) => format!("已为 {} 块屏幕分别设置壁纸", map.len()),
                Err(e) => {
                    let msg = format!("设置失败：{}", ponyo_core::net::mirror::redact(&e));
                    log_failure(&sh.log_path, &msg);
                    let _ = tx.send(Msg::Notify(msg.clone()));
                    msg
                }
            };
            let _ = tx.send(Msg::Status(s));
        });
    }

    fn next(&mut self, d: isize) {
        let favs = ponyo_core::store::fav_candidates(&self.favs);
        let seed = self.rotation_seed();
        let keys = self.cfg.rotation_channels.clone().unwrap_or_default();
        let mut choices: Vec<Choice> = match ponyo_core::channels::pick_rotation_channel(&keys, self.last_rot.as_deref().filter(|_| d >= 0), seed) {
            Some(k) => vec![Choice::Channel(k)],
            None => vec![],
        };
        if self.scope_fav && !favs.is_empty() { choices.push(Choice::Favorite); }
        if choices.is_empty() { return; }
        let step = if d < 0 { -1 } else { 1 };
        self.scope_cursor = (self.scope_cursor as isize + step).rem_euclid(choices.len() as isize) as usize;
        match choices[self.scope_cursor].clone() {
            Choice::Favorite => {
                if let Some(it) = ponyo_core::store::pick_favorite(&self.favs, self.last_rot.as_deref(), seed) {
                    self.last_rot = Some(it.store_id());
                    self.rot_idx += 1;
                    self.apply(&it);
                }
            }
            Choice::Channel(key) => {
                let (sh, tx, gn) = (self.sh.clone(), self.tx.clone(), self.generation);
                let resolution = self.cfg.resolution.clone();
                let sorting = self.cfg.sorting.clone();
                let targets = self.cfg.target_monitors.clone();
                let en = self.enabled_indices();
                let multi = self.per_monitor && self.sh.setter.capabilities().per_monitor;
                std::thread::spawn(move || {
                    let req = FetchRequest { page: 1, per_page: 24, channel_key: key, resolution, sorting, ..Default::default() };
                    let mut batch = Vec::new();
                    for i in en { if let Ok(v) = sh.srcs[i].fetch(&sh.http, &req) { batch.extend(v); } }
                    if batch.is_empty() { let _ = tx.send(Msg::Status("所选范围暂无壁纸".into())); }
                    else if multi {
                        let mons = sh.setter.monitors().unwrap_or_default();
                        let selected = select_target_monitors(&mons, &targets);
                        let picks = per_monitor_picks(batch.len(), selected.len(), gn);
                        if picks.is_empty() {
                            let _ = tx.send(Msg::Status("没有可用显示器".into()));
                        } else {
                            let its: Vec<_> = picks.iter().map(|k| batch[*k].clone()).collect();
                            let _ = tx.send(Msg::RotateMulti(its));
                        }
                    } else {
                        let _ = tx.send(Msg::Rotate(batch[(gn as usize) % batch.len()].clone()));
                    }
                });
            }
        }
        self.next_at = Instant::now() + Duration::from_secs(self.interval as u64 * 60);
    }

    fn rotation_seed(&self) -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as u64).unwrap_or(0)
            ^ (self.rot_idx as u64).wrapping_mul(6364136223846793005)
    }

    fn refresh_latency(&mut self) {
        self.net_latency = "测速中...".into();
        let (sh, link, tx, chain) = (self.sh.clone(), self.chain.current(), self.net_tx.clone(), self.chain.clone());
        std::thread::spawn(move || {
            let _ = tx.send(NetMsg::Chain(wallhaven::chain_summary(&chain)));
            let r = wallhaven::measure_latency(&sh.http, &link);
            let _ = tx.send(NetMsg::Latency(match r { Ok(ms) if ms < 2000 => format!("{ms} ms"), Ok(ms) => format!("{ms} ms（偏慢）"), Err(e) => e }));
        });
    }
}

fn install_cjk_font(ctx: &egui::Context) {
    if let Some(b) = embedded_font() {
        let mut f = egui::FontDefinitions::default();
        f.font_data.insert("cjk".into(), Arc::new(egui::FontData::from_static(b)));
        for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] { f.families.entry(fam).or_default().push("cjk".into()); }
        ctx.set_fonts(f);
        return;
    }
    for p in ["C:/Windows/Fonts/msyh.ttc", "C:/Windows/Fonts/simhei.ttf", "/System/Library/Fonts/PingFang.ttc", "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"] {
        if let Ok(b) = std::fs::read(p) {
            let mut f = egui::FontDefinitions::default();
            f.font_data.insert("cjk".into(), Arc::new(egui::FontData::from_owned(b)));
            for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] { f.families.entry(fam).or_default().push("cjk".into()); }
            ctx.set_fonts(f); return;
        }
    }
}

fn embedded_font() -> Option<&'static [u8]> {
    let b = include_bytes!("../assets/PonyoCJK.ttf");
    (!b.is_empty()).then_some(b as &'static [u8])
}

/// 构建脚本收集的全部源码字形；字体子集必须覆盖这些字符。
#[cfg(test)]
fn font_glyphs() -> &'static str { include_str!(concat!(env!("OUT_DIR"), "/glyphs.txt")) }

#[cfg(test)]
mod tests {
    use super::*;

    /// 防止「库」这类文案字符再次漏进子集：逐个码位用 fontdue 式最小 cmap 检查。
    #[test]
    fn embedded_subset_covers_all_source_glyphs() {
        let font = embedded_font().expect("embedded font");
        let runtime: String = font_glyphs().chars().chain(RUNTIME_TEXT.chars()).collect();
        let missing: Vec<char> = runtime.chars().filter(|c| !c.is_ascii() && !cmap_has(font, *c)).collect();
        assert!(missing.is_empty(), "font subset missing {} glyphs: {:?}", missing.len(), &missing[..missing.len().min(40)]);
    }

    #[test]
    fn file_uri_uses_three_slashes() {
        let uri = file_uri(std::path::Path::new(r"C:\Users\admin\cache\thumb\a.jpg"));
        assert_eq!(uri, "file:///C:/Users/admin/cache/thumb/a.jpg");
        assert!(!uri.contains('\\'));
    }

    #[test]
    fn crop_uv_keeps_16_9_center() {
        let wide = crop_uv((3200, 1080));
        assert!((wide.width() - 0.6).abs() < 0.01);
        assert!((wide.center().x - 0.5).abs() < 0.001);
        let tall = crop_uv((1080, 3200));
        assert!((tall.height() - 0.18984375).abs() < 0.01);
        assert!((tall.center().y - 0.5).abs() < 0.001);
        assert_eq!(crop_uv((1600, 900)), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)));
    }

    #[test]
    fn tray_left_click_opens_once_and_right_click_never_opens() {
        use tray_icon::{MouseButton, MouseButtonState};
        let mut s = TrayClickState::default();
        let t0 = Instant::now();
        assert!(s.should_show(MouseButton::Left, MouseButtonState::Up, false, t0));
        assert!(!s.should_show(MouseButton::Left, MouseButtonState::Up, false, t0 + Duration::from_millis(120)));
        assert!(!s.should_show(MouseButton::Left, MouseButtonState::Down, false, t0 + Duration::from_millis(600)));
        assert!(!s.should_show(MouseButton::Right, MouseButtonState::Up, false, t0 + Duration::from_millis(900)));
        assert!(s.should_show(MouseButton::Left, MouseButtonState::Up, true, t0 + Duration::from_millis(1200)));
    }

    #[test]
    fn normal_start_is_visible_unless_minimized_requested() {
        // 正常双击（无 --minimized）必须可见，即使配置里 StartMinimized=true 也一样：
        // DEF-1 的实测现象就是配置默认 true 把普通启动也隐藏了。
        assert!(!should_start_hidden(false), "normal start must be visible");
        // 只有自启项/带参启动才隐藏（autostart_set(on, true) 会写 --minimized）。
        assert!(should_start_hidden(true), "autostart passes --minimized");
    }

    #[test]
    fn second_instance_restore_request_is_consumed_once() {
        // 清掉可能残留的置位，避免与其他测试交叉影响。
        let _ = take_restore_request();
        assert!(!take_restore_request(), "无请求时不应唤回");
        signal_restore();
        signal_restore();
        assert!(take_restore_request(), "有请求时必须唤回一次");
        assert!(!take_restore_request(), "请求消费后必须清零，避免每帧重复恢复");
    }

    #[test]
    fn grid_never_overflows_available_width() {
        for width in [520.0, 800.0, 1280.0, 1600.0, 2400.0] {
            let (cols, card_w, gap) = grid_layout(width);
            let used = cols as f32 * card_w + (cols as f32 - 1.0) * gap;
            assert!(used <= width + 0.01, "width={width} cols={cols} used={used}");
            assert!((2..=6).contains(&cols));
            assert!(card_w >= 200.0, "cards too narrow at width={width}: {card_w}");
        }
    }

    #[test]
    fn square_thumbnail_is_center_cropped_not_letterboxed() {
        let uv = crop_uv((93, 93));
        assert!((uv.width() - 1.0).abs() < 0.001 && uv.height() < 1.0, "square image must crop top/bottom: {uv:?}");
        assert!((uv.center().y - 0.5).abs() < 0.001);
        assert!((uv.height() - 9.0 / 16.0).abs() < 0.001);
        assert!((uv.top() - (0.5 - 9.0 / 32.0)).abs() < 0.001);
    }

    #[test]
    fn top_bar_always_reserves_settings_button() {
        for width in [640.0, 900.0, 1244.0, 1600.0] {
            let (left, right, gap) = top_bar_widths(width);
            assert!(right >= 72.0);
            assert!(left + gap + right <= width + 0.01);
        }
    }

    #[test]
    fn gallery_row_spacing_does_not_add_extra_item_gaps() {
        // 行内间距归零后，总宽必须正好等于 cols*card_w + (cols-1)*gap，
        // 否则 egui 默认的 item_spacing 会额外叠加，把最右列顶出视口。
        let (cols, card_w, gap) = grid_layout(1280.0);
        let total = cols as f32 * card_w + (cols as f32 - 1.0) * gap;
        assert!((total - 1280.0).abs() < 0.01);
    }

    #[test]
    fn target_monitor_selection_boundaries() {
        let mons = vec![ponyo_platform::MonitorId("M1".into()), ponyo_platform::MonitorId("M2".into()), ponyo_platform::MonitorId("M3".into())];
        // 目标为空 → 全部显示器（顺序不变）
        let all = select_target_monitors(&mons, &[]);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].0.as_str(), "M1");
        // 选子集：保持显示器枚举顺序，与目标书写顺序无关
        let targets: Vec<String> = vec!["M3".into(), "M1".into()];
        let picked = select_target_monitors(&mons, &targets);
        assert_eq!(picked.len(), 2);
        assert_eq!(picked[0].0.as_str(), "M1");
        assert_eq!(picked[1].0.as_str(), "M3");
        // 不存在的目标被忽略；全不匹配 → 回退全部（不返回空集）
        let bad: Vec<String> = vec!["M9".into()];
        assert_eq!(select_target_monitors(&mons, &bad).len(), 3);
        // 重复目标自然去重
        let dup: Vec<String> = vec!["M2".into(), "M2".into()];
        assert_eq!(select_target_monitors(&mons, &dup).len(), 1);
        // 无显示器 → 空
        assert!(select_target_monitors(&[], &targets).is_empty());
    }

    #[test]
    fn per_monitor_picks_guard_empty_and_wrap() {
        assert!(per_monitor_picks(0, 3, 0).is_empty());
        assert!(per_monitor_picks(5, 0, 0).is_empty());
        let p = per_monitor_picks(5, 3, 2);
        assert_eq!(p.len(), 3);
        assert_eq!(p[0], 2usize);
        assert_eq!(p[1], 3usize);
        assert_eq!(p[2], 4usize);
        // 屏幕数超过批次大小：回绕且不出界
        let q = per_monitor_picks(3, 5, 1);
        assert_eq!(q.len(), 5);
        for v in &q { assert!(*v < 3usize); }
        assert_eq!(q[0], 1usize);
        assert_eq!(q[2], 0usize);
        // 单张批次：每块屏都取 0
        let s = per_monitor_picks(1, 3, 7);
        assert_eq!(s[0], 0usize);
        assert_eq!(s[2], 0usize);
    }

    #[test]
    fn dpi_scales_corner_mark_and_arrow() {
        // 100% DPI 保持基准几何
        let c = corner_mark_size(1.0);
        assert!((c.0 - 6.0).abs() < 0.001 && (c.1 - 6.0).abs() < 0.001 && (c.2 - 2.0).abs() < 0.001 && (c.3 - 6.0).abs() < 0.001);
        let a = arrow_size(1.0);
        assert!((a.0 - 10.0).abs() < 0.001 && (a.1 - 6.0).abs() < 0.001);
        // 200% DPI 等比放大
        let a2 = arrow_size(2.0);
        assert!((a2.0 - 20.0).abs() < 0.001 && (a2.1 - 12.0).abs() < 0.001);
        assert!((corner_mark_size(1.5).0 - 9.0).abs() < 0.001);
        // 非正 DPI 回退 1.0（不缩放、不产生 0/负尺寸）
        let a0 = arrow_size(0.0);
        assert!((a0.0 - 10.0).abs() < 0.001 && (a0.1 - 6.0).abs() < 0.001);
        let an = arrow_size(-1.0);
        assert!((an.0 - 10.0).abs() < 0.001 && (an.1 - 6.0).abs() < 0.001);
        // 极端高 DPI 被夹到上限
        assert!(arrow_size(99.0).0 <= 40.0);
    }

    #[test]
    fn resolution_tiers_cover_six_cs_tiers() {
        // 对齐 C# MainForm.ResTiers（v1.2.0：3 → 6 档）
        assert_eq!(RESOLUTION_TIERS.len(), 6);
        assert_eq!(RESOLUTION_TIERS[0].0, "1080p");
        assert_eq!(RESOLUTION_TIERS[0].1, "1920x1080");
        assert_eq!(RESOLUTION_TIERS[5].0, "10K");
        assert_eq!(RESOLUTION_TIERS[5].1, "10240x4320");
        assert!(RESOLUTION_TIERS.iter().any(|(l, v)| *l == "5K" && *v == "5120x2880"));
        assert!(RESOLUTION_TIERS.iter().any(|(l, v)| *l == "8K" && *v == "7680x4320"));
        // 默认分辨率在档位内
        assert!(RESOLUTION_TIERS.iter().any(|(_, v)| *v == "2560x1440"));
    }


    fn cmap_has(font: &[u8], ch: char) -> bool {
        if font.len() < 12 { return false; }
        let n = u16::from_be_bytes([font[4], font[5]]);
        let mut cmap = None;
        for i in 0..n as usize {
            let o = 12 + i * 16;
            if &font[o..o + 4] == b"cmap" { cmap = Some(u32::from_be_bytes([font[o + 8], font[o + 9], font[o + 10], font[o + 11]]) as usize); }
        }
        let Some(c) = cmap else { return false };
        let count = u16::from_be_bytes([font[c + 2], font[c + 3]]) as usize;
        let cp = ch as u32;
        for i in 0..count {
            let r = c + 4 + i * 8;
            let sub = c + u32::from_be_bytes([font[r + 4], font[r + 5], font[r + 6], font[r + 7]]) as usize;
            if u16::from_be_bytes([font[sub], font[sub + 1]]) != 4 { continue; }
            let segx2 = u16::from_be_bytes([font[sub + 6], font[sub + 7]]) as usize;
            let ends = sub + 14;
            let starts = ends + segx2 + 2;
            let deltas = starts + segx2;
            let ranges = deltas + segx2;
            for s in 0..segx2 / 2 {
                let end = u16::from_be_bytes([font[ends + s * 2], font[ends + s * 2 + 1]]) as u32;
                let start = u16::from_be_bytes([font[starts + s * 2], font[starts + s * 2 + 1]]) as u32;
                if cp < start || cp > end { continue; }
                let delta = i16::from_be_bytes([font[deltas + s * 2], font[deltas + s * 2 + 1]]) as i32;
                let ro = u16::from_be_bytes([font[ranges + s * 2], font[ranges + s * 2 + 1]]) as usize;
                if ro == 0 { return ((cp as i32 + delta) & 0xFFFF) != 0; }
                let g = ranges + s * 2 + ro + (cp as usize - start as usize) * 2;
                let glyph = u16::from_be_bytes([font[g], font[g + 1]]);
                return (glyph as i32 + delta & 0xFFFF) != 0;
            }
        }
        false
    }
}

impl App {
    fn top_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("tb").show(ui, |ui| {
            ui.add_space(6.0);
            let (left_w, right_w, gap) = top_bar_widths(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(egui::vec2(left_w, 30.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    self.source_menu(ui);
                    self.rotation_menu(ui);
                    self.display_menu(ui);
                    if ui.button("换一批").clicked() { self.reload(); }
                });
                ui.add_space(gap);
                if ui.add_sized([right_w, 30.0], egui::Button::new("设置")).clicked() { self.settings_open = true; self.settings_first = true; }
            });
            ui.add_space(6.0);
        });
    }

    fn source_menu(&mut self, ui: &mut egui::Ui) {
        let label = format!("壁纸源 {}", self.enabled.iter().filter(|b| **b).count());
        let _resp = menu_button(ui, &label, |ui| {
            ui.label(egui::RichText::new("按住条目上下拖动，顺序即拉取与轮换优先级；勾选决定是否启用").size(12.0).color(theme::muted(ui.ctx())));
            ui.add_space(4.0);
            let mut from = None;
            for (pos, key) in self.source_order.clone().iter().enumerate() {
                let Some(idx) = self.sh.srcs.iter().position(|s| s.key() == key) else { continue };
                let id = egui::Id::unique(key.as_str());
                let resp = ui.dnd_drag_source(id, pos, |ui| {
                    egui::Frame::new().fill(theme::surface_2(ui.ctx())).corner_radius(theme::RADIUS_WIDGET).inner_margin(egui::Margin::symmetric(8, 5))
                        .show(ui, |ui| ui.horizontal(|ui| { ui.label(egui::RichText::new("拖动").size(11.0).color(theme::muted(ui.ctx()))); ui.checkbox(&mut self.enabled[idx], self.sh.srcs[idx].display_name()); }));
                }).response;
                if resp.hovered() { ui.painter().rect_stroke(resp.rect, theme::RADIUS_WIDGET, egui::Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.6)), egui::StrokeKind::Inside); }
                if let Some(p) = resp.dnd_release_payload::<usize>() { from = Some((*p, pos)); }
            }
            if let Some((p, to)) = from { self.move_source(p, to); }
        });
    }

    fn move_source(&mut self, from: usize, to: usize) {
        if !ponyo_core::config::move_order(&mut self.source_order, from, to) { return; }
        self.cfg.source_order = Some(self.source_order.clone());
        self.cfg.save(&self.cfg_path);
        self.reload();
    }

    fn rotation_menu(&mut self, ui: &mut egui::Ui) {
        let _resp = menu_button(ui, &format!("轮换 {} 分", self.interval), |ui| {
            ui.checkbox(&mut self.auto, "自动更换");
            ui.label(format!("下一张 {} 秒后", self.next_at.saturating_duration_since(Instant::now()).as_secs()));
            ui.add_space(4.0);
            ui.label(egui::RichText::new("间隔").size(12.0).color(theme::muted(ui.ctx())));
            for m in [10u32, 30, 60, 1440] { if ui.radio_value(&mut self.interval, m, if m < 60 { format!("{m} 分") } else if m == 60 { "1 小时".into() } else { "每天".into() }).clicked() { self.next_at = Instant::now() + Duration::from_secs(m as u64 * 60); } }
            ui.add_space(4.0);
            ui.label(egui::RichText::new("二级分类（多选）").size(12.0).color(theme::muted(ui.ctx())));
            let mut keys = ponyo_core::channels::RotationScope::from_groups(&self.scope, self.scope_fav).channels;
            let mut changed = false;
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for (gname, _) in GROUPS.iter() {
                    let gsel = group_selected(&keys, gname);
                    if ui.selectable_label(gsel, egui::RichText::new(*gname).strong()).clicked() { self.select_group(gname); }
                    for k in ponyo_core::channels::group_channels(gname).iter().copied() {
                        let name = ponyo_core::channels::find(k).map(|c| c.name).unwrap_or(k);
                        let mut on = channel_selected(&keys, k);
                        if ui.checkbox(&mut on, name).changed() {
                            if on { keys.push(k.to_string()); } else { keys.retain(|x| x != k); }
                            changed = true;
                        }
                    }
                }
                if ui.checkbox(&mut self.scope_fav, "收藏").changed() { changed = true; }
            });
            if changed {
                if keys.is_empty() { keys = ponyo_core::channels::ALL.iter().map(|c| c.key.to_string()).collect(); }
                self.cfg.rotation_channels = Some(keys);
                let (f, fav) = scope_flags(self.cfg.rotation_channels.as_deref().unwrap_or_default());
                self.scope = f; self.scope_fav = fav;
                self.cfg.save(&self.cfg_path);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| { if ui.button("上一张").clicked() { self.next(-1); } if ui.button("下一张").clicked() { self.next(1); } });
        });
    }

    fn display_menu(&mut self, ui: &mut egui::Ui) {
        let _resp = menu_button(ui, &format!("显示 {}", self.fill.label()), |ui| {
            ui.label(egui::RichText::new("填充方式").size(12.0).color(theme::muted(ui.ctx())));
            let caps = self.sh.setter.capabilities();
            for m in FillMode::ALL { ui.add_enabled_ui(caps.fill_modes.contains(&m), |ui| { ui.radio_value(&mut self.fill, m, m.label()); }); }
            ui.add_space(4.0);
            ui.label(egui::RichText::new("分辨率").size(12.0).color(theme::muted(ui.ctx())));
            for (label, value) in RESOLUTION_TIERS { ui.radio_value(&mut self.cfg.resolution, (*value).to_string(), format!("{label} {value}")); }
            ui.add_space(4.0);
            ui.label(egui::RichText::new("排序").size(12.0).color(theme::muted(ui.ctx())));
            egui::ComboBox::from_id_salt("sorting").selected_text(&self.cfg.sorting).show_ui(ui, |ui| {
                for s in ["random", "toplist", "date_added", "relevance"] { ui.selectable_value(&mut self.cfg.sorting, s.to_string(), s); }
            });
            ui.add_space(4.0);
            ui.label(egui::RichText::new("多显示器").size(12.0).color(theme::muted(ui.ctx())));
            ui.radio_value(&mut self.per_monitor, false, "所有屏幕同图");
            ui.add_enabled_ui(caps.per_monitor, |ui| { ui.radio_value(&mut self.per_monitor, true, "每屏独立"); });
        });
    }

    fn side_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("side").default_size(210.0).show(ui, |ui| {
            ui.add_space(6.0);
            if ui.selectable_label(self.favorites_view, egui::RichText::new(format!("收藏 {}", self.favs.len())).strong()).on_hover_text("浏览收藏，可取消收藏或设为壁纸").clicked() { self.show_favorites(); }
            ui.add_space(4.0);
            let keys = self.cfg.rotation_channels.clone().unwrap_or_default();
            for (gname, _) in GROUPS.iter() {
                let sel = !self.favorites_view && self.group.as_deref() == Some(*gname);
                let head = ui.selectable_label(sel, egui::RichText::new(*gname).size(15.0).strong()).on_hover_text(format!("查看{gname}全部二级分类"));
                if head.clicked() { self.select_group(gname); }
                egui::CollapsingHeader::new("").id_salt(("grp", gname)).default_open(false).show(ui, |ui| {
                    for k in ponyo_core::channels::group_channels(gname) {
                        let name = ponyo_core::channels::find(k).map(|c| c.name).unwrap_or(k);
                        let picked = !self.favorites_view && self.group.is_none() && self.channel == k;
                        if ui.selectable_label(picked, name).on_hover_text("查看该二级分类").clicked() {
                            self.favorites_view = false; self.group = None; self.channel = k.to_string();
                            self.cfg.sub = k.to_string(); self.cfg.save(&self.cfg_path); self.reload();
                        }
                        let mut in_scope = channel_selected(&keys, k);
                        if ui.small_button(if in_scope { "轮换中" } else { "加入轮换" }).clicked() { in_scope = !in_scope; self.toggle_scope_channel(k); }
                    }
                });
            }
        });
    }

    fn gallery(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            if self.loading && self.items.is_empty() { self.skeleton(ui); return; }
            let title = if self.favorites_view { format!("收藏 {}", self.items.len()) }
                else if let Some(g) = &self.group { format!("{g}（全部二级分类）") }
                else { ponyo_core::channels::find(&self.channel).map(|c| c.name.to_string()).unwrap_or_else(|| "壁纸".into()) };
            ui.horizontal(|ui| {
                ui.heading(title);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(format!("{} 张", self.items.len())).size(12.0).color(theme::muted(ui.ctx())));
                });
            });
            ui.add_space(6.0);
            if self.items.is_empty() {
                let note = self.empty_note.clone().unwrap_or_else(|| "没有取到图片，换一个分类或检查网络".into());
                ui.vertical_centered(|ui| {
                    ui.add_space(80.0);
                    ui.heading("这里还没有图片");
                    ui.label(egui::RichText::new(note).color(theme::muted(ui.ctx())));
                    ui.add_space(8.0);
                    if ui.button("换一批").clicked() { self.reload(); }
                });
                return;
            }
            let (cols, w, gap) = grid_layout(ui.available_width());
            let mut act: Option<(u8, WallpaperItem)> = None;
            let items = self.items.clone();
            let sa = egui::ScrollArea::vertical().show(ui, |ui| {
                for row in items.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for (i, it) in row.iter().enumerate() {
                            if i > 0 { ui.add_space(gap); }
                            let (_, a) = self.card(ui, it, w);
                            if let Some(x) = a { act = Some(x); }
                        }
                    });
                    ui.add_space(gap);
                }
            });
            let at_end = sa.state.clamped_offset().y + sa.inner_rect.height() >= sa.content_size.y - 240.0;
            if at_end && !self.items.is_empty() && !self.favorites_view && !self.loading && self.page < 20 { self.more(); }
            match act {
                Some((0, it)) => self.preview = Some(it),
                Some((1, it)) => self.apply(&it),
                Some((_, it)) => {
                    let on = ponyo_core::store::toggle(&mut self.favs, &it);
                    let _ = ponyo_core::store::save_list(&self.fav_path, &self.favs);
                    if self.favorites_view { self.show_favorites(); }
                    self.status = format!("{}（共 {} 张）", if on { "已收藏" } else { "已取消收藏" }, self.favs.len());
                }
                None => {}
            }
        });
    }

    fn card(&mut self, ui: &mut egui::Ui, it: &WallpaperItem, w: f32) -> (egui::Response, Option<(u8, WallpaperItem)>) {
        let h = w * theme::CARD_RATIO;
        let mut act = None;
        let resp = ui.scope(|ui| {
            let r = match self.thumbs.get(&it.store_id()) {
                Some(p) => {
                    let sid = it.store_id();
                    if !self.thumb_uv.contains_key(&sid) {
                        if let Ok((iw, ih)) = image::image_dimensions(p) {
                            self.thumb_uv.insert(sid.clone(), crop_uv((iw, ih)));
                        }
                    }
                    let mut img = egui::Image::new(file_uri(p)).fit_to_exact_size(egui::vec2(w, h)).maintain_aspect_ratio(false).corner_radius(theme::RADIUS_CARD).sense(egui::Sense::click());
                    if let Some(uv) = self.thumb_uv.get(&sid) { img = img.uv(*uv); }
                    ui.add(img)
                }
                None => { let (r, pt) = ui.allocate_painter(egui::vec2(w, h), egui::Sense::click()); pt.rect_filled(r.rect, egui::CornerRadius::same(theme::RADIUS_CARD), theme::surface_2(ui.ctx())); r }
            };
            ui.painter().rect_filled(egui::Rect::from_min_max(r.rect.left_bottom() - egui::vec2(0.0, 28.0), r.rect.right_bottom()), egui::CornerRadius { nw: 0, ne: 0, sw: theme::RADIUS_CARD, se: theme::RADIUS_CARD }, Color32::from_black_alpha(if r.hovered() { 170 } else { 100 }));
            ui.painter().text(r.rect.left_bottom() + egui::vec2(8.0, -8.0), egui::Align2::LEFT_BOTTOM, if r.hovered() { "单击预览　双击设为壁纸" } else { it.resolution.as_str() }, egui::FontId::proportional(11.0), theme::TEXT);
            if r.hovered() { ui.painter().rect_stroke(r.rect, theme::RADIUS_CARD, egui::Stroke::new(1.5, theme::ACCENT.gamma_multiply(0.6)), egui::StrokeKind::Inside); }
            let label = it.source_label();
            let galley = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(11.0), theme::TEXT);
            let (inset, pad_x, pad_y, rad) = corner_mark_size(ui.ctx().pixels_per_point());
            let badge = egui::Rect::from_min_size(r.rect.left_top() + egui::vec2(inset, inset), galley.size() + egui::vec2(pad_x * 2.0, pad_y * 2.0));
            ui.painter().rect_filled(badge, egui::CornerRadius::same(rad as u8), Color32::from_black_alpha(205));
            ui.painter().rect_stroke(badge, egui::CornerRadius::same(rad as u8), egui::Stroke::new(1.0, Color32::from_white_alpha(60)), egui::StrokeKind::Inside);
            ui.painter().galley(badge.min + egui::vec2(pad_x, pad_y), galley, theme::TEXT);
            if r.hovered() {
                let b = egui::Rect::from_min_size(r.rect.right_top() - egui::vec2(30.0, -8.0), egui::vec2(22.0, 22.0));
                ui.painter().circle_filled(b.center(), 11.0, Color32::from_black_alpha(150));
                ui.painter().text(b.center(), egui::Align2::CENTER_CENTER, if self.favs.iter().any(|f| f.store_id() == it.store_id()) { "已" } else { "藏" }, egui::FontId::proportional(12.0), theme::TEXT);
            }
            if r.double_clicked() { act = Some((1, it.clone())); } else if r.clicked() { act = Some((0, it.clone())); }
            r.context_menu(|ui| {
                if ui.button("设为壁纸").clicked() { act = Some((1, it.clone())); }
                let fav = self.favs.iter().any(|f| f.store_id() == it.store_id());
                if ui.button(if fav { "取消收藏" } else { "收藏" }).clicked() { act = Some((2, it.clone())); }
            });
            r
        }).inner;
        (resp, act)
    }

    fn skeleton(&self, ui: &mut egui::Ui) {
        let t = ui.input(|i| i.time) as f32;
        let a = 0.06 + 0.06 * ((t * 2.0).sin() * 0.5 + 0.5);
        let (cols, w, gap) = grid_layout(ui.available_width());
        for _ in 0..2 {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for i in 0..cols {
                    if i > 0 { ui.add_space(gap); }
                    let (r, pt) = ui.allocate_painter(egui::vec2(w, w * theme::CARD_RATIO), egui::Sense::hover());
                    pt.rect_filled(r.rect, egui::CornerRadius::same(theme::RADIUS_CARD), theme::surface_2(ui.ctx()).gamma_multiply(a));
                }
            });
            ui.add_space(gap);
        }
    }

    fn preview_window(&mut self, ctx: &egui::Context) {
        let Some(it) = self.preview.clone() else { return };
        let mut open = true;
        egui::Window::new("预览").open(&mut open).default_size([900.0, 560.0]).show(ctx, |ui| {
            let full = self.sh.full_dir.join(format!("{}.jpg", it.store_id().replace(['/', '\\', ':'], "_")));
            let thumb = self.thumbs.get(&it.store_id()).cloned();
            if !full.exists() && thumb.is_none() {
                let (sh, tx, item) = (self.sh.clone(), self.tx.clone(), it.clone());
                std::thread::spawn(move || ensure_thumb(&sh, &tx, &item));
            }
            let src = if full.exists() { Some(full) } else { thumb };
            egui::Frame::new().fill(Color32::BLACK).corner_radius(theme::RADIUS_CARD).show(ui, |ui| {
                let w = ui.available_width().min(860.0);
                let h = w * theme::CARD_RATIO;
                match src {
                    Some(p) => {
                        let mut img = egui::Image::new(file_uri(&p)).fit_to_exact_size(egui::vec2(w, h)).maintain_aspect_ratio(false);
                        if let Ok((iw, ih)) = image::image_dimensions(&p) { img = img.uv(crop_uv((iw, ih))); }
                        ui.add(img);
                    }
                    None => { ui.allocate_space(egui::vec2(w, h)); ui.spinner(); }
                }
            });
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(format!("{}，{}", it.store_id(), it.resolution)).color(theme::muted(ui.ctx())));
                if ui.button("设为壁纸").clicked() { self.apply(&it); }
                let fav = self.favs.iter().any(|f| f.store_id() == it.store_id());
                if ui.button(if fav { "取消收藏" } else { "收藏" }).clicked() {
                    ponyo_core::store::toggle(&mut self.favs, &it);
                    let _ = ponyo_core::store::save_list(&self.fav_path, &self.favs);
                }
            });
        });
        if !open { self.preview = None; }
    }

    /// 设置页：egui 原生独立视口（可拖到主窗口外、非模态）。
    fn settings_viewport(&mut self, ctx: &egui::Context) {
        let id = egui::ViewportId::from_hash_of("ponyo-settings");
        let mut open = true;
        let mut do_ping = false;
        let mut do_restore = false;
        let mut do_open_cache = false;
        let mut do_open_logs = false;
        let mut do_guide = false;
        let mut do_change_cache = false;
        let mut do_unlock = false;
        let mut do_lock = false;
        let mut do_change_pwd = false;
        let mut seen_pos = None;
        let mut builder = egui::ViewportBuilder::default()
            .with_title("Ponyo 壁纸 设置").with_inner_size([540.0, 680.0]).with_min_inner_size([470.0, 520.0])
            .with_resizable(true);
        if self.settings_first {
            if let Some(p) = self.cfg.settings_pos { builder = builder.with_position(egui::pos2(p[0], p[1])); }
        }
        ctx.show_viewport_immediate(id, builder, |ui, _class| {
            egui::CentralPanel::default().show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("设置");
                    if !self.settings_msg.is_empty() {
                        ui.label(egui::RichText::new(&self.settings_msg).size(12.0).color(theme::ACCENT));
                    }
                    ui.add_space(8.0);
                    section(ui, "系统", |ui| {
                        if ui.checkbox(&mut self.autostart, "开机自启").changed() { autostart_set(self.autostart, self.cfg.start_minimized); }
                        // 该项只决定「自启时是否带 --minimized」，不影响手动双击启动的可见性。
                        if ui.checkbox(&mut self.cfg.start_minimized, "自启时最小化到托盘").changed() {
                            self.cfg.save(&self.cfg_path);
                            if self.autostart { autostart_set(true, self.cfg.start_minimized); }
                        }
                        ui.horizontal(|ui| {
                            ui.label("界面主题");
                            let mut t = self.cfg.theme;
                            egui::ComboBox::from_id_salt("theme").selected_text(["跟随系统", "浅色", "深色"][t.clamp(0, 2) as usize]).show_ui(ui, |ui| {
                                for (i, n) in ["跟随系统", "浅色", "深色"].iter().enumerate() { ui.selectable_value(&mut t, i as i32, *n); }
                            });
                            if t != self.cfg.theme { self.cfg.theme = t; theme::apply(ui.ctx(), t); self.cfg.save(&self.cfg_path); }
                        });
                    });
                    section(ui, "网络与代理", |ui| {
                        ui.label(format!("当前链路：{}", self.net_chain));
                        ui.label(format!("延迟：{}", self.net_latency));
                        ui.label(egui::RichText::new("链路顺序：直连，默认反代主备，用户代理。默认地址不会写入日志。").size(12.0).color(theme::muted(ui.ctx())));
                        ui.horizontal(|ui| {
                            do_ping = ui.button("测速").clicked();
                            do_restore = ui.button("恢复默认代理").clicked();
                            do_guide = ui.button("代理填写指南").clicked();
                        });
                    });
                    section(ui, "缓存", |ui| {
                        let used = (ponyo_core::store::dir_size(&self.sh.full_dir) + ponyo_core::store::dir_size(&self.sh.thumb_dir)) / 1048576;
                        ui.horizontal(|ui| {
                            ui.label("配额 MB");
                            if ui.add(egui::Slider::new(&mut self.cfg.cache_limit_mb, 100..=10240)).changed() { self.cfg.save(&self.cfg_path); }
                        });
                        ui.label(format!("已用 {used} MB，收藏 {} 张", self.favs.len()));
                        ui.label(egui::RichText::new(format!("缓存目录：{}", self.sh.full_dir.display())).size(12.0).color(theme::muted(ui.ctx())));
                        ui.horizontal(|ui| {
                            ui.label("新目录");
                            ui.add(egui::TextEdit::singleline(&mut self.cache_dir_edit).hint_text("留空恢复默认，保存后重启生效").desired_width(260.0));
                            if ui.button("保存目录").clicked() { do_change_cache = true; }
                        });
                        ui.horizontal(|ui| {
                            if ui.button("清理缓存").clicked() { self.confirm_clean = true; }
                            do_open_cache = ui.button("打开缓存文件夹").clicked();
                        });
                        if self.confirm_clean {
                            ui.label(egui::RichText::new("清理会删除原图与缩略图缓存，收藏记录不受影响。").size(12.0).color(theme::ACCENT));
                            ui.horizontal(|ui| {
                                if ui.button("确认清理").clicked() {
                                    ponyo_core::store::trim_cache(&self.sh.full_dir, 0, &[]);
                                    ponyo_core::store::trim_cache(&self.sh.thumb_dir, 0, &[]);
                                    self.thumbs.clear(); self.thumb_uv.clear(); self.confirm_clean = false; self.settings_msg = "缓存已清理".into();
                                }
                                if ui.button("取消").clicked() { self.confirm_clean = false; }
                            });
                        }
                        if self.wipe_step == 0 {
                            if ui.button("完全清理（恢复出厂）").clicked() { self.wipe_step = 1; }
                        } else {
                            ui.label(egui::RichText::new("完全清理将删除设置、历史、收藏、缓存和日志，不可恢复。").size(12.0).color(theme::ACCENT));
                            ui.horizontal(|ui| {
                                if ui.button(if self.wipe_step == 1 { "继续" } else { "确认删除全部数据" }).clicked() { self.wipe_step += 1; }
                                if ui.button("取消").clicked() { self.wipe_step = 0; }
                            });
                            if self.wipe_step >= 3 {
                                let root = self.cfg_path.parent().and_then(|p| p.parent()).map(|p| p.to_path_buf());
                                if let Some(root) = root { let _ = std::fs::remove_dir_all(root); }
                                self.quitting = true; self.wipe_step = 0;
                            }
                        }
                    });
                    section(ui, "诊断", |ui| {
                        do_open_logs = ui.button("打开日志文件夹").clicked();
                        ui.label(egui::RichText::new("Ctrl+Alt+N 下一张，Ctrl+Alt+P 上一张").size(12.0).color(theme::muted(ui.ctx())));
                        ui.label(egui::RichText::new(format!("版本 {}", env!("CARGO_PKG_VERSION"))).size(12.0).color(theme::muted(ui.ctx())));
                    });
                    section(ui, "高级", |ui| {
                        if !ponyo_core::auth::unlocked() {
                            ui.label(egui::RichText::new("高级设置受密码保护：API Key、NSFW 入口与手填代理。").size(12.0).color(theme::muted(ui.ctx())));
                            ui.add(egui::TextEdit::singleline(&mut self.advanced_pwd).password(true).hint_text(if ponyo_core::auth::has_password(&self.cfg.hidden_password_hash) { "输入访问密码" } else { "首次使用：设置访问密码" }));
                            ui.horizontal(|ui| {
                                do_unlock = ui.button(if ponyo_core::auth::has_password(&self.cfg.hidden_password_hash) { "解锁" } else { "设置并解锁" }).clicked();
                                if ponyo_core::auth::has_password(&self.cfg.hidden_password_hash) && ui.button("清除密码").clicked() {
                                    self.cfg.hidden_password_hash.clear(); self.cfg.save(&self.cfg_path); ponyo_core::auth::lock(); self.advanced_msg = "已清除访问密码".to_string();
                                }
                            });
                            if !self.advanced_msg.is_empty() { ui.label(egui::RichText::new(&self.advanced_msg).size(12.0).color(theme::ACCENT)); }
                        } else {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("已解锁").color(theme::ACCENT));
                                do_lock = ui.button("重新锁定").clicked();
                            });
                            ui.label(egui::RichText::new("NSFW 分类需要 API Key，保存后立即生效").size(12.0).color(theme::muted(ui.ctx())));
                            let mut key = self.cfg.api_key.clone();
                            ui.horizontal(|ui| {
                                if ui.add(egui::TextEdit::singleline(&mut key).password(!self.show_api_key).hint_text("Wallhaven API Key").desired_width(300.0)).changed() { self.cfg.api_key = key.trim().to_string(); self.cfg.save(&self.cfg_path); }
                                if ui.button(if self.show_api_key { "隐藏" } else { "显示" }).clicked() { self.show_api_key = !self.show_api_key; }
                            });
                            if ui.checkbox(&mut self.cfg.show_nsfw, "首页显示 NSFW 分类").changed() { self.cfg.save(&self.cfg_path); }
                            ui.add_space(4.0);
                            ui.label(egui::RichText::new("修改访问密码").size(12.0).color(theme::muted(ui.ctx())));
                            ui.horizontal(|ui| {
                                ui.add(egui::TextEdit::singleline(&mut self.advanced_pwd).password(true).hint_text("新密码"));
                                do_change_pwd = ui.button("保存密码").clicked();
                            });
                            ui.checkbox(&mut self.cfg.manual_proxy_locked, "锁定手填代理");
                            let mut manual = self.cfg.manual_proxy.clone();
                            if ui.add(egui::TextEdit::singleline(&mut manual).hint_text("socks5h://127.0.0.1:7890")).changed() { self.cfg.manual_proxy = manual.trim().to_string(); }
                            if ui.button("应用代理").clicked() { self.chain.rebuild(chain_input(&self.cfg)); self.cfg.save(&self.cfg_path); self.settings_msg = "代理已应用".into(); }
                        }
                    });
                    ui.add_space(12.0);
                    if ui.button("完成").clicked() { open = false; }
                });
            });
            if ui.input(|i| i.viewport().close_requested()) { open = false; }
            seen_pos = ui.input(|i| i.viewport().outer_rect).map(|r| [r.min.x, r.min.y]);
        });
        self.settings_first = true;
        if !open {
            self.settings_open = false; self.settings_first = false;
            if let Some(p) = seen_pos { self.cfg.settings_pos = Some(p); }
            self.cfg.save(&self.cfg_path);
        } else if let Some(p) = seen_pos {
            self.cfg.settings_pos = Some(p);
        }
        if do_ping { self.refresh_latency(); }
        if do_guide {
            let dir = self.cfg_path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| self.sh.full_dir.clone());
            self.settings_msg = match open_proxy_guide(&dir) { Ok(p) => format!("已打开 {}", p.display()), Err(e) => format!("打开指南失败：{e}") };
        }
        if do_change_cache {
            self.cfg.cache_dir_path = self.cache_dir_edit.trim().to_string();
            self.cfg.save(&self.cfg_path);
            self.settings_msg = if self.cfg.cache_dir_path.is_empty() { "已恢复默认缓存目录，重启后生效".into() } else { "缓存目录已保存，重启后生效".into() };
        }
        if do_unlock {
            let pwd = self.advanced_pwd.trim().to_string();
            if pwd.is_empty() { self.advanced_msg = "密码不能为空".into(); }
            else if !ponyo_core::auth::has_password(&self.cfg.hidden_password_hash) {
                self.cfg.hidden_password_hash = ponyo_core::auth::hash(&pwd); self.cfg.save(&self.cfg_path);
                ponyo_core::auth::unlock(); self.advanced_pwd.clear(); self.advanced_msg = "密码已设置并解锁".into();
            } else if ponyo_core::auth::verify(&pwd, &self.cfg.hidden_password_hash) {
                ponyo_core::auth::unlock(); self.advanced_pwd.clear(); self.advanced_msg.clear();
            } else { self.advanced_msg = "密码错误".into(); }
        }
        if do_lock { ponyo_core::auth::lock(); self.advanced_pwd.clear(); self.advanced_msg.clear(); }
        if do_change_pwd {
            let pwd = self.advanced_pwd.trim().to_string();
            if pwd.is_empty() { self.advanced_msg = "新密码不能为空".into(); }
            else { self.cfg.hidden_password_hash = ponyo_core::auth::hash(&pwd); self.cfg.save(&self.cfg_path); self.advanced_pwd.clear(); self.advanced_msg = "密码已修改".into(); }
        }
        if do_restore {
            self.cfg.proxy_url.clear(); self.cfg.proxy_urls = None;
            self.cfg.cf_proxy_url.clear(); self.cfg.cf_proxy_urls = None;
            self.cfg.manual_proxy.clear(); self.cfg.manual_proxy_locked = false;
            self.cfg.preferred_chain.clear(); self.chain.rebuild(chain_input(&self.cfg));
            self.cfg.save(&self.cfg_path); self.net_chain = wallhaven::chain_summary(&self.chain); self.net_latency = "未测".into();
            self.reload();
        }
        if do_open_cache { let _ = std::process::Command::new("explorer").arg(&self.sh.full_dir).spawn(); }
        if do_open_logs { let _ = std::process::Command::new("explorer").arg(self.sh.log_path.parent().unwrap_or(&self.sh.full_dir)).spawn(); }
    }
}

fn section(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(theme::surface(ui.ctx())).stroke(egui::Stroke::new(1.0, theme::border(ui.ctx()))).corner_radius(theme::RADIUS_CARD).inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(title).size(16.0).strong());
            ui.add_space(6.0);
            add(ui);
        });
    ui.add_space(10.0);
}

impl eframe::App for App {
    /// 隐藏到托盘时 eframe 不调用 `ui`，只调用 `logic`；这里消费「第二实例唤回」请求，
    /// 让双击 exe 在隐藏态也能把窗口显示出来。
    fn logic(&mut self, ctx: &egui::Context, _f: &mut eframe::Frame) {
        if take_restore_request() { restore_main_window(ctx); }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.first_frame {
            self.first_frame = false;
            if self.start_hidden && self.sys.is_some() { ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false)); }
        }
        // 第二实例被启动（双击 exe）时，接受线程置位，这里唤回主窗口而非重复创建。
        if take_restore_request() { restore_main_window(&ctx); }
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting && self.sys.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        while let Ok(m) = self.net_rx.try_recv() { match m { NetMsg::Chain(s) => self.net_chain = s, NetMsg::Latency(s) => self.net_latency = s } }
        while let Ok(m) = self.rx.try_recv() { match m {
            Msg::Page(g, v, n) if g == self.generation => {
                self.items.extend(v);
                self.loading = false;
                self.empty_note = self.items.is_empty().then(|| "没有取到图片，换一个分类或检查网络".to_string());
                self.status = format!("已加载 {} 张，{n}", self.items.len());
            }
            Msg::Page(..) => {}
            Msg::Thumb(id, p) => { self.thumbs.insert(id, p); }
            Msg::ThumbFail(id) => {
                self.thumbs.remove(&id);
                self.thumb_uv.remove(&id);
                self.status = format!("缩略图加载失败：{id}（已写入日志）");
            }
            Msg::Status(s) => self.status = s,
            Msg::Notify(s) => if let Some(h) = &self.sys { let _ = h._tray.set_tooltip(Some(format!("Ponyo 壁纸：{s}"))); },
            Msg::Rotate(it) => self.apply(&it),
            Msg::RotateMulti(its) => self.apply_multi(its),
        } }
        let mut step = 0isize;
        if let Some(h) = &self.sys {
            while let Ok(e) = global_hotkey::GlobalHotKeyEvent::receiver().try_recv() { if e.state == global_hotkey::HotKeyState::Pressed { if e.id == h.next_id { step = 1 } else if e.id == h.prev_id { step = -1 } } }
            while let Ok(e) = tray_icon::menu::MenuEvent::receiver().try_recv() {
                if e.id == h.m_next { step = 1 } else if e.id == h.m_prev { step = -1 }
                else if e.id == h.m_show { restore_main_window(&ctx); }
                else if e.id == h.m_quit { self.quitting = true; ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
            }
            while let Ok(e) = tray_icon::TrayIconEvent::receiver().try_recv() {
                if e.id() != &h.tray_id { continue; }
                let show = match e {
                    tray_icon::TrayIconEvent::Click { button, button_state, .. } => self.tray_click.should_show(button, button_state, false, Instant::now()),
                    tray_icon::TrayIconEvent::DoubleClick { button, .. } => self.tray_click.should_show(button, tray_icon::MouseButtonState::Up, true, Instant::now()),
                    _ => false,
                };
                if show { restore_main_window(&ctx); }
            }
        }
        if step != 0 { self.next(step); }
        if self.settings_open && !self.settings_measured { self.settings_measured = true; self.refresh_latency(); }
        if !self.settings_open { self.settings_measured = false; }
        let (iv, au, fm, mo, res, sort, en) = (self.cfg.interval_minutes, self.cfg.rotation_enabled, self.cfg.fill_mode.clone(), self.cfg.monitors.clone(), self.cfg.resolution.clone(), self.cfg.sorting.clone(), self.cfg.enabled_sources.clone());
        self.cfg.interval_minutes = self.interval; self.cfg.rotation_enabled = self.auto; self.cfg.fill_mode = self.fill.key().into(); self.cfg.monitors = if self.per_monitor { "independent".into() } else { "all".into() };
        self.cfg.enabled_sources = Some(self.sh.srcs.iter().zip(&self.enabled).filter(|(_, b)| **b).map(|(s, _)| s.key().to_string()).collect());
        self.cfg.source_order = Some(self.source_order.clone());
        let mut keys = self.cfg.rotation_channels.clone().unwrap_or_else(|| ponyo_core::channels::ALL.iter().map(|c| c.key.to_string()).collect());
        if self.scope_fav && !keys.iter().any(|k| k == "fav") { keys.push("fav".into()); }
        if !self.scope_fav { keys.retain(|k| k != "fav"); }
        self.cfg.rotation_channels = Some(keys);
        if (iv, au, fm, mo, res, sort, en) != (self.cfg.interval_minutes, self.cfg.rotation_enabled, self.cfg.fill_mode.clone(), self.cfg.monitors.clone(), self.cfg.resolution.clone(), self.cfg.sorting.clone(), self.cfg.enabled_sources.clone()) { self.cfg.save(&self.cfg_path); }
        if self.auto && Instant::now() >= self.next_at { self.next(1); }
        ctx.request_repaint_after(Duration::from_millis(120));

        // 面板顺序必须是 顶部 → 底部 → 左侧 → 中央；底部先声明，才能从中央区域扣除高度。
        self.top_bar(ui);
        egui::Panel::bottom("sb").exact_size(28.0).show_separator_line(false).show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| { ui.label(egui::RichText::new(&self.status).size(12.0).color(theme::muted(ui.ctx()))); });
        });
        self.side_bar(ui);
        self.gallery(ui);
        self.preview_window(&ctx);
        if self.settings_open { self.settings_viewport(&ctx); }
    }
}
