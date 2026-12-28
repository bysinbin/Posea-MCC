use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppPositionRule {
    pub id: String,
    pub app_name: String,
    pub exe_path: String,
    pub monitor_id: String,
    pub layout_id: String,
    pub zone_index: usize,
    pub auto_launch: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub selected_monitor_id: Option<String>,
    pub active_splits: HashMap<String, String>, // monitor_id -> layout_id
    pub minimize_to_tray: bool,
    pub launch_on_startup: bool,
    #[serde(default = "default_true")]
    pub auto_arrange_on_split: bool,
    #[serde(default = "default_true")]
    pub drag_snap_enabled: bool,
    pub shift_drag_snap: bool, // when true, requires holding Shift while dragging
    pub mode_5_9_active: bool,
    pub picture_mode_overrides: HashMap<String, u32>,
    pub rgb_gains: HashMap<String, [u32; 3]>, // monitor_id -> [r, g, b]
    pub app_positions: Vec<AppPositionRule>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            selected_monitor_id: None,
            active_splits: HashMap::new(),
            minimize_to_tray: false,
            launch_on_startup: false,
            auto_arrange_on_split: true,
            drag_snap_enabled: true,
            shift_drag_snap: false,
            mode_5_9_active: false,
            picture_mode_overrides: HashMap::new(),
            rgb_gains: HashMap::new(),
            app_positions: Vec::new(),
        }
    }
}

pub struct AppState {
    pub config: Mutex<AppConfig>,
    pub five_nine_monitor: Mutex<Option<String>>,
    pub last_overlay: Mutex<Option<serde_json::Value>>,
}

impl AppState {
    pub fn load() -> Self {
        let cfg = load_config_from_disk().unwrap_or_default();
        Self {
            config: Mutex::new(cfg),
            five_nine_monitor: Mutex::new(None),
            last_overlay: Mutex::new(None),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let cfg = self
            .config
            .lock()
            .map_err(|_| "Config mutex poisoned".to_string())?
            .clone();
        save_config_to_disk(&cfg)
    }
}

pub fn config_file_path() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("PoseaMonitorControlCenter").join("config.json")
}

fn load_config_from_disk() -> Option<AppConfig> {
    let path = config_file_path();
    let content = fs::read_to_string(path).ok()?;
    serde_json::from_str(&content).ok()
}

fn save_config_to_disk(cfg: &AppConfig) -> Result<(), String> {
    let path = config_file_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed creating config dir: {}", e))?;
    }
    let json =
        serde_json::to_string_pretty(cfg).map_err(|e| format!("Failed serializing config: {}", e))?;
    fs::write(path, json).map_err(|e| format!("Failed writing config: {}", e))
}
