use crate::split::{list_open_windows, snap_window_to_zone};
use crate::state::AppPositionRule;
use std::process::Command;
use std::thread;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_SZ,
};

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE_NAME: &str = "PoseaMonitorControlCenter";

fn to_wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn set_windows_startup(enable: bool) -> Result<(), String> {
    let subkey = to_wide_z(RUN_SUBKEY);
    let val_name = to_wide_z(RUN_VALUE_NAME);
    unsafe {
        let mut hkey = HKEY::default();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if status.0 != 0 {
            return Err(format!("RegOpenKeyExW failed: {}", status.0));
        }

        let res = if enable {
            let exe = std::env::current_exe()
                .map_err(|e| format!("Failed resolving exe path: {}", e))?;
            let cmd = format!("\"{}\" --minimized", exe.display());
            let data = to_wide_z(&cmd);
            let bytes = std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2);
            let s = RegSetValueExW(hkey, PCWSTR(val_name.as_ptr()), 0, REG_SZ, Some(bytes));
            if s.0 == 0 {
                Ok(())
            } else {
                Err(format!("RegSetValueExW failed: {}", s.0))
            }
        } else {
            let s = RegDeleteValueW(hkey, PCWSTR(val_name.as_ptr()));
            // ERROR_FILE_NOT_FOUND (2) is fine when disabling
            if s.0 == 0 || s.0 == 2 {
                Ok(())
            } else {
                Err(format!("RegDeleteValueW failed: {}", s.0))
            }
        };

        let _ = RegCloseKey(hkey);
        res
    }
}

pub fn apply_app_positions(rules: &[AppPositionRule], allow_launch: bool) -> Result<usize, String> {
    let mut applied = 0usize;

    for rule in rules {
        let target_lower = rule.exe_path.to_lowercase();
        let target_name = rule.app_name.to_lowercase();

        let find_matching_hwnd = || -> Option<isize> {
            list_open_windows(false)
                .into_iter()
                .find(|w| {
                    (!target_lower.is_empty() && w.exe_path.to_lowercase() == target_lower)
                        || (!target_name.is_empty()
                            && (w.exe_name.to_lowercase() == target_name
                                || w.title.to_lowercase().contains(&target_name)))
                })
                .map(|w| w.hwnd)
        };

        let mut hwnd_opt = find_matching_hwnd();

        if hwnd_opt.is_none() && allow_launch && rule.auto_launch && !rule.exe_path.is_empty() {
            if Command::new(&rule.exe_path).spawn().is_ok() {
                for _ in 0..15 {
                    thread::sleep(Duration::from_millis(350));
                    if let Some(h) = find_matching_hwnd() {
                        hwnd_opt = Some(h);
                        break;
                    }
                }
            }
        }

        if let Some(hwnd) = hwnd_opt {
            if snap_window_to_zone(
                &rule.monitor_id,
                &rule.layout_id,
                rule.zone_index,
                hwnd,
                false,
            )
            .is_ok()
            {
                applied += 1;
            }
        }
    }

    Ok(applied)
}
