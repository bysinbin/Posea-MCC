use crate::display::{enumerate_monitors, MonitorGeometry};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::imageops::FilterType;
use image::{ColorType, ImageBuffer, ImageEncoder, Rgb};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::sync::{Mutex, OnceLock};
use windows::core::PWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    GetObjectW, ReleaseDC, SelectObject, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassLongPtrW, GetClassNameW, GetForegroundWindow, GetIconInfo,
    GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, IsZoomed, SendMessageTimeoutW, SetForegroundWindow, SetWindowPos,
    ShowWindow, GCLP_HICON, GCLP_HICONSM, GWL_EXSTYLE, HICON, HWND_NOTOPMOST, HWND_TOP,
    HWND_TOPMOST, ICONINFO, ICON_BIG, ICON_SMALL2, SMTO_ABORTIFHUNG, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SW_RESTORE, WM_GETICON, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};

static THUMBNAIL_CACHE: OnceLock<Mutex<HashMap<isize, String>>> = OnceLock::new();
static ICON_CACHE: OnceLock<Mutex<HashMap<isize, String>>> = OnceLock::new();

fn thumb_cache() -> &'static Mutex<HashMap<isize, String>> {
    THUMBNAIL_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn icon_cache() -> &'static Mutex<HashMap<isize, String>> {
    ICON_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZoneFraction {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub is_pip: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplitLayoutDef {
    pub id: String,
    pub name: String,
    pub category: String, // "full" | "2" | "3" | "4" | "6_8" | "pip"
    pub zones: Vec<ZoneFraction>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub is_pip: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopWindow {
    pub hwnd: isize,
    pub title: String,
    pub exe_name: String,
    pub exe_path: String,
    pub pid: u32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub is_minimized: bool,
    pub thumbnail_data_url: Option<String>,
    pub icon_data_url: Option<String>,
}

pub fn all_split_layouts() -> Vec<SplitLayoutDef> {
    let z = |x, y, w, h| ZoneFraction {
        x,
        y,
        w,
        h,
        is_pip: false,
    };
    let pip = |x, y, w, h| ZoneFraction {
        x,
        y,
        w,
        h,
        is_pip: true,
    };

    vec![
        // Full screen
        SplitLayoutDef {
            id: "full".into(),
            name: "Full Screen".into(),
            category: "full".into(),
            zones: vec![z(0.0, 0.0, 1.0, 1.0)],
        },
        // 2-Screen Split (3 presets matching LG OSC)
        SplitLayoutDef {
            id: "split_2_2_1".into(),
            name: "2-Screen (2:1)".into(),
            category: "2".into(),
            zones: vec![z(0.0, 0.0, 0.6667, 1.0), z(0.6667, 0.0, 0.3333, 1.0)],
        },
        SplitLayoutDef {
            id: "split_2_v".into(),
            name: "2-Screen Vertical".into(),
            category: "2".into(),
            zones: vec![z(0.0, 0.0, 0.5, 1.0), z(0.5, 0.0, 0.5, 1.0)],
        },
        SplitLayoutDef {
            id: "split_2_h".into(),
            name: "2-Screen Horizontal".into(),
            category: "2".into(),
            zones: vec![z(0.0, 0.0, 1.0, 0.5), z(0.0, 0.5, 1.0, 0.5)],
        },
        // 3-Screen Split (5 presets matching LG OSC)
        SplitLayoutDef {
            id: "split_3_l2_r1".into(),
            name: "3-Screen (2 Left + 1 Right)".into(),
            category: "3".into(),
            zones: vec![
                z(0.0, 0.0, 0.5, 0.5),
                z(0.0, 0.5, 0.5, 0.5),
                z(0.5, 0.0, 0.5, 1.0),
            ],
        },
        SplitLayoutDef {
            id: "split_3_l1_r2".into(),
            name: "3-Screen (1 Left + 2 Right)".into(),
            category: "3".into(),
            zones: vec![
                z(0.0, 0.0, 0.5, 1.0),
                z(0.5, 0.0, 0.5, 0.5),
                z(0.5, 0.5, 0.5, 0.5),
            ],
        },
        SplitLayoutDef {
            id: "split_3_t2_b1".into(),
            name: "3-Screen (2 Top + 1 Bottom)".into(),
            category: "3".into(),
            zones: vec![
                z(0.0, 0.0, 0.5, 0.5),
                z(0.5, 0.0, 0.5, 0.5),
                z(0.0, 0.5, 1.0, 0.5),
            ],
        },
        SplitLayoutDef {
            id: "split_3_t1_b2".into(),
            name: "3-Screen (1 Top + 2 Bottom)".into(),
            category: "3".into(),
            zones: vec![
                z(0.0, 0.0, 1.0, 0.5),
                z(0.0, 0.5, 0.5, 0.5),
                z(0.5, 0.5, 0.5, 0.5),
            ],
        },
        SplitLayoutDef {
            id: "split_3_cols".into(),
            name: "3-Screen Columns".into(),
            category: "3".into(),
            zones: vec![
                z(0.0, 0.0, 0.3333, 1.0),
                z(0.3333, 0.0, 0.3334, 1.0),
                z(0.6667, 0.0, 0.3333, 1.0),
            ],
        },
        // 4-Screen Split (2 presets)
        SplitLayoutDef {
            id: "split_4_grid".into(),
            name: "4-Screen Grid (2×2)".into(),
            category: "4".into(),
            zones: vec![
                z(0.0, 0.0, 0.5, 0.5),
                z(0.5, 0.0, 0.5, 0.5),
                z(0.0, 0.5, 0.5, 0.5),
                z(0.5, 0.5, 0.5, 0.5),
            ],
        },
        SplitLayoutDef {
            id: "split_4_cols".into(),
            name: "4-Screen Columns".into(),
            category: "4".into(),
            zones: vec![
                z(0.0, 0.0, 0.25, 1.0),
                z(0.25, 0.0, 0.25, 1.0),
                z(0.5, 0.0, 0.25, 1.0),
                z(0.75, 0.0, 0.25, 1.0),
            ],
        },
        // 6 & 8 Screen Split (2 presets)
        SplitLayoutDef {
            id: "split_6_grid".into(),
            name: "6-Screen Grid (3×2)".into(),
            category: "6_8".into(),
            zones: vec![
                z(0.0, 0.0, 0.3333, 0.5),
                z(0.3333, 0.0, 0.3334, 0.5),
                z(0.6667, 0.0, 0.3333, 0.5),
                z(0.0, 0.5, 0.3333, 0.5),
                z(0.3333, 0.5, 0.3334, 0.5),
                z(0.6667, 0.5, 0.3333, 0.5),
            ],
        },
        SplitLayoutDef {
            id: "split_8_grid".into(),
            name: "8-Screen Grid (4×2)".into(),
            category: "6_8".into(),
            zones: vec![
                z(0.0, 0.0, 0.25, 0.5),
                z(0.25, 0.0, 0.25, 0.5),
                z(0.5, 0.0, 0.25, 0.5),
                z(0.75, 0.0, 0.25, 0.5),
                z(0.0, 0.5, 0.25, 0.5),
                z(0.25, 0.5, 0.25, 0.5),
                z(0.5, 0.5, 0.25, 0.5),
                z(0.75, 0.5, 0.25, 0.5),
            ],
        },
        // PIP (4 corner presets matching LG OSC)
        SplitLayoutDef {
            id: "pip_br".into(),
            name: "PIP Bottom-Right".into(),
            category: "pip".into(),
            zones: vec![z(0.0, 0.0, 1.0, 1.0), pip(0.58, 0.54, 0.40, 0.42)],
        },
        SplitLayoutDef {
            id: "pip_bl".into(),
            name: "PIP Bottom-Left".into(),
            category: "pip".into(),
            zones: vec![z(0.0, 0.0, 1.0, 1.0), pip(0.02, 0.54, 0.40, 0.42)],
        },
        SplitLayoutDef {
            id: "pip_tr".into(),
            name: "PIP Top-Right".into(),
            category: "pip".into(),
            zones: vec![z(0.0, 0.0, 1.0, 1.0), pip(0.58, 0.04, 0.40, 0.42)],
        },
        SplitLayoutDef {
            id: "pip_tl".into(),
            name: "PIP Top-Left".into(),
            category: "pip".into(),
            zones: vec![z(0.0, 0.0, 1.0, 1.0), pip(0.02, 0.04, 0.40, 0.42)],
        },
    ]
}

pub fn find_layout(layout_id: &str) -> Option<SplitLayoutDef> {
    all_split_layouts().into_iter().find(|l| l.id == layout_id)
}

pub fn compute_zone_rects(monitor: &MonitorGeometry, layout: &SplitLayoutDef) -> Vec<PixelRect> {
    layout
        .zones
        .iter()
        .map(|z| {
            let x = monitor.work_x + (monitor.work_width as f64 * z.x).round() as i32;
            let y = monitor.work_y + (monitor.work_height as f64 * z.y).round() as i32;
            let width = (monitor.work_width as f64 * z.w).round() as i32;
            let height = (monitor.work_height as f64 * z.h).round() as i32;
            PixelRect {
                x,
                y,
                width,
                height,
                is_pip: z.is_pip,
            }
        })
        .collect()
}

pub fn compute_five_nine_rects(monitor: &MonitorGeometry) -> (PixelRect, PixelRect) {
    // 21:9 = 16:9 main workspace on the left + 5:9 side dock on the right
    let dock_w = ((monitor.work_width as f64) * (5.0 / 21.0)).round() as i32;
    let dock_w = dock_w.clamp(340, (monitor.work_width / 3).max(360));
    let main_w = (monitor.work_width - dock_w).max(640);

    let main_rect = PixelRect {
        x: monitor.work_x,
        y: monitor.work_y,
        width: main_w,
        height: monitor.work_height,
        is_pip: false,
    };
    let dock_rect = PixelRect {
        x: monitor.work_x + main_w,
        y: monitor.work_y,
        width: dock_w,
        height: monitor.work_height,
        is_pip: false,
    };
    (main_rect, dock_rect)
}

fn get_process_exe_path(pid: u32) -> String {
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(handle);
        if ok && size > 0 {
            String::from_utf16_lossy(&buf[..size as usize])
        } else {
            String::new()
        }
    }
}

fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    unsafe {
        let res = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            size_of::<u32>() as u32,
        );
        res.is_ok() && cloaked != 0
    }
}

fn capture_window_thumbnail(hwnd: HWND, max_w: u32, max_h: u32) -> Option<String> {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut rect: RECT = zeroed();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return None;
        }
        let src_w = rect.right - rect.left;
        let src_h = rect.bottom - rect.top;
        if src_w < 40 || src_h < 40 {
            return None;
        }

        let scale = (max_w as f64 / src_w as f64).min(max_h as f64 / src_h as f64).min(1.0);
        let dst_w = ((src_w as f64 * scale).round() as i32).max(16);
        let dst_h = ((src_h as f64 * scale).round() as i32).max(16);

        let screen_dc = GetDC(HWND::default());
        if screen_dc.is_invalid() {
            return None;
        }

        let full_dc = CreateCompatibleDC(screen_dc);
        let full_bmp = CreateCompatibleBitmap(screen_dc, src_w, src_h);
        let old_full = SelectObject(full_dc, full_bmp);

        // PW_RENDERFULLCONTENT = 0x00000002 captures DirectComposition / GPU-rendered windows
        let printed = PrintWindow(hwnd, full_dc, PRINT_WINDOW_FLAGS(2)).as_bool()
            || PrintWindow(hwnd, full_dc, PRINT_WINDOW_FLAGS(0)).as_bool();

        if !printed {
            let win_dc = GetDC(hwnd);
            if !win_dc.is_invalid() {
                let _ = BitBlt(full_dc, 0, 0, src_w, src_h, win_dc, 0, 0, SRCCOPY);
                ReleaseDC(hwnd, win_dc);
            }
        }

        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = src_w;
        bmi.bmiHeader.biHeight = -src_h; // top-down DIB
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;

        let mut bgra = vec![0u8; (src_w as usize) * (src_h as usize) * 4];
        let lines = GetDIBits(
            full_dc,
            full_bmp,
            0,
            src_h as u32,
            Some(bgra.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );

        SelectObject(full_dc, old_full);
        let _ = DeleteObject(full_bmp);
        let _ = DeleteDC(full_dc);
        ReleaseDC(HWND::default(), screen_dc);

        if lines == 0 {
            return None;
        }

        // Convert BGRA -> RGB full resolution buffer & guard against all-black blank frames
        let mut rgb = Vec::with_capacity((src_w as usize) * (src_h as usize) * 3);
        let mut non_black = 0usize;
        for chunk in bgra.chunks_exact(4) {
            let r = chunk[2];
            let g = chunk[1];
            let b = chunk[0];
            if r > 6 || g > 6 || b > 6 {
                non_black += 1;
            }
            rgb.push(r);
            rgb.push(g);
            rgb.push(b);
        }

        if non_black < 32 {
            return None;
        }

        let src_img = ImageBuffer::<Rgb<u8>, Vec<u8>>::from_raw(src_w as u32, src_h as u32, rgb)?;

        // High-quality bicubic CatmullRom resampling for crisp dark-mode UI text (no GDI HALFTONE artifacts)
        let final_img = if dst_w < src_w || dst_h < src_h {
            image::imageops::resize(&src_img, dst_w as u32, dst_h as u32, FilterType::CatmullRom)
        } else {
            src_img
        };

        // Lossless fast PNG preserves razor-sharp colored UI text with zero JPEG 4:2:0 chroma blur
        let mut png_bytes = Vec::new();
        let encoder =
            PngEncoder::new_with_quality(&mut png_bytes, CompressionType::Fast, PngFilter::Sub);
        if encoder
            .write_image(
                final_img.as_raw(),
                final_img.width(),
                final_img.height(),
                ColorType::Rgb8.into(),
            )
            .is_err()
        {
            return None;
        }

        Some(format!("data:image/png;base64,{}", BASE64.encode(&png_bytes)))
    }
}

fn extract_window_icon_png(hwnd: HWND) -> Option<String> {
    unsafe {
        let mut raw_icon: usize = 0;
        let _ = SendMessageTimeoutW(
            hwnd,
            WM_GETICON,
            WPARAM(ICON_BIG as usize),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            80,
            Some(&mut raw_icon),
        );
        if raw_icon == 0 {
            let _ = SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(ICON_SMALL2 as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                80,
                Some(&mut raw_icon),
            );
        }
        if raw_icon == 0 {
            raw_icon = GetClassLongPtrW(hwnd, GCLP_HICON) as usize;
        }
        if raw_icon == 0 {
            raw_icon = GetClassLongPtrW(hwnd, GCLP_HICONSM) as usize;
        }
        if raw_icon == 0 {
            return None;
        }

        let hicon = HICON(raw_icon as *mut c_void);
        let mut info: ICONINFO = zeroed();
        if GetIconInfo(hicon, &mut info).is_err() {
            return None;
        }

        let color_bmp = info.hbmColor;
        let mask_bmp = info.hbmMask;
        if color_bmp.is_invalid() {
            if !mask_bmp.is_invalid() {
                let _ = DeleteObject(mask_bmp);
            }
            return None;
        }

        let mut bmp: BITMAP = zeroed();
        let got = GetObjectW(
            color_bmp,
            size_of::<BITMAP>() as i32,
            Some(&mut bmp as *mut BITMAP as *mut c_void),
        );
        if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
            let _ = DeleteObject(color_bmp);
            if !mask_bmp.is_invalid() {
                let _ = DeleteObject(mask_bmp);
            }
            return None;
        }

        let w = bmp.bmWidth;
        let h = bmp.bmHeight;
        let screen_dc = GetDC(HWND::default());
        let mem_dc = CreateCompatibleDC(screen_dc);

        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;

        let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
        let lines = GetDIBits(
            mem_dc,
            color_bmp,
            0,
            h as u32,
            Some(bgra.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );

        let _ = DeleteDC(mem_dc);
        ReleaseDC(HWND::default(), screen_dc);
        let _ = DeleteObject(color_bmp);
        if !mask_bmp.is_invalid() {
            let _ = DeleteObject(mask_bmp);
        }

        if lines == 0 {
            return None;
        }

        // Convert BGRA -> RGBA (handle legacy icons with all-zero alpha channel)
        let has_alpha = bgra.chunks_exact(4).any(|c| c[3] != 0);
        let mut rgba = Vec::with_capacity(bgra.len());
        for c in bgra.chunks_exact(4) {
            rgba.push(c[2]);
            rgba.push(c[1]);
            rgba.push(c[0]);
            rgba.push(if has_alpha { c[3] } else { 255 });
        }

        let mut png_bytes = Vec::new();
        let encoder =
            PngEncoder::new_with_quality(&mut png_bytes, CompressionType::Fast, PngFilter::Sub);
        if encoder
            .write_image(&rgba, w as u32, h as u32, ColorType::Rgba8.into())
            .is_err()
        {
            return None;
        }
        Some(format!("data:image/png;base64,{}", BASE64.encode(&png_bytes)))
    }
}

struct EnumWinCtx {
    self_pid: u32,
    include_thumbnails: bool,
    windows: Vec<DesktopWindow>,
}

unsafe extern "system" fn enum_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumWinCtx);

    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }

    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || pid == ctx.self_pid {
        return BOOL(1);
    }

    let title_len = GetWindowTextLengthW(hwnd);
    if title_len <= 0 {
        return BOOL(1);
    }

    let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && (ex_style & WS_EX_APPWINDOW.0) == 0 {
        return BOOL(1);
    }

    if is_window_cloaked(hwnd) {
        return BOOL(1);
    }

    let mut cls_buf = [0u16; 128];
    let cls_len = GetClassNameW(hwnd, &mut cls_buf);
    let class_name = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
    if matches!(
        class_name.as_str(),
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "DV2ControlHost"
    ) {
        return BOOL(1);
    }

    let mut title_buf = vec![0u16; (title_len + 1) as usize];
    let read_len = GetWindowTextW(hwnd, &mut title_buf);
    let title = String::from_utf16_lossy(&title_buf[..read_len as usize])
        .trim()
        .to_string();
    if title.is_empty() || title == "Program Manager" || title == "Windows Input Experience" {
        return BOOL(1);
    }

    let mut rect: RECT = zeroed();
    let _ = GetWindowRect(hwnd, &mut rect);
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    let is_minimized = IsIconic(hwnd).as_bool();
    if !is_minimized && (width < 80 || height < 50) {
        return BOOL(1);
    }

    let exe_path = get_process_exe_path(pid);
    let exe_name = std::path::Path::new(&exe_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("app.exe")
        .to_string();

    let hwnd_raw = hwnd.0 as isize;
    let thumbnail_data_url = if ctx.include_thumbnails {
        if !is_minimized {
            match capture_window_thumbnail(hwnd, 1080, 640) {
                Some(fresh) => {
                    if let Ok(mut cache) = thumb_cache().lock() {
                        cache.insert(hwnd_raw, fresh.clone());
                    }
                    Some(fresh)
                }
                None => thumb_cache()
                    .lock()
                    .ok()
                    .and_then(|c| c.get(&hwnd_raw).cloned()),
            }
        } else {
            // Keep the last crisp cached screenshot when a window is minimized!
            thumb_cache()
                .lock()
                .ok()
                .and_then(|c| c.get(&hwnd_raw).cloned())
        }
    } else {
        None
    };

    let icon_data_url = if ctx.include_thumbnails {
        let cached = icon_cache()
            .lock()
            .ok()
            .and_then(|c| c.get(&hwnd_raw).cloned());
        if cached.is_some() {
            cached
        } else if let Some(fresh_icon) = extract_window_icon_png(hwnd) {
            if let Ok(mut cache) = icon_cache().lock() {
                cache.insert(hwnd_raw, fresh_icon.clone());
            }
            Some(fresh_icon)
        } else {
            None
        }
    } else {
        None
    };

    ctx.windows.push(DesktopWindow {
        hwnd: hwnd_raw,
        title,
        exe_name,
        exe_path,
        pid,
        x: rect.left,
        y: rect.top,
        width,
        height,
        is_minimized,
        thumbnail_data_url,
        icon_data_url,
    });

    BOOL(1)
}

pub fn list_open_windows(include_thumbnails: bool) -> Vec<DesktopWindow> {
    let mut ctx = EnumWinCtx {
        self_pid: unsafe { GetCurrentProcessId() },
        include_thumbnails,
        windows: Vec::new(),
    };
    unsafe {
        let ptr = &mut ctx as *mut EnumWinCtx as isize;
        let _ = EnumWindows(Some(enum_windows_cb), LPARAM(ptr));
    }

    if include_thumbnails {
        let alive: HashSet<isize> = ctx.windows.iter().map(|w| w.hwnd).collect();
        if let Ok(mut tc) = thumb_cache().lock() {
            tc.retain(|k, _| alive.contains(k));
        }
        if let Ok(mut ic) = icon_cache().lock() {
            ic.retain(|k, _| alive.contains(k));
        }
    }

    ctx.windows
}

pub fn snap_window_to_rect(
    hwnd_raw: isize,
    rect: &PixelRect,
    activate: bool,
) -> Result<(), String> {
    let hwnd = HWND(hwnd_raw as *mut c_void);
    unsafe {
        let was_iconic_or_zoomed = IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool();
        if was_iconic_or_zoomed {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            std::thread::sleep(std::time::Duration::from_millis(25));
        }

        // Compensate for Windows 10/11 invisible DWM resize shadow borders
        let mut win_rect: RECT = zeroed();
        let mut ext_rect: RECT = zeroed();
        let (pad_l, pad_t, pad_r, pad_b) = if GetWindowRect(hwnd, &mut win_rect).is_ok()
            && DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut ext_rect as *mut RECT as *mut c_void,
                size_of::<RECT>() as u32,
            )
            .is_ok()
        {
            (
                (ext_rect.left - win_rect.left).clamp(0, 24),
                (ext_rect.top - win_rect.top).clamp(0, 24),
                (win_rect.right - ext_rect.right).clamp(0, 24),
                (win_rect.bottom - ext_rect.bottom).clamp(0, 24),
            )
        } else {
            (0, 0, 0, 0)
        };

        let insert_after = if rect.is_pip {
            HWND_TOPMOST
        } else if activate {
            HWND_TOP
        } else {
            HWND_NOTOPMOST
        };

        let flags = if activate {
            SWP_SHOWWINDOW
        } else {
            SWP_NOACTIVATE | SWP_SHOWWINDOW
        };

        SetWindowPos(
            hwnd,
            insert_after,
            rect.x - pad_l,
            rect.y - pad_t,
            rect.width + pad_l + pad_r,
            rect.height + pad_top_bottom_sum(pad_t, pad_b),
            flags,
        )
        .map_err(|e| format!("SetWindowPos failed: {}", e))?;

        if activate {
            let _ = SetForegroundWindow(hwnd);
        }
    }
    Ok(())
}

#[inline]
fn pad_top_bottom_sum(pad_t: i32, pad_b: i32) -> i32 {
    pad_t + pad_b
}

pub fn snap_window_to_zone(
    monitor_id: &str,
    layout_id: &str,
    zone_index: usize,
    hwnd_raw: isize,
    activate: bool,
) -> Result<(), String> {
    let monitor = enumerate_monitors()
        .into_iter()
        .find(|m| m.id == monitor_id)
        .ok_or_else(|| format!("Monitor not found: {}", monitor_id))?;
    let layout = find_layout(layout_id)
        .ok_or_else(|| format!("Split layout not found: {}", layout_id))?;
    let rects = compute_zone_rects(&monitor, &layout);
    let rect = rects
        .get(zone_index)
        .ok_or_else(|| format!("Zone index {} out of range", zone_index))?;
    snap_window_to_rect(hwnd_raw, rect, activate)
}

pub fn auto_arrange_monitor_windows(monitor_id: &str, layout_id: &str) -> Result<usize, String> {
    let monitor = enumerate_monitors()
        .into_iter()
        .find(|m| m.id == monitor_id)
        .ok_or_else(|| format!("Monitor not found: {}", monitor_id))?;
    let layout = find_layout(layout_id)
        .ok_or_else(|| format!("Split layout not found: {}", layout_id))?;
    let rects = compute_zone_rects(&monitor, &layout);

    let mut windows: Vec<DesktopWindow> = list_open_windows(false)
        .into_iter()
        .filter(|w| !w.is_minimized)
        .collect();

    // Prioritize windows whose center currently lies on the target monitor
    windows.sort_by_key(|w| {
        let cx = w.x + w.width / 2;
        let cy = w.y + w.height / 2;
        let on_mon = cx >= monitor.x
            && cx < monitor.x + monitor.width
            && cy >= monitor.y
            && cy < monitor.y + monitor.height;
        if on_mon { 0u8 } else { 1u8 }
    });

    if layout_id == "full" {
        // Clear any leftover PIP topmost state on visible windows & fit top window to full work area
        let mut count = 0usize;
        if let Some(first) = windows.first() {
            if let Some(full_rect) = rects.first() {
                if snap_window_to_rect(first.hwnd, full_rect, false).is_ok() {
                    count = 1;
                }
            }
        }
        return Ok(count);
    }

    let mut snapped = 0usize;
    for (idx, win) in windows.into_iter().take(rects.len()).enumerate() {
        if snap_window_to_rect(win.hwnd, &rects[idx], false).is_ok() {
            snapped += 1;
        }
    }
    Ok(snapped)
}

pub fn focus_window_in_16_9(monitor_id: &str, hwnd_raw: isize) -> Result<(), String> {
    let monitor = enumerate_monitors()
        .into_iter()
        .find(|m| m.id == monitor_id)
        .ok_or_else(|| format!("Monitor not found: {}", monitor_id))?;
    let (main_rect, _) = compute_five_nine_rects(&monitor);
    snap_window_to_rect(hwnd_raw, &main_rect, true)
}

pub fn snap_foreground_to_16_9(monitor_id: &str) -> Result<(), String> {
    let fg = unsafe { GetForegroundWindow() };
    let self_pid = unsafe { GetCurrentProcessId() };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
    if fg.0.is_null() || pid == self_pid {
        // Fallback to first open non-minimized window
        let wins = list_open_windows(false);
        if let Some(first) = wins.into_iter().find(|w| !w.is_minimized) {
            return focus_window_in_16_9(monitor_id, first.hwnd);
        }
        return Err("No active desktop window to snap".into());
    }
    focus_window_in_16_9(monitor_id, fg.0 as isize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_layouts_and_five_nine_geometry() {
        let layouts = all_split_layouts();
        assert_eq!(layouts.len(), 17);

        let fake_mon = MonitorGeometry {
            id: "DISPLAY1".into(),
            device_name: "DISPLAY1".into(),
            friendly_name: "LG HDR WQHD".into(),
            manufacturer: "GSM".into(),
            product_code: "7755".into(),
            is_primary: true,
            x: 0,
            y: 0,
            width: 3440,
            height: 1440,
            work_x: 0,
            work_y: 0,
            work_width: 3440,
            work_height: 1400,
            refresh_rate: 85,
            orientation: 0,
            dpi_scale: 1.0,
            hdr_enabled: false,
            hmonitor_raw: 0,
        };

        let (main_r, dock_r) = compute_five_nine_rects(&fake_mon);
        assert_eq!(main_r.width + dock_r.width, 3440);
        assert_eq!(dock_r.x, main_r.width);
        assert_eq!(main_r.height, 1400);
        assert_eq!(dock_r.height, 1400);

        for l in &layouts {
            let rects = compute_zone_rects(&fake_mon, l);
            assert_eq!(rects.len(), l.zones.len());
            for r in rects {
                assert!(r.width > 0 && r.height > 0);
            }
        }

        let open = list_open_windows(false);
        println!("Detected {} visible desktop windows", open.len());
        for w in open.iter().take(5) {
            println!("  Win: '{}' ({}) {}x{}", w.title, w.exe_name, w.width, w.height);
        }
    }
}

