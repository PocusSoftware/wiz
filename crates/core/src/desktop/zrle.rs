//! ZRLE, the compressed update encoding: one zlib stream for the whole connection, holding
//! 64x64 tiles that are raw, a single color, palette packed or run-length coded.

use flate2::{Decompress, FlushDecompress};

use super::Quality;

pub(super) struct Zrle {
    zlib: Decompress,
    data: Vec<u8>,
    quality: Quality,
}

impl Zrle {
    pub(super) fn new(quality: Quality) -> Self {
        Self {
            zlib: Decompress::new(true),
            data: Vec::new(),
            quality,
        }
    }

    /// The pixel format the connection asked for.
    pub(super) fn quality(&self) -> Quality {
        self.quality
    }

    /// The `w` x `h` rectangle in `compressed` as BGRA pixels.
    pub(super) fn decode(
        &mut self,
        compressed: &[u8],
        w: usize,
        h: usize,
    ) -> Result<Vec<u8>, String> {
        self.inflate(compressed)?;
        tiles(&self.data, self.quality, w, h).ok_or_else(|| "damaged ZRLE update".into())
    }

    fn inflate(&mut self, compressed: &[u8]) -> Result<(), String> {
        self.data.clear();
        let mut used = 0;
        loop {
            self.data.reserve(64 * 1024);
            let before = self.zlib.total_in();
            self.zlib
                .decompress_vec(&compressed[used..], &mut self.data, FlushDecompress::Sync)
                .map_err(|e| e.to_string())?;
            used += usize::try_from(self.zlib.total_in() - before).unwrap_or(usize::MAX);
            let room_left = self.data.len() < self.data.capacity();
            if used >= compressed.len() && room_left {
                return Ok(());
            }
        }
    }
}

/// Reads the decompressed tile data, failing on a short or malformed stream.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    quality: Quality,
}

impl Reader<'_> {
    fn byte(&mut self) -> Option<u8> {
        let b = *self.data.get(self.at)?;
        self.at += 1;
        Some(b)
    }

    /// A compact pixel in the format asked for in `rfb`.
    fn pixel(&mut self) -> Option<[u8; 4]> {
        let size = self.quality.compact_size();
        let p = self.data.get(self.at..self.at + size)?;
        self.at += size;
        Some(self.quality.to_bgra(p))
    }

    fn palette(&mut self, n: usize) -> Option<Vec<[u8; 4]>> {
        (0..n).map(|_| self.pixel()).collect()
    }

    /// A run length: 1 plus bytes up to and including the first one below 255.
    fn run(&mut self) -> Option<usize> {
        let mut len = 1;
        loop {
            let b = self.byte()?;
            len += usize::from(b);
            if b != 255 {
                return Some(len);
            }
        }
    }
}

fn tiles(data: &[u8], quality: Quality, w: usize, h: usize) -> Option<Vec<u8>> {
    let mut out = vec![0u8; w * h * 4];
    let mut r = Reader {
        data,
        at: 0,
        quality,
    };
    for ty in (0..h).step_by(64) {
        for tx in (0..w).step_by(64) {
            let (tw, th) = (64.min(w - tx), 64.min(h - ty));
            let tile = tile(&mut r, tw, th)?;
            for (row, line) in tile.chunks(tw).enumerate() {
                let start = ((ty + row) * w + tx) * 4;
                for (i, px) in line.iter().enumerate() {
                    out[start + i * 4..start + i * 4 + 4].copy_from_slice(px);
                }
            }
        }
    }
    Some(out)
}

/// One tile's pixels, row by row.
fn tile(r: &mut Reader<'_>, w: usize, h: usize) -> Option<Vec<[u8; 4]>> {
    let count = w * h;
    let kind = r.byte()?;
    let mut px = Vec::with_capacity(count);
    match kind {
        0 => {
            for _ in 0..count {
                px.push(r.pixel()?);
            }
        }
        1 => px.resize(count, r.pixel()?),
        2..=16 => {
            let palette = r.palette(kind.into())?;
            let bits = match kind {
                2 => 1,
                3 | 4 => 2,
                _ => 4,
            };
            let mask = (1u8 << bits) - 1;
            for _ in 0..h {
                let (mut byte, mut left) = (0u8, 0);
                for _ in 0..w {
                    if left == 0 {
                        byte = r.byte()?;
                        left = 8;
                    }
                    left -= bits;
                    px.push(*palette.get(usize::from((byte >> left) & mask))?);
                }
            }
        }
        128 => {
            while px.len() < count {
                let color = r.pixel()?;
                let len = r.run()?;
                px.extend(std::iter::repeat_n(color, len.min(count - px.len())));
            }
        }
        130..=255 => {
            let palette = r.palette(usize::from(kind - 128))?;
            while px.len() < count {
                let b = r.byte()?;
                let color = *palette.get(usize::from(b & 127))?;
                let len = if b & 128 != 0 { r.run()? } else { 1 };
                px.extend(std::iter::repeat_n(color, len.min(count - px.len())));
            }
        }
        _ => return None,
    }
    Some(px)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::ZlibEncoder;

    use super::*;

    const RED: [u8; 4] = [0, 0, 255, 255];
    const BLUE: [u8; 4] = [255, 0, 0, 255];

    fn pixels(out: &[u8]) -> Vec<[u8; 4]> {
        out.chunks(4).map(|c| [c[0], c[1], c[2], c[3]]).collect()
    }

    /// Compress `parts` as one zlib stream, cut into one chunk per part like a server does.
    fn stream(parts: &[Vec<u8>]) -> Vec<Vec<u8>> {
        let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
        let mut chunks = Vec::new();
        for p in parts {
            z.write_all(p).unwrap();
            z.flush().unwrap();
            chunks.push(std::mem::take(z.get_mut()));
        }
        chunks
    }

    #[test]
    fn decodes_every_tile_kind_across_one_stream() {
        // A 2x2 solid tile, then a 3x1 raw tile, a packed palette and both RLE forms.
        let solid = vec![1, 0, 0, 255];
        let raw = vec![0, 0, 0, 255, 255, 0, 0, 0, 0, 255];
        // Palette of two, one bit each: red blue blue red, padded per row.
        let packed = vec![2, 0, 0, 255, 255, 0, 0, 0b0110_0000];
        let plain_rle = vec![128, 0, 0, 255, 2, 255, 0, 0, 0];
        let palette_rle = vec![130, 0, 0, 255, 255, 0, 0, 128 | 1, 1, 0];
        let chunks = stream(&[solid, raw, packed, plain_rle, palette_rle]);
        let mut z = Zrle::new(Quality::Full);
        assert_eq!(pixels(&z.decode(&chunks[0], 2, 2).unwrap()), [RED; 4]);
        assert_eq!(
            pixels(&z.decode(&chunks[1], 3, 1).unwrap()),
            [RED, BLUE, RED]
        );
        assert_eq!(
            pixels(&z.decode(&chunks[2], 4, 1).unwrap()),
            [RED, BLUE, BLUE, RED]
        );
        assert_eq!(
            pixels(&z.decode(&chunks[3], 4, 1).unwrap()),
            [RED, RED, RED, BLUE]
        );
        assert_eq!(
            pixels(&z.decode(&chunks[4], 3, 1).unwrap()),
            [BLUE, BLUE, RED]
        );
    }

    #[test]
    fn fast_tiles_hold_16_bit_pixels() {
        // RGB565, little endian: pure red, then white, as a 2x1 raw tile.
        let chunks = stream(&[vec![0, 0x00, 0xf8, 0xff, 0xff]]);
        let out = pixels(&Zrle::new(Quality::Fast).decode(&chunks[0], 2, 1).unwrap());
        assert_eq!(out, [RED, [255; 4]]);
    }

    #[test]
    fn tiles_are_placed_in_the_rectangle() {
        // 65x1: a full 64 wide tile of red, then a 1x1 tile of blue.
        let chunks = stream(&[vec![1, 0, 0, 255, 1, 255, 0, 0]]);
        let out = pixels(&Zrle::new(Quality::Full).decode(&chunks[0], 65, 1).unwrap());
        assert_eq!(out.len(), 65);
        assert_eq!(out[63], RED);
        assert_eq!(out[64], BLUE);
    }

    #[test]
    fn damaged_data_is_an_error() {
        let chunks = stream(&[vec![0, 1, 2]]);
        assert!(Zrle::new(Quality::Full).decode(&chunks[0], 2, 2).is_err());
        let chunks = stream(&[vec![77]]);
        assert!(Zrle::new(Quality::Full).decode(&chunks[0], 1, 1).is_err());
        assert!(Zrle::new(Quality::Full).decode(b"not zlib", 1, 1).is_err());
    }
}
