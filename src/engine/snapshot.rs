//! CPU-readable pixel snapshots and baseline comparison with tolerance.
//!
//! A [`Snapshot`] is the offscreen frame copied back into host memory; the
//! custom `.rsui-snap` format stores width/height followed by raw RGBA bytes,
//! so baselines can be diffed without any image encoder. Baselines live under
//! `tests/snapshots/baselines/` (override with `RSUI_SNAP_DIR`); set
//! `RSUI_SNAP_UPDATE=1` to regenerate them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Per-channel delta (0..=255) counted as identical when comparing snapshots.
pub const CHANNEL_TOLERANCE: u8 = 4;
/// Acceptable fraction of differing pixels for a snapshot to pass.
pub const MAX_DIFF_RATIO: f64 = 0.02;
/// Acceptable worst single-channel delta.
pub const MAX_CHANNEL_DIFF: u8 = 64;

/// CPU-readable pixel snapshot of one rendered frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// Frame width in physical pixels.
    pub width: u32,
    /// Frame height in physical pixels.
    pub height: u32,
    /// Row-major RGBA bytes, 4 bytes per pixel.
    pub pixels: Vec<u8>,
}

/// Per-pixel drift summary between two snapshots.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SnapDiff {
    /// Total pixel count.
    pub total: usize,
    /// Pixels outside the per-channel tolerance.
    pub different: usize,
    /// Fraction of differing pixels (`different / total`).
    pub ratio: f64,
    /// Largest single-channel absolute difference.
    pub max_channel_diff: u8,
    /// Mean absolute channel difference over all channels.
    pub mean_channel_diff: f64,
}

impl Snapshot {
    /// Compares `self` against `other`; dimensions must match.
    ///
    /// A pixel counts as matching when every channel's absolute difference is
    /// at most `tol`.
    #[must_use]
    pub fn compare(&self, other: &Snapshot, tol: u8) -> SnapDiff {
        assert_eq!(self.width, other.width, "snapshot width mismatch");
        assert_eq!(self.height, other.height, "snapshot height mismatch");
        let total = (self.width * self.height) as usize;
        let mut different = 0usize;
        let mut max_diff = 0u8;
        let mut acc: u64 = 0;
        for pixel in 0..total {
            let base = pixel * 4;
            let mut pixel_ok = true;
            for channel in 0..4 {
                let delta = self.pixels[base + channel].abs_diff(other.pixels[base + channel]);
                acc += u64::from(delta);
                max_diff = max_diff.max(delta);
                if delta > tol {
                    pixel_ok = false;
                }
            }
            if !pixel_ok {
                different += 1;
            }
        }
        let channels = self.pixels.len() as f64;
        SnapDiff {
            total,
            different,
            ratio: different as f64 / total.max(1) as f64,
            max_channel_diff: max_diff,
            mean_channel_diff: acc as f64 / channels.max(1.0),
        }
    }

    /// Writes the snapshot in the custom `.rsui-snap` binary format.
    ///
    /// Layout: magic `RSUI1`, `u32 LE` width, `u32 LE` height, RGBA bytes.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut out = Vec::with_capacity(13 + self.pixels.len());
        out.extend_from_slice(b"RSUI1");
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&self.pixels);
        fs::write(path, out)
    }

    /// Loads a snapshot previously written by [`Snapshot::save`].
    pub fn load(path: &Path) -> io::Result<Self> {
        let bytes = fs::read(path)?;
        if bytes.len() < 13 || &bytes[0..5] != b"RSUI1" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "bad snapshot header (expected RSUI1)",
            ));
        }
        let width = u32::from_le_bytes(
            bytes[5..9]
                .try_into()
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "truncated width"))?,
        );
        let height = u32::from_le_bytes(
            bytes[9..13]
                .try_into()
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "truncated height"))?,
        );
        let expected = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "overflow"))?
            * 4;
        if bytes.len() != 13 + expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "snapshot pixel size mismatch",
            ));
        }
        Ok(Snapshot {
            width,
            height,
            pixels: bytes[13..].to_vec(),
        })
    }
}

impl Snapshot {
    /// Encodes the frame as an RGBA8 PNG (uncompressed DEFLATE blocks).
    ///
    /// The engine build has no PNG dependency, so this writer emits a valid
    /// PNG using stored (uncompressed) zlib blocks: files are larger than a
    /// compressed PNG but open in every viewer and need only ~60 lines of code.
    #[must_use]
    pub fn encode_png(&self) -> Vec<u8> {
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &byte in bytes {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
                }
            }
            !crc
        }
        fn adler32(bytes: &[u8]) -> u32 {
            let (mut a, mut b) = (1u32, 0u32);
            for &byte in bytes {
                a = (a + u32::from(byte)) % 65521;
                b = (b + a) % 65521;
            }
            (b << 16) | a
        }
        fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let start = out.len();
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            let crc = crc32(&out[start..]);
            out.extend_from_slice(&crc.to_be_bytes());
        }
        let mut out = Vec::with_capacity(64 + self.pixels.len());
        out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&self.width.to_be_bytes());
        ihdr.extend_from_slice(&self.height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &ihdr);
        // Raw scanlines: filter byte 0 followed by RGBA pixels.
        let row = self.width as usize * 4;
        let mut raw = Vec::with_capacity((row + 1) * self.height as usize);
        for y in 0..self.height as usize {
            raw.push(0);
            raw.extend_from_slice(&self.pixels[y * row..(y + 1) * row]);
        }
        // zlib stream with stored DEFLATE blocks (max 65535 bytes each).
        let mut z = Vec::with_capacity(raw.len() + raw.len() / 65535 * 5 + 16);
        z.extend_from_slice(&[0x78, 0x01]);
        let mut offset = 0usize;
        while offset < raw.len() {
            let len = (raw.len() - offset).min(65_535);
            let final_block = offset + len == raw.len();
            z.push(u8::from(final_block));
            z.extend_from_slice(&(len as u16).to_le_bytes());
            z.extend_from_slice(&(!(len as u16)).to_le_bytes());
            z.extend_from_slice(&raw[offset..offset + len]);
            offset += len;
        }
        z.extend_from_slice(&adler32(&raw).to_be_bytes());
        chunk(&mut out, b"IDAT", &z);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    /// Writes the snapshot to `path` as a PNG image.
    ///
    /// # Errors
    /// Returns an I/O error when the file cannot be written.
    pub fn save_png(&self, path: &Path) -> io::Result<()> {
        fs::write(path, self.encode_png())
    }
}

/// Directory used for baseline snapshots (overridable with `RSUI_SNAP_DIR`).
#[must_use]
pub fn baseline_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("RSUI_SNAP_DIR") {
        return PathBuf::from(dir);
    }
    PathBuf::from("tests/snapshots/baselines")
}

/// Path of the baseline file for `name` on the current platform.
///
/// Windows (GDI) and Unix (FreeType) rasterise glyphs differently, so each
/// platform keeps its own baseline file; Windows keeps the historical
/// extension-less name so existing committed baselines stay valid.
#[must_use]
pub fn baseline_path(name: &str) -> PathBuf {
    let dir = baseline_dir();
    #[cfg(windows)]
    {
        dir.join(format!("{name}.rsui-snap"))
    }
    #[cfg(not(windows))]
    {
        dir.join(format!("{name}-{}.rsui-snap", std::env::consts::OS))
    }
}

/// Saves the baseline when missing or `RSUI_SNAP_UPDATE=1`; otherwise compares
/// the current snapshot against it.
///
/// # Errors
/// Returns a human-readable mismatch when the snapshot drifts outside
/// [`CHANNEL_TOLERANCE`] / [`MAX_DIFF_RATIO`] / [`MAX_CHANNEL_DIFF`].
pub fn check_baseline(name: &str, snap: &Snapshot) -> Result<(), String> {
    let path = baseline_path(name);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let update = std::env::var("RSUI_SNAP_UPDATE").is_ok();
    if update || !path.exists() {
        snap.save(&path).map_err(|error| error.to_string())?;
        return Ok(());
    }
    let base = Snapshot::load(&path).map_err(|error| error.to_string())?;
    let diff = snap.compare(&base, CHANNEL_TOLERANCE);
    if diff.ratio <= MAX_DIFF_RATIO && diff.max_channel_diff <= MAX_CHANNEL_DIFF {
        Ok(())
    } else {
        Err(format!(
            "snapshot `{name}` drifted: {}/{} pixels differ ({:.2}%), max channel diff {}, mean {:.2}",
            diff.different,
            diff.total,
            diff.ratio * 100.0,
            diff.max_channel_diff,
            diff.mean_channel_diff
        ))
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_encoding_writes_valid_signature_and_ihdr() {
        let snap = Snapshot {
            width: 2,
            height: 1,
            pixels: vec![255, 0, 0, 255, 0, 255, 0, 128],
        };
        let png = snap.encode_png();
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(&png[16..20], &2u32.to_be_bytes());
        assert_eq!(&png[20..24], &1u32.to_be_bytes());
        assert!(png.windows(4).any(|window| window == b"IDAT"));
        assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
    }

}
