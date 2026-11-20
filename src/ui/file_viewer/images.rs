//! Raster decoding stays on the reader thread, with encoded and decoded size bounds.
use eframe::egui;
use image::{ImageFormat, ImageReader, Limits};
use std::io::Cursor;

pub const MAX_BYTES: u64 = 20 * 1024 * 1024;
const MAX_SIDE: u32 = 8192;
const MAX_PIXELS: u64 = 16_000_000;

pub fn decode(bytes: &[u8], format: ImageFormat) -> Result<egui::ColorImage, String> {
    if !format.reading_enabled() {
        return Err(format!(
            "Unsupported image format ({format:?}). Use Open in default app."
        ));
    }
    let reader = || {
        let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        reader
    };
    let (width, height) = reader().into_dimensions().map_err(decode_error)?;
    if u64::from(width) * u64::from(height) > MAX_PIXELS || width == 0 || height == 0 {
        return Err("This image is too large to display (limit: 16 megapixels, 8192 pixels per side). Use Open in default app.".into());
    }
    let pixels = reader().decode().map_err(decode_error)?.into_rgba8();
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [width as usize, height as usize],
        &pixels,
    ))
}

fn decode_error(error: image::ImageError) -> String {
    format!(
        "Could not decode this image: {error}. Image limits: 16 megapixels, 8192 pixels per side. Use Open in default app."
    )
}

/// Fit never enlarges small images; actual size uses scrolling instead of clipping.
pub fn display_size(size: egui::Vec2, available: egui::Vec2, actual: bool) -> egui::Vec2 {
    if actual {
        return size;
    }
    let available = available.max(egui::vec2(1.0, 1.0));
    size * (available.x / size.x).min(available.y / size.y).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fit_preserves_aspect_ratio_and_actual_size_is_scrollable() {
        assert_eq!(
            display_size(egui::vec2(1280.0, 920.0), egui::vec2(640.0, 600.0), false),
            egui::vec2(640.0, 460.0)
        );
        assert_eq!(
            display_size(egui::vec2(10.0, 20.0), egui::vec2(640.0, 600.0), false),
            egui::vec2(10.0, 20.0)
        );
        assert_eq!(
            display_size(egui::vec2(1280.0, 920.0), egui::vec2(640.0, 600.0), true),
            egui::vec2(1280.0, 920.0)
        );
    }
}
