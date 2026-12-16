use kt_core::CoreResult;
use kt_core::multimap::MultimapDb;
use kt_core::paths::AppPaths;
use kt_core::traits::OcrProvider;
use kt_cv::global_relocator::TeyvatGlobalRelocator;
use kt_cv::locator::MapLocator;
use kt_cv::map_state::MapScreenStateMachine;
use kt_cv::minimap_tracker::{HybridMinimapTracker, MinimapTrackerConfig};
use kt_cv::tile_cache::{LruTerrainTileCache, TileCacheConfig};
use kt_net::hd_assets::{
    HdTileConfig, HoyolabHdTileProvider, TILE_BASE, UndergroundOverlayConfig,
    UndergroundOverlayProvider,
};
use std::sync::Arc;
use std::time::Duration;

pub const PRODUCTION_TILE_CACHE_CAPACITY: usize = 24;

pub struct TrackingStack {
    pub locator: Arc<MapLocator>,
    pub maps_db: Arc<MultimapDb>,
    pub minimap_tracker: HybridMinimapTracker,
    pub state_machine: MapScreenStateMachine,
}

pub fn build_tracking_stack(
    paths: &AppPaths,
    ocr: Option<Arc<dyn OcrProvider>>,
) -> CoreResult<TrackingStack> {
    let locator = Arc::new(MapLocator::new(ocr));
    let state_machine = MapScreenStateMachine::new();
    let maps_db = locator.multimap_db_arc();
    let hd = HoyolabHdTileProvider::from_config(HdTileConfig {
        disk_dir: paths.tiles_dir.clone(),
        maps_db: Arc::clone(&maps_db),
        tile_base: TILE_BASE.to_owned(),
        timeout: Duration::from_secs(5),
        async_fetch: true,
        offline: false,
        max_workers: 4,
    })?;
    let ug = UndergroundOverlayProvider::from_config(UndergroundOverlayConfig {
        disk_dir: paths.ug_overlays_dir.clone(),
        maps_db: Arc::clone(&maps_db),
        timeout: Duration::from_secs(8),
        async_fetch: true,
        offline: false,
        max_workers: 2,
    })?;
    let tiles = LruTerrainTileCache::from_config(TileCacheConfig {
        max_tiles: PRODUCTION_TILE_CACHE_CAPACITY,
        npz_path: None,
        use_default_npz: true,
        disk_cache_dir: Some(paths.tiles_dir.clone()),
        terrain_data: locator.terrain_data().clone(),
        tile_provider: Some(Arc::new(hd)),
        async_fetch: true,
        ..Default::default()
    })
    .map_err(|e| {
        kt_core::CoreError::InvalidData(format!("LruTerrainTileCache init failed: {e}"))
    })?;
    let relocator = Arc::new(TeyvatGlobalRelocator::from_terrain_data_with_npz(
        locator.terrain_data(),
        None,
        None,
        true,
        true,
    ));
    relocator.warmup_async();
    let minimap_tracker =
        HybridMinimapTracker::new(Arc::new(tiles), MinimapTrackerConfig::production_defaults())
            .map_err(|e| {
                kt_core::CoreError::InvalidData(format!("HybridMinimapTracker init failed: {e}"))
            })?
            .with_multimap_db(Arc::clone(&maps_db))
            .with_ug_provider(Arc::new(ug))
            .with_global_relocator(relocator)
            .with_paimon_cache_path(paths.paimon_cache_path());

    Ok(TrackingStack {
        locator,
        maps_db,
        minimap_tracker,
        state_machine,
    })
}
