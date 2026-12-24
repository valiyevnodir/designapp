//! Pictures waiting on the disk instead of in memory: ones just placed
//! (until the next save copies them into the working file) and ones made for
//! an export (until they are copied into it).
//!
//! The file has no name (on Linux, macOS and the like): the system frees its
//! space when the last picture using it is gone, also after a crash.

use crate::image::{ImageData, OpenFile, OriginalData, Span};
use std::fs::File;
use std::io::{self, Seek, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Smaller ones stay in memory.
const SMALL: usize = 64 * 1024;

pub struct Spill {
    /// Its end, where the next one goes.
    out: Mutex<File>,
    file: Arc<OpenFile>,
}

impl Spill {
    /// A new one in `folder` (made if missing). Not in the system's folder
    /// for temporary files: on many computers that one is in memory.
    pub fn new(folder: &Path) -> io::Result<Spill> {
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        std::fs::create_dir_all(folder)?;
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = folder.join(format!(".pictures-{}-{n}.tmp", std::process::id()));
        // One left by a crashed program that had the same number.
        let _ = std::fs::remove_file(&path);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let out = options.open(&path)?;
        let file = OpenFile::open(&path);
        // Both stay open; only the name goes.
        let _ = std::fs::remove_file(&path);
        Ok(Spill { out: Mutex::new(out), file: file? })
    }

    pub(crate) fn file(&self) -> Arc<OpenFile> {
        self.file.clone()
    }

    pub(crate) fn add(&self, bytes: &[u8], packed: bool) -> io::Result<Span> {
        let mut out = self.out.lock().unwrap_or_else(|e| e.into_inner());
        let offset = out.seek(io::SeekFrom::End(0))?;
        out.write_all(bytes)?;
        Ok(Span { offset, len: bytes.len() as u64, packed })
    }

    /// The same picture, kept on the disk (as it is when it is small, there
    /// already, or the disk refuses). `pack`: pixels packed as the working
    /// file has them.
    pub fn keep(&self, data: ImageData, pack: bool) -> ImageData {
        let put = |bytes: &[u8]| -> Option<Span> {
            if pack {
                let (packed, smaller) = crate::pdf::packed_pixels(bytes);
                if smaller {
                    return self.add(&packed, true).ok();
                }
            }
            self.add(bytes, false).ok()
        };
        let kept = match &data {
            ImageData::Jpeg { bytes, .. } | ImageData::Packed { bytes, .. } if bytes.len() >= SMALL => {
                self.add(bytes, false).ok().and_then(|span| data.in_file(&self.file, span, None))
            }
            ImageData::Pixels { data: pixels, alpha, .. } if pixels.len() >= SMALL => put(pixels).and_then(|main| {
                let mask = match alpha {
                    Some(a) => Some(put(a)?),
                    None => None,
                };
                data.in_file(&self.file, main, mask)
            }),
            _ => None,
        };
        kept.unwrap_or(data)
    }

    /// The same for a picture's original file.
    pub fn keep_original(&self, data: OriginalData) -> OriginalData {
        let OriginalData::Memory(bytes) = &data else { return data };
        if bytes.len() < SMALL {
            return data;
        }
        let mut stream = lopdf::Stream::new(lopdf::Dictionary::new(), bytes.to_vec());
        let _ = stream.compress();
        let span = if stream.content.len() < bytes.len() { self.add(&stream.content, true) } else { self.add(bytes, false) };
        match span {
            Ok(span) => OriginalData::InFile { key: crate::image::bytes_key(bytes), span, file: self.file() },
            Err(_) => data,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::{Look, Original};

    fn noise(n: usize) -> Vec<u8> {
        let mut x = 88172645463325252u64;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    #[test]
    fn pictures_come_back_exactly_and_nothing_is_left_behind() {
        let dir = std::env::temp_dir().join(format!("designapp-spill-{}", std::process::id()));
        let spill = Spill::new(&dir).unwrap();
        #[cfg(unix)]
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "no name on the disk");
        let plain = vec![7u8; 90_000];
        for data in [
            ImageData::Pixels { width: 300, height: 100, look: Look::plain(3), data: noise(90_000), alpha: Some(plain[..30_000].to_vec()) },
            ImageData::Pixels { width: 300, height: 100, look: Look::plain(3), data: plain.clone(), alpha: None },
            ImageData::Jpeg { bytes: noise(80_000), width: 9, height: 9, components: 3, orientation: 6 },
        ] {
            for pack in [false, true] {
                let kept = spill.keep(data.clone(), pack);
                assert!(kept.is_in_file());
                assert_eq!(kept.key(), data.key());
                assert_eq!(kept.in_memory().unwrap().as_ref(), &data);
            }
        }
        for bytes in [plain, noise(80_000)] {
            let original = Original { name: "a.tif".into(), data: spill.keep_original(OriginalData::Memory(Arc::new(bytes.clone()))) };
            assert!(original.is_in_file());
            assert_eq!(*original.bytes().unwrap(), bytes);
        }
        let small = ImageData::Jpeg { bytes: noise(100), width: 1, height: 1, components: 3, orientation: 1 };
        assert!(!spill.keep(small, true).is_in_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
