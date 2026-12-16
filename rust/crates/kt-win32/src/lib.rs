pub mod audio;
pub mod authenticode;
pub mod capture;
pub mod game_settings;
pub mod hdr_tonemap;
pub mod hotkey;
pub mod hotkey_conflicts;
pub mod locale;
pub mod runtime;
pub mod tray;
pub mod wgc_hdr;
pub mod win_ocr;

pub use kt_core::traits::{ConflictAdvisor, LocaleProvider, OcrProvider};
