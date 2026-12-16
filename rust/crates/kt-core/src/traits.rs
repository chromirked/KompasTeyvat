use crate::config::HoyolabSyncConfig;
use crate::frame::FrameView;
use crate::CoreResult;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MapVersionCheckResult {

    pub updated_maps: BTreeMap<i32, (String, String)>,

    pub new_map_ids: Vec<i32>,

    pub teyvat_changed: bool,
}

impl MapVersionCheckResult {
    pub fn has_updates(&self) -> bool {
        !self.updated_maps.is_empty() || !self.new_map_ids.is_empty()
    }
}

pub trait OcrProvider: Send + Sync {
    fn recognize_text(&self, frame: FrameView<'_>) -> CoreResult<String>;
}

pub trait TileProvider: Send + Sync {
    fn request_tile(
        &self,
        map_id: i32,
        z: i32,
        x: i32,
        y: i32,
        async_fetch: bool,
    ) -> Option<Vec<u8>>;

    fn downloads(&self) -> u64 {
        0
    }
}

pub trait UndergroundOverlaySource: Send + Sync {
    fn get_overlay_bytes(&self, map_id: i32, floor_id: &str, async_fetch: bool) -> Option<Vec<u8>>;
}

pub trait ConflictAdvisor: Send + Sync {
    fn check_conflicts(&self, request: &Value) -> CoreResult<Value>;
    fn remap_external(&self, request: &Value) -> CoreResult<Value>;
    fn restore_external(&self, request: &Value) -> CoreResult<Value>;
}

pub trait LocaleProvider: Send + Sync {
    fn system_language_tag(&self) -> String;
}

pub trait DatasetSyncRunner: Send + Sync {
    fn check_online_map_versions(
        &self,
        sync_cfg: &HoyolabSyncConfig,
        local_versions: &BTreeMap<i32, String>,
    ) -> CoreResult<MapVersionCheckResult>;

    fn hydrate_into(&self, staging_dir: &Path, sync_cfg: &HoyolabSyncConfig) -> CoreResult<()>;
}
