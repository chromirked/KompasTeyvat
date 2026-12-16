pub mod fonts;
pub mod layered;
pub mod mmap_overlay;
pub mod radar_map;
pub(crate) mod star_dart;
pub mod toast;

pub use radar_map::{
    DirectMinimapSpec, RADAR_LEASE_MS, RADAR_MAX_SIZE, RADAR_MIN_SIZE, RadarAssetSource,
    RadarEditPlaceholder, RadarLayoutCallback, RadarMapController, RadarPin, RadarRouteLeg,
    RadarScene, RadarTargetHint, compute_default_radar_rect, parse_radar_pins_payload,
    radar_overlaps_cv_zones, radar_rect_to_relative, resolve_direct_minimap_rect,
    resolve_radar_rect, underground_overlay_screen_box, world_to_minimap_px, world_to_radar_px,
};

pub use mmap_overlay::{
    MMapEdgeArrow, MMapGuideScene, MMapGuideStage, MMapOverlayController, MMapOverlayMode, MMapPath,
    MMapPinGuideCard, MMapPinMarker, MMapTeleportMarker, parse_hex_rgba,
};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum HudError {
    #[error("core error: {0}")]
    Core(#[from] kt_core::CoreError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("image error: {0}")]
    Image(#[from] image::ImageError),
    #[error("Win32 error: {0}")]
    Win32(String),
    #[error("invalid pixel buffer: {0}")]
    InvalidBuffer(String),
    #[error("render error: {0}")]
    Render(String),
    #[error("PNG encode error: {0}")]
    PngEncode(String),
}

pub type HudResult<T> = Result<T, HudError>;
