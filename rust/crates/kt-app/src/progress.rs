use kt_core::atomic_io;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum HoyolabMode {
    #[default]
    Local,
    LoginSync,
}

impl HoyolabMode {
    pub const fn label(self) -> &'static str {
        self.label_for(CatalogLang::En)
    }

    pub const fn label_for(self, lang: CatalogLang) -> &'static str {
        match (self, lang) {
            (Self::Local, CatalogLang::En) => "HoYoLAB Local (No Sign-In)",
            (Self::LoginSync, CatalogLang::En) => "HoYoLAB Account (Synced)",
            (Self::Local, CatalogLang::Id) => "HoYoLAB Lokal (Tanpa Login)",
            (Self::LoginSync, CatalogLang::Id) => "HoYoLAB Login (Sinkron Akun)",
        }
    }

    pub fn hoyolab_url(map_id: i32) -> String {
        format!("https://act.hoyolab.com/ys/app/interactive-map/index.html#/map/{map_id}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum CatalogLang {
    #[default]
    En,
    Id,
}

impl CatalogLang {
    pub const fn api_code(self) -> &'static str {
        match self {
            Self::En => "en-us",
            Self::Id => "id-id",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::En => "EN",
            Self::Id => "ID",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayPrefs {
    pub mode: HoyolabMode,
    pub catalog_lang: CatalogLang,
    pub selected_map_id: i32,
    pub mmap_pins_enabled: bool,
    pub minimap_pins_enabled: bool,
    pub mmap_icon_scale: f32,
    pub minimap_icon_scale: f32,
    pub overlay_opacity: f32,
    pub hide_off_floor: bool,
    pub fast_drag_fade: bool,
    pub minimize_to_tray: bool,
    pub farm_include_specialty: bool,
    pub farm_include_mob: bool,
    pub farm_include_boss: bool,
    pub favorite_categories: BTreeMap<i32, BTreeSet<i32>>,
    pub enabled_categories: BTreeMap<i32, BTreeSet<i32>>,
    pub marked_pins: BTreeMap<i32, BTreeSet<String>>,
    pub hoyolab_logged_in: bool,
    pub hoyolab_account_name: String,
    pub hoyolab_account_avatar: String,
    pub hoyolab_account_marks: BTreeMap<i32, BTreeSet<String>>,
}

impl Default for OverlayPrefs {
    fn default() -> Self {
        Self {
            mode: HoyolabMode::Local,
            catalog_lang: CatalogLang::En,
            selected_map_id: 2,
            mmap_pins_enabled: true,
            minimap_pins_enabled: true,
            mmap_icon_scale: 1.0,
            minimap_icon_scale: 1.0,
            overlay_opacity: 0.96,
            hide_off_floor: false,
            fast_drag_fade: true,
            minimize_to_tray: true,
            farm_include_specialty: true,
            farm_include_mob: true,
            farm_include_boss: false,
            favorite_categories: BTreeMap::new(),
            enabled_categories: BTreeMap::new(),
            marked_pins: BTreeMap::new(),
            hoyolab_logged_in: false,
            hoyolab_account_name: String::new(),
            hoyolab_account_avatar: String::new(),
            hoyolab_account_marks: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayRuntimePrefs {
    pub mode: HoyolabMode,
    pub catalog_lang: CatalogLang,
    pub selected_map_id: i32,
    pub mmap_pins_enabled: bool,
    pub minimap_pins_enabled: bool,
    pub mmap_icon_scale: f32,
    pub minimap_icon_scale: f32,
    pub overlay_opacity: f32,
    pub hide_off_floor: bool,
    pub fast_drag_fade: bool,
}

impl OverlayPrefs {
    pub const fn runtime(&self) -> OverlayRuntimePrefs {
        OverlayRuntimePrefs {
            mode: self.mode,
            catalog_lang: self.catalog_lang,
            selected_map_id: self.selected_map_id,
            mmap_pins_enabled: self.mmap_pins_enabled,
            minimap_pins_enabled: self.minimap_pins_enabled,
            mmap_icon_scale: self.mmap_icon_scale,
            minimap_icon_scale: self.minimap_icon_scale,
            overlay_opacity: self.overlay_opacity,
            hide_off_floor: self.hide_off_floor,
            fast_drag_fade: self.fast_drag_fade,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProgressStore {
    path: PathBuf,
    pub prefs: OverlayPrefs,
    pub rev: u64,
    undo_stack: Vec<(i32, String, bool)>,
}

impl ProgressStore {
    pub fn load(path: PathBuf) -> Self {
        let prefs = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<OverlayPrefs>(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            prefs,
            rev: 1,
            undo_stack: Vec::new(),
        }
    }

    pub fn save(&mut self) {
        self.rev = self.rev.wrapping_add(1);
        if let Ok(bytes) = serde_json::to_vec_pretty(&self.prefs) {
            let _ = atomic_io::write_bytes_atomic(&self.path, &bytes);
        }
    }

    pub fn is_marked(&self, map_id: i32, pin_id: &str) -> bool {
        self.prefs
            .marked_pins
            .get(&map_id)
            .is_some_and(|set| set.contains(pin_id))
    }

    pub fn set_marked(&mut self, map_id: i32, pin_id: &str, marked: bool) -> bool {
        let entry = self.prefs.marked_pins.entry(map_id).or_default();
        let prev = entry.contains(pin_id);
        if prev == marked {
            return false;
        }
        if marked {
            entry.insert(pin_id.to_owned());
        } else {
            entry.remove(pin_id);
        }
        self.undo_stack.push((map_id, pin_id.to_owned(), prev));
        if self.undo_stack.len() > 200 {
            self.undo_stack.remove(0);
        }
        self.save();
        true
    }

    pub fn toggle_marked(&mut self, map_id: i32, pin_id: &str) -> bool {
        let next = !self.is_marked(map_id, pin_id);
        self.set_marked(map_id, pin_id, next);
        next
    }

    pub fn undo_last(&mut self) -> Option<(i32, String, bool)> {
        let (map_id, pin_id, prev_marked) = self.undo_stack.pop()?;
        let entry = self.prefs.marked_pins.entry(map_id).or_default();
        if prev_marked {
            entry.insert(pin_id.clone());
        } else {
            entry.remove(&pin_id);
        }
        self.save();
        Some((map_id, pin_id, prev_marked))
    }

    pub fn toggle_favorite(&mut self, map_id: i32, label_id: i32) {
        let set = self.prefs.favorite_categories.entry(map_id).or_default();
        if !set.remove(&label_id) {
            set.insert(label_id);
        }
        self.save();
    }

    pub fn toggle_category(&mut self, map_id: i32, label_id: i32) {
        let set = self.prefs.enabled_categories.entry(map_id).or_default();
        if !set.remove(&label_id) {
            set.insert(label_id);
        }
        self.save();
    }

    pub fn set_categories(&mut self, map_id: i32, label_ids: impl IntoIterator<Item = i32>) {
        let set: BTreeSet<i32> = label_ids.into_iter().collect();
        self.prefs.enabled_categories.insert(map_id, set);
        self.save();
    }

    pub fn merge_categories(&mut self, map_id: i32, label_ids: impl IntoIterator<Item = i32>) {
        let set = self.prefs.enabled_categories.entry(map_id).or_default();
        for id in label_ids {
            set.insert(id);
        }
        self.save();
    }

    pub fn reset_map_progress(&mut self, map_id: i32) -> usize {
        self.undo_stack.retain(|(mid, _, _)| *mid != map_id);
        let removed = self
            .prefs
            .marked_pins
            .remove(&map_id)
            .map_or(0, |s| s.len());
        self.save();
        removed
    }

    pub fn export_backup(&self, dst: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&self.prefs.marked_pins).map_err(|e| e.to_string())?;
        atomic_io::write_bytes_atomic(dst, &bytes).map_err(|e| e.to_string())
    }

    pub fn import_backup(&mut self, src: &Path) -> Result<usize, String> {
        let raw = std::fs::read_to_string(src).map_err(|e| e.to_string())?;
        let imported: BTreeMap<i32, BTreeSet<String>> =
            serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let mut added = 0usize;
        for (mid, ids) in imported {
            let entry = self.prefs.marked_pins.entry(mid).or_default();
            for id in ids {
                if entry.insert(id) {
                    added += 1;
                }
            }
        }
        self.save();
        Ok(added)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_toggle_and_undo_roundtrip() {
        let tmp = std::env::temp_dir().join("kt_overlay_progress_test.json");
        let _ = std::fs::remove_file(&tmp);
        let mut store = ProgressStore::load(tmp.clone());
        assert!(!store.is_marked(2, "p1"));
        assert!(store.toggle_marked(2, "p1"));
        assert!(store.is_marked(2, "p1"));
        let undone = store.undo_last().expect("undo entry");
        assert_eq!(undone, (2, "p1".to_owned(), false));
        assert!(!store.is_marked(2, "p1"));
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn hoyolab_session_and_english_default_persist_roundtrip() {
        let tmp = std::env::temp_dir().join("kt_overlay_hoyolab_session_test.json");
        let _ = std::fs::remove_file(&tmp);
        let mut store = ProgressStore::load(tmp.clone());
        assert_eq!(store.prefs.catalog_lang, CatalogLang::En);
        store.prefs.mode = HoyolabMode::LoginSync;
        store.prefs.hoyolab_logged_in = true;
        store.prefs.hoyolab_account_name = "TravelerTest".to_owned();
        store.prefs.hoyolab_account_avatar = "https://example.com/a.png".to_owned();
        store
            .prefs
            .hoyolab_account_marks
            .entry(2)
            .or_default()
            .insert("12345".to_owned());
        store.save();

        let reloaded = ProgressStore::load(tmp.clone());
        assert!(reloaded.prefs.hoyolab_logged_in);
        assert_eq!(reloaded.prefs.hoyolab_account_name, "TravelerTest");
        assert_eq!(
            reloaded.prefs.hoyolab_account_avatar,
            "https://example.com/a.png"
        );
        assert!(
            reloaded
                .prefs
                .hoyolab_account_marks
                .get(&2)
                .is_some_and(|s| s.contains("12345"))
        );
        let _ = std::fs::remove_file(&tmp);
    }
}
