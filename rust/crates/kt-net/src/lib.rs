pub mod farming;
pub mod hd_assets;
pub mod hoyolab_sync;
pub mod public_pins;

pub use kt_core::traits::{DatasetSyncRunner, TileProvider, UndergroundOverlaySource};

pub(crate) fn dynamic_image_to_gray_bt601(img: image::DynamicImage) -> image::GrayImage {
    use image::GrayImage;
    use kt_core::frame::rgb_px_to_gray;

    match img {
        image::DynamicImage::ImageLuma8(g) => g,
        image::DynamicImage::ImageLumaA8(la) => {
            let (w, h) = la.dimensions();
            let gray: Vec<u8> = la.as_raw().as_chunks::<2>().0.iter().map(|px| px[0]).collect();
            GrayImage::from_raw(w, h, gray).expect("LumaA8 -> GrayImage dimensions")
        }
        image::DynamicImage::ImageRgb8(rgb) => {
            let (w, h) = rgb.dimensions();
            let gray: Vec<u8> = rgb
                .as_raw()
                .as_chunks::<3>()
                .0
                .iter()
                .map(|px| rgb_px_to_gray(px[0], px[1], px[2]))
                .collect();
            GrayImage::from_raw(w, h, gray).expect("Rgb8 -> GrayImage dimensions")
        }
        image::DynamicImage::ImageRgba8(rgba) => {
            let (w, h) = rgba.dimensions();
            let gray: Vec<u8> = rgba
                .as_raw()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|px| rgb_px_to_gray(px[0], px[1], px[2]))
                .collect();
            GrayImage::from_raw(w, h, gray).expect("Rgba8 -> GrayImage dimensions")
        }
        other => {
            let rgb = other.to_rgb8();
            let (w, h) = rgb.dimensions();
            let gray: Vec<u8> = rgb
                .as_raw()
                .as_chunks::<3>()
                .0
                .iter()
                .map(|px| rgb_px_to_gray(px[0], px[1], px[2]))
                .collect();
            GrayImage::from_raw(w, h, gray).expect("converted Rgb8 -> GrayImage dimensions")
        }
    }
}
