//! Image files, crops, histograms and base64 for the lab's reports.
use lightcraft_raster::Rgba8;

/// JPEG bytes of an 8-bit render.
pub fn jpeg(img: &Rgba8, quality: u8) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(img.width * img.height * 3);
    for p in &img.data {
        rgb.extend_from_slice(&p[..3]);
    }
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    let _ = enc.encode(&rgb, img.width as u32, img.height as u32, image::ExtendedColorType::Rgb8);
    out
}

pub fn png_rgba(w: usize, h: usize, data: &[[u8; 4]]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(w * h * 4);
    for p in data {
        raw.extend_from_slice(p);
    }
    let mut out = Vec::new();
    let enc = image::codecs::png::PngEncoder::new(&mut out);
    let _ = image::ImageEncoder::write_image(enc, &raw, w as u32, h as u32, image::ExtendedColorType::Rgba8);
    out
}

/// A window of an image (clamped).
pub fn crop(img: &Rgba8, x: usize, y: usize, w: usize, h: usize) -> Rgba8 {
    let x = x.min(img.width.saturating_sub(1));
    let y = y.min(img.height.saturating_sub(1));
    let w = w.min(img.width - x).max(1);
    let h = h.min(img.height - y).max(1);
    let mut data = Vec::with_capacity(w * h);
    for yy in y..y + h {
        data.extend_from_slice(&img.data[yy * img.width + x..yy * img.width + x + w]);
    }
    Rgba8 { width: w, height: h, data }
}

/// Luma + R, G, B histogram drawn as a small PNG (256 x 96), colours added like a camera's.
pub fn histogram_png(img: &Rgba8) -> Vec<u8> {
    let (w, h) = (256usize, 96usize);
    let mut bins = [[0u32; 256]; 4];
    for p in &img.data {
        bins[0][p[0] as usize] += 1;
        bins[1][p[1] as usize] += 1;
        bins[2][p[2] as usize] += 1;
        let l = (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32).round() as usize;
        bins[3][l.min(255)] += 1;
    }
    // scale to the 99.5th percentile bin height, so a spike at 0 / 255 doesn't flatten the rest
    let mut all: Vec<u32> = bins.iter().flat_map(|b| b[1..255].iter().copied()).collect();
    all.sort_unstable();
    let top = all[(all.len() as f64 * 0.995) as usize].max(1) as f32;
    let mut px = vec![[18u8, 18, 22, 255]; w * h];
    for x in 0..256 {
        for (c, colour) in [(0usize, [200u8, 60, 60]), (1, [60, 190, 80]), (2, [70, 110, 230])] {
            let hh = ((bins[c][x] as f32 / top).min(1.0) * (h as f32 - 1.0)) as usize;
            for y in h - 1 - hh..h {
                let q = &mut px[y * w + x];
                for k in 0..3 {
                    q[k] = q[k].saturating_add(colour[k] / 2);
                }
            }
        }
        let hl = ((bins[3][x] as f32 / top).min(1.0) * (h as f32 - 1.0)) as usize;
        let y = h - 1 - hl;
        px[y * w + x] = [235, 235, 235, 255];
    }
    png_rgba(w, h, &px)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        s.push(B64[(n >> 18) as usize & 63] as char);
        s.push(B64[(n >> 12) as usize & 63] as char);
        s.push(if chunk.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if chunk.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    s
}

pub fn data_uri(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", base64(bytes))
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
    }
}

/// Box-filter downscale so the long edge is at most `edge` (for thumbnails).
pub fn shrink(img: &Rgba8, edge: usize) -> Rgba8 {
    let long = img.width.max(img.height);
    if long <= edge || edge == 0 {
        return img.clone();
    }
    let k = long as f32 / edge as f32;
    let (w, h) = (((img.width as f32 / k).round() as usize).max(1), ((img.height as f32 / k).round() as usize).max(1));
    let mut data = Vec::with_capacity(w * h);
    for y in 0..h {
        let (y0, y1) = ((y as f32 * k) as usize, (((y + 1) as f32 * k) as usize).min(img.height).max((y as f32 * k) as usize + 1));
        for x in 0..w {
            let (x0, x1) = ((x as f32 * k) as usize, (((x + 1) as f32 * k) as usize).min(img.width).max((x as f32 * k) as usize + 1));
            let mut a = [0u32; 3];
            let mut n = 0u32;
            for yy in y0..y1.min(img.height) {
                for xx in x0..x1.min(img.width) {
                    let p = img.data[yy * img.width + xx];
                    for c in 0..3 {
                        a[c] += p[c] as u32;
                    }
                    n += 1;
                }
            }
            let n = n.max(1);
            data.push([(a[0] / n) as u8, (a[1] / n) as u8, (a[2] / n) as u8, 255]);
        }
    }
    Rgba8 { width: w, height: h, data }
}
