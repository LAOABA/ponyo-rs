//! Windows：专用 COM STA 线程持有 IDesktopWallpaper，命令通道串行调用；失败降级 SPI + 注册表。
use super::*;
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;

enum Cmd {
    Monitors(Sender<Result<Vec<MonitorId>, String>>),
    SetAll(PathBuf, FillMode, Sender<Result<(), String>>),
    SetPer(Vec<(MonitorId, PathBuf)>, FillMode, Sender<Result<(), String>>),
}

pub struct ComSetter { tx: Mutex<Option<Sender<Cmd>>> }

fn pos(m: FillMode) -> DESKTOP_WALLPAPER_POSITION {
    match m { FillMode::Center => DWPOS_CENTER, FillMode::Tile => DWPOS_TILE, FillMode::Stretch => DWPOS_STRETCH, FillMode::Fit => DWPOS_FIT, FillMode::Span => DWPOS_SPAN, FillMode::Fill => DWPOS_FILL }
}

impl ComSetter {
    pub fn start() -> Self {
        let (tx, rx) = channel::<Cmd>();
        let ok = std::thread::Builder::new().name("com-sta".into()).spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let dw: Option<IDesktopWallpaper> = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).ok();
            for cmd in rx {
                match cmd {
                    Cmd::Monitors(r) => { let _ = r.send(match &dw { Some(d) => list(d), None => Err("IDesktopWallpaper 不可用".into()) }); }
                    Cmd::SetAll(p, m, r) => {
                        let res = match &dw { Some(d) => set(d, None, &p, m), None => Err("no com".into()) };
                        let _ = r.send(res.or_else(|_| spi(&p, m)));
                    }
                    Cmd::SetPer(map, m, r) => {
                        let res = match &dw {
                            Some(d) => map.iter().try_for_each(|(id, p)| set(d, Some(&id.0), p, m)),
                            None => Err("no com".into()),
                        };
                        let _ = r.send(res.or_else(|_| map.first().map(|f| spi(&f.1, m)).unwrap_or(Err("empty".into()))));
                    }
                }
            }
            CoUninitialize();
        }).is_ok();
        ComSetter { tx: Mutex::new(ok.then_some(tx)) }
    }
    fn send<T>(&self, mk: impl FnOnce(Sender<T>) -> Cmd) -> Result<T, String> {
        let (rt, rr) = channel();
        self.tx.lock().unwrap().as_ref().ok_or("com thread down")?.send(mk(rt)).map_err(|e| e.to_string())?;
        rr.recv().map_err(|e| e.to_string())
    }
}

unsafe fn list(d: &IDesktopWallpaper) -> Result<Vec<MonitorId>, String> {
    unsafe {
        let n = d.GetMonitorDevicePathCount().map_err(|e| e.to_string())?;
        let mut v = Vec::new();
        for i in 0..n {
            let id = d.GetMonitorDevicePathAt(i).map_err(|e| e.to_string())?;
            v.push(MonitorId(id.to_string().unwrap_or_default()));
            CoTaskMemFree(Some(id.0 as _));
        }
        Ok(v)
    }
}

unsafe fn set(d: &IDesktopWallpaper, mon: Option<&str>, p: &Path, m: FillMode) -> Result<(), String> {
    unsafe {
        let path = HSTRING::from(p.as_os_str());
        d.SetPosition(pos(m)).map_err(|e| e.to_string())?;
        match mon {
            Some(id) => { let h = HSTRING::from(id); d.SetWallpaper(PCWSTR(h.as_ptr()), PCWSTR(path.as_ptr())) }
            None => d.SetWallpaper(PCWSTR::null(), PCWSTR(path.as_ptr())),
        }.map_err(|e| e.to_string())
    }
}

fn spi(p: &Path, m: FillMode) -> Result<(), String> {
    use windows::Win32::System::Registry::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    let (style, tile) = match m { FillMode::Fit => ("6", "0"), FillMode::Stretch => ("2", "0"), FillMode::Tile => ("0", "1"), FillMode::Center => ("0", "0"), FillMode::Span => ("22", "0"), FillMode::Fill => ("10", "0") };
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from("Control Panel\\Desktop"), Some(0), KEY_SET_VALUE, &mut key).is_ok() {
            for (n, v) in [("WallpaperStyle", style), ("TileWallpaper", tile)] {
                let w: Vec<u16> = v.encode_utf16().chain(Some(0)).collect();
                let b = std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2);
                let _ = RegSetValueExW(key, &HSTRING::from(n), Some(0), REG_SZ, Some(b));
            }
            let _ = RegCloseKey(key);
        }
        let mut w: Vec<u16> = p.as_os_str().encode_wide_vec();
        SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(w.as_mut_ptr() as _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE).map_err(|e| e.to_string())
    }
}

trait Wide { fn encode_wide_vec(&self) -> Vec<u16>; }
impl Wide for std::ffi::OsStr {
    fn encode_wide_vec(&self) -> Vec<u16> { use std::os::windows::ffi::OsStrExt; self.encode_wide().chain(Some(0)).collect() }
}

impl WallpaperSetter for ComSetter {
    fn capabilities(&self) -> Capabilities { Capabilities { per_monitor: true, fill_modes: &FillMode::ALL, global_hotkey: true } }
    fn monitors(&self) -> Result<Vec<MonitorId>, String> { self.send(Cmd::Monitors)? }
    fn set_all(&self, p: &Path, m: FillMode) -> Result<(), String> { self.send(|r| Cmd::SetAll(p.to_path_buf(), m, r))? }
    fn set_per_monitor(&self, map: &[(MonitorId, PathBuf)], m: FillMode) -> Result<(), String> { self.send(|r| Cmd::SetPer(map.to_vec(), m, r))? }
}
