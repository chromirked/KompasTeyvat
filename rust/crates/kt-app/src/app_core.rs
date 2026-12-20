use crate::farming_route::FarmingRoute;
use crate::progress::{
    CatalogLang, HoyolabMode, OverlayPrefs, OverlayRuntimePrefs, ProgressStore,
};
use eframe::egui;
use kt_core::frame::RectI32;
use kt_core::multimap::{MultimapDb, WaypointEntry, load_multimap_db};
use kt_core::paths::AppPaths;
use kt_cv::view_tracker::ViewTransform;
use kt_cv::zoom_slider::map_scale_multiplier;
use kt_hud::mmap_overlay::{
    MMapGuideScene, MMapGuideStage, MMapOverlayController, MMapOverlayMode, MMapPath,
    MMapPinGuideCard, MMapPinMarker, MMapTeleportMarker,
};
use kt_hud::radar_map::{
    DirectMinimapSpec, RadarAssetSource, RadarMapController, RadarPin, RadarRouteLeg, RadarScene,
    RadarTargetHint, OculusRing, is_pin_same_floor,
};
use kt_hud::toast::{HudToastOverlay, ToastKind};
use kt_net::farming::{
    CharacterMaterial, CharacterSummary, fetch_character_list, fetch_character_materials,
    match_farming_categories,
};
use kt_net::public_pins::{
    MapPinBundle, PinGuideInfo, PublicIconCache, fetch_pin_guide, fetch_public_map_bundle_lang,
};
use kt_win32::audio::AudioFeedback;
use kt_win32::capture::WindowFinder;
use kt_win32::runtime::{find_window_by_title, restore_and_focus_hwnd};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

static EMPTY_PINS: std::sync::LazyLock<Arc<Vec<RadarPin>>> = std::sync::LazyLock::new(Arc::default);
static EMPTY_EXCLUSIONS: std::sync::LazyLock<Arc<HashSet<String>>> =
    std::sync::LazyLock::new(Arc::default);

pub const KNOWN_MAPS: &[(i32, &str)] = &[
    (2, "Teyvat"),
    (7, "Enkanomiya"),
    (9, "The Chasm"),
    (34, "Sea of Bygone Eras"),
    (36, "Sacred Mountain"),
];

#[derive(Debug, Clone)]
pub enum WebViewCommand {
    ChildOutput(Arc<()>, Option<String>),
    OpenHoyolabLogin(i32),
    SilentSync(i32),
    ProbeSync,
    Close,
    SyncMark {
        map_id: i32,
        pin_id: String,
        marked: bool,
    },
}

#[derive(Debug, Clone, Default)]
pub struct LiveTelemetry {
    pub dataset_ready: bool,
    pub dataset_status: String,
    pub game_found: bool,
    pub map_open: bool,
    pub map_id: i32,
    pub world_x: Option<f64>,
    pub world_y: Option<f64>,
    pub is_underground: bool,
    pub floor_id: Option<i32>,
    pub floor_name: String,
    pub minimap_mode: String,
    pub visible_mmap_pins: usize,
    pub hoyolab_logged_in: bool,
    pub hoyolab_account_name: String,
    pub hoyolab_account_avatar: String,
    pub hoyolab_synced_marks: usize,
    pub hoyolab_syncing: bool,
    pub last_action_msg: String,
}

pub(crate) fn is_oculus_category(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    name.ends_with("oculus")
        || matches!(name.as_str(), "crimson agate" | "lumenspar" | "plume of purifying light" | "spirit carp")
}

const MARK_RANGE: f64 = 65.0;
const GUIDE_RANGE: f64 = 120.0;

#[derive(Clone, Copy, PartialEq)]
struct PlayerPosition {
    x: f64,
    y: f64,
    underground: bool,
    floor: Option<i32>,
}

impl PlayerPosition {
    fn from_live(t: &LiveTelemetry) -> Option<Self> {
        Some(Self { x: t.world_x?, y: t.world_y?, underground: t.is_underground, floor: t.floor_id })
    }

    // Prefer a collectible reachable by both shortcuts, then one in guide range.
    // Ordinary pins participate only as a fallback for the requested shortcut.
    fn nearest(self, pins: &[RadarPin], hide_off_floor: bool, range: f64, only_oculus: bool) -> Option<(usize, f64)> {
        let floor = self.floor.map(|id| id.to_string());
        pins.iter().enumerate()
            .filter(|(_, p)| !p.marked && (!only_oculus || p.is_oculus))
            .filter_map(|(i, p)| {
                let dx = p.lng - self.x;
                let dy = p.lat - self.y;
                if dx.abs() > range || dy.abs() > range {
                    return None;
                }
                let d = dx.hypot(dy);
                if !(d <= range) || (hide_off_floor && !is_pin_same_floor(p, self.underground, floor.as_deref())) {
                    return None;
                }
                let priority = if !p.is_oculus { 2 } else if d <= MARK_RANGE { 0 } else { 1 };
                let penalty = if self.underground == p.is_underground { 0.0 } else { 25.0 };
                Some((i, d, priority, d + penalty))
            })
            .min_by(|a, b| a.2.cmp(&b.2).then_with(|| a.3.total_cmp(&b.3)))
            .map(|(i, d, _, _)| (i, d))
    }

    fn ring(self, pins: &[RadarPin], hide_off_floor: bool) -> Option<(usize, OculusRing)> {
        self.nearest(pins, hide_off_floor, GUIDE_RANGE, true).map(|(i, d)| {
            (i, if d <= MARK_RANGE { OculusRing::MarkAndGuide } else { OculusRing::GuideOnly })
        })
    }
}

pub struct MMapHitSnapshot {
    view: ViewTransform,
    prefs: OverlayRuntimePrefs,
    drag_opacity: f32,
    player_ug: bool,
    player: Option<PlayerPosition>,
    pins: Arc<Vec<RadarPin>>,
    scene: Arc<MMapGuideScene>,
    hits: Vec<(usize, f32, f32)>,
    bundle: Option<Arc<MapPinBundle>>,
}

impl MMapHitSnapshot {
    fn nearest(&self, cx: i32, cy: i32) -> Option<(String, String)> {
        let rect = self.scene.game_rect;
        let x = (cx - rect.x) as f32;
        let y = (cy - rect.y) as f32;
        let radius = 36.0 * (rect.height as f32 / 1440.0).clamp(0.75, 1.8);
        let (idx, _) = self
            .hits
            .iter()
            .map(|&(idx, px, py)| (idx, (px - x).hypot(py - y)))
            .filter(|(_, d)| *d <= radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        let pin = &self.pins[idx];
        let title = self
            .bundle
            .as_ref()
            .and_then(|b| b.categories.iter().rev().find(|c| c.id == pin.label_id))
            .map_or("Pin HoYoLAB", |c| c.name.as_str());
        Some((pin.id.clone(), title.to_owned()))
    }
}

#[derive(Debug, Clone)]
pub struct ActivePinGuide {
    pub map_id: i32,
    pub pin_id: String,
    pub title: String,
    pub loading: bool,
    pub info: Option<PinGuideInfo>,
    pub tip_index: usize,
}

impl ActivePinGuide {
    pub fn to_card(&self) -> MMapPinGuideCard {
        if self.loading {
            return MMapPinGuideCard {
                title: self.title.clone(),
                subtitle: format!("Pin #{} · HoYoLAB Guide", self.pin_id),
                body: "Loading guide from HoYoLAB...".to_owned(),
                footer: "Alt+H Close".to_owned(),
                image_png: None,
            };
        }
        if let Some(info) = self.info.as_ref().filter(|info| !info.tips.is_empty()) {
            let total = info.tips.len();
            let idx = self.tip_index % total;
            let tip = &info.tips[idx];
            let footer = if total > 1 {
                format!("Tip {}/{} · Alt+N Next · Alt+H Close", idx + 1, total)
            } else {
                "Tip 1/1 · Alt+H Close".to_owned()
            };
            return MMapPinGuideCard {
                title: info.title.clone(),
                subtitle: format!("{} · Pin #{}", tip.author, info.pin_id),
                body: tip.text.clone(),
                footer,
                image_png: tip.image_png.clone(),
            };
        }
        MMapPinGuideCard {
            title: self.title.clone(),
            subtitle: format!("Pin #{}", self.pin_id),
            body: "Failed to load HoYoLAB guide (check connection or try again).".to_owned(),
            footer: "Alt+H Close".to_owned(),
            image_png: None,
        }
    }
}

pub struct AppOverlayAssets {
    pub maps_db: Arc<MultimapDb>,
    pub icon_cache: PublicIconCache,
}

impl RadarAssetSource for AppOverlayAssets {
    fn maps_db(&self) -> Arc<MultimapDb> {
        Arc::clone(&self.maps_db)
    }
    fn tile_generation(&self) -> u64 {
        0
    }
    fn icon_generation(&self) -> u64 {
        self.icon_cache.generation()
    }
    fn get_color_tile_bytes(&self, _map_id: i32, _zoom: i32, _tx: i32, _ty: i32) -> Option<Vec<u8>> {
        None
    }
    fn prefetch_color_tiles_async(&self, _map_id: i32, _tiles: &[(i32, i32, i32)]) {}
    fn get_ug_overlay_bytes(&self, _map_id: i32, _group_id: i32, _floor_id: i32) -> Option<Vec<u8>> {
        None
    }
    fn get_icon_bytes_or_request(&self, map_id: i32, label_id: i32) -> Option<Vec<u8>> {
        self.icon_cache.get_label_bytes_or_request(map_id, label_id)
    }
    fn get_icon_url_bytes_or_request(&self, url: &str) -> Option<Vec<u8>> {
        self.icon_cache.get_url_bytes_or_request(url)
    }
}

struct MinimapRoute {
    map_id: i32,
    generation: u64,
    legs: Arc<Vec<RadarRouteLeg>>,
    target: Option<RadarTargetHint>,
}

struct ActivePinsCache {
    map_id: i32,
    lang: CatalogLang,
    mode: HoyolabMode,
    progress_rev: u64,
    mark_gen: u64,
    bundle: std::sync::Weak<MapPinBundle>,
    pins: Arc<Vec<RadarPin>>,
}

pub struct AppCore {
    pub paths: AppPaths,
    pub icon_cache: PublicIconCache,
    pub progress: Mutex<ProgressStore>,
    pub public_bundles: Mutex<HashMap<(i32, CatalogLang), Arc<MapPinBundle>>>,
    pub loading_map: Mutex<Option<(i32, CatalogLang)>>,
    pub load_error: Mutex<Option<String>>,
    pub hoyolab_account_marks: Mutex<HashMap<i32, HashSet<String>>>,
    pub mark_gen: AtomicU64,
    active_pins_cache: Mutex<Option<ActivePinsCache>>,
    minimap_route_cache: Mutex<Option<MinimapRoute>>,
    pub characters: Mutex<Vec<CharacterSummary>>,
    pub characters_loading: AtomicBool,
    pub characters_error: Mutex<Option<String>>,
    pub char_materials: Mutex<HashMap<String, Vec<CharacterMaterial>>>,
    pub char_materials_loading: Mutex<Option<String>>,
    pub farming_route: Mutex<Option<FarmingRoute>>,
    pub active_guide: Mutex<Option<ActivePinGuide>>,
    pub telemetry: Mutex<LiveTelemetry>,
    pub last_mmap_hits: Mutex<Option<MMapHitSnapshot>>,
    pub mmap_overlay: Arc<MMapOverlayController>,
    pub minimap_overlay: Mutex<Option<RadarMapController>>,
    pub toast: Arc<HudToastOverlay>,
    pub audio: Arc<AudioFeedback>,
    pub webview_tx: Mutex<Option<mpsc::Sender<WebViewCommand>>>,
    pub main_hwnd: AtomicIsize,
    pub egui_ctx: Mutex<Option<egui::Context>>,
    pub show_window_requested: AtomicBool,
    pub quit_requested: AtomicBool,
    pub restart_requested: AtomicBool,
    pub maps_db: Mutex<Arc<MultimapDb>>,
}

impl AppCore {
    pub fn new(paths: AppPaths) -> Arc<Self> {
        let core = Self::offline(paths);
        let prefs = core.runtime_prefs();
        core.request_load_public_map(prefs.selected_map_id, prefs.catalog_lang, false);
        core
    }

    fn offline(paths: AppPaths) -> Arc<Self> {
        let app_data_dir = paths.cache_dir.join("overlay_state");
        let _ = std::fs::create_dir_all(&app_data_dir);
        let progress_path = app_data_dir.join("progress.json");
        let icon_cache = PublicIconCache::new(paths.cache_dir.join("public_icons"));
        let progress = ProgressStore::load(progress_path);
        let empty_db = Arc::new(MultimapDb::default());

        let mmap_overlay = Arc::new(MMapOverlayController::new());
        let assets: Arc<dyn RadarAssetSource> = Arc::new(AppOverlayAssets {
            maps_db: Arc::clone(&empty_db),
            icon_cache: icon_cache.clone(),
        });
        mmap_overlay.set_capture_visible(true);
        mmap_overlay.set_assets(Arc::clone(&assets));

        let minimap_ctrl = RadarMapController::new_with_offset(
            assets,
            None,
            0.0,
            f64::from(progress.prefs.overlay_opacity),
            true,
            None,
            (0, 0),
        );

        let initial_map = progress.prefs.selected_map_id;
        let saved_logged_in = progress.prefs.hoyolab_logged_in;
        let saved_account_name = progress.prefs.hoyolab_account_name.clone();
        let saved_account_avatar = progress.prefs.hoyolab_account_avatar.clone();
        let mut hydrated_marks: HashMap<i32, HashSet<String>> = HashMap::new();
        let mut total_saved_marks = 0usize;
        for (&mid, set) in &progress.prefs.hoyolab_account_marks {
            total_saved_marks += set.len();
            hydrated_marks.insert(mid, set.iter().cloned().collect());
        }
        Arc::new(Self {
            paths,
            icon_cache,
            progress: Mutex::new(progress),
            public_bundles: Mutex::new(HashMap::new()),
            loading_map: Mutex::new(None),
            load_error: Mutex::new(None),
            hoyolab_account_marks: Mutex::new(hydrated_marks),
            mark_gen: AtomicU64::new(1),
            active_pins_cache: Mutex::new(None),
            minimap_route_cache: Mutex::new(None),
            characters: Mutex::new(Vec::new()),
            characters_loading: AtomicBool::new(false),
            characters_error: Mutex::new(None),
            char_materials: Mutex::new(HashMap::new()),
            char_materials_loading: Mutex::new(None),
            farming_route: Mutex::new(None),
            active_guide: Mutex::new(None),
            telemetry: Mutex::new(LiveTelemetry {
                map_id: initial_map,
                dataset_status: "Checking CV map dataset...".to_owned(),
                hoyolab_logged_in: saved_logged_in,
                hoyolab_account_name: saved_account_name,
                hoyolab_account_avatar: saved_account_avatar,
                hoyolab_synced_marks: total_saved_marks,
                ..Default::default()
            }),
            last_mmap_hits: Mutex::new(None),
            mmap_overlay,
            minimap_overlay: Mutex::new(Some(minimap_ctrl)),
            toast: Arc::new(HudToastOverlay::new()),
            audio: Arc::new(AudioFeedback::new(true, 45)),
            webview_tx: Mutex::new(None),
            main_hwnd: AtomicIsize::new(0),
            egui_ctx: Mutex::new(None),
            show_window_requested: AtomicBool::new(false),
            quit_requested: AtomicBool::new(false),
            restart_requested: AtomicBool::new(false),
            maps_db: Mutex::new(empty_db),
        })
    }

    pub fn register_ui_context(&self, ctx: egui::Context) {
        *self.egui_ctx.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx);
        self.capture_main_hwnd_if_missing();
    }

    pub fn capture_main_hwnd_if_missing(&self) {
        if self.main_hwnd.load(Ordering::Acquire) == 0
            && let Some(hwnd) = find_window_by_title("KompasTeyvat")
        {
            self.main_hwnd.store(hwnd, Ordering::Release);
        }
    }

    pub fn request_show_window(&self) {
        self.capture_main_hwnd_if_missing();
        self.request_ui(false);
    }

    pub fn request_quit(&self) {
        self.request_ui(true);
    }

    fn request_ui(&self, quit: bool) {
        let flag = if quit {
            &self.quit_requested
        } else {
            &self.show_window_requested
        };
        flag.store(true, Ordering::Release);
        let hwnd = self.main_hwnd.load(Ordering::Acquire);
        if hwnd != 0 {
            let _ = restore_and_focus_hwnd(hwnd);
        }
        if let Some(ctx) = self
            .egui_ctx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            if quit {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint();
        }
    }

    pub(crate) fn release_tracking_cache(&self) {
        self.active_pins_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        self.minimap_route_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
    }

    pub fn bump_mark_gen(&self) {
        self.mark_gen.fetch_add(1, Ordering::Release);
    }

    pub fn mark_generation(&self) -> u64 {
        self.mark_gen.load(Ordering::Acquire)
    }

    pub fn prefs_snapshot(&self) -> OverlayPrefs {
        self.progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .prefs
            .clone()
    }

    pub fn runtime_prefs(&self) -> OverlayRuntimePrefs {
        self.progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .prefs
            .runtime()
    }

    pub fn set_maps_db(&self, db: Arc<MultimapDb>) {
        *self.maps_db.lock().unwrap_or_else(|e| e.into_inner()) = Arc::clone(&db);
        let assets: Arc<dyn RadarAssetSource> = Arc::new(AppOverlayAssets {
            maps_db: db,
            icon_cache: self.icon_cache.clone(),
        });
        self.mmap_overlay.set_assets(assets);
    }

    pub fn current_bundle(&self, map_id: i32, lang: CatalogLang) -> Option<Arc<MapPinBundle>> {
        let g = self.public_bundles.lock().unwrap_or_else(|e| e.into_inner());
        g.get(&(map_id, lang))
            .or_else(|| g.get(&(map_id, CatalogLang::En)))
            .cloned()
    }

    pub fn request_load_public_map(
        self: &Arc<Self>,
        map_id: i32,
        lang: CatalogLang,
        force_refresh: bool,
    ) {
        let key = (map_id, lang);
        {
            let mut loading = self.loading_map.lock().unwrap_or_else(|e| e.into_inner());
            if *loading == Some(key) {
                return;
            }
            *loading = Some(key);
        }
        *self.load_error.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let cache_dir = self.paths.cache_dir.join("public_bundles");
        let _ = std::fs::create_dir_all(&cache_dir);
        let core = Arc::clone(self);
        let _ = thread::Builder::new()
            .name(format!("kt-pins-{map_id}"))
            .spawn(move || {
                match fetch_public_map_bundle_lang(map_id, lang.api_code(), &cache_dir, force_refresh)
                {
                    Ok(bundle) => {
                        core.icon_cache.register_bundle_icons(&bundle);
                        let mut map = core
                            .public_bundles
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        map.retain(|&(mid, _), _| mid == map_id);
                        map.insert(key, Arc::new(bundle));
                        drop(map);
                        core.bump_mark_gen();
                        *core.load_error.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    }
                    Err(err) => {
                        *core.load_error.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(format!("Gagal memuat katalog map {map_id}: {err}"));
                    }
                }
                let mut loading = core.loading_map.lock().unwrap_or_else(|e| e.into_inner());
                if *loading == Some(key) {
                    *loading = None;
                }
            });
    }

    pub fn request_load_characters(self: &Arc<Self>, force_refresh: bool) {
        if self.characters_loading.swap(true, Ordering::AcqRel) {
            return;
        }
        *self.characters_error.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let cache_dir = self.paths.cache_dir.join("farming_catalog");
        let _ = std::fs::create_dir_all(&cache_dir);
        let core = Arc::clone(self);
        let _ = thread::Builder::new()
            .name("kt-yatta-chars".into())
            .spawn(move || {
                match fetch_character_list(&cache_dir, force_refresh) {
                    Ok(list) => {
                        *core.characters.lock().unwrap_or_else(|e| e.into_inner()) = list;
                        *core.characters_error.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    }
                    Err(err) => {
                        *core.characters_error.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(format!("Gagal memuat daftar karakter: {err}"));
                    }
                }
                core.characters_loading.store(false, Ordering::Release);
            });
    }

    pub fn request_load_character_materials(
        self: &Arc<Self>,
        char_id: String,
        force_refresh: bool,
    ) {
        if !force_refresh
            && self
                .char_materials
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(&char_id)
        {
            return;
        }
        {
            let mut loading = self
                .char_materials_loading
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if loading.as_deref() == Some(char_id.as_str()) {
                return;
            }
            *loading = Some(char_id.clone());
        }
        let cache_dir = self.paths.cache_dir.join("farming_catalog");
        let _ = std::fs::create_dir_all(&cache_dir);
        let core = Arc::clone(self);
        let _ = thread::Builder::new()
            .name(format!("kt-yatta-mat-{char_id}"))
            .spawn(move || {
                if let Ok(mats) = fetch_character_materials(&char_id, &cache_dir, force_refresh) {
                    core.char_materials
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(char_id.clone(), mats);
                }
                let mut loading = core
                    .char_materials_loading
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if loading.as_deref() == Some(char_id.as_str()) {
                    *loading = None;
                }
            });
    }

    fn resolve_waypoints_for_map(
        &self,
        map_id: i32,
        bundle: &MapPinBundle,
    ) -> Vec<WaypointEntry> {
        {
            let db = self.maps_db.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(meta) = db.maps.get(&map_id)
                && !meta.waypoints.is_empty()
            {
                return meta.waypoints.clone();
            }
        }
        let mm_path = self.paths.resolve_data_asset("multimap_v4.json");
        if mm_path.is_file()
            && let Ok(db) = load_multimap_db(&mm_path)
            && let Some(meta) = db.maps.get(&map_id)
            && !meta.waypoints.is_empty()
        {
            return meta.waypoints.clone();
        }
        let mut wp_cat_ids = HashSet::new();
        for cat in &bundle.categories {
            let n = cat.name.to_ascii_lowercase();
            if n.contains("teleport waypoint")
                || n.contains("statue of the seven")
                || n.contains("titik teleport")
            {
                wp_cat_ids.insert(cat.id);
            }
        }
        bundle
            .pins
            .iter()
            .filter(|p| wp_cat_ids.contains(&p.label_id))
            .map(|p| WaypointEntry {
                id: p.id.parse().unwrap_or(0),
                label_id: p.label_id,
                is_primary: true,
                x_pos: p.lng,
                y_pos: p.lat,
                area_id: 0,
                map_id,
                z_level: p.z_level,
                icon_sign: p.icon_sign,
                point_group: None,
            })
            .collect()
    }

    pub fn activate_character_farming(&self, char_name: &str, char_id: &str) -> Result<usize, String> {
        let prefs = self.prefs_snapshot();
        let map_id = prefs.selected_map_id;
        let bundle = self
            .current_bundle(map_id, CatalogLang::En)
            .or_else(|| self.current_bundle(map_id, prefs.catalog_lang))
            .ok_or_else(|| "Katalog pin map belum dimuat.".to_owned())?;
        let mats = self
            .char_materials
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(char_id)
            .cloned()
            .ok_or_else(|| "Data material karakter masih dimuat.".to_owned())?;

        let ids = match_farming_categories(
            &mats,
            &bundle.categories,
            prefs.farm_include_specialty,
            prefs.farm_include_mob,
            prefs.farm_include_boss,
        );
        if ids.is_empty() {
            return Err(format!(
                "Tidak ada kategori cocok untuk {char_name} di map saat ini (coba pindah ke Teyvat)."
            ));
        }
        let count = ids.len();
        self.progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_categories(map_id, ids);

        let route_cat_ids: HashSet<i32> = match_farming_categories(
            &mats,
            &bundle.categories,
            prefs.farm_include_specialty,
            prefs.farm_include_mob,
            false,
        )
        .into_iter()
        .collect();
        let route_pins: Vec<&kt_net::public_pins::PublicPin> = bundle
            .pins
            .iter()
            .filter(|p| route_cat_ids.contains(&p.label_id))
            .collect();
        let waypoints = self.resolve_waypoints_for_map(map_id, &bundle);
        let player_pos = {
            let t = self.telemetry.lock().unwrap_or_else(|e| e.into_inner());
            if t.map_id == map_id {
                t.world_x.zip(t.world_y)
            } else {
                None
            }
        };
        let built_route = FarmingRoute::build(
            char_name.to_owned(),
            map_id,
            &route_pins,
            &waypoints,
            player_pos,
        );
        let msg = if let Some(ref r) = built_route {
            format!(
                "Rute Farming {char_name}: {} titik · {} klaster Teleport (Alt+[/] pindah klaster)",
                r.total_stops(),
                r.clusters.len()
            )
        } else {
            format!("Mode Farming {char_name}: {count} kategori aktif di Map & Minimap")
        };
        *self
            .farming_route
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = built_route;
        self.bump_mark_gen();
        self.set_last_action(msg.clone());
        self.toast
            .show_toast(&msg, "", ToastKind::Success, 2400, None);
        Ok(count)
    }

    pub fn clear_farming_route(&self) {
        *self
            .farming_route
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        self.bump_mark_gen();
        self.set_last_action("Farming route cleared".to_owned());
    }

    pub fn reset_farming_route(&self) {
        let mut g = self
            .farming_route
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(ref mut r) = *g {
            r.reset_progress();
            let msg = format!("Farming route {} reset (0/{})", r.char_name, r.total_stops());
            drop(g);
            self.bump_mark_gen();
            self.set_last_action(msg.clone());
            self.toast
                .show_toast(&msg, "", ToastKind::Info, 1800, None);
        }
    }

    pub fn step_farming_cluster(&self, delta: isize) {
        let mut g = self
            .farming_route
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(ref mut r) = *g else {
            return;
        };
        if let Some((cur, total)) = r.step_cluster(delta) {
            let rem = r
                .active_cluster_ref()
                .map_or(0, |c| c.remaining_count());
            let msg = format!(
                "Route {}: Teleport {cur}/{total} ({rem} stops left)",
                r.char_name
            );
            drop(g);
            self.bump_mark_gen();
            self.audio.play_info();
            self.set_last_action(msg.clone());
            self.toast
                .show_toast(&msg, "", ToastKind::Info, 1700, None);
        }
    }

    pub fn auto_advance_farming_route(&self, map_id: i32, wx: f64, wy: f64, is_ug: bool) {
        let mut g = self
            .farming_route
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(ref mut r) = *g else {
            return;
        };
        if r.map_id != map_id {
            return;
        }
        if let Some((_pin_id, stop_no, switched)) = r.try_auto_advance(wx, wy, is_ug, 14.0) {
            let done = r.done_stops();
            let total = r.total_stops();
            let msg = if switched {
                format!(
                    "Cluster complete! Next Teleport {}/{} ({done}/{total})",
                    r.active_cluster + 1,
                    r.clusters.len()
                )
            } else {
                format!("Stop #{stop_no} collected ({done}/{total})")
            };
            drop(g);
            self.bump_mark_gen();
            self.audio.play_success();
            self.set_last_action(msg.clone());
            self.toast
                .show_toast(&msg, "", ToastKind::Success, 1500, None);
        }
    }

    pub fn switch_mode(self: &Arc<Self>, mode: HoyolabMode) {
        let (selected_map, lang, already_logged_in) = {
            let mut p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            p.prefs.mode = mode;
            p.save();
            (
                p.prefs.selected_map_id,
                p.prefs.catalog_lang,
                p.prefs.hoyolab_logged_in,
            )
        };
        self.bump_mark_gen();
        if self.current_bundle(selected_map, lang).is_none() {
            self.request_load_public_map(selected_map, lang, false);
        }
        if mode == HoyolabMode::Local {
            self.send_webview_cmd(WebViewCommand::Close);
        } else if !already_logged_in {
            self.send_webview_cmd(WebViewCommand::OpenHoyolabLogin(selected_map));
        }
        self.set_last_action(format!("Mode: {}", mode.label_for(lang)));
    }

    pub fn sign_out_hoyolab(&self) {
        self.send_webview_cmd(WebViewCommand::Close);
        self.hoyolab_account_marks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        {
            let mut p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            p.prefs.hoyolab_logged_in = false;
            p.prefs.hoyolab_account_name.clear();
            p.prefs.hoyolab_account_avatar.clear();
            p.prefs.hoyolab_account_marks.clear();
            p.save();
        }
        {
            let mut t = self.telemetry.lock().unwrap_or_else(|e| e.into_inner());
            t.hoyolab_logged_in = false;
            t.hoyolab_account_name.clear();
            t.hoyolab_account_avatar.clear();
            t.hoyolab_synced_marks = 0;
            t.hoyolab_syncing = false;
        }
        let profile_dir = self.paths.cache_dir.join("webview2_profile");
        let _ = std::fs::remove_dir_all(&profile_dir);
        self.bump_mark_gen();
        self.set_last_action("Signed out of HoYoLAB".to_owned());
        if let Some(ctx) = self
            .egui_ctx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            ctx.request_repaint();
        }
    }

    pub fn set_hoyolab_syncing(&self, syncing: bool) {
        self.telemetry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .hoyolab_syncing = syncing;
        if let Some(ctx) = self
            .egui_ctx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            ctx.request_repaint();
        }
    }

    pub fn send_webview_cmd(&self, cmd: WebViewCommand) {
        if let Some(tx) = self
            .webview_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            let _ = tx.send(cmd);
        }
    }

    pub fn on_hoyolab_sync_marks(
        &self,
        map_id: i32,
        logged_in: bool,
        account_name: String,
        account_avatar: String,
        marks: HashSet<String>,
    ) {
        let (total_count, changed) = {
            let mut acct = self
                .hoyolab_account_marks
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let entry = acct.entry(map_id).or_default();
            let before = entry.len();
            entry.extend(marks.iter().cloned());
            let changed = before != entry.len();
            (acct.values().map(HashSet::len).sum::<usize>(), changed)
        };
        {
            let mut p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            let mut dirty = false;
            if logged_in && !p.prefs.hoyolab_logged_in {
                p.prefs.hoyolab_logged_in = true;
                dirty = true;
            }
            if !account_name.is_empty() && p.prefs.hoyolab_account_name != account_name {
                p.prefs.hoyolab_account_name = account_name.clone();
                dirty = true;
            }
            if !account_avatar.is_empty() && p.prefs.hoyolab_account_avatar != account_avatar {
                p.prefs.hoyolab_account_avatar = account_avatar.clone();
                dirty = true;
            }
            let saved_set = p.prefs.hoyolab_account_marks.entry(map_id).or_default();
            let before = saved_set.len();
            for id in &marks {
                saved_set.insert(id.clone());
            }
            if saved_set.len() != before {
                dirty = true;
            }
            if dirty {
                p.save();
            }
        }
        if changed {
            self.bump_mark_gen();
        }
        {
            let mut t = self.telemetry.lock().unwrap_or_else(|e| e.into_inner());
            if logged_in {
                t.hoyolab_logged_in = true;
            }
            if !account_name.is_empty() {
                t.hoyolab_account_name = account_name;
            }
            if !account_avatar.is_empty() {
                t.hoyolab_account_avatar = account_avatar;
            }
            t.hoyolab_synced_marks = total_count;
            t.hoyolab_syncing = false;
        }
        if let Some(ctx) = self
            .egui_ctx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            ctx.request_repaint();
        }
    }

    pub fn account_marks_for_map(&self, map_id: i32) -> Option<HashSet<String>> {
        self.hoyolab_account_marks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&map_id)
            .cloned()
    }

    pub fn active_pins_for_map(&self, map_id: i32) -> Arc<Vec<RadarPin>> {
        let (lang, mode, progress_rev) = {
            let p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            (p.prefs.catalog_lang, p.prefs.mode, p.rev)
        };
        let Some(bundle) = self.current_bundle(map_id, lang) else {
            return Arc::clone(&EMPTY_PINS);
        };
        let mark_gen = self.mark_generation();
        let bundle_ref = Arc::downgrade(&bundle);
        if let Some(ref cached) = *self
            .active_pins_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            && cached.map_id == map_id
            && cached.lang == lang
            && cached.mode == mode
            && cached.progress_rev == progress_rev
            && cached.mark_gen == mark_gen
            && cached.bundle.ptr_eq(&bundle_ref)
        {
            return Arc::clone(&cached.pins);
        }

        let (enabled_cats, local_marks) = {
            let p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            let Some(cats) = p.prefs.enabled_categories.get(&map_id) else {
                return Arc::clone(&EMPTY_PINS);
            };
            if cats.is_empty() {
                return Arc::clone(&EMPTY_PINS);
            }
            (cats.clone(), p.prefs.marked_pins.get(&map_id).cloned())
        };
        let acct_marks = if mode == HoyolabMode::LoginSync {
            self.account_marks_for_map(map_id)
        } else {
            None
        };

        let route_sets: Option<(HashSet<String>, HashSet<String>)> = {
            let g = self
                .farming_route
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            match g.as_ref() {
                Some(r) if r.map_id == map_id => {
                    let mut all_ids = HashSet::new();
                    let mut done_ids = HashSet::new();
                    for c in &r.clusters {
                        for s in &c.stops {
                            all_ids.insert(s.pin_id.clone());
                            if s.done {
                                done_ids.insert(s.pin_id.clone());
                            }
                        }
                    }
                    Some((all_ids, done_ids))
                }
                _ => None,
            }
        };

        let collectibles: HashSet<_> = bundle.categories.iter()
            .filter(|c| enabled_cats.contains(&c.id) && is_oculus_category(&c.name))
            .map(|c| c.id)
            .collect();
        let icons: HashMap<i32, Arc<str>> = bundle
            .categories
            .iter()
            .filter(|c| enabled_cats.contains(&c.id) && !c.icon_url.is_empty())
            .map(|c| (c.id, Arc::from(c.icon_url.as_str())))
            .collect();
        let mut out = Vec::new();
        for p in &bundle.pins {
            if !enabled_cats.contains(&p.label_id) {
                continue;
            }
            if let Some((ref all_ids, ref done_ids)) = route_sets
                && all_ids.contains(&p.id)
            {
                if done_ids.contains(&p.id) {
                    continue;
                }
            } else if local_marks.as_ref().is_some_and(|m| m.contains(&p.id))
                || acct_marks.as_ref().is_some_and(|m| m.contains(&p.id))
            {
                continue;
            }
            out.push(RadarPin {
                id: p.id.clone(),
                lat: p.lat,
                lng: p.lng,
                label_id: p.label_id,
                icon_url: icons.get(&p.label_id).cloned(),
                floor_id: p.floor_id.clone(),
                marked: false,
                is_oculus: collectibles.contains(&p.label_id),
                is_underground: p.is_underground,
                icon_sign: p.icon_sign,
                z_level: p.z_level,
            });
        }
        let arc = Arc::new(out);
        *self
            .active_pins_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(ActivePinsCache {
            map_id,
            lang,
            mode,
            progress_rev,
            mark_gen,
            bundle: bundle_ref,
            pins: Arc::clone(&arc),
        });
        arc
    }

    pub fn active_guide_card(&self) -> Option<MMapPinGuideCard> {
        self.active_guide
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(ActivePinGuide::to_card)
    }

    pub fn build_guide_only_scene(&self, game_rect: RectI32, map_id: i32) -> Option<MMapGuideScene> {
        let card = self.active_guide_card()?;
        Some(MMapGuideScene {
            mode: MMapOverlayMode::Full,
            game_rect,
            map_id,
            stage: MMapGuideStage::PinGuide,
            accent: [173, 134, 255, 235],
            paths: Vec::new(),
            pins: Vec::new(),
            focus_box: None,
            focus_label: String::new(),
            arrow: None,
            teleport: None,
            banner: None,
            pin_guide: Some(card),
        })
    }

    pub fn build_mmap_scene(
        &self,
        game_rect: RectI32,
        view: ViewTransform,
        drag_opacity: f32,
    ) -> Option<Arc<MMapGuideScene>> {
        let prefs = self.runtime_prefs();
        let pins = prefs
            .mmap_pins_enabled
            .then(|| self.active_pins_for_map(view.map_id));
        let Some(pins) = pins.filter(|pins| !pins.is_empty()) else {
            *self
                .last_mmap_hits
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;
            return self
                .build_guide_only_scene(game_rect, view.map_id)
                .map(Arc::new);
        };
        let guide_card = self.active_guide_card();
        let (w, h) = (f64::from(game_rect.width), f64::from(game_rect.height));
        if w < 320.0 || h < 240.0 || !(view.scale.is_finite() && view.scale > 0.0) {
            *self
                .last_mmap_hits
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;
            return None;
        }

        let (player_ug, player) = {
            let t = self.telemetry.lock().unwrap_or_else(|e| e.into_inner());
            (t.is_underground, PlayerPosition::from_live(&t).filter(|_| t.map_id == view.map_id))
        };

        if let Some(last) = self
            .last_mmap_hits
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            && last.prefs == prefs
            && last.view == view
            && last.scene.game_rect == game_rect
            && last.player_ug == player_ug
            && last.player == player
            && last.drag_opacity == drag_opacity
            && Arc::ptr_eq(&last.pins, &pins)
            && last.scene.pin_guide == guide_card
        {
            return Some(Arc::clone(&last.scene));
        }

        let ui_s = (game_rect.height as f32 / 1440.0).clamp(0.65, 1.8);
        let scale_1440 = view.scale
            * kt_core::ui_layout::ui_scale_1440(game_rect.width as usize, game_rect.height as usize)
            / map_scale_multiplier(view.map_id).max(1e-6);
        let zoom_t = ((scale_1440 - 0.45) / 1.35).clamp(0.0, 1.0) as f32;
        let base_scale = (1.18 - 0.34 * zoom_t) * ui_s * prefs.mmap_icon_scale.clamp(0.5, 2.0);

        let margin_x = 28.0 * f64::from(ui_s);
        let margin_top = 24.0 * f64::from(ui_s);
        let margin_bot = 48.0 * f64::from(ui_s);

        let target = player.and_then(|pos| pos.ring(&pins, prefs.hide_off_floor));
        let floor = player.and_then(|pos| pos.floor).map(|id| id.to_string());
        let mut visible: Vec<(usize, f32, f32, bool)> = Vec::new();
        for (idx, pin) in pins.iter().enumerate() {
            if pin.marked {
                continue;
            }
            let same_floor = is_pin_same_floor(pin, player_ug, floor.as_deref());
            if prefs.hide_off_floor && !same_floor {
                continue;
            }
            let (sx, sy) = view.world_to_screen(pin.lng, pin.lat);
            if !sx.is_finite() || !sy.is_finite() {
                continue;
            }
            if sx < -margin_x || sx > w + margin_x || sy < -margin_top || sy > h + margin_bot {
                continue;
            }
            visible.push((idx, sx.round() as f32, sy.round() as f32, same_floor));
        }

        if visible.is_empty() && guide_card.is_none() {
            *self.last_mmap_hits.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return None;
        }
        visible.sort_by(|a, b| {
            let highlighted = |idx| target.is_some_and(|(i, _)| i == idx);
            highlighted(a.0).cmp(&highlighted(b.0))
                .then_with(|| a.3.cmp(&b.3))
                .then_with(|| a.2.total_cmp(&b.2))
                .then_with(|| a.1.total_cmp(&b.1))
        });

        let declutter = visible.len() > 450;
        let cell_px = (14.0 * ui_s).max(8.0);
        let mut occupied: HashSet<(i32, i32)> = HashSet::with_capacity(if declutter {
            visible.len().min(8192)
        } else {
            0
        });
        let mut markers = Vec::with_capacity(visible.len().min(600));
        let mut hits = Vec::with_capacity(visible.len().min(600));
        let master_alpha = prefs.overlay_opacity.clamp(0.35, 1.0) * drag_opacity.clamp(0.35, 1.0);

        let route_snapshot = self
            .farming_route
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .filter(|r| r.map_id == view.map_id);
        let next_route_pin_id = route_snapshot
            .as_ref()
            .and_then(|r| r.next_undone_in_active().map(|(_, s)| s.pin_id.as_str()));
        let mut numbers = HashMap::new();

        let mut route_paths: Vec<MMapPath> = Vec::new();
        let mut teleport_marker: Option<MMapTeleportMarker> = None;
        if let Some(ref route) = route_snapshot {
            for (ci, cluster) in route.clusters.iter().enumerate() {
                let emphasized = ci == route.active_cluster;
                let mut pts = Vec::with_capacity(cluster.stops.len() + 1);
                let mut done = Vec::with_capacity(cluster.stops.len() + 1);
                let (ax, ay) = view.world_to_screen(cluster.anchor_x, cluster.anchor_y);
                if ax.is_finite() && ay.is_finite() {
                    pts.push([ax.round() as f32, ay.round() as f32]);
                    done.push(true);
                }
                let mut any_on_screen = ax >= -margin_x
                    && ax <= w + margin_x
                    && ay >= -margin_top
                    && ay <= h + margin_bot;
                for (i, s) in cluster.stops.iter().enumerate() {
                    if emphasized {
                        numbers.entry(s.pin_id.as_str()).or_insert((i + 1) as u16);
                    }
                    let (sx, sy) = view.world_to_screen(s.lng, s.lat);
                    if !sx.is_finite() || !sy.is_finite() {
                        continue;
                    }
                    if sx >= -margin_x && sx <= w + margin_x && sy >= -margin_top && sy <= h + margin_bot {
                        any_on_screen = true;
                    }
                    pts.push([sx.round() as f32, sy.round() as f32]);
                    done.push(s.done);
                }
                if any_on_screen && pts.len() >= 2 {
                    let col = if emphasized {
                        [201, 175, 255, 240]
                    } else {
                        [154, 130, 204, 125]
                    };
                    route_paths.push(MMapPath {
                        points: pts,
                        edges: Vec::new(),
                        done,
                        color: col,
                        emphasized,
                    });
                }
                if emphasized
                    && ax.is_finite()
                    && ay.is_finite()
                    && ax >= 0.0
                    && ax <= w
                    && ay >= 0.0
                    && ay <= h
                {
                    let rem = cluster.remaining_count();
                    teleport_marker = Some(MMapTeleportMarker {
                        x: ax.round() as f32,
                        y: ay.round() as f32,
                        title: cluster.anchor_name.clone(),
                        subtitle: format!("{} · {} titik tersisa", route.char_name, rem),
                        warn: cluster
                            .anchor_underground
                            .then(|| "Bawah Tanah".to_owned()),
                    });
                }
            }
        }

        for (idx, sx, sy, same_floor) in visible {
            let pin = &pins[idx];
            let oculus = target.filter(|(i, _)| *i == idx).map(|(_, ring)| ring);
            if declutter && oculus.is_none() {
                let cell = ((sx / cell_px).floor() as i32, (sy / cell_px).floor() as i32);
                if !occupied.insert(cell) {
                    continue;
                }
            }
            let eff_sign = if pin.icon_sign != 0 {
                pin.icon_sign
            } else if pin.is_underground && pin.z_level == 0 {
                1
            } else {
                0
            };
            hits.push((idx, sx, sy - 18.0 * base_scale));
            let floor_alpha = if same_floor { 1.0 } else { 0.40 };
            let route_index = numbers.get(pin.id.as_str()).copied();
            let is_next = next_route_pin_id == Some(pin.id.as_str());
            markers.push(MMapPinMarker {
                x: sx,
                y: sy,
                label_id: pin.label_id,
                icon_url: pin.icon_url.clone(),
                icon_sign: eff_sign,
                z_level: pin.z_level,
                is_selected: is_next,
                oculus,
                is_locked: false,
                scale: if is_next { base_scale * 1.12 } else { base_scale },
                opacity: (floor_alpha * master_alpha).clamp(0.18, 1.0),
                route_index,
            });
        }

        self.telemetry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .visible_mmap_pins = markers.len();
        let scene = Arc::new(MMapGuideScene {
            mode: MMapOverlayMode::Full,
            game_rect,
            map_id: view.map_id,
            stage: if route_paths.is_empty() {
                MMapGuideStage::Pins
            } else {
                MMapGuideStage::Route
            },
            accent: [208, 190, 255, 236],
            paths: route_paths,
            pins: markers,
            focus_box: None,
            focus_label: String::new(),
            arrow: None,
            teleport: teleport_marker,
            banner: None,
            pin_guide: guide_card,
        });
        let bundle = self.current_bundle(view.map_id, prefs.catalog_lang);
        *self
            .last_mmap_hits
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(MMapHitSnapshot {
            view,
            prefs,
            drag_opacity,
            player_ug,
            player,
            pins,
            scene: Arc::clone(&scene),
            hits,
            bundle,
        });
        Some(scene)
    }

    pub fn push_minimap_frame(
        &self,
        game_rect: RectI32,
        map_id: i32,
        world_x: f64,
        world_y: f64,
        is_underground: bool,
        floor_id: Option<i32>,
        floor_short: String,
        mut spec: DirectMinimapSpec,
    ) {
        let prefs = self.runtime_prefs();
        if !prefs.minimap_pins_enabled {
            self.hide_minimap();
            return;
        }
        let pins = self.active_pins_for_map(map_id);
        spec.oculus = PlayerPosition {
            x: world_x, y: world_y, underground: is_underground, floor: floor_id,
        }.ring(&pins, spec.hide_off_floor);
        let (route_legs, target_hint) = self.minimap_route(map_id);
        if let Ok(guard) = self.minimap_overlay.lock()
            && let Some(ref ctrl) = *guard
        {
            ctrl.set_layout_params(None, 0.0, f64::from(prefs.overlay_opacity));
            ctrl.update(RadarScene {
                game_rect,
                map_id,
                world_x,
                world_y,
                vx: 0.0,
                vy: 0.0,
                body_heading: None,
                camera_heading: None,
                is_underground,
                group_id: None,
                floor_id,
                floor_short,
                pins,
                excluded_ids: Arc::clone(&EMPTY_EXCLUSIONS),
                target: target_hint,
                route_anchor: None,
                route_legs,
                capture_visible: true,
                edit_hint: String::new(),
                minimap_overlay: Some(spec),
            });
        }
    }

    fn minimap_route(&self, map_id: i32) -> (Arc<Vec<RadarRouteLeg>>, Option<RadarTargetHint>) {
        let generation = self.mark_generation();
        let mut cache = self
            .minimap_route_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(route) = cache.as_ref()
            && route.map_id == map_id
            && route.generation == generation
        {
            return (Arc::clone(&route.legs), route.target.clone());
        }
        let (legs, target) = {
            let g = self
                .farming_route
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(ref r) = *g
                && r.map_id == map_id
                && let Some(cluster) = r.active_cluster_ref()
            {
                let mut legs = Vec::with_capacity(cluster.stops.len());
                let mut prev_x = cluster.anchor_x;
                let mut prev_y = cluster.anchor_y;
                for (idx, s) in cluster.stops.iter().enumerate() {
                    legs.push(RadarRouteLeg {
                        from_lat: prev_y,
                        from_lng: prev_x,
                        to_lat: s.lat,
                        to_lng: s.lng,
                        done: s.done,
                        step_index: idx,
                        color: [201, 175, 255, 232],
                        emphasized: true,
                    });
                    prev_x = s.lng;
                    prev_y = s.lat;
                }
                let tgt = r.next_undone_in_active().map(|(_, s)| RadarTargetHint {
                    id: s.pin_id.clone(),
                    lat: s.lat,
                    lng: s.lng,
                    is_locked: false,
                    is_underground: s.is_underground,
                    floor_id: None,
                    is_route_stop: true,
                    accent: Some([201, 175, 255, 240]),
                });
                (Arc::new(legs), tgt)
            } else {
                (Arc::new(Vec::new()), None)
            }
        };
        *cache = Some(MinimapRoute {
            map_id,
            generation,
            legs: Arc::clone(&legs),
            target: target.clone(),
        });
        (legs, target)
    }

    pub fn hide_minimap(&self) {
        if let Ok(guard) = self.minimap_overlay.lock()
            && let Some(ref ctrl) = *guard
        {
            ctrl.hide();
        }
    }

    pub fn toggle_mmap_pins(&self) {
        let enabled = {
            let mut p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            p.prefs.mmap_pins_enabled = !p.prefs.mmap_pins_enabled;
            p.save();
            p.prefs.mmap_pins_enabled
        };
        if !enabled && self.active_guide_card().is_none() {
            self.mmap_overlay.hide();
        }
        let msg = if enabled {
            "Overlay Map (M): ON"
        } else {
            "Overlay Map (M): OFF"
        };
        self.set_last_action(msg.to_owned());
        self.toast
            .show_toast(msg, "", ToastKind::Info, 1500, None);
    }

    pub fn toggle_minimap_pins(&self) {
        let enabled = {
            let mut p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            p.prefs.minimap_pins_enabled = !p.prefs.minimap_pins_enabled;
            p.save();
            p.prefs.minimap_pins_enabled
        };
        if !enabled {
            self.hide_minimap();
        }
        let msg = if enabled {
            "Overlay Minimap: ON"
        } else {
            "Overlay Minimap: OFF"
        };
        self.set_last_action(msg.to_owned());
        self.toast
            .show_toast(msg, "", ToastKind::Info, 1500, None);
    }

    pub fn toggle_nearest_pin_guide(self: &Arc<Self>) {
        if self
            .active_guide
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .is_some()
        {
            self.set_last_action("Guide Card ditutup".to_owned());
            return;
        }
        let (map_id, player) = {
            let t = self.telemetry.lock().unwrap_or_else(|e| e.into_inner());
            let Some(player) = PlayerPosition::from_live(&t) else {
                self.toast.show_toast(
                    "Posisi belum terkunci",
                    "Buka Map (M) sebentar untuk sinkronisasi",
                    ToastKind::Warning,
                    1800,
                    None,
                );
                return;
            };
            (t.map_id, player)
        };
        let pins = self.active_pins_for_map(map_id);
        let best = player.nearest(&pins, self.runtime_prefs().hide_off_floor, GUIDE_RANGE, false)
            .map(|(i, distance)| (&pins[i], distance));

        let Some((pin, _)) = best else {
            self.toast.show_toast(
                "Tidak ada pin aktif dalam radius 120m",
                "Aktifkan kategori pin atau Shift+Klik Kiri di Map (M)",
                ToastKind::Warning,
                1800,
                None,
            );
            return;
        };
        let prefs = self.prefs_snapshot();
        let title = self
            .current_bundle(map_id, prefs.catalog_lang)
            .and_then(|b| {
                b.categories
                    .iter()
                    .find(|c| c.id == pin.label_id)
                    .map(|c| c.name.clone())
            })
            .unwrap_or_else(|| "Pin HoYoLAB".to_owned());
        self.open_pin_guide(map_id, pin.id.clone(), title);
    }

    fn cursor_hit(&self) -> Option<(i32, Option<(String, String)>)> {
        let (cx, cy) = WindowFinder::cursor_screen_pos()?;
        let guard = self
            .last_mmap_hits
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let snap = guard.as_ref()?;
        Some((snap.view.map_id, snap.nearest(cx, cy)))
    }

    pub fn open_pin_guide_at_cursor(self: &Arc<Self>) {
        let Some((map_id, hit)) = self.cursor_hit() else {
            return;
        };
        if let Some((id, title)) = hit {
            self.open_pin_guide(map_id, id, title);
        } else if self
            .active_guide
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .is_none()
        {
            self.toast.show_toast(
                "Arahkan kursor tepat ke ikon pin lalu Shift + Klik Kiri",
                "",
                ToastKind::Info,
                1500,
                None,
            );
        }
    }

    pub fn open_pin_guide(self: &Arc<Self>, map_id: i32, pin_id: String, title: String) {
        let lang = self.prefs_snapshot().catalog_lang;
        *self.active_guide.lock().unwrap_or_else(|e| e.into_inner()) = Some(ActivePinGuide {
            map_id,
            pin_id: pin_id.clone(),
            title: title.clone(),
            loading: true,
            info: None,
            tip_index: 0,
        });
        self.set_last_action(format!("Membuka Guide Pin #{pin_id}..."));
        let core = Arc::clone(self);
        let _ = thread::Builder::new()
            .name("kt-pin-guide".into())
            .spawn(move || {
                let res = fetch_pin_guide(map_id, &pin_id, &title, lang.api_code());
                let mut g = core.active_guide.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(active) = g.as_mut()
                    && active.pin_id == pin_id
                    && active.map_id == map_id
                {
                    active.loading = false;
                    if let Ok(info) = res {
                        active.info = Some(info);
                    }
                }
            });
    }

    pub fn next_pin_guide_tip(&self) {
        let mut g = self.active_guide.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(active) = g.as_mut()
            && let Some(ref info) = active.info
            && !info.tips.is_empty()
        {
            active.tip_index = (active.tip_index + 1) % info.tips.len();
        }
    }

    pub fn mark_nearest_pin(&self) {
        let (map_id, player) = {
            let t = self.telemetry.lock().unwrap_or_else(|e| e.into_inner());
            let Some(player) = PlayerPosition::from_live(&t) else {
                self.toast.show_toast(
                    "Posisi belum terkunci",
                    "Buka Map (M) sebentar untuk sinkronisasi",
                    ToastKind::Warning,
                    1800,
                    None,
                );
                return;
            };
            (t.map_id, player)
        };
        let pins = self.active_pins_for_map(map_id);
        let best = player.nearest(&pins, self.runtime_prefs().hide_off_floor, MARK_RANGE, false)
            .map(|(i, distance)| (&pins[i], distance));

        let Some((pin, dist)) = best else {
            self.audio.play_warning();
            self.toast.show_toast(
                "Tidak ada pin aktif dalam radius 65m",
                "",
                ToastKind::Warning,
                1600,
                None,
            );
            return;
        };
        self.apply_mark_change(map_id, &pin.id, true);
        self.audio.play_success();
        let msg = format!("Ditandai: Pin #{} ({:.0}m)", pin.id, dist);
        self.set_last_action(msg.clone());
        self.toast
            .show_toast(&msg, "", ToastKind::Success, 1600, None);
    }

    pub fn undo_last_mark(&self) {
        {
            let mut g = self
                .farming_route
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(ref mut r) = *g
                && let Some(pin_id) = r.undo_last()
            {
                let msg = format!("Undo Farming Stop #{pin_id}");
                drop(g);
                self.bump_mark_gen();
                self.audio.play_info();
                self.set_last_action(msg.clone());
                self.toast
                    .show_toast(&msg, "", ToastKind::Info, 1500, None);
                return;
            }
        }
        let undone = self
            .progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .undo_last();
        let Some((map_id, pin_id, prev_marked)) = undone else {
            self.toast
                .show_toast("Tidak ada tanda untuk di-undo", "", ToastKind::Info, 1400, None);
            return;
        };
        self.sync_hoyolab_mark(map_id, &pin_id, prev_marked);
        self.audio.play_info();
        let msg = format!("Undo Pin #{pin_id}");
        self.set_last_action(msg.clone());
        self.toast
            .show_toast(&msg, "", ToastKind::Info, 1500, None);
    }

    pub fn mark_pin_at_cursor(&self) {
        let Some((map_id, Some((id, title)))) = self.cursor_hit() else {
            return;
        };
        self.apply_mark_change(map_id, &id, true);
        self.audio.play_success();
        let msg = format!("Ditandai: {title} (#{id})");
        self.set_last_action(msg.clone());
        self.toast
            .show_toast(&msg, "", ToastKind::Success, 1600, None);
    }

    fn apply_mark_change(&self, map_id: i32, pin_id: &str, marked: bool) {
        if marked {
            let mut g = self
                .farming_route
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(ref mut r) = *g
                && r.map_id == map_id
                && r.mark_pin_done(pin_id).is_some()
            {
                drop(g);
                self.bump_mark_gen();
                return;
            }
        }
        self.progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_marked(map_id, pin_id, marked);
        self.sync_hoyolab_mark(map_id, pin_id, marked);
    }

    fn sync_hoyolab_mark(&self, map_id: i32, pin_id: &str, marked: bool) {
        {
            let mut p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            if p.prefs.mode != HoyolabMode::LoginSync {
                self.bump_mark_gen();
                return;
            }
            if p.prefs.hoyolab_logged_in {
                let entry = p.prefs.hoyolab_account_marks.entry(map_id).or_default();
                if marked {
                    entry.insert(pin_id.to_owned());
                } else {
                    entry.remove(pin_id);
                }
                p.save();
            }
        }
        let total_count = {
            let mut acct = self
                .hoyolab_account_marks
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let entry = acct.entry(map_id).or_default();
            if marked {
                entry.insert(pin_id.to_owned());
            } else {
                entry.remove(pin_id);
            }
            acct.values().map(HashSet::len).sum::<usize>()
        };
        self.bump_mark_gen();
        self.telemetry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .hoyolab_synced_marks = total_count;
        self.send_webview_cmd(WebViewCommand::SyncMark {
            map_id,
            pin_id: pin_id.to_owned(),
            marked,
        });
    }

    pub fn set_last_action(&self, msg: String) {
        self.telemetry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_action_msg = msg;
    }

    pub fn backup_default_path(&self) -> PathBuf {
        self.paths
            .cache_dir
            .join("overlay_state")
            .join("kompasteyvat_backup.json")
    }

    pub fn shutdown_overlays(&self) {
        self.mmap_overlay.close();
        if let Ok(mut g) = self.minimap_overlay.lock()
            && let Some(ctrl) = g.take()
        {
            ctrl.close();
        }
        self.toast.close();
        self.audio.close();
        if let Some(tx) = self
            .webview_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = tx.send(WebViewCommand::Close);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use kt_net::public_pins::PublicPin;

    pub(crate) fn fixture(count: usize) -> Arc<AppCore> {
        let mut paths = AppPaths::resolve_with(&Default::default());
        paths.cache_dir = std::env::temp_dir().join(format!(
            "kt-scenes-{}-{count}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let core = AppCore::offline(paths);
        let pins = (0..count)
            .map(|i| PublicPin {
                id: i.to_string(),
                map_id: 2,
                label_id: 1,
                lat: (i / 100 * 24) as f64,
                lng: (i % 100 * 24) as f64,
                floor_id: None,
                is_underground: false,
                icon_sign: 0,
                z_level: 0,
            })
            .collect();
        let category = kt_net::public_pins::PinCategory {
            id: 1,
            icon_url: "https://example.invalid/marker.png".into(),
            name: String::new(),
            group_name: String::new(),
            total_count: count,
        };
        let bundle = MapPinBundle {
            map_id: 2,
            pins,
            categories: vec![category],
        };
        core.public_bundles
            .lock()
            .unwrap()
            .insert((2, CatalogLang::En), Arc::new(bundle));
        core.progress.lock().unwrap().set_categories(2, [1]);
        core
    }

    pub(crate) fn cleanup(core: &AppCore) {
        core.shutdown_overlays();
        let root = &core.paths.cache_dir;
        std::fs::remove_file(root.join("overlay_state/progress.json")).unwrap();
        for dir in ["overlay_state", "public_icons", ""] {
            std::fs::remove_dir(root.join(dir)).unwrap();
        }
    }

    const RECT: RectI32 = RectI32 {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    const VIEW: ViewTransform = ViewTransform {
        map_id: 2,
        scale: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    #[test]
    fn oculus_collectibles_exclude_unrelated_plume_names() {
        for name in ["Anemoculus", "Cryoculus", "Lunoculus", "Crimson Agate",
                     "Lumenspar", "Plume of Purifying Light", "Spirit Carp"] {
            assert!(is_oculus_category(name), "{name}");
        }
        for name in ["Jadeplume Terrorshroom", "Ancient Scarlet-Plume Finch", "Chest"] {
            assert!(!is_oculus_category(name), "{name}");
        }
    }

    #[test]
    fn oculus_ring_and_shortcuts_agree_at_both_distance_limits() {
        let core = fixture(3);
        let mut pins = core.active_pins_for_map(2).as_ref().clone();
        let pos = PlayerPosition { x: 0.0, y: 0.0, underground: false, floor: None };
        pins[1].is_oculus = true;
        pins[2].is_oculus = true;
        pins[1].lng = 65.0;
        pins[2].lng = 120.0;
        assert_eq!(pos.ring(&pins, false), Some((1, OculusRing::MarkAndGuide)));
        for radius in [MARK_RANGE, GUIDE_RANGE] {
            assert_eq!(pos.nearest(&pins, false, radius, false), Some((1, 65.0)));
        }
        pins[1].marked = true;
        assert_eq!(pos.ring(&pins, false), Some((2, OculusRing::GuideOnly)));
        assert_eq!(pos.nearest(&pins, false, GUIDE_RANGE, false), Some((2, 120.0)));
        assert_eq!(pos.nearest(&pins, false, MARK_RANGE, false), Some((0, 0.0)));
        pins[2].lng = 120.01;
        assert_eq!(pos.ring(&pins, false), None);
        pins[2].lng = 12.0;
        pins[2].is_underground = true;
        pins[2].floor_id = Some("1".into());
        assert_eq!(pos.ring(&pins, true), None);
        assert_eq!(pos.nearest(&pins, true, GUIDE_RANGE, false), Some((0, 0.0)));
        cleanup(&core);
    }

    #[test]
    fn oculus_map_highlights_one_and_retargets_after_movement_and_marking() {
        let core = fixture(3);
        {
            let mut bundles = core.public_bundles.lock().unwrap();
            let bundle = Arc::make_mut(bundles.get_mut(&(2, CatalogLang::En)).unwrap());
            bundle.categories[0].name = "Spirit Carp".into();
        }
        let view = ViewTransform { tx: -100.0, ty: -200.0, ..VIEW };
        let ring = || {
            let scene = core.build_mmap_scene(RECT, view, 1.0).unwrap();
            scene.pins.iter().filter_map(|p| p.oculus.map(|r| (p.x, r))).collect::<Vec<_>>()
        };
        assert!(ring().is_empty());
        {
            let mut t = core.telemetry.lock().unwrap();
            t.map_id = 2;
            t.world_x = Some(0.0);
            t.world_y = Some(0.0);
        }
        assert_eq!(ring(), [(100.0, OculusRing::MarkAndGuide)]);
        core.telemetry.lock().unwrap().world_x = Some(48.0);
        assert_eq!(ring(), [(148.0, OculusRing::MarkAndGuide)]);
        core.apply_mark_change(2, "2", true);
        assert_eq!(ring(), [(124.0, OculusRing::MarkAndGuide)]);
        core.telemetry.lock().unwrap().world_x = Some(112.0);
        assert_eq!(ring(), [(124.0, OculusRing::GuideOnly)]);
        cleanup(&core);
    }

    #[test]
    fn map_workload() {
        let core = fixture(10000);
        for pan in [false, true] {
            for _ in 0..3 {
                let mut samples = Vec::with_capacity(201);
                for i in 0..201 {
                    let view = ViewTransform {
                        tx: if pan { (i % 100) as f64 } else { 0.0 },
                        ..VIEW
                    };
                    let start = std::time::Instant::now();
                    let scene = core.build_mmap_scene(RECT, view, 1.0).unwrap();
                    assert!(std::hint::black_box(scene.pins.len()) > 3000);
                    drop(scene);
                    if i != 0 {
                        samples.push(start.elapsed().as_nanos());
                    }
                }
                samples.sort_unstable();
                println!("pan={pan} ns median={} p95={}", samples[99], samples[189]);
            }
        }
        cleanup(&core);
    }

    #[test]
    fn guides_with_no_tips_fall_back_without_panicking() {
        let guide = ActivePinGuide {
            map_id: 2,
            pin_id: "42".into(),
            title: "Chest".into(),
            loading: false,
            tip_index: 0,
            info: Some(PinGuideInfo {
                map_id: 2,
                pin_id: "42".into(),
                title: "Chest".into(),
                tips: vec![],
            }),
        };
        assert!(!guide.to_card().body.is_empty());
    }

    #[test]
    fn local_edits_never_touch_account_marks() {
        let core = fixture(12);
        for id in ["1", "2", "3"] {
            core.apply_mark_change(2, id, true);
            assert!(
                core.account_marks_for_map(2)
                    .is_none_or(|set| set.is_empty())
            );
        }
        cleanup(&core);
    }

    #[test]
    fn reset_forgets_only_that_maps_undo_history() {
        let core = fixture(9);
        let mut p = core.progress.lock().unwrap();
        for map in [2, 7, 9, 34, 36] {
            p.set_marked(99, "keep", true);
            p.set_marked(map, "a", true);
            p.set_marked(map, "a", false);
            p.reset_map_progress(map);
            assert_eq!(p.undo_last(), Some((99, "keep".into(), false)));
            assert!(!p.is_marked(map, "a"));
        }
        drop(p);
        cleanup(&core);
    }

    #[test]
    fn cached_scene_matches_rebuild_across_changes() {
        let core = fixture(512);
        for i in 0..48 {
            let view = ViewTransform {
                tx: (i % 4 * 7) as f64,
                scale: 0.75 + (i % 3) as f64,
                ..VIEW
            };
            let rect = RectI32 { x: i * 2, ..RECT };
            let alpha = if i % 2 == 0 { 0.42 } else { 1.0 };
            let first = core.build_mmap_scene(rect, view, alpha).unwrap();
            let next = core.build_mmap_scene(rect, view, alpha).unwrap();
            assert!(Arc::ptr_eq(&first, &next));
            let click = |scene: &MMapGuideScene| {
                let m = &scene.pins[0];
                core.last_mmap_hits
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .nearest(rect.x + m.x as i32, (m.y - 18.0 * m.scale).round() as i32)
                    .unwrap()
                    .0
            };
            let id = click(&first);
            core.progress.lock().unwrap().set_marked(2, &id, true);
            let changed = core.build_mmap_scene(rect, view, alpha).unwrap();
            assert_ne!(click(&changed), id);
            core.last_mmap_hits.lock().unwrap().take();
            assert_eq!(changed, core.build_mmap_scene(rect, view, alpha).unwrap());
        }
        cleanup(&core);
    }

    #[test]
    fn route_redraws_only_after_world_or_progress_changes() {
        let core = fixture(16);
        let bundle = core.current_bundle(2, CatalogLang::En).unwrap();
        let pins: Vec<_> = bundle.pins.iter().collect();
        let route = FarmingRoute::build("Test".into(), 2, &pins, &[], None).unwrap();
        *core.farming_route.lock().unwrap() = Some(route);
        core.bump_mark_gen();
        for i in 0..pins.len() {
            let (before, target) = core.minimap_route(2);
            let target = target.unwrap();
            let scene = core.build_mmap_scene(RECT, VIEW, 1.0).unwrap();
            let marker = scene.pins.iter().find(|p| p.is_selected).unwrap();
            assert_eq!(marker.route_index, Some((i + 1) as u16));
            assert_eq!(before.iter().filter(|leg| leg.done).count(), i);
            for _ in 0..8 {
                assert!(Arc::ptr_eq(&before, &core.minimap_route(2).0));
            }
            core.apply_mark_change(2, &target.id, true);
            let (after, _) = core.minimap_route(2);
            assert!(!Arc::ptr_eq(&before, &after));
            assert!(
                !core
                    .active_pins_for_map(2)
                    .iter()
                    .any(|p| p.id == target.id)
            );
            assert!(core.minimap_route(7).0.is_empty());
        }
        assert!(core.minimap_route(2).1.is_none());
        cleanup(&core);
    }

    #[test]
    fn account_and_local_filters_track_marks_and_guide_changes() {
        let core = fixture(64);
        assert!(core.mmap_overlay.capture_visible());
        let pins = core.active_pins_for_map(2);
        assert!(Arc::ptr_eq(
            pins[0].icon_url.as_ref().unwrap(),
            pins[1].icon_url.as_ref().unwrap()
        ));
        let marks: HashSet<String> = (0..64).step_by(3).map(|i| i.to_string()).collect();
        core.on_hoyolab_sync_marks(2, true, "Test".into(), String::new(), marks.clone());
        let generation = core.mark_generation();
        for _ in 0..8 {
            core.on_hoyolab_sync_marks(2, true, "Test".into(), String::new(), marks.clone());
            assert_eq!(core.mark_generation(), generation);
        }
        for mode in [
            HoyolabMode::Local,
            HoyolabMode::LoginSync,
            HoyolabMode::Local,
        ] {
            {
                let mut p = core.progress.lock().unwrap();
                p.prefs.mode = mode;
                p.save();
            }
            let first = core.build_mmap_scene(RECT, VIEW, 1.0).unwrap();
            assert_eq!(
                first.pins.len(),
                if mode == HoyolabMode::Local {
                    64
                } else {
                    64 - marks.len()
                }
            );
            for loading in [true, false] {
                *core.active_guide.lock().unwrap() = Some(ActivePinGuide {
                    map_id: 2,
                    pin_id: "1".into(),
                    title: "Guide".into(),
                    loading,
                    info: None,
                    tip_index: 0,
                });
                let shown = core.build_mmap_scene(RECT, VIEW, 1.0).unwrap();
                assert_eq!(
                    shown
                        .pin_guide
                        .as_ref()
                        .unwrap()
                        .body
                        .starts_with("Loading"),
                    loading
                );
                assert_eq!(first.pins, shown.pins);
            }
            core.active_guide.lock().unwrap().take();
            assert_eq!(first, core.build_mmap_scene(RECT, VIEW, 1.0).unwrap());
        }
        cleanup(&core);
    }

    #[test]
    fn tray_quit_is_terminal_even_after_repeated_show_requests() {
        let core = fixture(13);
        for seq in 0..64u32 {
            core.quit_requested.store(false, Ordering::Release);
            core.show_window_requested.store(false, Ordering::Release);
            let mut quit = false;
            for bit in 0..6 {
                if seq & (1 << bit) == 0 {
                    core.request_ui(false);
                    assert!(core.show_window_requested.swap(false, Ordering::AcqRel));
                } else {
                    quit = true;
                    core.request_quit();
                }
                assert_eq!(core.quit_requested.load(Ordering::Acquire), quit);
            }
        }
        cleanup(&core);
    }
}
