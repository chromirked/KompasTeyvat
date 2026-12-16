pub mod assets;
pub mod atomic_io;
pub mod config;
pub mod frame;
pub mod multimap;
pub mod npz;
pub mod paths;
pub mod protocol;
pub mod traits;
pub mod ui_layout;

use thiserror::Error;

pub const APP_VERSION: &str = "1.0.0";
pub const ELEVATED_TASK_NAME: &str = "KompasTeyvat_Elevated";
pub const SINGLE_INSTANCE_MUTEX: &str = r"Local\KompasTeyvat_SingleInstance_v1";

pub const WORLD_ANCHOR_Y_OFFSET: f64 = -8.5;
pub const WORLD_ANCHOR_MAP_IDS: [i32; 4] = [2, 9, 34, 36];
pub const ARROW_PIVOT_OFFSET_PX_1440: f64 = 2.78;

pub const WM_APP_CAPTURE_AFFINITY: u32 = 0x8015;
pub const WDA_NONE: u32 = 0x00;
pub const WDA_EXCLUDEFROMCAPTURE: u32 = 0x11;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("ZIP archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("invalid data: {0}")]
    InvalidData(String),
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("sync error: {0}")]
    Sync(String),
}

pub type CoreResult<T> = Result<T, CoreError>;
