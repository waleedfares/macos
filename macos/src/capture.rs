use std::io::Cursor;

use base64::Engine;
use image::imageops::FilterType;
use image::{ImageFormat, Rgb, RgbImage};

use crate::config::{BORDER_TRIM_TOLERANCE, MAX_IMAGE_WIDTH};

fn dominant_corner_color(img: &RgbImage) -> Rgb<u8> {
    let w = img.width();
    let h = img.height();
    let corners = [
        *img.get_pixel(0, 0),
        *img.get_pixel(w - 1, 0),
        *img.get_pixel(0, h - 1),
        *img.get_pixel(w - 1, h - 1),
    ];
    let mut best = corners[0];
    let mut best_count = 0usize;
    for c in corners {
        let count = corners.iter().filter(|&&x| x == c).count();
        if count > best_count {
            best_count = count;
            best = c;
        }
    }
    best
}

pub fn trim_solid_borders(img: &RgbImage, tolerance: u8) -> RgbImage {
    let (w, h) = img.dimensions();
    if w < 4 || h < 4 {
        return img.clone();
    }

    let bg = dominant_corner_color(img);
    let tol = tolerance as i16;

    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut found = false;

    for (x, y, px) in img.enumerate_pixels() {
        let dr = (px[0] as i16 - bg[0] as i16).abs();
        let dg = (px[1] as i16 - bg[1] as i16).abs();
        let db = (px[2] as i16 - bg[2] as i16).abs();
        if dr > tol || dg > tol || db > tol {
            found = true;
            if x < min_x {
                min_x = x;
            }
            if y < min_y {
                min_y = y;
            }
            if x > max_x {
                max_x = x;
            }
            if y > max_y {
                max_y = y;
            }
        }
    }

    if !found {
        return img.clone();
    }

    let crop_w = max_x - min_x + 1;
    let crop_h = max_y - min_y + 1;
    image::imageops::crop_imm(img, min_x, min_y, crop_w, crop_h).to_image()
}

pub fn downscale_if_needed(img: RgbImage, max_width: u32) -> RgbImage {
    let (w, h) = img.dimensions();
    if w <= max_width || max_width == 0 {
        return img;
    }
    let ratio = max_width as f64 / w as f64;
    let new_h = ((h as f64 * ratio).round() as u32).max(1);
    image::imageops::resize(&img, max_width, new_h, FilterType::Lanczos3)
}

pub fn encode_png_base64_data_uri(img: &RgbImage) -> Result<String, String> {
    let mut buf = Cursor::new(Vec::new());
    img.write_to(&mut buf, ImageFormat::Png)
        .map_err(|_| "Capture failed".to_string())?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(buf.into_inner());
    Ok(format!("data:image/png;base64,{b64}"))
}

pub fn prepare_data_uri(raw: &RgbImage) -> Result<String, String> {
    let trimmed = trim_solid_borders(raw, BORDER_TRIM_TOLERANCE);
    let scaled = downscale_if_needed(trimmed, MAX_IMAGE_WIDTH);
    encode_png_base64_data_uri(&scaled)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_removes_solid_margins() {
        let mut img = RgbImage::from_pixel(400, 300, Rgb([255, 255, 255]));
        for y in 60..200 {
            for x in 80..280 {
                img.put_pixel(x, y, Rgb([10, 20, 30]));
            }
        }
        let trimmed = trim_solid_borders(&img, 5);
        assert_eq!(trimmed.dimensions(), (200, 140));
    }

    #[test]
    fn trim_all_solid_keeps_dimensions() {
        let img = RgbImage::from_pixel(100, 80, Rgb([240, 240, 240]));
        let trimmed = trim_solid_borders(&img, 5);
        assert_eq!(trimmed.dimensions(), (100, 80));
    }

    #[test]
    fn downscale_only_above_max_width() {
        let small = RgbImage::from_pixel(1200, 800, Rgb([255, 255, 255]));
        assert_eq!(downscale_if_needed(small, 1200).dimensions(), (1200, 800));

        let large = RgbImage::from_pixel(2800, 1400, Rgb([255, 255, 255]));
        assert_eq!(downscale_if_needed(large, 1200).dimensions(), (1200, 600));
    }

    #[test]
    fn encode_png_roundtrip() {
        let img = RgbImage::from_pixel(32, 24, Rgb([12, 34, 56]));
        let uri = encode_png_base64_data_uri(&img).unwrap();
        assert!(uri.starts_with("data:image/png;base64,"));
        let b64 = uri.strip_prefix("data:image/png;base64,").unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap().to_rgb8();
        assert_eq!(decoded.dimensions(), (32, 24));
        assert_eq!(*decoded.get_pixel(0, 0), Rgb([12, 34, 56]));
    }
}
