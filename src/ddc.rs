use crate::display::{enumerate_monitors, MonitorGeometry};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;
use windows::Win32::Devices::Display::{
    CapabilitiesRequestAndCapabilitiesReply, DestroyPhysicalMonitors, GetCapabilitiesStringLength,
    GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR,
    GetVCPFeatureAndVCPFeatureReply, SetVCPFeature, MC_VCP_CODE_TYPE, PHYSICAL_MONITOR,
};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Gdi::HMONITOR;

static DDC_BUS_LOCK: Mutex<()> = Mutex::new(());

// Standard MCCS + LG Proprietary VCP Codes
pub const VCP_BRIGHTNESS: u8 = 0x10;
pub const VCP_CONTRAST: u8 = 0x12;
pub const VCP_COLOR_TEMP: u8 = 0x14;
pub const VCP_LG_PICTURE_MODE: u8 = 0x15;
pub const VCP_RED_GAIN: u8 = 0x16;
pub const VCP_GREEN_GAIN: u8 = 0x18;
pub const VCP_BLUE_GAIN: u8 = 0x1A;
pub const VCP_INPUT_SOURCE: u8 = 0x60;
pub const VCP_AUDIO_VOLUME: u8 = 0x62;
pub const VCP_AUDIO_MUTE: u8 = 0x8D;
pub const VCP_POWER_MODE: u8 = 0xD6;
pub const VCP_LG_ALT_INPUT: u8 = 0xF4;
pub const VCP_LG_ASPECT_RATIO: u8 = 0xF5;
pub const VCP_LG_ENERGY_SAVING: u8 = 0xF6;
pub const VCP_LG_RESPONSE_TIME: u8 = 0xF7;
pub const VCP_LG_ADAPTIVE_SYNC: u8 = 0xF8;
pub const VCP_LG_BLACK_STABILIZER: u8 = 0xF9;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VcpReading {
    pub code: u8,
    pub current: u32,
    pub max: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VcpOption {
    pub value: u32,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PictureModePreset {
    pub id: String,
    pub label: String,
    pub group: String, // "GENERAL" | "GAME" | "ADVANCED"
    pub vcp_value: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorFullState {
    pub geometry: MonitorGeometry,
    pub ddc_supported: bool,
    pub model_hint: String,
    pub mccs_version: String,
    pub capabilities_raw: String,
    pub supported_vcp_codes: Vec<u8>,
    pub brightness: Option<VcpReading>,
    pub contrast: Option<VcpReading>,
    pub picture_mode: Option<VcpReading>,
    pub response_time: Option<VcpReading>,
    pub response_time_options: Vec<VcpOption>,
    pub adaptive_sync: Option<VcpReading>,
    pub adaptive_sync_options: Vec<VcpOption>,
    pub black_stabilizer: Option<VcpReading>,
    pub volume: Option<VcpReading>,
    pub mute: Option<VcpReading>,
    pub input_source: Option<VcpReading>,
    pub input_options: Vec<VcpOption>,
    pub color_temp: Option<VcpReading>,
    pub color_temp_options: Vec<VcpOption>,
    pub red_gain: Option<VcpReading>,
    pub green_gain: Option<VcpReading>,
    pub blue_gain: Option<VcpReading>,
    pub aspect_ratio: Option<VcpReading>,
    pub aspect_ratio_options: Vec<VcpOption>,
    pub energy_saving: Option<VcpReading>,
    pub energy_saving_options: Vec<VcpOption>,
    pub power_mode: Option<VcpReading>,
    pub picture_modes: Vec<PictureModePreset>,
}

pub fn default_lg_picture_modes(overrides: &HashMap<String, u32>) -> Vec<PictureModePreset> {
    let defaults = [
        ("custom", "Custom", "GENERAL", 11u32),
        ("reader", "Reader", "GENERAL", 1u32),
        ("cinema", "Cinema", "GENERAL", 48u32),
        ("standard", "Standard", "GENERAL", 14u32),
        ("hdr_effect", "HDR Effect", "GENERAL", 44u32),
        ("vivid", "Vivid", "GENERAL", 32u32),
        ("fps", "FPS", "GAME", 28u32),
        ("rts", "RTS", "GAME", 13u32),
        ("color_weakness", "Color Weakness", "ADVANCED", 6u32),
    ];

    defaults
        .into_iter()
        .map(|(id, label, group, def_val)| PictureModePreset {
            id: id.to_string(),
            label: label.to_string(),
            group: group.to_string(),
            vcp_value: overrides.get(id).copied().unwrap_or(def_val),
        })
        .collect()
}

#[derive(Debug, Default)]
pub struct ParsedCapabilities {
    pub model_hint: String,
    pub mccs_version: String,
    pub vcp_values: HashMap<u8, Vec<String>>,
}

pub fn parse_capabilities(raw: &str) -> ParsedCapabilities {
    let mut parsed = ParsedCapabilities::default();
    if raw.is_empty() {
        return parsed;
    }

    // Extract mccs_ver(...)
    if let Some(pos) = raw.find("mccs_ver(") {
        let rest = &raw[pos + 9..];
        if let Some(end) = rest.find(')') {
            parsed.mccs_version = rest[..end].trim().to_string();
        }
    }

    // Extract model(...) or LG's quirky type(lcd)WN75Ccmds(...) token
    if let Some(pos) = raw.find("model(") {
        let rest = &raw[pos + 6..];
        if let Some(end) = rest.find(')') {
            parsed.model_hint = rest[..end].trim().to_string();
        }
    } else if let Some(tpos) = raw.find("type(lcd)") {
        let after = &raw[tpos + 9..];
        if let Some(cpos) = after.find("cmds(") {
            let candidate = after[..cpos].trim();
            if !candidate.is_empty() && candidate.len() <= 32 {
                parsed.model_hint = candidate.to_string();
            }
        }
    }

    // Extract vcp(...) block with nested parentheses support
    if let Some(vpos) = raw.find("vcp(") {
        let bytes = raw.as_bytes();
        let start = vpos + 4;
        let mut depth = 1usize;
        let mut end = start;
        while end < bytes.len() && depth > 0 {
            match bytes[end] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            if depth > 0 {
                end += 1;
            }
        }
        let body = &raw[start..end];
        let mut i = 0;
        let b = body.as_bytes();
        while i < b.len() {
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= b.len() {
                break;
            }
            let tok_start = i;
            while i < b.len() && b[i].is_ascii_hexdigit() {
                i += 1;
            }
            if tok_start == i {
                i += 1;
                continue;
            }
            let code_str = &body[tok_start..i];
            let code = match u8::from_str_radix(code_str, 16) {
                Ok(c) => c,
                Err(_) => continue,
            };

            let mut values = Vec::new();
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && b[i] == b'(' {
                i += 1;
                let vstart = i;
                let mut vdepth = 1usize;
                while i < b.len() && vdepth > 0 {
                    match b[i] {
                        b'(' => vdepth += 1,
                        b')' => vdepth -= 1,
                        _ => {}
                    }
                    if vdepth > 0 {
                        i += 1;
                    }
                }
                let val_block = &body[vstart..i];
                for tok in val_block.split_whitespace() {
                    if !tok.is_empty() {
                        values.push(tok.to_string());
                    }
                }
                if i < b.len() && b[i] == b')' {
                    i += 1;
                }
            }

            parsed.vcp_values.insert(code, values);
        }
    }

    parsed
}

fn with_physical_monitor<F, R>(hmonitor_raw: isize, f: F) -> Result<R, String>
where
    F: FnOnce(HANDLE) -> Result<R, String>,
{
    let _guard = DDC_BUS_LOCK
        .lock()
        .map_err(|_| "DDC lock poisoned".to_string())?;
    let hmon = HMONITOR(hmonitor_raw as *mut std::ffi::c_void);

    unsafe {
        let mut count = 0u32;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(hmon, &mut count).is_err() || count == 0 {
            return Err("No physical monitor handles available for this display".to_string());
        }
        let mut arr = vec![PHYSICAL_MONITOR::default(); count as usize];
        if GetPhysicalMonitorsFromHMONITOR(hmon, &mut arr).is_err() {
            return Err("GetPhysicalMonitorsFromHMONITOR failed".to_string());
        }

        let handle = arr[0].hPhysicalMonitor;
        let res = f(handle);
        let _ = DestroyPhysicalMonitors(&arr);
        res
    }
}

fn read_vcp_handle(handle: HANDLE, code: u8) -> Option<VcpReading> {
    for attempt in 0..2 {
        let mut vct = MC_VCP_CODE_TYPE(0);
        let mut cur = 0u32;
        let mut max = 0u32;
        let ok = unsafe {
            GetVCPFeatureAndVCPFeatureReply(
                handle,
                code,
                Some(&mut vct),
                &mut cur,
                Some(&mut max),
            ) != 0
        };
        // VESA DDC/CI inter-command bus settling delay for LG scalers
        thread::sleep(Duration::from_millis(35));
        if ok {
            return Some(VcpReading {
                code,
                current: cur,
                max,
            });
        }
        if attempt == 0 {
            thread::sleep(Duration::from_millis(45));
        }
    }
    None
}

fn write_vcp_handle(handle: HANDLE, code: u8, value: u32) -> Result<(), String> {
    for attempt in 0..2 {
        let ok = unsafe { SetVCPFeature(handle, code, value) != 0 };
        thread::sleep(Duration::from_millis(40));
        if ok {
            return Ok(());
        }
        if attempt == 0 {
            thread::sleep(Duration::from_millis(50));
        }
    }
    Err(format!(
        "SetVCPFeature failed for VCP 0x{:02X} = {}",
        code, value
    ))
}

fn read_capabilities_handle(handle: HANDLE) -> String {
    unsafe {
        let mut len = 0u32;
        if GetCapabilitiesStringLength(handle, &mut len) == 0 || len == 0 || len > 8192 {
            return String::new();
        }
        let mut buf = vec![0u8; len as usize];
        if CapabilitiesRequestAndCapabilitiesReply(handle, &mut buf) == 0 {
            return String::new();
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..end]).to_string()
    }
}

fn build_response_time_options(parsed: &ParsedCapabilities) -> Vec<VcpOption> {
    let default_opts = vec![
        VcpOption { value: 0, label: "Faster".into() },
        VcpOption { value: 1, label: "Fast".into() },
        VcpOption { value: 2, label: "Normal".into() },
        VcpOption { value: 3, label: "Off".into() },
    ];
    if let Some(vals) = parsed.vcp_values.get(&VCP_LG_RESPONSE_TIME) {
        if !vals.is_empty() {
            let mut out = Vec::new();
            for tok in vals {
                if let Ok(v) = u32::from_str_radix(tok, 16) {
                    if !out.iter().any(|o: &VcpOption| o.value == v) {
                        let label = match v {
                            0 => "Faster",
                            1 => "Fast",
                            2 => "Normal",
                            3 => "Off",
                            _ => "Custom",
                        };
                        out.push(VcpOption {
                            value: v,
                            label: label.to_string(),
                        });
                    }
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
    }
    default_opts
}

fn build_adaptive_sync_options(parsed: &ParsedCapabilities) -> Vec<VcpOption> {
    if let Some(vals) = parsed.vcp_values.get(&VCP_LG_ADAPTIVE_SYNC) {
        let parsed_nums: Vec<u32> = vals
            .iter()
            .filter_map(|t| u32::from_str_radix(t, 16).ok())
            .collect();
        if parsed_nums.len() == 2 && parsed_nums.contains(&0) && parsed_nums.contains(&1) {
            return vec![
                VcpOption { value: 0, label: "Off".into() },
                VcpOption { value: 1, label: "On".into() },
            ];
        } else if parsed_nums.contains(&2) || parsed_nums.contains(&3) {
            let mut out = vec![VcpOption { value: 0, label: "Off".into() }];
            if parsed_nums.contains(&1) {
                out.push(VcpOption { value: 1, label: "Basic".into() });
            }
            if parsed_nums.contains(&2) {
                out.push(VcpOption { value: 2, label: "Basic".into() });
            }
            if parsed_nums.contains(&3) {
                out.push(VcpOption { value: 3, label: "Extended".into() });
            }
            return out;
        }
    }
    vec![
        VcpOption { value: 0, label: "Off".into() },
        VcpOption { value: 1, label: "On".into() },
    ]
}

fn build_input_options(parsed: &ParsedCapabilities) -> Vec<VcpOption> {
    let label_for = |v: u32| -> String {
        match v {
            0x01 => "VGA 1".into(),
            0x03 => "DVI 1".into(),
            0x04 => "DVI 2".into(),
            0x0F => "DisplayPort 1".into(),
            0x10 => "DisplayPort 2 / USB-C".into(),
            0x11 => "HDMI 1".into(),
            0x12 => "HDMI 2".into(),
            0x13 => "HDMI 3".into(),
            0x1B => "USB-C".into(),
            _ => format!("Input 0x{:02X}", v),
        }
    };

    if let Some(vals) = parsed.vcp_values.get(&VCP_INPUT_SOURCE) {
        let mut out = Vec::new();
        for tok in vals {
            if let Ok(v) = u32::from_str_radix(tok, 16) {
                if !out.iter().any(|o: &VcpOption| o.value == v) {
                    out.push(VcpOption {
                        value: v,
                        label: label_for(v),
                    });
                }
            }
        }
        if !out.is_empty() {
            return out;
        }
    }

    vec![
        VcpOption { value: 0x0F, label: "DisplayPort 1".into() },
        VcpOption { value: 0x10, label: "DisplayPort 2 / USB-C".into() },
        VcpOption { value: 0x11, label: "HDMI 1".into() },
        VcpOption { value: 0x12, label: "HDMI 2".into() },
    ]
}

fn build_color_temp_options(parsed: &ParsedCapabilities) -> Vec<VcpOption> {
    let label_for = |v: u32| -> String {
        match v {
            0x01 => "sRGB".into(),
            0x04 => "5000K (Warm)".into(),
            0x05 => "6500K (Medium)".into(),
            0x06 => "7500K".into(),
            0x08 => "9300K (Cool)".into(),
            0x0B => "User / Custom".into(),
            _ => format!("Preset 0x{:02X}", v),
        }
    };
    if let Some(vals) = parsed.vcp_values.get(&VCP_COLOR_TEMP) {
        let mut out = Vec::new();
        for tok in vals {
            if let Ok(v) = u32::from_str_radix(tok, 16) {
                if !out.iter().any(|o: &VcpOption| o.value == v) {
                    out.push(VcpOption {
                        value: v,
                        label: label_for(v),
                    });
                }
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    vec![
        VcpOption { value: 0x05, label: "6500K (Medium)".into() },
        VcpOption { value: 0x08, label: "9300K (Cool)".into() },
        VcpOption { value: 0x0B, label: "User / Custom".into() },
    ]
}

fn build_aspect_ratio_options(parsed: &ParsedCapabilities) -> Vec<VcpOption> {
    let label_for = |v: u32| -> String {
        match v {
            0 => "Full Wide".into(),
            1 => "Original".into(),
            2 => "Cinema 1".into(),
            3 => "Cinema 2".into(),
            4 => "1:1 (Just Scan)".into(),
            _ => format!("Mode {}", v),
        }
    };
    if let Some(vals) = parsed.vcp_values.get(&VCP_LG_ASPECT_RATIO) {
        let mut out = Vec::new();
        for tok in vals {
            if let Ok(v) = u32::from_str_radix(tok, 16) {
                if !out.iter().any(|o: &VcpOption| o.value == v) {
                    out.push(VcpOption {
                        value: v,
                        label: label_for(v),
                    });
                }
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    vec![
        VcpOption { value: 0, label: "Full Wide".into() },
        VcpOption { value: 1, label: "Original".into() },
        VcpOption { value: 2, label: "Cinema 1".into() },
        VcpOption { value: 3, label: "Cinema 2".into() },
        VcpOption { value: 4, label: "1:1 (Just Scan)".into() },
    ]
}

fn build_energy_saving_options(parsed: &ParsedCapabilities) -> Vec<VcpOption> {
    let label_for = |v: u32| -> String {
        match v {
            0 => "Off".into(),
            1 => "Low".into(),
            2 => "High".into(),
            _ => format!("Level {}", v),
        }
    };
    if let Some(vals) = parsed.vcp_values.get(&VCP_LG_ENERGY_SAVING) {
        let mut out = Vec::new();
        for tok in vals {
            if let Ok(v) = u32::from_str_radix(tok, 16) {
                if !out.iter().any(|o: &VcpOption| o.value == v) {
                    out.push(VcpOption {
                        value: v,
                        label: label_for(v),
                    });
                }
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    vec![
        VcpOption { value: 0, label: "Off".into() },
        VcpOption { value: 1, label: "Low".into() },
        VcpOption { value: 2, label: "High".into() },
    ]
}

pub fn probe_monitor_state(
    geom: MonitorGeometry,
    picture_mode_overrides: &HashMap<String, u32>,
) -> MonitorFullState {
    let presets = default_lg_picture_modes(picture_mode_overrides);
    let hmon = geom.hmonitor_raw;

    let probed = with_physical_monitor(hmon, |handle| {
        let caps_raw = read_capabilities_handle(handle);
        let parsed = parse_capabilities(&caps_raw);

        let brightness = read_vcp_handle(handle, VCP_BRIGHTNESS);
        let contrast = read_vcp_handle(handle, VCP_CONTRAST);
        let picture_mode = read_vcp_handle(handle, VCP_LG_PICTURE_MODE);
        let response_time = read_vcp_handle(handle, VCP_LG_RESPONSE_TIME);
        let adaptive_sync = read_vcp_handle(handle, VCP_LG_ADAPTIVE_SYNC);
        let black_stabilizer = read_vcp_handle(handle, VCP_LG_BLACK_STABILIZER);
        let volume = read_vcp_handle(handle, VCP_AUDIO_VOLUME);
        let mute = read_vcp_handle(handle, VCP_AUDIO_MUTE);
        let input_source = read_vcp_handle(handle, VCP_INPUT_SOURCE);
        let color_temp = read_vcp_handle(handle, VCP_COLOR_TEMP);
        let red_gain = read_vcp_handle(handle, VCP_RED_GAIN);
        let green_gain = read_vcp_handle(handle, VCP_GREEN_GAIN);
        let blue_gain = read_vcp_handle(handle, VCP_BLUE_GAIN);
        let aspect_ratio = read_vcp_handle(handle, VCP_LG_ASPECT_RATIO);
        let energy_saving = read_vcp_handle(handle, VCP_LG_ENERGY_SAVING);
        let power_mode = read_vcp_handle(handle, VCP_POWER_MODE);

        let ddc_supported = brightness.is_some() || contrast.is_some() || !caps_raw.is_empty();
        let mut supported_codes: Vec<u8> = parsed.vcp_values.keys().copied().collect();
        supported_codes.sort_unstable();

        Ok(MonitorFullState {
            geometry: geom.clone(),
            ddc_supported,
            model_hint: parsed.model_hint.clone(),
            mccs_version: parsed.mccs_version.clone(),
            capabilities_raw: caps_raw,
            supported_vcp_codes: supported_codes,
            brightness,
            contrast,
            picture_mode,
            response_time,
            response_time_options: build_response_time_options(&parsed),
            adaptive_sync,
            adaptive_sync_options: build_adaptive_sync_options(&parsed),
            black_stabilizer,
            volume,
            mute,
            input_source,
            input_options: build_input_options(&parsed),
            color_temp,
            color_temp_options: build_color_temp_options(&parsed),
            red_gain,
            green_gain,
            blue_gain,
            aspect_ratio,
            aspect_ratio_options: build_aspect_ratio_options(&parsed),
            energy_saving,
            energy_saving_options: build_energy_saving_options(&parsed),
            power_mode,
            picture_modes: presets.clone(),
        })
    });

    match probed {
        Ok(state) => state,
        Err(_) => {
            let empty_parsed = ParsedCapabilities::default();
            MonitorFullState {
                geometry: geom,
                ddc_supported: false,
                model_hint: String::new(),
                mccs_version: String::new(),
                capabilities_raw: String::new(),
                supported_vcp_codes: Vec::new(),
                brightness: None,
                contrast: None,
                picture_mode: None,
                response_time: None,
                response_time_options: build_response_time_options(&empty_parsed),
                adaptive_sync: None,
                adaptive_sync_options: build_adaptive_sync_options(&empty_parsed),
                black_stabilizer: None,
                volume: None,
                mute: None,
                input_source: None,
                input_options: build_input_options(&empty_parsed),
                color_temp: None,
                color_temp_options: build_color_temp_options(&empty_parsed),
                red_gain: None,
                green_gain: None,
                blue_gain: None,
                aspect_ratio: None,
                aspect_ratio_options: build_aspect_ratio_options(&empty_parsed),
                energy_saving: None,
                energy_saving_options: build_energy_saving_options(&empty_parsed),
                power_mode: None,
                picture_modes: presets,
            }
        }
    }
}

pub fn probe_all_monitors(overrides: &HashMap<String, u32>) -> Vec<MonitorFullState> {
    enumerate_monitors()
        .into_iter()
        .map(|g| probe_monitor_state(g, overrides))
        .collect()
}

fn find_hmonitor_for_id(monitor_id: &str) -> Result<isize, String> {
    enumerate_monitors()
        .into_iter()
        .find(|m| m.id == monitor_id)
        .map(|m| m.hmonitor_raw)
        .ok_or_else(|| format!("Monitor not found: {}", monitor_id))
}

pub fn read_vcp(monitor_id: &str, code: u8) -> Result<VcpReading, String> {
    let hmon = find_hmonitor_for_id(monitor_id)?;
    with_physical_monitor(hmon, |handle| {
        read_vcp_handle(handle, code)
            .ok_or_else(|| format!("Failed to read VCP 0x{:02X}", code))
    })
}

pub fn write_vcp(monitor_id: &str, code: u8, value: u32) -> Result<(), String> {
    // Safety validation: block known unsafe/corrupting registers & out-of-range values
    match code {
        VCP_COLOR_TEMP => {
            return Err(
                "VCP 0x14 (Color Temp) write is disabled for LG firmware safety; use GPU Color Temp instead."
                    .to_string(),
            );
        }
        VCP_BRIGHTNESS | VCP_CONTRAST | VCP_AUDIO_VOLUME | VCP_LG_BLACK_STABILIZER => {
            if value > 100 {
                return Err(format!("Value {} out of safe range 0..=100 for 0x{:02X}", value, code));
            }
        }
        VCP_AUDIO_MUTE => {
            if value != 1 && value != 2 {
                return Err("Audio Mute (0x8D) only allows 1 (Mute) or 2 (Unmute)".into());
            }
        }
        VCP_POWER_MODE => {
            if value != 1 && value != 4 {
                return Err("Power Mode (0xD6) only allows 1 (On) or 4 (Standby)".into());
            }
        }
        VCP_LG_RESPONSE_TIME | VCP_LG_ADAPTIVE_SYNC => {
            if value > 3 {
                return Err(format!("Value {} out of safe range 0..=3 for 0x{:02X}", value, code));
            }
        }
        VCP_LG_ASPECT_RATIO => {
            if value > 4 {
                return Err(format!("Value {} out of safe range 0..=4 for Aspect Ratio", value));
            }
        }
        VCP_LG_ENERGY_SAVING => {
            if value > 2 {
                return Err(format!("Value {} out of safe range 0..=2 for Energy Saving", value));
            }
        }
        _ => {
            if value > 255 {
                return Err(format!("Value {} exceeds safe 8-bit limit for 0x{:02X}", value, code));
            }
        }
    }

    let hmon = find_hmonitor_for_id(monitor_id)?;
    with_physical_monitor(hmon, |handle| write_vcp_handle(handle, code, value))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VcpDiagnosticRow {
    pub code: u8,
    pub code_hex: String,
    pub name: String,
    pub current: Option<u32>,
    pub max: Option<u32>,
}

pub fn read_vcp_diagnostics(monitor_id: &str) -> Result<Vec<VcpDiagnosticRow>, String> {
    let hmon = find_hmonitor_for_id(monitor_id)?;
    let list: &[(u8, &str)] = &[
        (VCP_BRIGHTNESS, "Brightness"),
        (VCP_CONTRAST, "Contrast"),
        (VCP_COLOR_TEMP, "Color Temp"),
        (VCP_LG_PICTURE_MODE, "LG Picture Mode"),
        (VCP_RED_GAIN, "Red Gain"),
        (VCP_GREEN_GAIN, "Green Gain"),
        (VCP_BLUE_GAIN, "Blue Gain"),
        (VCP_INPUT_SOURCE, "Input Source"),
        (VCP_AUDIO_VOLUME, "Speaker Volume"),
        (VCP_AUDIO_MUTE, "Audio Mute"),
        (VCP_POWER_MODE, "Power Mode"),
        (VCP_LG_ALT_INPUT, "LG Alt Register (0xF4)"),
        (VCP_LG_ASPECT_RATIO, "LG Aspect Ratio"),
        (VCP_LG_ENERGY_SAVING, "LG Smart Energy Saving"),
        (VCP_LG_RESPONSE_TIME, "LG Response Time"),
        (VCP_LG_ADAPTIVE_SYNC, "LG Adaptive-Sync / VRR"),
        (VCP_LG_BLACK_STABILIZER, "LG Black Stabilizer"),
    ];

    with_physical_monitor(hmon, |handle| {
        let mut rows = Vec::with_capacity(list.len());
        for &(code, name) in list {
            let reading = read_vcp_handle(handle, code);
            rows.push(VcpDiagnosticRow {
                code,
                code_hex: format!("0x{:02X}", code),
                name: name.to_string(),
                current: reading.as_ref().map(|r| r.current),
                max: reading.as_ref().map(|r| r.max),
            });
        }
        Ok(rows)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lg_wn75c_capabilities() {
        let cap = "(prot(monitor)type(lcd)WN75Ccmds(01 02 03 0C E3 F3)vcp(02 04 05 08 10 12 14(05 08 0B ) 16 18 1A 52 60( 11 12 0F 10) AC AE B2 B6 C0 C6 C8 C9 D6(01 04) DF 62 8D F4 F5(00 01 02 02 03 04) F6(00 01 02) 4D 4E 4F 15(01 06 09 10 11 13 14 28 29 32  44 48) F7(00 01 02 03) F8(00 01) F9 EF FD(00 01) FE(00 01 02) FF)mccs_ver(2.1)mswhql(1))";
        let parsed = parse_capabilities(cap);
        assert_eq!(parsed.model_hint, "WN75C");
        assert_eq!(parsed.mccs_version, "2.1");
        assert!(parsed.vcp_values.contains_key(&VCP_BRIGHTNESS));
        assert!(parsed.vcp_values.contains_key(&VCP_LG_PICTURE_MODE));
        assert_eq!(build_response_time_options(&parsed).len(), 4);
        assert_eq!(build_adaptive_sync_options(&parsed).len(), 2);
        assert_eq!(build_input_options(&parsed).len(), 4);
        assert_eq!(build_aspect_ratio_options(&parsed).len(), 5);
        assert_eq!(build_energy_saving_options(&parsed).len(), 3);
    }

    #[test]
    fn safety_validator_blocks_unsafe_vcp_writes() {
        assert!(write_vcp("NON_EXISTENT", VCP_COLOR_TEMP, 11).is_err());
        assert!(write_vcp("NON_EXISTENT", VCP_BRIGHTNESS, 150).is_err());
        assert!(write_vcp("NON_EXISTENT", VCP_POWER_MODE, 2).is_err());
        assert!(write_vcp("NON_EXISTENT", VCP_LG_ADAPTIVE_SYNC, 9).is_err());
    }

    #[test]
    fn live_probe_connected_monitors_read_only() {
        let monitors = probe_all_monitors(&HashMap::new());
        assert!(!monitors.is_empty(), "Expected at least one connected monitor");
        for m in &monitors {
            println!(
                "Probed: {} ({}{}) {}x{}@{}Hz | DDC={} | model_hint={} | br={:?} ct={:?} mode={:?} rt={:?} vrr={:?} bs={:?}",
                m.geometry.friendly_name,
                m.geometry.manufacturer,
                m.geometry.product_code,
                m.geometry.width,
                m.geometry.height,
                m.geometry.refresh_rate,
                m.ddc_supported,
                m.model_hint,
                m.brightness.as_ref().map(|v| v.current),
                m.contrast.as_ref().map(|v| v.current),
                m.picture_mode.as_ref().map(|v| v.current),
                m.response_time.as_ref().map(|v| v.current),
                m.adaptive_sync.as_ref().map(|v| v.current),
                m.black_stabilizer.as_ref().map(|v| v.current),
            );
        }
    }
}

