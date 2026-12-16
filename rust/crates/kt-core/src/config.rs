use crate::atomic_io;
use crate::{CoreError, CoreResult};
const DEFAULT_SYNC_PORT: u16 = 8765;
const DEFAULT_LAN_PORT: u16 = 8766;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

pub const VALID_LANGUAGES: [&str; 3] = ["auto", "vi", "en"];
pub const VALID_GUIDE_ZOOM_MODES: [&str; 3] = ["cycle", "compact", "large"];
pub const VALID_MMAP_OVERLAY_MODES: [&str; 3] = ["full", "minimal", "off"];
pub const VALID_AUTO_UPDATE_MODES: [&str; 3] = ["auto_download", "notify_only", "off"];
pub const VALID_APP_UPDATE_MODES: [&str; 3] = ["auto", "notify", "off"];

pub const CURRENT_HOTKEY_PROFILE_VERSION: u32 = 3;
pub const DEFAULT_HOTKEY_NAV_MARK: &str = "alt+f";
pub const DEFAULT_HOTKEY_NAV_UNDO: &str = "alt+t";
pub const DEFAULT_HOTKEY_NAV_GUIDE: &str = "alt+h";

pub const DEFAULT_HOTKEY_NAV_GUIDE_NEXT: &str = "alt+n";
pub const DEFAULT_HOTKEY_NAV_NEXT: &str = "alt+e";

pub const DEFAULT_HOTKEY_NAV_LAYOUT: &str = "alt+f3";
pub const DEFAULT_HOTKEY_NAV_TOGGLE: &str = "alt+x";

pub const DEFAULT_HOTKEY_NAV_UNLOCK: &str = "alt+f2";
pub const DEFAULT_HOTKEY_RADAR_TOGGLE: &str = "alt+`";
pub const DEFAULT_HOTKEY_ROUTE_PREV: &str = "alt+[";
pub const DEFAULT_HOTKEY_ROUTE_NEXT: &str = "alt+]";
pub const DEFAULT_RADAR_ZOOM: f64 = -0.45;
pub const RADAR_ZOOM_MIN: f64 = -1.2;
pub const RADAR_ZOOM_MAX: f64 = 2.8;
pub const DEFAULT_RADAR_OPACITY: f64 = 0.94;
pub const RADAR_OPACITY_MIN: f64 = 0.45;
pub const RADAR_OPACITY_MAX: f64 = 1.0;

pub const DEFAULT_HOYOLAB_BASE_API: &str = "https://sg-public-api.hoyolab.com/common/map_user/ys_obc";
pub const DEFAULT_HOYOLAB_TILE_BASE: &str = "https://act-webstatic.hoyoverse.com/map_manage/map";
pub const DEFAULT_HOYOLAB_RPC_MAP_VERSION: &str = "4.5";
pub const DEFAULT_HOYOLAB_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64)";
pub const DEFAULT_PROBE_ID_RANGE: [i32; 2] = [1, 80];

const TRUSTED_HOYOLAB_DOMAINS: &[&str] = &[
    "hoyoverse.com",
    "hoyolab.com",
    "mihoyo.com",
    "yuanshen.com",
    "akamaized.net",
];

fn host_matches_trusted_domain(host: &str) -> bool {
    if host.is_empty()
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return false;
    }
    TRUSTED_HOYOLAB_DOMAINS.iter().any(|d| {
        host == *d
            || host
                .strip_suffix(d)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}

pub fn is_trusted_hoyolab_url(raw: &str, allow_loopback: bool) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    let (is_https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return false;
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return false;
    }

    let (host, port_opt) = if let Some(after_open) = authority.strip_prefix('[') {
        let Some(close) = after_open.find(']') else {
            return false;
        };
        let h = &after_open[..close];
        let tail = &after_open[close + 1..];
        let port_opt = if tail.is_empty() {
            None
        } else {
            let Some(p) = tail.strip_prefix(':') else {
                return false;
            };
            Some(p)
        };
        (h, port_opt)
    } else {
        match authority.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        }
    };

    if let Some(port) = port_opt
        && (port.is_empty()
            || !port.bytes().all(|b| b.is_ascii_digit())
            || port.parse::<u16>().ok().is_none_or(|p| p == 0))
    {
        return false;
    }

    let host_lower = host.to_ascii_lowercase();
    let is_loopback =
        host_lower == "localhost" || host_lower == "127.0.0.1" || host_lower == "::1";
    if is_loopback {
        return allow_loopback;
    }

    is_https && port_opt.is_none() && host_matches_trusted_domain(&host_lower)
}

pub const DEFAULT_INSTRUCTIONS_VI: &str = "Cấu hình phím tắt cho Genshin Helper. Hỗ trợ: mouse4, mouse5, middle, alt+f11, alt+f12, alt+q, f10, alt+mouse4, ctrl+q, v.v. Bạn có thể sửa trực tiếp tại đây hoặc click vào biểu tượng bánh răng trên Web Map.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HoyolabSyncConfig {
    pub base_api: String,
    pub tile_base: String,
    pub rpc_map_version: String,
    pub user_agent: String,
    pub default_map_ids: Vec<i32>,

    pub probe_id_range: [i32; 2],

    pub map_priorities: BTreeMap<String, i32>,
    pub primary_landmark_labels: Vec<i32>,

    pub auto_check_on_startup: bool,

    pub auto_update_mode: String,
}

impl Default for HoyolabSyncConfig {
    fn default() -> Self {
        let mut map_priorities = BTreeMap::new();
        for (mid, prio) in [(2, 1), (7, 4), (9, 3), (34, 5), (36, 6), (37, 7), (40, 2)] {
            map_priorities.insert(mid.to_string(), prio);
        }
        Self {
            base_api: DEFAULT_HOYOLAB_BASE_API.to_owned(),
            tile_base: DEFAULT_HOYOLAB_TILE_BASE.to_owned(),
            rpc_map_version: DEFAULT_HOYOLAB_RPC_MAP_VERSION.to_owned(),
            user_agent: DEFAULT_HOYOLAB_USER_AGENT.to_owned(),
            default_map_ids: vec![2, 7, 9, 34, 36, 37, 40],
            probe_id_range: DEFAULT_PROBE_ID_RANGE,
            map_priorities,
            primary_landmark_labels: vec![2, 3, 154],
            auto_check_on_startup: true,
            auto_update_mode: "auto_download".to_owned(),
        }
    }
}

impl<'de> Deserialize<'de> for HoyolabSyncConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let val = Value::deserialize(deserializer)?;
        let Some(map) = val.as_object() else {
            return Err(serde::de::Error::custom(
                "hoyolab_sync config must be a JSON object",
            ));
        };
        Ok(Self::from_json_map(map))
    }
}

impl HoyolabSyncConfig {
    pub fn from_json_map(map: &Map<String, Value>) -> Self {
        let mut cfg = Self::default();
        cfg.base_api = parse_string_or(map.get("base_api"), &cfg.base_api);
        cfg.tile_base = parse_string_or(map.get("tile_base"), &cfg.tile_base);
        cfg.rpc_map_version = parse_string_or(map.get("rpc_map_version"), &cfg.rpc_map_version);
        cfg.user_agent = parse_string_or(map.get("user_agent"), &cfg.user_agent);
        if let Some(ids) = parse_i32_vec(map.get("default_map_ids"))
            && !ids.is_empty()
        {
            cfg.default_map_ids = ids;
        }
        if let Some(arr) = map.get("probe_id_range").and_then(Value::as_array)
            && arr.len() == 2
            && let (Some(a), Some(b)) = (parse_i32_val(&arr[0]), parse_i32_val(&arr[1]))
        {
            cfg.probe_id_range = [a, b];
        }
        if let Some(obj) = map.get("map_priorities").and_then(Value::as_object) {
            let mut parsed = BTreeMap::new();
            for (k, v) in obj {
                if let Some(p) = parse_i32_val(v) {
                    parsed.insert(k.clone(), p);
                }
            }
            if !parsed.is_empty() {
                cfg.map_priorities = parsed;
            }
        }
        if let Some(labels) = parse_i32_vec(map.get("primary_landmark_labels"))
            && !labels.is_empty()
        {
            cfg.primary_landmark_labels = labels;
        }
        cfg.auto_check_on_startup =
            parse_bool_or(map.get("auto_check_on_startup"), cfg.auto_check_on_startup);
        cfg.auto_update_mode =
            parse_string_or(map.get("auto_update_mode"), &cfg.auto_update_mode);
        cfg.normalize();
        cfg
    }

    pub fn normalize(&mut self) {
        let trimmed_api = self.base_api.trim().trim_end_matches('/').to_owned();
        if trimmed_api.is_empty() || !is_trusted_hoyolab_url(&trimmed_api, false) {
            self.base_api = DEFAULT_HOYOLAB_BASE_API.to_owned();
        } else {
            self.base_api = trimmed_api;
        }
        let trimmed_tile = self.tile_base.trim().trim_end_matches('/').to_owned();
        if trimmed_tile.is_empty() || !is_trusted_hoyolab_url(&trimmed_tile, false) {
            self.tile_base = DEFAULT_HOYOLAB_TILE_BASE.to_owned();
        } else {
            self.tile_base = trimmed_tile;
        }
        if self.rpc_map_version.trim().is_empty() {
            self.rpc_map_version = DEFAULT_HOYOLAB_RPC_MAP_VERSION.to_owned();
        } else {
            self.rpc_map_version = self.rpc_map_version.trim().to_owned();
        }
        if self.user_agent.trim().is_empty() {
            self.user_agent = DEFAULT_HOYOLAB_USER_AGENT.to_owned();
        }
        if self.default_map_ids.is_empty() {
            self.default_map_ids = vec![2, 7, 9, 34, 36, 37, 40];
        }
        if self.primary_landmark_labels.is_empty() {
            self.primary_landmark_labels = vec![2, 3, 154];
        }

        let min_id = self.probe_id_range[0].clamp(1, 500);
        let max_id = self.probe_id_range[1].clamp(min_id, 500);
        self.probe_id_range = [min_id, max_id];

        let mode = self.auto_update_mode.trim().to_ascii_lowercase();
        self.auto_update_mode = if VALID_AUTO_UPDATE_MODES.contains(&mode.as_str()) {
            mode
        } else {
            "auto_download".to_owned()
        };
    }

    pub fn priority_for_map(&self, map_id: i32) -> i32 {
        self.map_priorities
            .get(&map_id.to_string())
            .copied()
            .unwrap_or(50 + map_id)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppConfig {
    pub hotkey: String,
    pub hotkey_sync: String,
    pub hotkey_debug: String,
    pub hotkey_switch: String,
    pub hotkey_nav_mark: String,
    pub hotkey_nav_undo: String,
    pub hotkey_nav_guide: String,
    pub hotkey_nav_guide_next: String,
    pub hotkey_nav_next: String,
    pub hotkey_nav_layout: String,
    pub hotkey_nav_toggle: String,
    pub hotkey_nav_unlock: String,
    pub hotkey_radar_toggle: String,
    pub hotkey_route_prev: String,
    pub hotkey_route_next: String,

    pub hotkey_profile_version: u32,
    pub hotkey_suppress_conflicts: bool,
    pub audio_enabled: bool,
    pub audio_volume: i32,
    pub chest_search_radius: f64,
    pub ws_port: u16,
    pub auto_sync_m: bool,

    pub single_monitor_mode: bool,
    pub language: String,
    pub minimap_tracking: bool,
    pub nav_hud_enabled: bool,
    pub nav_hud_capture_visible: bool,
    pub nav_hud_position: String,
    pub nav_hud_custom_pos: Option<[f64; 2]>,
    pub nav_hud_guide_zoom_mode: String,
    pub mmap_overlay_mode: String,

    pub radar_enabled: bool,

    pub radar_rect: Option<[f64; 4]>,

    pub radar_zoom: f64,

    pub radar_opacity: f64,
    pub lan_companion_enabled: bool,
    pub lan_companion_port: u16,

    pub app_update_mode: String,

    pub auto_check_app_updates: bool,
    pub hoyolab_sync: HoyolabSyncConfig,
    pub instructions: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            hotkey: "alt+f11".to_owned(),
            hotkey_sync: "alt+f11".to_owned(),
            hotkey_debug: "alt+f12".to_owned(),
            hotkey_switch: "alt+q".to_owned(),
            hotkey_nav_mark: DEFAULT_HOTKEY_NAV_MARK.to_owned(),
            hotkey_nav_undo: DEFAULT_HOTKEY_NAV_UNDO.to_owned(),
            hotkey_nav_guide: DEFAULT_HOTKEY_NAV_GUIDE.to_owned(),
            hotkey_nav_guide_next: DEFAULT_HOTKEY_NAV_GUIDE_NEXT.to_owned(),
            hotkey_nav_next: DEFAULT_HOTKEY_NAV_NEXT.to_owned(),
            hotkey_nav_layout: DEFAULT_HOTKEY_NAV_LAYOUT.to_owned(),
            hotkey_nav_toggle: DEFAULT_HOTKEY_NAV_TOGGLE.to_owned(),
            hotkey_nav_unlock: DEFAULT_HOTKEY_NAV_UNLOCK.to_owned(),
            hotkey_radar_toggle: DEFAULT_HOTKEY_RADAR_TOGGLE.to_owned(),
            hotkey_route_prev: DEFAULT_HOTKEY_ROUTE_PREV.to_owned(),
            hotkey_route_next: DEFAULT_HOTKEY_ROUTE_NEXT.to_owned(),
            hotkey_profile_version: CURRENT_HOTKEY_PROFILE_VERSION,
            hotkey_suppress_conflicts: true,
            audio_enabled: true,
            audio_volume: 50,
            chest_search_radius: 30.0,
            ws_port: DEFAULT_SYNC_PORT,
            auto_sync_m: true,
            single_monitor_mode: false,
            language: "auto".to_owned(),
            minimap_tracking: true,
            nav_hud_enabled: true,
            nav_hud_capture_visible: false,
            nav_hud_position: "under_minimap".to_owned(),
            nav_hud_custom_pos: None,
            nav_hud_guide_zoom_mode: "cycle".to_owned(),
            mmap_overlay_mode: "full".to_owned(),
            radar_enabled: true,
            radar_rect: None,
            radar_zoom: DEFAULT_RADAR_ZOOM,
            radar_opacity: DEFAULT_RADAR_OPACITY,
            lan_companion_enabled: false,
            lan_companion_port: DEFAULT_LAN_PORT,
            app_update_mode: "notify".to_owned(),
            auto_check_app_updates: true,
            hoyolab_sync: HoyolabSyncConfig::default(),
            instructions: DEFAULT_INSTRUCTIONS_VI.to_owned(),
        }
    }
}

impl<'de> Deserialize<'de> for AppConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let val = Value::deserialize(deserializer)?;
        let Some(map) = val.as_object() else {
            return Err(serde::de::Error::custom(
                "config root must be a JSON object",
            ));
        };
        Ok(Self::from_json_map(map))
    }
}

impl AppConfig {

    pub fn from_json_map(map: &Map<String, Value>) -> Self {
        let mut cfg = Self::default();

        let resolved_sync = parse_hotkey_sync(map);
        cfg.hotkey = resolved_sync.clone();
        cfg.hotkey_sync = resolved_sync;

        cfg.hotkey_debug = parse_string_or(map.get("hotkey_debug"), &cfg.hotkey_debug);
        cfg.hotkey_switch = parse_string_or(map.get("hotkey_switch"), &cfg.hotkey_switch);
        cfg.hotkey_nav_mark = parse_string_or(map.get("hotkey_nav_mark"), &cfg.hotkey_nav_mark);
        cfg.hotkey_nav_undo = parse_string_or(map.get("hotkey_nav_undo"), &cfg.hotkey_nav_undo);
        cfg.hotkey_nav_guide = parse_string_or(map.get("hotkey_nav_guide"), &cfg.hotkey_nav_guide);
        cfg.hotkey_nav_guide_next =
            parse_string_or(map.get("hotkey_nav_guide_next"), &cfg.hotkey_nav_guide_next);
        cfg.hotkey_nav_next = parse_string_or(map.get("hotkey_nav_next"), &cfg.hotkey_nav_next);
        cfg.hotkey_nav_layout =
            parse_string_or(map.get("hotkey_nav_layout"), &cfg.hotkey_nav_layout);
        cfg.hotkey_nav_toggle =
            parse_string_or(map.get("hotkey_nav_toggle"), &cfg.hotkey_nav_toggle);
        cfg.hotkey_nav_unlock =
            parse_string_or(map.get("hotkey_nav_unlock"), &cfg.hotkey_nav_unlock);
        cfg.hotkey_radar_toggle =
            parse_string_or(map.get("hotkey_radar_toggle"), &cfg.hotkey_radar_toggle);
        cfg.hotkey_route_prev =
            parse_string_or(map.get("hotkey_route_prev"), &cfg.hotkey_route_prev);
        cfg.hotkey_route_next =
            parse_string_or(map.get("hotkey_route_next"), &cfg.hotkey_route_next);

        let loaded_profile_ver = map
            .get("hotkey_profile_version")
            .and_then(Value::as_u64)
            .unwrap_or(1) as u32;
        if loaded_profile_ver < 2 {
            if normalize_hotkey(&cfg.hotkey_nav_mark) == "alt+k" {
                cfg.hotkey_nav_mark = DEFAULT_HOTKEY_NAV_MARK.to_owned();
            }
            if normalize_hotkey(&cfg.hotkey_nav_undo) == "alt+shift+k" {
                cfg.hotkey_nav_undo = DEFAULT_HOTKEY_NAV_UNDO.to_owned();
            }
            if normalize_hotkey(&cfg.hotkey_nav_next) == "alt+n" {
                cfg.hotkey_nav_next = DEFAULT_HOTKEY_NAV_NEXT.to_owned();
            }
            if normalize_hotkey(&cfg.hotkey_nav_layout) == "alt+shift+h" {
                cfg.hotkey_nav_layout = DEFAULT_HOTKEY_NAV_LAYOUT.to_owned();
            }
            if normalize_hotkey(&cfg.hotkey_radar_toggle) == "alt+shift+x" {
                cfg.hotkey_radar_toggle = DEFAULT_HOTKEY_RADAR_TOGGLE.to_owned();
            }
        }

        if loaded_profile_ver < 3 {
            migrate_retired_default(
                &mut cfg,
                |c| &mut c.hotkey_nav_unlock,
                "alt+f6",
                DEFAULT_HOTKEY_NAV_UNLOCK,
            );
            migrate_retired_default(
                &mut cfg,
                |c| &mut c.hotkey_nav_layout,
                "alt+f7",
                DEFAULT_HOTKEY_NAV_LAYOUT,
            );
        }
        cfg.hotkey_profile_version = CURRENT_HOTKEY_PROFILE_VERSION;

        cfg.hotkey_suppress_conflicts = parse_bool_or(
            map.get("hotkey_suppress_conflicts"),
            cfg.hotkey_suppress_conflicts,
        );
        cfg.audio_enabled = parse_bool_or(map.get("audio_enabled"), cfg.audio_enabled);
        cfg.audio_volume = parse_volume(map.get("audio_volume"), cfg.audio_volume);
        cfg.chest_search_radius =
            parse_positive_f64(map.get("chest_search_radius"), cfg.chest_search_radius);
        cfg.ws_port = parse_port(map.get("ws_port"), cfg.ws_port);
        cfg.auto_sync_m = parse_bool_or(map.get("auto_sync_m"), cfg.auto_sync_m);
        cfg.single_monitor_mode =
            parse_bool_or(map.get("single_monitor_mode"), cfg.single_monitor_mode);
        cfg.language = parse_string_or(map.get("language"), &cfg.language);
        cfg.minimap_tracking = parse_bool_or(map.get("minimap_tracking"), cfg.minimap_tracking);
        cfg.nav_hud_enabled = parse_bool_or(map.get("nav_hud_enabled"), cfg.nav_hud_enabled);
        cfg.nav_hud_capture_visible = parse_bool_or(
            map.get("nav_hud_capture_visible"),
            cfg.nav_hud_capture_visible,
        );
        cfg.nav_hud_position = parse_string_or(map.get("nav_hud_position"), &cfg.nav_hud_position);
        cfg.nav_hud_custom_pos = parse_custom_pos(map.get("nav_hud_custom_pos"));
        cfg.nav_hud_guide_zoom_mode = parse_string_or(
            map.get("nav_hud_guide_zoom_mode"),
            &cfg.nav_hud_guide_zoom_mode,
        );
        cfg.mmap_overlay_mode = parse_string_or(
            map.get("mmap_overlay_mode"),
            &cfg.mmap_overlay_mode,
        );
        cfg.radar_enabled = parse_bool_or(map.get("radar_enabled"), cfg.radar_enabled);
        cfg.radar_rect = parse_radar_rect(map.get("radar_rect"));
        cfg.radar_zoom = parse_f64_or(map.get("radar_zoom"), cfg.radar_zoom);
        cfg.radar_opacity = parse_f64_or(map.get("radar_opacity"), cfg.radar_opacity);
        cfg.lan_companion_enabled =
            parse_bool_or(map.get("lan_companion_enabled"), cfg.lan_companion_enabled);
        cfg.lan_companion_port = parse_port(map.get("lan_companion_port"), cfg.lan_companion_port);
        if let Some(raw_mode) = map.get("app_update_mode").and_then(Value::as_str) {
            cfg.app_update_mode = raw_mode.to_owned();
            cfg.auto_check_app_updates = !raw_mode.trim().eq_ignore_ascii_case("off");
        } else {
            cfg.auto_check_app_updates =
                parse_bool_or(map.get("auto_check_app_updates"), cfg.auto_check_app_updates);
            cfg.app_update_mode = if cfg.auto_check_app_updates {
                "notify".to_owned()
            } else {
                "off".to_owned()
            };
        }

        if let Some(sync_obj) = map.get("hoyolab_sync").and_then(Value::as_object) {
            cfg.hoyolab_sync = HoyolabSyncConfig::from_json_map(sync_obj);
        }

        cfg.instructions = parse_string_or(map.get("instructions"), &cfg.instructions);

        cfg.normalize();
        cfg
    }

    pub fn normalize(&mut self) {
        let primary = normalize_hotkey(&self.hotkey);
        let sync = normalize_hotkey(&self.hotkey_sync);
        let resolved_sync = if !primary.is_empty() {
            primary
        } else if !sync.is_empty() {
            sync
        } else {
            "alt+f11".to_owned()
        };
        self.hotkey = resolved_sync.clone();
        self.hotkey_sync = resolved_sync;

        self.hotkey_debug = non_empty_or(&self.hotkey_debug, "alt+f12");
        self.hotkey_switch = non_empty_or(&self.hotkey_switch, "alt+q");
        self.hotkey_nav_mark = non_empty_or(&self.hotkey_nav_mark, DEFAULT_HOTKEY_NAV_MARK);
        self.hotkey_nav_undo = non_empty_or(&self.hotkey_nav_undo, DEFAULT_HOTKEY_NAV_UNDO);
        self.hotkey_nav_guide = non_empty_or(&self.hotkey_nav_guide, DEFAULT_HOTKEY_NAV_GUIDE);
        self.hotkey_nav_guide_next =
            non_empty_or(&self.hotkey_nav_guide_next, DEFAULT_HOTKEY_NAV_GUIDE_NEXT);
        self.hotkey_nav_next = non_empty_or(&self.hotkey_nav_next, DEFAULT_HOTKEY_NAV_NEXT);
        self.hotkey_nav_layout = non_empty_or(&self.hotkey_nav_layout, DEFAULT_HOTKEY_NAV_LAYOUT);
        self.hotkey_nav_toggle = non_empty_or(&self.hotkey_nav_toggle, DEFAULT_HOTKEY_NAV_TOGGLE);
        self.hotkey_nav_unlock = non_empty_or(&self.hotkey_nav_unlock, DEFAULT_HOTKEY_NAV_UNLOCK);
        self.hotkey_radar_toggle =
            non_empty_or(&self.hotkey_radar_toggle, DEFAULT_HOTKEY_RADAR_TOGGLE);
        self.hotkey_route_prev =
            non_empty_or(&self.hotkey_route_prev, DEFAULT_HOTKEY_ROUTE_PREV);
        self.hotkey_route_next =
            non_empty_or(&self.hotkey_route_next, DEFAULT_HOTKEY_ROUTE_NEXT);
        if self.hotkey_profile_version < CURRENT_HOTKEY_PROFILE_VERSION {
            self.hotkey_profile_version = CURRENT_HOTKEY_PROFILE_VERSION;
        }

        self.audio_volume = self.audio_volume.clamp(0, 100);
        if !self.chest_search_radius.is_finite() || self.chest_search_radius <= 0.0 {
            self.chest_search_radius = 30.0;
        }
        if self.ws_port == 0 {
            self.ws_port = DEFAULT_SYNC_PORT;
        }
        if self.lan_companion_port == 0 {
            self.lan_companion_port = DEFAULT_LAN_PORT;
        }

        let lang = self.language.trim().to_ascii_lowercase();
        self.language = if VALID_LANGUAGES.contains(&lang.as_str()) {
            lang
        } else {
            "auto".to_owned()
        };

        let pos = self.nav_hud_position.trim().to_ascii_lowercase();
        self.nav_hud_position = if pos.is_empty() {
            "under_minimap".to_owned()
        } else {
            pos
        };

        self.nav_hud_custom_pos = self.nav_hud_custom_pos.and_then(|[fx, fy]| {
            if fx.is_finite()
                && fy.is_finite()
                && (0.0..=1.0).contains(&fx)
                && (0.0..=1.0).contains(&fy)
            {
                Some([
                    (fx * 10_000.0).round() / 10_000.0,
                    (fy * 10_000.0).round() / 10_000.0,
                ])
            } else {
                None
            }
        });

        let gzm = self.nav_hud_guide_zoom_mode.trim().to_ascii_lowercase();
        self.nav_hud_guide_zoom_mode = if VALID_GUIDE_ZOOM_MODES.contains(&gzm.as_str()) {
            gzm
        } else {
            "cycle".to_owned()
        };

        let mmo = self.mmap_overlay_mode.trim().to_ascii_lowercase();
        self.mmap_overlay_mode = if VALID_MMAP_OVERLAY_MODES.contains(&mmo.as_str()) {
            mmo
        } else {
            "full".to_owned()
        };

        self.radar_rect = self.radar_rect.and_then(|[x, y, w, h]| {
            if x.is_finite()
                && y.is_finite()
                && w.is_finite()
                && h.is_finite()
                && (0.0..=0.98).contains(&x)
                && (0.0..=0.98).contains(&y)
                && (0.05..=0.85).contains(&w)
                && (0.05..=0.85).contains(&h)
            {
                Some([
                    (x * 10_000.0).round() / 10_000.0,
                    (y * 10_000.0).round() / 10_000.0,
                    (w * 10_000.0).round() / 10_000.0,
                    (h * 10_000.0).round() / 10_000.0,
                ])
            } else {
                None
            }
        });
        self.radar_zoom = if self.radar_zoom.is_finite() {
            ((self.radar_zoom.clamp(RADAR_ZOOM_MIN, RADAR_ZOOM_MAX)) * 100.0).round() / 100.0
        } else {
            DEFAULT_RADAR_ZOOM
        };
        self.radar_opacity = if self.radar_opacity.is_finite() {
            ((self.radar_opacity.clamp(RADAR_OPACITY_MIN, RADAR_OPACITY_MAX)) * 100.0).round()
                / 100.0
        } else {
            DEFAULT_RADAR_OPACITY
        };

        if self.instructions.trim().is_empty() {
            self.instructions = DEFAULT_INSTRUCTIONS_VI.to_owned();
        }

        let app_upd = self.app_update_mode.trim().to_ascii_lowercase();
        self.app_update_mode = if VALID_APP_UPDATE_MODES.contains(&app_upd.as_str()) {
            app_upd
        } else if self.auto_check_app_updates {
            "notify".to_owned()
        } else {
            "off".to_owned()
        };
        self.auto_check_app_updates = self.app_update_mode != "off";

        self.hoyolab_sync.normalize();
    }

    pub fn from_json_str(raw: &str) -> CoreResult<Self> {
        let map: Map<String, Value> = serde_json::from_str(raw)?;
        Ok(Self::from_json_map(&map))
    }

    pub fn to_json_pretty(&self) -> CoreResult<String> {
        atomic_io::to_json_pretty_4(self)
    }

    pub fn save_to_file(&self, path: &Path) -> CoreResult<()> {
        atomic_io::write_json_atomic(path, self)
    }

    pub fn load_from_file(path: &Path) -> CoreResult<Self> {
        let raw = std::fs::read_to_string(path).map_err(CoreError::Io)?;
        Self::from_json_str(&raw)
    }

    pub fn load_or_create(path: &Path) -> Self {
        if path.is_file() {
            if let Ok(raw) = std::fs::read_to_string(path)
                && let Ok(map) = serde_json::from_str::<Map<String, Value>>(&raw)
            {
                let prev_ver = map
                    .get("hotkey_profile_version")
                    .and_then(Value::as_u64)
                    .unwrap_or(1) as u32;
                let cfg = Self::from_json_map(&map);
                if prev_ver < CURRENT_HOTKEY_PROFILE_VERSION {
                    let _ = cfg.save_to_file(path);
                }
                return cfg;
            }
            Self::default()
        } else {
            let cfg = Self::default();
            let _ = cfg.save_to_file(path);
            cfg
        }
    }
}

fn all_hotkeys(cfg: &AppConfig) -> [&str; 15] {
    [
        &cfg.hotkey,
        &cfg.hotkey_sync,
        &cfg.hotkey_debug,
        &cfg.hotkey_switch,
        &cfg.hotkey_nav_mark,
        &cfg.hotkey_nav_undo,
        &cfg.hotkey_nav_guide,
        &cfg.hotkey_nav_guide_next,
        &cfg.hotkey_nav_next,
        &cfg.hotkey_nav_layout,
        &cfg.hotkey_nav_toggle,
        &cfg.hotkey_nav_unlock,
        &cfg.hotkey_radar_toggle,
        &cfg.hotkey_route_prev,
        &cfg.hotkey_route_next,
    ]
}

fn migrate_retired_default(
    cfg: &mut AppConfig,
    field: fn(&mut AppConfig) -> &mut String,
    retired: &str,
    new_default: &str,
) {
    if normalize_hotkey(field(cfg)) != retired {
        return;
    }
    let new_norm = normalize_hotkey(new_default);
    if all_hotkeys(cfg).iter().any(|hk| normalize_hotkey(hk) == new_norm) {
        return;
    }
    *field(cfg) = new_default.to_owned();
}

fn normalize_hotkey(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

fn non_empty_or(raw: &str, fallback: &str) -> String {
    let cleaned = normalize_hotkey(raw);
    if cleaned.is_empty() {
        fallback.to_owned()
    } else {
        cleaned
    }
}

fn parse_hotkey_sync(map: &Map<String, Value>) -> String {
    if let Some(s) = map.get("hotkey").and_then(Value::as_str) {
        let cleaned = normalize_hotkey(s);
        if !cleaned.is_empty() {
            return cleaned;
        }
    }
    if let Some(s) = map.get("hotkey_sync").and_then(Value::as_str) {
        let cleaned = normalize_hotkey(s);
        if !cleaned.is_empty() {
            return cleaned;
        }
    }
    "alt+f11".to_owned()
}

fn parse_string_or(val: Option<&Value>, default: &str) -> String {
    match val.and_then(Value::as_str) {
        Some(s) => s.to_owned(),
        None => default.to_owned(),
    }
}

fn parse_bool_or(val: Option<&Value>, default: bool) -> bool {
    match val {
        Some(Value::Bool(b)) => *b,
        _ => default,
    }
}

fn parse_f64_or(val: Option<&Value>, default: f64) -> f64 {
    match val {
        Some(Value::Number(n)) => n.as_f64().filter(|f| f.is_finite()).unwrap_or(default),
        Some(Value::String(s)) => s
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .unwrap_or(default),
        _ => default,
    }
}

fn parse_radar_rect(val: Option<&Value>) -> Option<[f64; 4]> {
    let arr = val?.as_array()?;
    if arr.len() != 4 {
        return None;
    }
    let x = parse_f64_or(Some(&arr[0]), f64::NAN);
    let y = parse_f64_or(Some(&arr[1]), f64::NAN);
    let w = parse_f64_or(Some(&arr[2]), f64::NAN);
    let h = parse_f64_or(Some(&arr[3]), f64::NAN);
    if x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite() {
        Some([x, y, w, h])
    } else {
        None
    }
}

fn parse_i32_val(val: &Value) -> Option<i32> {
    match val {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i32::try_from(i).ok()
            } else if let Some(u) = n.as_u64() {
                i32::try_from(u).ok()
            } else {
                None
            }
        }
        Value::String(s) => s.trim().parse::<i32>().ok(),
        _ => None,
    }
}

fn parse_i32_vec(val: Option<&Value>) -> Option<Vec<i32>> {
    let arr = val?.as_array()?;
    let out: Vec<i32> = arr.iter().filter_map(parse_i32_val).collect();
    Some(out)
}

fn parse_port(val: Option<&Value>, default: u16) -> u16 {
    match val {
        Some(Value::Number(n)) => {
            if let Some(u) = n.as_u64() {
                if (1..=65535).contains(&u) {
                    return u as u16;
                }
            } else if let Some(i) = n.as_i64() {
                if (1..=65535).contains(&i) {
                    return i as u16;
                }
            } else if let Some(f) = n.as_f64()
                && f.is_finite()
                && f.fract() == 0.0
                && (1.0..=65535.0).contains(&f)
            {
                return f as u16;
            }
            default
        }
        Some(Value::String(s)) => match s.trim().parse::<i64>() {
            Ok(p) if (1..=65535).contains(&p) => p as u16,
            _ => default,
        },
        _ => default,
    }
}

fn parse_volume(val: Option<&Value>, default: i32) -> i32 {
    match val {
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                i.clamp(0, 100) as i32
            } else if let Some(u) = n.as_u64() {
                u.min(100) as i32
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() {
                    f.round().clamp(0.0, 100.0) as i32
                } else {
                    default
                }
            } else {
                default
            }
        }
        Some(Value::String(s)) => match s.trim().parse::<f64>() {
            Ok(f) if f.is_finite() => f.round().clamp(0.0, 100.0) as i32,
            _ => default,
        },
        _ => default,
    }
}

fn parse_positive_f64(val: Option<&Value>, default: f64) -> f64 {
    let parsed = match val {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    match parsed {
        Some(f) if f.is_finite() && f > 0.0 => f,
        _ => default,
    }
}

fn parse_custom_pos(val: Option<&Value>) -> Option<[f64; 2]> {
    let arr = val?.as_array()?;
    if arr.len() != 2 {
        return None;
    }
    let parse_coord = |v: &Value| -> Option<f64> {
        match v {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.trim().parse::<f64>().ok(),
            _ => None,
        }
    };
    let fx = parse_coord(&arr[0])?;
    let fy = parse_coord(&arr[1])?;
    if fx.is_finite() && fy.is_finite() && (0.0..=1.0).contains(&fx) && (0.0..=1.0).contains(&fy)
    {
        Some([
            (fx * 10_000.0).round() / 10_000.0,
            (fy * 10_000.0).round() / 10_000.0,
        ])
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEST_SEQ: AtomicUsize = AtomicUsize::new(0);

    fn make_temp_dir(label: &str) -> PathBuf {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "gh_core_config_{label}_{}_{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn defaults_match_python_invariants() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.hotkey, "alt+f11");
        assert_eq!(cfg.hotkey_sync, "alt+f11");
        assert_eq!(cfg.hotkey_nav_mark, "alt+f");
        assert_eq!(cfg.hotkey_nav_undo, "alt+t");
        assert_eq!(cfg.hotkey_nav_next, "alt+e");
        assert_eq!(cfg.hotkey_nav_layout, "alt+f3");
        assert_eq!(cfg.hotkey_nav_unlock, "alt+f2");
        assert_eq!(cfg.hotkey_radar_toggle, "alt+`");
        assert_eq!(cfg.hotkey_route_prev, "alt+[");
        assert_eq!(cfg.hotkey_route_next, "alt+]");
        assert_eq!(cfg.hotkey_profile_version, CURRENT_HOTKEY_PROFILE_VERSION);
        assert_eq!(cfg.ws_port, 8765);
        assert_eq!(cfg.lan_companion_port, 8766);
        assert!(!cfg.lan_companion_enabled);
        assert!(!cfg.nav_hud_capture_visible);
        assert_eq!(cfg.mmap_overlay_mode, "full");
        assert!(cfg.hotkey_suppress_conflicts);
        assert_eq!(cfg.hoyolab_sync.rpc_map_version, "4.5");
        assert_eq!(cfg.hoyolab_sync.probe_id_range, [1, 80]);
        assert_eq!(cfg.hoyolab_sync.auto_update_mode, "auto_download");
        assert_eq!(cfg.app_update_mode, "notify");
        assert!(cfg.auto_check_app_updates);
        assert_eq!(cfg.hoyolab_sync.priority_for_map(40), 2);
        assert_eq!(cfg.hoyolab_sync.priority_for_map(99), 149);
    }

    #[test]
    fn legacy_v1_hotkeys_migrate_to_shift_free_left_hand_preserving_custom() {
        let legacy_json = r#"{
            "hotkey_nav_mark": "alt+k",
            "hotkey_nav_undo": "alt+shift+k",
            "hotkey_nav_next": "mouse5",
            "hotkey_nav_layout": "alt+shift+h",
            "hotkey_radar_toggle": "alt+shift+x"
        }"#;
        let cfg = AppConfig::from_json_str(legacy_json).expect("legacy json");
        assert_eq!(cfg.hotkey_profile_version, CURRENT_HOTKEY_PROFILE_VERSION);
        assert_eq!(cfg.hotkey_nav_mark, "alt+f");
        assert_eq!(cfg.hotkey_nav_undo, "alt+t");
        assert_eq!(cfg.hotkey_nav_next, "mouse5", "custom binding must be preserved");
        assert_eq!(cfg.hotkey_nav_layout, "alt+f3");
        assert_eq!(cfg.hotkey_radar_toggle, "alt+`");
        assert_eq!(cfg.hotkey_nav_unlock, "alt+f2");

        let v2_json = r#"{
            "hotkey_profile_version": 2,
            "hotkey_nav_mark": "alt+k"
        }"#;
        let cfg2 = AppConfig::from_json_str(v2_json).expect("v2 json");
        assert_eq!(cfg2.hotkey_nav_mark, "alt+k");
    }

    #[test]
    fn v2_unlock_and_layout_defaults_move_left_preserving_custom_bindings() {
        let untouched = AppConfig::from_json_str(
            r#"{"hotkey_profile_version": 2, "hotkey_nav_unlock": "ALT+F6", "hotkey_nav_layout": "alt+f7"}"#,
        )
        .expect("v2 defaults");
        assert_eq!(untouched.hotkey_nav_unlock, "alt+f2");
        assert_eq!(untouched.hotkey_nav_layout, "alt+f3");
        assert_eq!(untouched.hotkey_profile_version, 3);

        let custom = AppConfig::from_json_str(
            r#"{"hotkey_profile_version": 2, "hotkey_nav_unlock": "alt+f8", "hotkey_nav_layout": "mouse4"}"#,
        )
        .expect("v2 custom");
        assert_eq!(custom.hotkey_nav_unlock, "alt+f8");
        assert_eq!(custom.hotkey_nav_layout, "mouse4");

        let taken = AppConfig::from_json_str(
            r#"{"hotkey_profile_version": 2, "hotkey_nav_guide": "alt+f2", "hotkey_nav_unlock": "alt+f6", "hotkey_nav_layout": "alt+f7"}"#,
        )
        .expect("v2 taken");
        assert_eq!(taken.hotkey_nav_guide, "alt+f2");
        assert_eq!(taken.hotkey_nav_unlock, "alt+f6");
        assert_eq!(taken.hotkey_nav_layout, "alt+f3");

        let v3 = AppConfig::from_json_str(
            r#"{"hotkey_profile_version": 3, "hotkey_nav_unlock": "alt+f6", "hotkey_nav_layout": "alt+f7"}"#,
        )
        .expect("v3");
        assert_eq!(v3.hotkey_nav_unlock, "alt+f6");
        assert_eq!(v3.hotkey_nav_layout, "alt+f7");
    }

    #[test]
    fn json_roundtrip_and_normalization() {
        let raw = r#"{
            "hotkey": "ALT+F10",
            "audio_volume": 150,
            "language": "INVALID",
            "nav_hud_custom_pos": [0.123456, 0.5],
            "nav_hud_guide_zoom_mode": "LARGE"
        }"#;
        let cfg = AppConfig::from_json_str(raw).expect("valid config json");
        assert_eq!(cfg.hotkey, "alt+f10");
        assert_eq!(cfg.hotkey_sync, "alt+f10");
        assert_eq!(cfg.audio_volume, 100);
        assert_eq!(cfg.language, "auto");
        assert_eq!(cfg.nav_hud_custom_pos, Some([0.1235, 0.5]));
        assert_eq!(cfg.nav_hud_guide_zoom_mode, "large");

        assert_eq!(cfg.hoyolab_sync, HoyolabSyncConfig::default());

        let serialized = cfg.to_json_pretty().expect("serialize config");
        assert!(serialized.contains("\n    \"hotkey\": \"alt+f10\""));
        assert!(!serialized.contains("\\u"));
        let reparsed = AppConfig::from_json_str(&serialized).expect("reparse config");
        assert_eq!(cfg, reparsed);
    }

    #[test]
    fn hoyolab_sync_partial_override_and_validation() {
        let raw = r#"{
            "hoyolab_sync": {
                "base_api": "https://example.com/api/",
                "rpc_map_version": "6.0",
                "probe_id_range": [50, 10],
                "auto_update_mode": "bogus"
            }
        }"#;
        let cfg = AppConfig::from_json_str(raw).expect("valid json");
        assert_eq!(cfg.hoyolab_sync.base_api, DEFAULT_HOYOLAB_BASE_API);
        let trusted = AppConfig::from_json_str(
            r#"{"hoyolab_sync":{"base_api":"https://sg-public-api.hoyolab.com/common/map_user/ys_obc/"}}"#,
        )
        .expect("valid trusted json");
        assert_eq!(
            trusted.hoyolab_sync.base_api,
            "https://sg-public-api.hoyolab.com/common/map_user/ys_obc"
        );
        assert_eq!(cfg.hoyolab_sync.rpc_map_version, "6.0");
        assert_eq!(cfg.hoyolab_sync.probe_id_range, [50, 50]);
        assert_eq!(cfg.hoyolab_sync.auto_update_mode, "auto_download");
        assert_eq!(
            cfg.hoyolab_sync.default_map_ids,
            vec![2, 7, 9, 34, 36, 37, 40]
        );
    }

    #[test]
    fn out_of_range_custom_pos_is_cleared() {
        let raw = r#"{"nav_hud_custom_pos": [1.5, 0.2]}"#;
        let cfg = AppConfig::from_json_str(raw).expect("valid json");
        assert_eq!(cfg.nav_hud_custom_pos, None);
    }

    #[test]
    fn tolerant_per_field_fallbacks_preserve_other_fields() {
        for bad_port in ["0", "-1", "70000", "\"bad\"", "null"] {
            let raw = format!(
                r#"{{"lan_companion_port": {bad_port}, "ws_port": {bad_port}, "language": "vi", "audio_enabled": false}}"#
            );
            let cfg = AppConfig::from_json_str(&raw).expect("per-field tolerance");
            assert_eq!(cfg.lan_companion_port, 8766);
            assert_eq!(cfg.ws_port, 8765);
            assert_eq!(cfg.language, "vi");
            assert!(!cfg.audio_enabled);
        }

        let raw = r#"{
            "hotkey_sync": "ALT+F9",
            "audio_volume": 75.6,
            "chest_search_radius": -10,
            "nav_hud_custom_pos": ["x", 0.5],
            "hoyolab_sync": null,
            "minimap_tracking": null
        }"#;
        let cfg = AppConfig::from_json_str(raw).expect("tolerant parse");
        assert_eq!(cfg.hotkey, "alt+f9");
        assert_eq!(cfg.hotkey_sync, "alt+f9");
        assert_eq!(cfg.audio_volume, 76);
        assert_eq!(cfg.chest_search_radius, 30.0);
        assert_eq!(cfg.nav_hud_custom_pos, None);
        assert_eq!(cfg.hoyolab_sync, HoyolabSyncConfig::default());
        assert!(cfg.minimap_tracking);

        let neg_vol = AppConfig::from_json_str(r#"{"audio_volume": -5}"#).expect("neg vol");
        assert_eq!(neg_vol.audio_volume, 0);
        let bad_vol = AppConfig::from_json_str(r#"{"audio_volume": "bad"}"#).expect("bad vol");
        assert_eq!(bad_vol.audio_volume, 50);
    }

    #[test]
    fn invalid_json_syntax_still_returns_error() {
        let err = AppConfig::from_json_str("{not valid json").expect_err("must error");
        assert!(matches!(err, CoreError::Json(_)));
    }

    #[test]
    fn load_or_create_creates_missing_and_preserves_corrupt_file() {
        let base = make_temp_dir("load_or_create");
        let cfg_path = base.join("config.json");

        let created = AppConfig::load_or_create(&cfg_path);
        assert_eq!(created, AppConfig::default());
        assert!(cfg_path.is_file());
        let saved_text = std::fs::read_to_string(&cfg_path).expect("read saved config");
        assert!(saved_text.contains("\n    \"hotkey\": \"alt+f11\""));
        assert!(saved_text.contains("Cấu hình phím tắt"));

        std::fs::write(&cfg_path, "{corrupt user edit").expect("write corrupt");
        let loaded = AppConfig::load_or_create(&cfg_path);
        assert_eq!(loaded, AppConfig::default());
        assert_eq!(
            std::fs::read_to_string(&cfg_path).expect("read corrupt"),
            "{corrupt user edit"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn radar_zoom_clamp_allows_high_zoom_up_to_max() {
        let mut cfg = AppConfig::from_json_str(r#"{"radar_zoom": 1.5}"#).expect("mid zoom");
        assert!((cfg.radar_zoom - 1.5).abs() < 1e-6);

        cfg = AppConfig::from_json_str(r#"{"radar_zoom": 2.8}"#).expect("max zoom");
        assert!((cfg.radar_zoom - RADAR_ZOOM_MAX).abs() < 1e-6);

        cfg = AppConfig::from_json_str(r#"{"radar_zoom": 9.0}"#).expect("over max zoom");
        assert!((cfg.radar_zoom - RADAR_ZOOM_MAX).abs() < 1e-6);

        cfg = AppConfig::from_json_str(r#"{"radar_zoom": -5.0}"#).expect("under min zoom");
        assert!((cfg.radar_zoom - RADAR_ZOOM_MIN).abs() < 1e-6);
    }

    #[test]
    fn trusted_hoyolab_url_allows_official_https_and_rejects_untrusted_origins() {
        assert!(is_trusted_hoyolab_url(DEFAULT_HOYOLAB_BASE_API, false));
        assert!(is_trusted_hoyolab_url(DEFAULT_HOYOLAB_TILE_BASE, false));
        assert!(is_trusted_hoyolab_url("https://uploadstatic.hoyoverse.com/a.png", false));
        assert!(!is_trusted_hoyolab_url("http://sg-public-api.hoyolab.com/a", false));
        assert!(!is_trusted_hoyolab_url("https://hoyolab.com.evil.example/a", false));
        assert!(!is_trusted_hoyolab_url("https://user@sg-public-api.hoyolab.com/a", false));
        assert!(!is_trusted_hoyolab_url("https://sg-public-api.hoyolab.com:8443/a", false));
        assert!(!is_trusted_hoyolab_url("http://127.0.0.1:8080/api", false));
        assert!(is_trusted_hoyolab_url("http://127.0.0.1:8080/api", true));
    }
}
