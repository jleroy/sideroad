//! Icons optimized by Xcode ("CgBI" PNG): they start with a `CgBI` chunk,
//! their image data has no zlib header, and their pixels are BGRA with
//! premultiplied alpha. Image libraries can't read them.

use std::io::Read;

use flate2::read::DeflateDecoder;

const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const RGBA: u8 = 6;

/// `data` as a standard PNG if it is a CgBI one, else unchanged.
pub fn normalize(data: Vec<u8>) -> Vec<u8> {
    let is_cgbi =
        data.starts_with(SIGNATURE) && data.get(12..16) == Some(b"CgBI");
    if !is_cgbi {
        return data;
    }
    convert(&data).unwrap_or(data)
}

/// The chunks of a PNG, as name and data.
fn chunks(data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut rest = data.get(SIGNATURE.len()..).unwrap_or_default();
    std::iter::from_fn(move || {
        let length = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?);
        let end = 8usize.checked_add(length as usize)?;
        let (name, body) = (rest.get(4..8)?, rest.get(8..end)?);
        // The CRC follows each chunk.
        rest = rest.get(end + 4..).unwrap_or_default();
        Some((name, body))
    })
}

fn convert(data: &[u8]) -> Option<Vec<u8>> {
    let mut header = None;
    let mut compressed = Vec::new();
    for (name, body) in chunks(data) {
        match name {
            b"IHDR" => header = Some(body),
            b"IDAT" => compressed.extend_from_slice(body),
            _ => {}
        }
    }
    let header = header.filter(|header| header.len() >= 13)?;
    let width = u32::from_be_bytes(header[0..4].try_into().ok()?);
    let height = u32::from_be_bytes(header[4..8].try_into().ok()?);
    // Xcode only writes 8-bit RGBA, not interlaced.
    if header[8] != 8 || header[9] != RGBA || header[12] != 0 {
        return None;
    }
    let mut filtered = Vec::new();
    DeflateDecoder::new(compressed.as_slice())
        .read_to_end(&mut filtered)
        .ok()?;

    let stride = width as usize * 4;
    let mut pixels = Vec::with_capacity(stride * height as usize);
    let mut previous = vec![0; stride];
    for row in filtered.chunks(stride + 1).take(height as usize) {
        let (filter, row) = row.split_first()?;
        if row.len() != stride {
            return None;
        }
        let row = unfilter(*filter, row, &previous)?;
        for pixel in row.chunks_exact(4) {
            pixels.extend(straight_rgba(pixel));
        }
        previous = row;
    }
    let image = image::RgbaImage::from_raw(width, height, pixels)?;
    let mut png = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(png)
}

/// Reverses the PNG filter of a row of 4-byte pixels.
fn unfilter(filter: u8, row: &[u8], previous: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0u8; row.len()];
    for i in 0..row.len() {
        let left = if i >= 4 { out[i - 4] } else { 0 };
        let up = previous[i];
        let up_left = if i >= 4 { previous[i - 4] } else { 0 };
        let predicted = match filter {
            0 => 0,
            1 => left,
            2 => up,
            3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
            4 => paeth(left, up, up_left),
            _ => return None,
        };
        out[i] = row[i].wrapping_add(predicted);
    }
    Some(out)
}

fn paeth(left: u8, up: u8, up_left: u8) -> u8 {
    let (a, b, c) = (i16::from(left), i16::from(up), i16::from(up_left));
    let p = a + b - c;
    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
    if pa <= pb && pa <= pc {
        left
    } else if pb <= pc {
        up
    } else {
        up_left
    }
}

/// A premultiplied BGRA pixel as straight RGBA.
fn straight_rgba(pixel: &[u8]) -> [u8; 4] {
    let (b, g, r, a) = (pixel[0], pixel[1], pixel[2], pixel[3]);
    let straight = |value: u8| match a {
        0 => 0,
        _ => ((u16::from(value) * 255 + u16::from(a) / 2) / u16::from(a))
            .min(255) as u8,
    };
    [straight(r), straight(g), straight(b), a]
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::DeflateEncoder;

    use super::*;

    fn chunk(png: &mut Vec<u8>, name: &[u8], body: &[u8]) {
        png.extend((body.len() as u32).to_be_bytes());
        png.extend(name);
        png.extend(body);
        // Ignored when reading.
        png.extend([0; 4]);
    }

    /// A CgBI PNG of 2×2 pixels, its rows filtered with `filters`.
    pub fn cgbi(filters: [u8; 2], color_type: u8) -> Vec<u8> {
        let mut header = Vec::new();
        header.extend(2u32.to_be_bytes());
        header.extend(2u32.to_be_bytes());
        header.extend([8, color_type, 0, 0, 0]);
        // Blue opaque, half-transparent red, transparent, white.
        let rows = [
            [255, 0, 0, 255, 0, 0, 64, 128],
            [9, 9, 9, 0, 255, 255, 255, 255],
        ];
        let mut raw = Vec::new();
        let mut previous = [0u8; 8];
        for (row, filter) in rows.iter().zip(filters) {
            raw.push(filter);
            for i in 0..8 {
                let left = if i >= 4 { row[i - 4] } else { 0 };
                let up_left = if i >= 4 { previous[i - 4] } else { 0 };
                let predicted = match filter {
                    1 => left,
                    2 => previous[i],
                    3 => ((u16::from(left) + u16::from(previous[i])) / 2) as u8,
                    4 => paeth(left, previous[i], up_left),
                    _ => 0,
                };
                raw.push(row[i].wrapping_sub(predicted));
            }
            previous = *row;
        }
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(&raw).unwrap();
        let mut png = SIGNATURE.to_vec();
        chunk(&mut png, b"CgBI", &[0; 4]);
        chunk(&mut png, b"IHDR", &header);
        chunk(&mut png, b"IDAT", &encoder.finish().unwrap());
        chunk(&mut png, b"IEND", &[]);
        png
    }

    #[test]
    fn converts_cgbi_icons() {
        for filters in [[0, 1], [2, 3], [4, 4]] {
            let png = normalize(cgbi(filters, RGBA));
            let image = image::load_from_memory(&png).unwrap().to_rgba8();
            assert_eq!(image.get_pixel(0, 0).0, [0, 0, 255, 255]);
            assert_eq!(image.get_pixel(1, 0).0, [128, 0, 0, 128]);
            assert_eq!(image.get_pixel(0, 1).0, [0, 0, 0, 0]);
            assert_eq!(image.get_pixel(1, 1).0, [255, 255, 255, 255]);
        }
    }

    #[test]
    fn keeps_other_data() {
        assert_eq!(normalize(b"plain".to_vec()), b"plain");
        let grey = cgbi([0, 0], 0);
        assert_eq!(normalize(grey.clone()), grey);
        let unknown_filter = cgbi([0, 9], RGBA);
        assert_eq!(normalize(unknown_filter.clone()), unknown_filter);
        let mut truncated = cgbi([0, 0], RGBA);
        truncated.truncate(60);
        assert_eq!(normalize(truncated.clone()), truncated);
    }
}
