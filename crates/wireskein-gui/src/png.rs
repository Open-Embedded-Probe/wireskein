//! A PNG of RGBA pixels (the view saved as an image): rows filtered by "up" and deflated.

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    let mut body = kind.to_vec();
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend(crc32(&body).to_be_bytes());
}

/// The PNG of `w` × `h` RGBA pixels, row by row.
pub fn encode(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let stride = w as usize * 4;
    let mut raw = Vec::with_capacity((stride + 1) * h as usize);
    for y in 0..h as usize {
        let row = &rgba[y * stride..(y + 1) * stride];
        if y == 0 {
            raw.push(0);
            raw.extend_from_slice(row);
        } else {
            // filter "up": the difference from the row above (a waveform's rows repeat)
            raw.push(2);
            let above = &rgba[(y - 1) * stride..y * stride];
            raw.extend(row.iter().zip(above).map(|(a, b)| a.wrapping_sub(*b)));
        }
    }
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut ihdr = vec![];
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// The pixels of `rect` (in physical pixels) cut out of an image `w` wide.
pub fn crop(rgba: &[u8], w: usize, x0: usize, y0: usize, cw: usize, ch: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(cw * ch * 4);
    for y in y0..y0 + ch {
        let a = (y * w + x0) * 4;
        out.extend_from_slice(&rgba[a..a + cw * 4]);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_png_inflates_back_to_its_rows() {
        let (w, h) = (3u32, 2u32);
        let px: Vec<u8> = (0..w * h * 4).map(|i| i as u8).collect();
        let png = super::encode(w, h, &px);
        assert_eq!(&png[1..4], b"PNG");
        // IDAT after the 8-byte signature and the 25-byte IHDR chunk
        let len = u32::from_be_bytes(png[33..37].try_into().unwrap()) as usize;
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&png[41..41 + len]).unwrap();
        assert_eq!(raw.len(), (w as usize * 4 + 1) * h as usize);
        assert_eq!(&raw[1..13], &px[0..12]);
        assert_eq!(super::crop(&px, 3, 1, 1, 2, 1), px[16..24].to_vec());
    }
}
