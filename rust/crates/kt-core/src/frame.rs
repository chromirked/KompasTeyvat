use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PixelFormat {
    Bgr8,
    Bgra8,
    Gray8,
    Rgba8,
}

impl PixelFormat {
    pub const fn channels(self) -> usize {
        match self {
            Self::Gray8 => 1,
            Self::Bgr8 => 3,
            Self::Bgra8 | Self::Rgba8 => 4,
        }
    }
}

#[inline]
pub const fn bgr_px_to_gray(b: u8, g: u8, r: u8) -> u8 {
    let y = ((3735u32 * b as u32) + (19235u32 * g as u32) + (9798u32 * r as u32) + 16_384) >> 15;
    if y > 255 { 255 } else { y as u8 }
}

#[inline]
pub const fn rgb_px_to_gray(r: u8, g: u8, b: u8) -> u8 {
    bgr_px_to_gray(b, g, r)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RectI32 {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameBuf {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub format: PixelFormat,
    pub data: Vec<u8>,
}

impl FrameBuf {
    pub fn new_zeroed(width: u32, height: u32, format: PixelFormat) -> Self {
        let stride = (width as usize) * format.channels();
        let data = vec![0u8; stride * (height as usize)];
        Self {
            width,
            height,
            stride,
            format,
            data,
        }
    }

    pub fn as_view(&self) -> FrameView<'_> {
        FrameView {
            width: self.width,
            height: self.height,
            stride: self.stride,
            format: self.format,
            data: &self.data,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FrameView<'a> {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub format: PixelFormat,
    pub data: &'a [u8],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_buf_allocates_exact_stride() {
        let frame = FrameBuf::new_zeroed(16, 8, PixelFormat::Bgra8);
        assert_eq!(frame.stride, 64);
        assert_eq!(frame.data.len(), 512);
        let view = frame.as_view();
        assert_eq!(view.width, 16);
        assert_eq!(view.height, 8);
    }

    #[test]
    fn bt601_px_to_gray_matches_opencv_values() {
        assert_eq!(rgb_px_to_gray(0, 0, 0), 0);
        assert_eq!(rgb_px_to_gray(255, 255, 255), 255);
        assert_eq!(rgb_px_to_gray(255, 0, 0), 76);
        assert_eq!(rgb_px_to_gray(0, 255, 0), 150);
        assert_eq!(rgb_px_to_gray(0, 0, 255), 29);
        assert_eq!(rgb_px_to_gray(200, 100, 50), 124);
        assert_eq!(rgb_px_to_gray(220, 60, 30), 104);
        assert_eq!(rgb_px_to_gray(97, 145, 165), 133);
        assert_eq!(rgb_px_to_gray(30, 20, 10), bgr_px_to_gray(10, 20, 30));
    }
}
