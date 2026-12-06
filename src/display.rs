use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::mem::{size_of, zeroed};
use windows::core::PCWSTR;
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, CreateDCW, DeleteDC, EnumDisplayMonitors, EnumDisplaySettingsW,
    GetMonitorInfoW, CDS_UPDATEREGISTRY, DEVMODEW, DISP_CHANGE_SUCCESSFUL, DMDO_180, DMDO_270,
    DMDO_90, DMDO_DEFAULT, DM_DISPLAYORIENTATION, DM_PELSHEIGHT, DM_PELSWIDTH,
    ENUM_CURRENT_SETTINGS, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::UI::ColorSystem::SetDeviceGammaRamp;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorGeometry {
    pub id: String,
    pub device_name: String,
    pub friendly_name: String,
    pub manufacturer: String,
    pub product_code: String,
    pub is_primary: bool,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub work_x: i32,
    pub work_y: i32,
    pub work_width: i32,
    pub work_height: i32,
    pub refresh_rate: u32,
    pub orientation: u32,
    pub dpi_scale: f64,
    pub hdr_enabled: bool,
    #[serde(skip)]
    pub hmonitor_raw: isize,
}

struct TargetMeta {
    friendly_name: String,
    manufacturer: String,
    product_code: String,
    hdr_enabled: bool,
}

fn decode_pnp_manufacturer(raw_edid_id: u16) -> String {
    // Windows DISPLAYCONFIG edidManufactureId stores the 2 EDID bytes as a little-endian u16
    // whereas EDID encodes the 3 5-bit letters in big-endian byte order.
    let be = raw_edid_id.swap_bytes();
    let c1 = ((be >> 10) & 0x1F) as u8;
    let c2 = ((be >> 5) & 0x1F) as u8;
    let c3 = (be & 0x1F) as u8;
    if (1..=26).contains(&c1) && (1..=26).contains(&c2) && (1..=26).contains(&c3) {
        format!(
            "{}{}{}",
            (b'@' + c1) as char,
            (b'@' + c2) as char,
            (b'@' + c3) as char
        )
    } else {
        format!("{:04X}", raw_edid_id)
    }
}

fn utf16_z_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len]).trim().to_string()
}

fn query_display_config_meta() -> HashMap<String, TargetMeta> {
    let mut map = HashMap::new();
    unsafe {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            .0
            != 0
        {
            return map;
        }
        let mut paths = vec![zeroed::<DISPLAYCONFIG_PATH_INFO>(); path_count as usize];
        let mut modes = vec![zeroed::<DISPLAYCONFIG_MODE_INFO>(); mode_count as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
        .0 != 0
        {
            return map;
        }

        for path in paths.iter().take(path_count as usize) {
            let mut src_name: DISPLAYCONFIG_SOURCE_DEVICE_NAME = zeroed();
            src_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            src_name.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            src_name.header.adapterId = path.sourceInfo.adapterId;
            src_name.header.id = path.sourceInfo.id;

            if DisplayConfigGetDeviceInfo(&mut src_name.header) != 0 {
                continue;
            }
            let gdi_name = utf16_z_to_string(&src_name.viewGdiDeviceName);

            let mut tgt_name: DISPLAYCONFIG_TARGET_DEVICE_NAME = zeroed();
            tgt_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            tgt_name.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            tgt_name.header.adapterId = path.targetInfo.adapterId;
            tgt_name.header.id = path.targetInfo.id;

            if DisplayConfigGetDeviceInfo(&mut tgt_name.header) != 0 {
                continue;
            }
            let friendly = utf16_z_to_string(&tgt_name.monitorFriendlyDeviceName);
            let manufacturer = decode_pnp_manufacturer(tgt_name.edidManufactureId);
            let product_code = format!("{:04X}", tgt_name.edidProductCodeId);

            let mut adv: DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO = zeroed();
            adv.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO;
            adv.header.size = size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32;
            adv.header.adapterId = path.targetInfo.adapterId;
            adv.header.id = path.targetInfo.id;
            let hdr_enabled = if DisplayConfigGetDeviceInfo(&mut adv.header) == 0 {
                (adv.Anonymous.value & 0x2) != 0
            } else {
                false
            };

            map.insert(
                gdi_name,
                TargetMeta {
                    friendly_name: if friendly.is_empty() {
                        "Generic Display".to_string()
                    } else {
                        friendly
                    },
                    manufacturer,
                    product_code,
                    hdr_enabled,
                },
            );
        }
    }
    map
}

fn query_devmode_info(device_name: &str) -> (u32, u32) {
    let wide: Vec<u16> = device_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let mut dm: DEVMODEW = zeroed();
        dm.dmSize = size_of::<DEVMODEW>() as u16;
        if EnumDisplaySettingsW(PCWSTR(wide.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm).as_bool() {
            let orient_code = dm.Anonymous1.Anonymous2.dmDisplayOrientation.0;
            let degrees = match orient_code {
                0 => 0,
                1 => 90,
                2 => 180,
                3 => 270,
                _ => 0,
            };
            return (dm.dmDisplayFrequency, degrees);
        }
    }
    (60, 0)
}

unsafe extern "system" fn enum_monitors_cb(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<(HMONITOR, MONITORINFOEXW)>);
    let mut info: MONITORINFOEXW = zeroed();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmonitor, &mut info.monitorInfo).as_bool() {
        list.push((hmonitor, info));
    }
    BOOL(1)
}

pub fn enumerate_monitors() -> Vec<MonitorGeometry> {
    let meta_map = query_display_config_meta();
    let mut raw_list: Vec<(HMONITOR, MONITORINFOEXW)> = Vec::new();
    unsafe {
        let ptr = &mut raw_list as *mut Vec<(HMONITOR, MONITORINFOEXW)> as isize;
        let _ = EnumDisplayMonitors(HDC::default(), None, Some(enum_monitors_cb), LPARAM(ptr));
    }

    let mut result = Vec::with_capacity(raw_list.len());
    for (idx, (hmon, info)) in raw_list.into_iter().enumerate() {
        let dev_name = utf16_z_to_string(&info.szDevice);
        let (refresh_rate, orientation) = query_devmode_info(&dev_name);

        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let dpi_scale = unsafe {
            if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
                && dpi_x > 0
            {
                dpi_x as f64 / 96.0
            } else {
                1.0
            }
        };

        let meta = meta_map.get(&dev_name);
        let friendly_name = meta
            .map(|m| m.friendly_name.clone())
            .unwrap_or_else(|| format!("Display {}", idx + 1));
        let manufacturer = meta
            .map(|m| m.manufacturer.clone())
            .unwrap_or_else(|| "UNK".to_string());
        let product_code = meta
            .map(|m| m.product_code.clone())
            .unwrap_or_else(|| "0000".to_string());
        let hdr_enabled = meta.map(|m| m.hdr_enabled).unwrap_or(false);

        let r = info.monitorInfo.rcMonitor;
        let w = info.monitorInfo.rcWork;
        let is_primary = (info.monitorInfo.dwFlags & 1) != 0;

        result.push(MonitorGeometry {
            id: dev_name.clone(),
            device_name: dev_name,
            friendly_name,
            manufacturer,
            product_code,
            is_primary,
            x: r.left,
            y: r.top,
            width: r.right - r.left,
            height: r.bottom - r.top,
            work_x: w.left,
            work_y: w.top,
            work_width: w.right - w.left,
            work_height: w.bottom - w.top,
            refresh_rate,
            orientation,
            dpi_scale,
            hdr_enabled,
            hmonitor_raw: hmon.0 as isize,
        });
    }

    // Put primary monitor first for consistent ordering
    result.sort_by(|a, b| b.is_primary.cmp(&a.is_primary).then_with(|| a.id.cmp(&b.id)));
    result
}

pub fn set_display_orientation(device_name: &str, degrees: u32) -> Result<u32, String> {
    let target_dmdo = match degrees {
        0 => DMDO_DEFAULT,
        90 => DMDO_90,
        180 => DMDO_180,
        270 => DMDO_270,
        _ => return Err(format!("Unsupported orientation: {}°", degrees)),
    };

    let wide: Vec<u16> = device_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut dm: DEVMODEW = zeroed();
        dm.dmSize = size_of::<DEVMODEW>() as u16;

        if !EnumDisplaySettingsW(PCWSTR(wide.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm).as_bool() {
            return Err(format!(
                "Failed to read display settings for {}",
                device_name
            ));
        }

        let old_orient = dm.Anonymous1.Anonymous2.dmDisplayOrientation;
        let prev_degrees = match old_orient.0 {
            0 => 0,
            1 => 90,
            2 => 180,
            3 => 270,
            _ => 0,
        };

        if old_orient == target_dmdo {
            return Ok(prev_degrees);
        }

        // Swap width and height when transitioning between landscape (0/180) and portrait (90/270)
        if (old_orient.0 % 2) != (target_dmdo.0 % 2) {
            std::mem::swap(&mut dm.dmPelsWidth, &mut dm.dmPelsHeight);
        }

        dm.Anonymous1.Anonymous2.dmDisplayOrientation = target_dmdo;
        dm.dmFields |= DM_DISPLAYORIENTATION | DM_PELSWIDTH | DM_PELSHEIGHT;

        let res = ChangeDisplaySettingsExW(
            PCWSTR(wide.as_ptr()),
            Some(&dm),
            None,
            CDS_UPDATEREGISTRY,
            None,
        );

        if res == DISP_CHANGE_SUCCESSFUL {
            Ok(prev_degrees)
        } else {
            Err(format!(
                "ChangeDisplaySettingsExW failed with code {}",
                res.0
            ))
        }
    }
}

#[repr(C)]
struct GammaRamp {
    red: [u16; 256],
    green: [u16; 256],
    blue: [u16; 256],
}

fn build_channel_lut(val: u32) -> [u16; 256] {
    let clamped = val.min(100) as f64;
    let mut lut = [0u16; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let out = if (clamped - 50.0).abs() < 0.01 {
            (i as u16) << 8
        } else {
            let norm = i as f64 / 255.0;
            let mapped = if clamped < 50.0 {
                // Keep scale >= 0.52 so Windows SetDeviceGammaRamp kernel validation always accepts 0..100
                let scale = 0.52 + (clamped / 50.0) * 0.48;
                norm * scale
            } else {
                let gamma = 1.0 - ((clamped - 50.0) / 50.0) * 0.42;
                norm.powf(gamma)
            };
            (mapped.clamp(0.0, 1.0) * 65280.0).round() as u16
        };
        *slot = out;
    }
    lut
}

pub fn set_monitor_rgb_gamma(
    device_name: &str,
    red: u32,
    green: u32,
    blue: u32,
) -> Result<(), String> {
    let wide: Vec<u16> = device_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let ramp = GammaRamp {
        red: build_channel_lut(red),
        green: build_channel_lut(green),
        blue: build_channel_lut(blue),
    };

    unsafe {
        let hdc = CreateDCW(PCWSTR::null(), PCWSTR(wide.as_ptr()), PCWSTR::null(), None);
        if hdc.is_invalid() {
            return Err(format!("CreateDCW failed for {}", device_name));
        }
        let ok = SetDeviceGammaRamp(hdc, &ramp as *const GammaRamp as *const std::ffi::c_void)
            .as_bool();
        let _ = DeleteDC(hdc);
        if ok {
            Ok(())
        } else {
            Err(format!(
                "SetDeviceGammaRamp rejected ramp ({}, {}, {}) for {}",
                red, green, blue, device_name
            ))
        }
    }
}

