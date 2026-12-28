use crate::display::enumerate_monitors;
use crate::state::AppState;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

pub const TRAY_ID: &str = "posea-mcc-tray";

pub fn build_tray_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let state = app.state::<AppState>();
    let cfg = state.config.lock().unwrap().clone();
    let monitors = enumerate_monitors();

    let selected_id = cfg
        .selected_monitor_id
        .clone()
        .filter(|id| monitors.iter().any(|m| &m.id == id))
        .or_else(|| monitors.first().map(|m| m.id.clone()))
        .unwrap_or_default();

    let active_orient = monitors
        .iter()
        .find(|m| m.id == selected_id)
        .map(|m| m.orientation)
        .unwrap_or(0);

    let active_split = cfg
        .active_splits
        .get(&selected_id)
        .cloned()
        .unwrap_or_else(|| "full".to_string());

    let five_nine_active = state.five_nine_monitor.lock().unwrap().is_some();

    let open_item = MenuItem::with_id(
        app,
        "tray_open",
        "Open Posea Monitor Control Center",
        true,
        None::<&str>,
    )?;
    let sep1 = PredefinedMenuItem::separator(app)?;

    // Monitor Selection submenu
    let mon_sub = Submenu::new(app, "Monitor Selection", true)?;
    if monitors.is_empty() {
        let empty = MenuItem::with_id(app, "tray_mon_none", "No monitors detected", false, None::<&str>)?;
        mon_sub.append(&empty)?;
    } else {
        for m in &monitors {
            let item = CheckMenuItem::with_id(
                app,
                format!("tray_mon::{}", m.id),
                format!("{} ({}×{})", m.friendly_name, m.width, m.height),
                true,
                m.id == selected_id,
                None::<&str>,
            )?;
            mon_sub.append(&item)?;
        }
    }

    // Display Orientation submenu
    let orient_sub = Submenu::new(app, "Display Orientation", true)?;
    for deg in [0u32, 90, 180, 270] {
        let item = CheckMenuItem::with_id(
            app,
            format!("tray_orient::{}", deg),
            format!("{}°", deg),
            true,
            active_orient == deg,
            None::<&str>,
        )?;
        orient_sub.append(&item)?;
    }

    // Screen Split submenu
    let split_sub = Submenu::new(app, "Screen Split", true)?;
    let quick_splits = [
        ("full", "Full Screen"),
        ("split_2_2_1", "2-Screen (2:1)"),
        ("split_2_v", "2-Screen Vertical"),
        ("split_2_h", "2-Screen Horizontal"),
        ("split_3_l2_r1", "3-Screen (2 Left + 1 Right)"),
        ("split_3_cols", "3-Screen Columns"),
        ("split_4_grid", "4-Screen Grid (2×2)"),
        ("pip_br", "PIP Bottom-Right"),
    ];
    for (id, label) in quick_splits {
        let item = CheckMenuItem::with_id(
            app,
            format!("tray_split::{}", id),
            label,
            true,
            active_split == id,
            None::<&str>,
        )?;
        split_sub.append(&item)?;
    }

    // 5:9 Ultrawide mode toggle
    let five_nine_item = CheckMenuItem::with_id(
        app,
        "tray_5_9",
        "5:9 Ultrawide Mode",
        true,
        five_nine_active,
        None::<&str>,
    )?;

    let sep2 = PredefinedMenuItem::separator(app)?;
    let exit_item = MenuItem::with_id(app, "tray_exit", "Exit", true, None::<&str>)?;

    Menu::with_items(
        app,
        &[
            &open_item,
            &sep1,
            &mon_sub,
            &orient_sub,
            &split_sub,
            &five_nine_item,
            &sep2,
            &exit_item,
        ],
    )
}

pub fn refresh_tray_menu(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Ok(menu) = build_tray_menu(app) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = build_tray_menu(app)?;
    let icon = app
        .default_window_icon()
        .cloned()
        .expect("Default window icon must be present");

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip("Posea Monitor Control Center")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.unminimize();
                    let _ = win.show();
                    let _ = win.set_focus();
                }
            }
        })
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            if id == "tray_open" {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.unminimize();
                    let _ = win.show();
                    let _ = win.set_focus();
                }
            } else if id == "tray_exit" {
                crate::clean_exit(app);
            } else if id == "tray_5_9" {
                let app_clone = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = crate::toggle_five_nine_internal(&app_clone, None);
                });
            } else if let Some(mon_id) = id.strip_prefix("tray_mon::") {
                let mon_id = mon_id.to_string();
                {
                    let state = app.state::<AppState>();
                    let mut cfg = state.config.lock().unwrap();
                    cfg.selected_monitor_id = Some(mon_id.clone());
                }
                let _ = app.state::<AppState>().save();
                refresh_tray_menu(app);
                let _ = app.emit("tray-monitor-selected", mon_id);
            } else if let Some(deg_str) = id.strip_prefix("tray_orient::") {
                if let Ok(deg) = deg_str.parse::<u32>() {
                    let mon_id = {
                        let state = app.state::<AppState>();
                        let cfg = state.config.lock().unwrap();
                        cfg.selected_monitor_id.clone()
                    }
                    .or_else(|| enumerate_monitors().first().map(|m| m.id.clone()));

                    if let Some(mid) = mon_id {
                        if crate::display::set_display_orientation(&mid, deg).is_ok() {
                            refresh_tray_menu(app);
                            let _ = app.emit("tray-orientation-changed", serde_json::json!({
                                "monitor_id": mid,
                                "degrees": deg
                            }));
                        }
                    }
                }
            } else if let Some(layout_id) = id.strip_prefix("tray_split::") {
                let layout_id = layout_id.to_string();
                let app_clone = app.clone();
                tauri::async_runtime::spawn(async move {
                    let mon_id = {
                        let state = app_clone.state::<AppState>();
                        let cfg = state.config.lock().unwrap();
                        cfg.selected_monitor_id.clone()
                    }
                    .or_else(|| enumerate_monitors().first().map(|m| m.id.clone()));
                    if let Some(mid) = mon_id {
                        let _ = crate::apply_split_internal(&app_clone, &mid, &layout_id, true);
                        let _ = app_clone.emit("tray-split-changed", serde_json::json!({
                            "monitor_id": mid,
                            "layout_id": layout_id
                        }));
                    }
                });
            }
        })
        .build(app)?;

    Ok(())
}
