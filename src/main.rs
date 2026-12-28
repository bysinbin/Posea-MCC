#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_positions;
mod ddc;
mod display;
mod split;
mod state;
mod tray;

use ddc::{
    probe_all_monitors, probe_monitor_state, read_vcp, read_vcp_diagnostics, write_vcp,
    MonitorFullState, VcpDiagnosticRow, VcpReading, VCP_LG_BLACK_STABILIZER,
};
use display::{enumerate_monitors, set_display_orientation, set_monitor_rgb_gamma};
use serde::{Deserialize, Serialize};
use split::{
    all_split_layouts, auto_arrange_monitor_windows, compute_five_nine_rects, compute_zone_rects,
    find_layout, focus_window_in_16_9, list_open_windows, snap_foreground_to_16_9,
    snap_window_to_rect, snap_window_to_zone, DesktopWindow, PixelRect, SplitLayoutDef,
};
use state::{AppConfig, AppPositionRule, AppState};
use std::mem::{size_of, zeroed};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::Duration;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WindowEvent,
};
use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, POINT, RECT};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongW,
    GetWindowRect, GetWindowThreadProcessId, SetForegroundWindow, SetWindowLongW, SetWindowPos,
    ShowWindow, GUITHREADINFO, GUI_INMOVESIZE, GWL_EXSTYLE, HWND_TOPMOST, SWP_HIDEWINDOW,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_RESTORE, SW_SHOW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

static OVERLAY_FLASH_SEQ: AtomicU64 = AtomicU64::new(0);
static IS_EXITING: AtomicBool = AtomicBool::new(false);

pub fn clean_exit(app: &AppHandle) {
    if IS_EXITING.swap(true, Ordering::SeqCst) {
        return;
    }
    for label in ["overlay", "dock", "main"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.hide();
        }
    }
    let _ = app.remove_tray_by_id(tray::TRAY_ID);
    app.exit(0);
    // Safety net so lingering WebView2 COM controllers or detached threads never block process exit
    thread::spawn(|| {
        thread::sleep(Duration::from_millis(250));
        std::process::exit(0);
    });
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PictureModeResult {
    picture_mode: Option<VcpReading>,
    brightness: Option<VcpReading>,
    contrast: Option<VcpReading>,
    black_stabilizer: Option<VcpReading>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FiveNineStatus {
    pub active: bool,
    pub monitor_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OverlayZonePayload {
    mode: String, // "zones" | "identify"
    monitor_name: String,
    monitor_res: String,
    layout_name: String,
    zones: Vec<OverlayZoneItem>,
    active_zone: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OverlayZoneItem {
    index: usize,
    x_pct: f64,
    y_pct: f64,
    w_pct: f64,
    h_pct: f64,
    is_pip: bool,
}

fn configure_overlay_clickthrough(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("overlay") {
        let _ = win.set_ignore_cursor_events(true);
        if let Ok(raw_hwnd) = win.hwnd() {
            let hwnd = HWND(raw_hwnd.0 as *mut std::ffi::c_void);
            unsafe {
                let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                let new_ex = ex
                    | WS_EX_NOACTIVATE.0
                    | WS_EX_TRANSPARENT.0
                    | WS_EX_LAYERED.0
                    | WS_EX_TOOLWINDOW.0;
                SetWindowLongW(hwnd, GWL_EXSTYLE, new_ex as i32);
            }
        }
    }
}

fn show_overlay_non_activating(
    app: &AppHandle,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    payload: &OverlayZonePayload,
) {
    if let Ok(val) = serde_json::to_value(payload) {
        if let Ok(mut guard) = app.state::<AppState>().last_overlay.lock() {
            *guard = Some(val);
        }
    }

    if let Some(win) = app.get_webview_window("overlay") {
        let _ = win.set_ignore_cursor_events(true);
        let _ = win.set_position(PhysicalPosition::new(x, y));
        let _ = win.set_size(PhysicalSize::new(width.max(100) as u32, height.max(100) as u32));
        let _ = win.emit("overlay-render", payload);
        if let Ok(raw_hwnd) = win.hwnd() {
            let hwnd = HWND(raw_hwnd.0 as *mut std::ffi::c_void);
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    width.max(100),
                    height.max(100),
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        } else {
            let _ = win.show();
        }
    }
}

fn hide_overlay_window(app: &AppHandle) {
    if let Ok(mut guard) = app.state::<AppState>().last_overlay.lock() {
        *guard = None;
    }
    if let Some(win) = app.get_webview_window("overlay") {
        if let Ok(raw_hwnd) = win.hwnd() {
            let hwnd = HWND(raw_hwnd.0 as *mut std::ffi::c_void);
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_HIDEWINDOW,
                );
            }
        } else {
            let _ = win.hide();
        }
    }
}

#[tauri::command]
fn get_overlay_payload(state: State<'_, AppState>) -> Option<serde_json::Value> {
    state.last_overlay.lock().ok().and_then(|g| g.clone())
}

#[tauri::command]
async fn get_monitors(state: State<'_, AppState>) -> Result<Vec<MonitorFullState>, String> {
    let overrides = state
        .config
        .lock()
        .map_err(|_| "Config lock error".to_string())?
        .picture_mode_overrides
        .clone();
    tauri::async_runtime::spawn_blocking(move || probe_all_monitors(&overrides))
        .await
        .map_err(|e| format!("Monitor probe task error: {}", e))
}

#[tauri::command]
async fn refresh_monitor(
    monitor_id: String,
    state: State<'_, AppState>,
) -> Result<MonitorFullState, String> {
    let overrides = state
        .config
        .lock()
        .map_err(|_| "Config lock error".to_string())?
        .picture_mode_overrides
        .clone();
    tauri::async_runtime::spawn_blocking(move || {
        let geom = enumerate_monitors()
            .into_iter()
            .find(|m| m.id == monitor_id)
            .ok_or_else(|| format!("Monitor not found: {}", monitor_id))?;
        Ok(probe_monitor_state(geom, &overrides))
    })
    .await
    .map_err(|e| format!("Refresh task error: {}", e))?
}

#[tauri::command]
async fn set_vcp(monitor_id: String, code: u8, value: u32) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || write_vcp(&monitor_id, code, value))
        .await
        .map_err(|e| format!("DDC write task error: {}", e))?
}

#[tauri::command]
async fn read_vcp_code(monitor_id: String, code: u8) -> Result<VcpReading, String> {
    tauri::async_runtime::spawn_blocking(move || read_vcp(&monitor_id, code))
        .await
        .map_err(|e| format!("DDC read task error: {}", e))?
}

#[tauri::command]
async fn set_picture_mode(monitor_id: String, vcp_value: u32) -> Result<PictureModeResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        write_vcp(&monitor_id, ddc::VCP_LG_PICTURE_MODE, vcp_value)?;
        thread::sleep(Duration::from_millis(140));
        Ok(PictureModeResult {
            picture_mode: read_vcp(&monitor_id, ddc::VCP_LG_PICTURE_MODE).ok(),
            brightness: read_vcp(&monitor_id, ddc::VCP_BRIGHTNESS).ok(),
            contrast: read_vcp(&monitor_id, ddc::VCP_CONTRAST).ok(),
            black_stabilizer: read_vcp(&monitor_id, VCP_LG_BLACK_STABILIZER).ok(),
        })
    })
    .await
    .map_err(|e| format!("Picture mode task error: {}", e))?
}

#[tauri::command]
async fn set_rgb_gain(
    state: State<'_, AppState>,
    monitor_id: String,
    red: u32,
    green: u32,
    blue: u32,
) -> Result<(), String> {
    let mid_clone = monitor_id.clone();
    tauri::async_runtime::spawn_blocking(move || {
        set_monitor_rgb_gamma(&mid_clone, red, green, blue)
    })
    .await
    .map_err(|e| format!("RGB LUT task error: {}", e))??;

    {
        let mut cfg = state
            .config
            .lock()
            .map_err(|_| "Config lock error".to_string())?;
        cfg.rgb_gains.insert(monitor_id, [red, green, blue]);
    }
    let _ = state.save();
    Ok(())
}

#[tauri::command]
async fn get_vcp_diagnostics(monitor_id: String) -> Result<Vec<VcpDiagnosticRow>, String> {
    tauri::async_runtime::spawn_blocking(move || read_vcp_diagnostics(&monitor_id))
        .await
        .map_err(|e| format!("Diagnostics task error: {}", e))?
}

#[tauri::command]
async fn set_orientation(
    app: AppHandle,
    monitor_id: String,
    degrees: u32,
) -> Result<u32, String> {
    let prev =
        tauri::async_runtime::spawn_blocking(move || set_display_orientation(&monitor_id, degrees))
            .await
            .map_err(|e| format!("Orientation task error: {}", e))??;
    tray::refresh_tray_menu(&app);
    Ok(prev)
}

#[tauri::command]
fn get_split_layouts() -> Vec<SplitLayoutDef> {
    all_split_layouts()
}

pub fn apply_split_internal(
    app: &AppHandle,
    monitor_id: &str,
    layout_id: &str,
    flash_overlay: bool,
) -> Result<usize, String> {
    let layout = find_layout(layout_id)
        .ok_or_else(|| format!("Unknown split layout: {}", layout_id))?;
    let monitor = enumerate_monitors()
        .into_iter()
        .find(|m| m.id == monitor_id)
        .ok_or_else(|| format!("Monitor not found: {}", monitor_id))?;

    let auto_arrange = {
        let state = app.state::<AppState>();
        let mut cfg = state.config.lock().unwrap();
        cfg.active_splits
            .insert(monitor_id.to_string(), layout_id.to_string());
        cfg.auto_arrange_on_split
    };
    let _ = app.state::<AppState>().save();
    tray::refresh_tray_menu(app);

    let arranged = if auto_arrange {
        auto_arrange_monitor_windows(monitor_id, layout_id).unwrap_or(0)
    } else {
        0
    };

    if flash_overlay {
        let payload = OverlayZonePayload {
            mode: "zones".into(),
            monitor_name: monitor.friendly_name.clone(),
            monitor_res: format!("{}×{}", monitor.width, monitor.height),
            layout_name: layout.name.clone(),
            zones: layout
                .zones
                .iter()
                .enumerate()
                .map(|(i, z)| OverlayZoneItem {
                    index: i,
                    x_pct: z.x * 100.0,
                    y_pct: z.y * 100.0,
                    w_pct: z.w * 100.0,
                    h_pct: z.h * 100.0,
                    is_pip: z.is_pip,
                })
                .collect(),
            active_zone: None,
        };

        let seq = OVERLAY_FLASH_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        show_overlay_non_activating(
            app,
            monitor.work_x,
            monitor.work_y,
            monitor.work_width,
            monitor.work_height,
            &payload,
        );

        let app_c = app.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(1350));
            if OVERLAY_FLASH_SEQ.load(Ordering::SeqCst) == seq {
                hide_overlay_window(&app_c);
            }
        });
    }

    Ok(arranged)
}

#[tauri::command]
async fn apply_split_layout(
    app: AppHandle,
    monitor_id: String,
    layout_id: String,
) -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || {
        apply_split_internal(&app, &monitor_id, &layout_id, true)
    })
    .await
    .map_err(|e| format!("Split layout task error: {}", e))?
}

#[tauri::command]
async fn flash_monitor_identify(app: AppHandle, monitor_id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let monitor = enumerate_monitors()
            .into_iter()
            .find(|m| m.id == monitor_id)
            .ok_or_else(|| format!("Monitor not found: {}", monitor_id))?;

        let payload = OverlayZonePayload {
            mode: "identify".into(),
            monitor_name: monitor.friendly_name.clone(),
            monitor_res: format!(
                "{}×{} @ {}Hz",
                monitor.width, monitor.height, monitor.refresh_rate
            ),
            layout_name: monitor.device_name.clone(),
            zones: Vec::new(),
            active_zone: None,
        };

        let seq = OVERLAY_FLASH_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        show_overlay_non_activating(
            &app,
            monitor.work_x,
            monitor.work_y,
            monitor.work_width,
            monitor.work_height,
            &payload,
        );

        let app_c = app.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(1800));
            if OVERLAY_FLASH_SEQ.load(Ordering::SeqCst) == seq {
                hide_overlay_window(&app_c);
            }
        });
        Ok(())
    })
    .await
    .map_err(|e| format!("Identify task error: {}", e))?
}

#[tauri::command]
async fn list_windows(include_thumbnails: bool) -> Result<Vec<DesktopWindow>, String> {
    tauri::async_runtime::spawn_blocking(move || list_open_windows(include_thumbnails))
        .await
        .map_err(|e| format!("Window list task error: {}", e))
}

#[tauri::command]
async fn snap_window_zone(
    monitor_id: String,
    layout_id: String,
    zone_index: usize,
    hwnd: isize,
    activate: bool,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        snap_window_to_zone(&monitor_id, &layout_id, zone_index, hwnd, activate)
    })
    .await
    .map_err(|e| format!("Snap task error: {}", e))?
}

#[tauri::command]
async fn auto_arrange_windows(monitor_id: String, layout_id: String) -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || {
        auto_arrange_monitor_windows(&monitor_id, &layout_id)
    })
    .await
    .map_err(|e| format!("Auto-arrange task error: {}", e))?
}

pub fn toggle_five_nine_internal(
    app: &AppHandle,
    monitor_id_opt: Option<String>,
) -> Result<FiveNineStatus, String> {
    let state = app.state::<AppState>();
    let currently_active = state.five_nine_monitor.lock().unwrap().is_some();

    if currently_active {
        if let Some(dock) = app.get_webview_window("dock") {
            let _ = dock.hide();
        }
        *state.five_nine_monitor.lock().unwrap() = None;
        {
            let mut cfg = state.config.lock().unwrap();
            cfg.mode_5_9_active = false;
        }
        let _ = state.save();
        tray::refresh_tray_menu(app);
        let status = FiveNineStatus {
            active: false,
            monitor_id: None,
        };
        let _ = app.emit("five-nine-changed", status.clone());
        return Ok(status);
    }

    let monitors = enumerate_monitors();
    let target_id = monitor_id_opt
        .or_else(|| state.config.lock().unwrap().selected_monitor_id.clone())
        .filter(|id| monitors.iter().any(|m| &m.id == id))
        .or_else(|| monitors.first().map(|m| m.id.clone()))
        .ok_or_else(|| "No monitor available for 5:9 mode".to_string())?;

    let monitor = monitors
        .into_iter()
        .find(|m| m.id == target_id)
        .ok_or_else(|| "Target monitor not found".to_string())?;

    let (_, dock_rect) = compute_five_nine_rects(&monitor);

    let dock_win = app
        .get_webview_window("dock")
        .ok_or_else(|| "5:9 dock window unavailable".to_string())?;

    let _ = dock_win.set_position(PhysicalPosition::new(dock_rect.x, dock_rect.y));
    let _ = dock_win.set_size(PhysicalSize::new(
        dock_rect.width as u32,
        dock_rect.height as u32,
    ));
    let _ = dock_win.show();
    let _ = dock_win.emit("dock-refresh", true);

    *state.five_nine_monitor.lock().unwrap() = Some(target_id.clone());
    {
        let mut cfg = state.config.lock().unwrap();
        cfg.mode_5_9_active = true;
    }
    let _ = state.save();
    tray::refresh_tray_menu(app);

    let status = FiveNineStatus {
        active: true,
        monitor_id: Some(target_id),
    };
    let _ = app.emit("five-nine-changed", status.clone());
    Ok(status)
}

#[tauri::command]
async fn toggle_five_nine(
    app: AppHandle,
    monitor_id: Option<String>,
) -> Result<FiveNineStatus, String> {
    tauri::async_runtime::spawn_blocking(move || toggle_five_nine_internal(&app, monitor_id))
        .await
        .map_err(|e| format!("5:9 toggle task error: {}", e))?
}

#[tauri::command]
fn get_five_nine_status(state: State<'_, AppState>) -> FiveNineStatus {
    let mon = state.five_nine_monitor.lock().unwrap().clone();
    FiveNineStatus {
        active: mon.is_some(),
        monitor_id: mon,
    }
}

#[tauri::command]
async fn dock_focus_window(state: State<'_, AppState>, hwnd: isize) -> Result<(), String> {
    let mon_id = state
        .five_nine_monitor
        .lock()
        .unwrap()
        .clone()
        .or_else(|| enumerate_monitors().first().map(|m| m.id.clone()))
        .ok_or_else(|| "No monitor found".to_string())?;
    tauri::async_runtime::spawn_blocking(move || focus_window_in_16_9(&mon_id, hwnd))
        .await
        .map_err(|e| format!("Dock focus task error: {}", e))?
}

#[tauri::command]
async fn dock_snap_active(state: State<'_, AppState>) -> Result<(), String> {
    let mon_id = state
        .five_nine_monitor
        .lock()
        .unwrap()
        .clone()
        .or_else(|| enumerate_monitors().first().map(|m| m.id.clone()))
        .ok_or_else(|| "No monitor found".to_string())?;
    tauri::async_runtime::spawn_blocking(move || snap_foreground_to_16_9(&mon_id))
        .await
        .map_err(|e| format!("Dock snap task error: {}", e))?
}

#[tauri::command]
fn get_config(state: State<'_, AppState>) -> AppConfig {
    state.config.lock().unwrap().clone()
}

#[tauri::command]
fn update_config(
    app: AppHandle,
    state: State<'_, AppState>,
    new_config: AppConfig,
) -> Result<AppConfig, String> {
    let prev_startup = state.config.lock().unwrap().launch_on_startup;
    if new_config.launch_on_startup != prev_startup {
        app_positions::set_windows_startup(new_config.launch_on_startup)?;
    }
    *state.config.lock().unwrap() = new_config.clone();
    state.save()?;
    tray::refresh_tray_menu(&app);
    Ok(new_config)
}

#[tauri::command]
fn set_selected_monitor(
    app: AppHandle,
    state: State<'_, AppState>,
    monitor_id: String,
) -> Result<(), String> {
    {
        let mut cfg = state.config.lock().unwrap();
        cfg.selected_monitor_id = Some(monitor_id);
    }
    state.save()?;
    tray::refresh_tray_menu(&app);
    Ok(())
}

#[tauri::command]
fn save_app_position(
    state: State<'_, AppState>,
    rule: AppPositionRule,
) -> Result<Vec<AppPositionRule>, String> {
    let list = {
        let mut cfg = state.config.lock().unwrap();
        if let Some(pos) = cfg.app_positions.iter().position(|r| r.id == rule.id) {
            cfg.app_positions[pos] = rule;
        } else {
            cfg.app_positions.push(rule);
        }
        cfg.app_positions.clone()
    };
    state.save()?;
    Ok(list)
}

#[tauri::command]
fn delete_app_position(
    state: State<'_, AppState>,
    rule_id: String,
) -> Result<Vec<AppPositionRule>, String> {
    let list = {
        let mut cfg = state.config.lock().unwrap();
        cfg.app_positions.retain(|r| r.id != rule_id);
        cfg.app_positions.clone()
    };
    state.save()?;
    Ok(list)
}

#[tauri::command]
async fn apply_saved_app_positions(
    state: State<'_, AppState>,
    allow_launch: bool,
) -> Result<usize, String> {
    let rules = state.config.lock().unwrap().app_positions.clone();
    tauri::async_runtime::spawn_blocking(move || {
        app_positions::apply_app_positions(&rules, allow_launch)
    })
    .await
    .map_err(|e| format!("App position task error: {}", e))?
}

#[tauri::command]
async fn window_minimize(app: AppHandle) {
    let app_c = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(win) = app_c.get_webview_window("main") {
            let _ = win.minimize();
        }
    });
}

#[tauri::command]
async fn window_close_action(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let min_to_tray = state
        .config
        .lock()
        .map(|c| c.minimize_to_tray)
        .unwrap_or(false);
    if min_to_tray {
        let app_c = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(win) = app_c.get_webview_window("main") {
                let _ = win.hide();
            }
        });
    } else {
        clean_exit(&app);
    }
    Ok(())
}

#[tauri::command]
async fn app_exit(app: AppHandle) {
    clean_exit(&app);
}

fn spawn_drag_snap_watcher(app: AppHandle) {
    thread::spawn(move || {
        let self_pid = unsafe { GetCurrentProcessId() };
        let mut tracking_hwnd: Option<isize> = None;
        let mut initial_rect: Option<(i32, i32, i32, i32)> = None;
        let mut drag_active = false;
        let mut last_zone: Option<usize> = None;
        let mut active_rects: Vec<PixelRect> = Vec::new();
        let mut active_mon_id: Option<String> = None;

        loop {
            thread::sleep(Duration::from_millis(28));

            let lbtn_down = unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 };
            let shift_down = unsafe { (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };

            let (drag_enabled, require_shift) = app
                .state::<AppState>()
                .config
                .lock()
                .map(|c| (c.drag_snap_enabled, c.shift_drag_snap))
                .unwrap_or((true, false));

            let modifier_ok = !require_shift || shift_down;

            if drag_enabled && lbtn_down && modifier_ok {
                let fg = unsafe { GetForegroundWindow() };
                if fg.0.is_null() {
                    continue;
                }
                let mut pid = 0u32;
                let tid = unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
                if pid == 0 || pid == self_pid {
                    continue;
                }

                // Check native Windows modal move/size loop (covers Explorer, Win32, Chrome, Electron, UWP)
                let mut gti: GUITHREADINFO = unsafe { zeroed() };
                gti.cbSize = size_of::<GUITHREADINFO>() as u32;
                let in_movesize = unsafe { GetGUIThreadInfo(tid, &mut gti).is_ok() }
                    && (gti.flags.0 & GUI_INMOVESIZE.0) != 0;

                let target_hwnd = if in_movesize && !gti.hwndMoveSize.0.is_null() {
                    gti.hwndMoveSize
                } else {
                    fg
                };

                let mut wr: RECT = unsafe { zeroed() };
                if unsafe { GetWindowRect(target_hwnd, &mut wr) }.is_err() {
                    continue;
                }
                let w_width = wr.right - wr.left;
                let w_height = wr.bottom - wr.top;
                let hwnd_raw = target_hwnd.0 as isize;

                if tracking_hwnd != Some(hwnd_raw) {
                    tracking_hwnd = Some(hwnd_raw);
                    initial_rect = Some((wr.left, wr.top, w_width, w_height));
                    drag_active = false;
                    last_zone = None;
                    active_mon_id = None;
                    continue;
                }

                if !drag_active {
                    let Some((ix, iy, iw, ih)) = initial_rect else {
                        continue;
                    };
                    // Distinguish genuine MOVE drag from RESIZE drag or in-window clicks
                    let same_size = (w_width - iw).abs() <= 2 && (w_height - ih).abs() <= 2;
                    if !same_size {
                        // Reset baseline on Aero un-maximize or active border resize
                        initial_rect = Some((wr.left, wr.top, w_width, w_height));
                        continue;
                    }
                    let moved = (wr.left - ix).abs() >= 8 || (wr.top - iy).abs() >= 8;
                    if !moved {
                        continue;
                    }
                    // Extra guard when not in native GUI_INMOVESIZE (e.g. custom titlebar apps)
                    if !in_movesize {
                        let mut pt = POINT::default();
                        let _ = unsafe { GetCursorPos(&mut pt) };
                        let in_caption_band = pt.y >= wr.top - 12 && pt.y <= wr.top + 68;
                        if !in_caption_band {
                            continue;
                        }
                    }

                    let mut pt = POINT::default();
                    let _ = unsafe { GetCursorPos(&mut pt) };
                    let monitors = enumerate_monitors();
                    let mon = monitors.into_iter().find(|m| {
                        pt.x >= m.x && pt.x < m.x + m.width && pt.y >= m.y && pt.y < m.y + m.height
                    });

                    if let Some(m) = mon {
                        let lid = app
                            .state::<AppState>()
                            .config
                            .lock()
                            .ok()
                            .and_then(|c| c.active_splits.get(&m.id).cloned())
                            .unwrap_or_else(|| "full".to_string());

                        if lid == "full" {
                            continue;
                        }
                        if let Some(layout) = find_layout(&lid) {
                            active_rects = compute_zone_rects(&m, &layout);
                            active_mon_id = Some(m.id.clone());
                            drag_active = true;
                            OVERLAY_FLASH_SEQ.fetch_add(1, Ordering::SeqCst);

                            let payload = OverlayZonePayload {
                                mode: "zones".into(),
                                monitor_name: m.friendly_name.clone(),
                                monitor_res: format!("{}×{}", m.width, m.height),
                                layout_name: layout.name.clone(),
                                zones: layout
                                    .zones
                                    .iter()
                                    .enumerate()
                                    .map(|(i, z)| OverlayZoneItem {
                                        index: i,
                                        x_pct: z.x * 100.0,
                                        y_pct: z.y * 100.0,
                                        w_pct: z.w * 100.0,
                                        h_pct: z.h * 100.0,
                                        is_pip: z.is_pip,
                                    })
                                    .collect(),
                                active_zone: None,
                            };

                            show_overlay_non_activating(
                                &app,
                                m.work_x,
                                m.work_y,
                                m.work_width,
                                m.work_height,
                                &payload,
                            );
                        }
                    }
                }

                if drag_active {
                    let mut pt = POINT::default();
                    let _ = unsafe { GetCursorPos(&mut pt) };

                    // Support dragging across multiple monitors dynamically
                    let monitors = enumerate_monitors();
                    if let Some(m) = monitors.into_iter().find(|m| {
                        pt.x >= m.x && pt.x < m.x + m.width && pt.y >= m.y && pt.y < m.y + m.height
                    }) {
                        if active_mon_id.as_deref() != Some(&m.id) {
                            let lid = app
                                .state::<AppState>()
                                .config
                                .lock()
                                .ok()
                                .and_then(|c| c.active_splits.get(&m.id).cloned())
                                .unwrap_or_else(|| "full".to_string());
                            if lid != "full" {
                                if let Some(layout) = find_layout(&lid) {
                                    active_rects = compute_zone_rects(&m, &layout);
                                    active_mon_id = Some(m.id.clone());
                                    last_zone = None;
                                    let payload = OverlayZonePayload {
                                        mode: "zones".into(),
                                        monitor_name: m.friendly_name.clone(),
                                        monitor_res: format!("{}×{}", m.width, m.height),
                                        layout_name: layout.name.clone(),
                                        zones: layout
                                            .zones
                                            .iter()
                                            .enumerate()
                                            .map(|(i, z)| OverlayZoneItem {
                                                index: i,
                                                x_pct: z.x * 100.0,
                                                y_pct: z.y * 100.0,
                                                w_pct: z.w * 100.0,
                                                h_pct: z.h * 100.0,
                                                is_pip: z.is_pip,
                                            })
                                            .collect(),
                                        active_zone: None,
                                    };
                                    show_overlay_non_activating(
                                        &app,
                                        m.work_x,
                                        m.work_y,
                                        m.work_width,
                                        m.work_height,
                                        &payload,
                                    );
                                }
                            }
                        }
                    }

                    // Prefer PIP zones first if cursor is inside a PIP corner
                    let mut hit: Option<usize> = None;
                    for (i, r) in active_rects.iter().enumerate().rev() {
                        if pt.x >= r.x
                            && pt.x < r.x + r.width
                            && pt.y >= r.y
                            && pt.y < r.y + r.height
                        {
                            hit = Some(i);
                            break;
                        }
                    }
                    if hit != last_zone {
                        last_zone = hit;
                        if let Some(win) = app.get_webview_window("overlay") {
                            let _ = win.emit("overlay-highlight", hit);
                        }
                    }
                }
            } else {
                if drag_active {
                    let drop_hwnd = tracking_hwnd;
                    let drop_rect = last_zone.and_then(|idx| active_rects.get(idx).cloned());
                    hide_overlay_window(&app);
                    if let (Some(hwnd_raw), Some(rect)) = (drop_hwnd, drop_rect) {
                        // Brief pause lets Windows finish ending the modal drag loop before we reposition
                        thread::sleep(Duration::from_millis(25));
                        let _ = snap_window_to_rect(hwnd_raw, &rect, true);
                    }
                    drag_active = false;
                }
                tracking_hwnd = None;
                initial_rect = None;
                last_zone = None;
                active_mon_id = None;
                active_rects.clear();
            }
        }
    });
}

fn acquire_single_instance_or_focus() -> Option<windows::Win32::Foundation::HANDLE> {
    unsafe {
        let handle = CreateMutexW(
            None,
            false,
            w!("Local\\PoseaMonitorControlCenter_SingleInstance_v1"),
        )
        .ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(hwnd) = FindWindowW(None, w!("Posea Monitor Control Center")) {
                if !hwnd.0.is_null() {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                    let _ = SetForegroundWindow(hwnd);
                }
            }
            let _ = windows::Win32::Foundation::CloseHandle(handle);
            return None;
        }
        Some(handle)
    }
}

fn main() {
    let _single_instance_guard = match acquire_single_instance_or_focus() {
        Some(h) => h,
        None => return,
    };

    let start_minimized = std::env::args().any(|a| a == "--minimized");

    tauri::Builder::default()
        .manage(AppState::load())
        .setup(move |app| {
            let handle = app.handle();
            configure_overlay_clickthrough(handle);
            tray::setup_tray(handle)?;

            // Restore any saved custom RGB LUT gains cleanly on launch
            let saved_rgb = app.state::<AppState>().config.lock().unwrap().rgb_gains.clone();
            for (mon_id, [r, g, b]) in saved_rgb {
                if r != 50 || g != 50 || b != 50 {
                    let _ = set_monitor_rgb_gamma(&mon_id, r, g, b);
                }
            }

            if start_minimized {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                }
                let rules = app.state::<AppState>().config.lock().unwrap().app_positions.clone();
                if !rules.is_empty() {
                    thread::spawn(move || {
                        thread::sleep(Duration::from_secs(2));
                        let _ = app_positions::apply_app_positions(&rules, true);
                    });
                }
            }

            spawn_drag_snap_watcher(handle.clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if IS_EXITING.load(Ordering::SeqCst) {
                return;
            }
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    let min_to_tray = window
                        .app_handle()
                        .state::<AppState>()
                        .config
                        .lock()
                        .map(|c| c.minimize_to_tray)
                        .unwrap_or(false);
                    if min_to_tray {
                        api.prevent_close();
                        let _ = window.hide();
                    } else {
                        api.prevent_close();
                        clean_exit(window.app_handle());
                    }
                }
            } else if window.label() == "dock" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                    let app = window.app_handle();
                    if let Ok(mut guard) = app.state::<AppState>().five_nine_monitor.lock() {
                        *guard = None;
                    }
                    tray::refresh_tray_menu(app);
                    let _ = app.emit(
                        "five-nine-changed",
                        FiveNineStatus {
                            active: false,
                            monitor_id: None,
                        },
                    );
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_monitors,
            refresh_monitor,
            set_vcp,
            read_vcp_code,
            set_picture_mode,
            set_rgb_gain,
            get_vcp_diagnostics,
            set_orientation,
            get_split_layouts,
            apply_split_layout,
            flash_monitor_identify,
            get_overlay_payload,
            list_windows,
            snap_window_zone,
            auto_arrange_windows,
            toggle_five_nine,
            get_five_nine_status,
            dock_focus_window,
            dock_snap_active,
            get_config,
            update_config,
            set_selected_monitor,
            save_app_position,
            delete_app_position,
            apply_saved_app_positions,
            window_minimize,
            window_close_action,
            app_exit,
        ])
        .run(tauri::generate_context!())
        .expect("Error running Posea Monitor Control Center");
}
