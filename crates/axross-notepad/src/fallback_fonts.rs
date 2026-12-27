//! Fonts for what the built-in ones cannot draw: CJK, Arabic, Hebrew, Indic, emoji, the control
//! pictures. The editor ships a monospace Latin font only; for any other character the system's
//! fonts are asked, by file path (no font-discovery crate: a short list of the places the
//! platforms keep theirs), and a font is used only if its character map has the character.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use egui::{FallbackRequest, FontData, FontFamily, FontInsert, FontPriority, FontProvider, InsertFontFamily};

/// Install the provider (once, at start).
pub fn install(ctx: &egui::Context) {
    ctx.add_font_provider(Arc::new(Fallback { files: Mutex::new(HashMap::new()) }));
}

struct Fallback {
    /// A font file read once (`None`: not there or not a font).
    files: Mutex<HashMap<PathBuf, Option<Arc<Vec<u8>>>>>,
}

impl FontProvider for Fallback {
    fn font_for(&self, req: &FallbackRequest<'_>) -> Option<FontInsert> {
        let ch = req.cluster.chars().next()?;
        for path in candidates(ch) {
            let Some(data) = self.load(&path) else { continue };
            let bytes: &[u8] = (*data).as_ref();
            let face = (0..face_count(bytes)).find(|&i| covers(bytes, i, ch));
            if let Some(index) = face {
                let name = format!("system:{}#{index}", path.display());
                return Some(FontInsert::new(
                    &name,
                    FontData::from_blob(data, index),
                    [FontFamily::Monospace, FontFamily::Proportional]
                        .into_iter()
                        .map(|family| InsertFontFamily { family, priority: FontPriority::Lowest })
                        .collect(),
                ));
            }
        }
        None
    }
}

impl Fallback {
    fn load(&self, path: &PathBuf) -> Option<egui::epaint::text::Blob> {
        let mut files = self.files.lock().ok()?;
        let entry = files.entry(path.clone()).or_insert_with(|| {
            let meta = std::fs::metadata(path).ok()?;
            // (a font file is a few MB; a CJK collection up to about 100 MB)
            if !meta.is_file() || meta.len() > 200 << 20 {
                return None;
            }
            std::fs::read(path).ok().map(Arc::new)
        });
        entry.clone().map(|a| a as egui::epaint::text::Blob)
    }
}

/// Which font files to look at for a character, most likely first.
fn candidates(ch: char) -> Vec<PathBuf> {
    let cjk = matches!(ch as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF);
    let emoji = matches!(ch as u32, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF);
    let mut v: Vec<&str> = vec![];
    let cjk_files = [
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        "/System/Library/Fonts/PingFang.ttc",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/System/Library/Fonts/AppleSDGothicNeo.ttc",
        "/Library/Fonts/Arial Unicode.ttf",
    ];
    let emoji_files = [
        "/usr/share/fonts/truetype/noto/NotoEmoji-Regular.ttf",
        "/usr/share/fonts/noto/NotoEmoji-Regular.ttf",
        "/usr/share/fonts/google-noto-emoji/NotoEmoji-Regular.ttf",
        "/usr/share/fonts/truetype/ancient-scripts/Symbola_hint.ttf",
        "/usr/share/fonts/truetype/unifont/unifont.ttf",
        "/System/Library/Fonts/Apple Symbols.ttf",
    ];
    let general = [
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/dejavu/DejaVuSansMono.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansHebrew-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansDevanagari-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf",
        "/usr/share/fonts/truetype/freefont/FreeMono.ttf",
        "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
        "/usr/share/fonts/truetype/unifont/unifont.ttf",
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/System/Library/Fonts/Apple Symbols.ttf",
        "/System/Library/Fonts/Supplemental/Courier New.ttf",
        "/System/Library/Fonts/Menlo.ttc",
    ];
    if cjk {
        v.extend(cjk_files);
        v.extend(general);
    } else if emoji {
        v.extend(emoji_files);
        v.extend(general);
        v.extend(cjk_files);
    } else {
        v.extend(general);
        v.extend(emoji_files);
        v.extend(cjk_files);
    }
    let mut out: Vec<PathBuf> = v.into_iter().map(PathBuf::from).collect();
    // Windows keeps its fonts in one folder
    if cfg!(windows) {
        let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let names: &[&str] = if cjk {
            &["msyh.ttc", "YuGothR.ttc", "meiryo.ttc", "malgun.ttf", "simsun.ttc", "seguisym.ttf"]
        } else if emoji {
            &["seguisym.ttf", "seguiemj.ttf", "segoeui.ttf"]
        } else {
            &["consola.ttf", "segoeui.ttf", "seguisym.ttf", "arial.ttf", "tahoma.ttf", "msyh.ttc"]
        };
        out.splice(0..0, names.iter().map(|n| root.join("Fonts").join(n)));
    }
    out
}

// ---------------------------------------------------------------- a font's character map

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// How many faces the file has (a collection: `ttcf`).
fn face_count(b: &[u8]) -> u32 {
    if b.get(0..4) == Some(b"ttcf") { be32(b, 8).unwrap_or(0).min(32) } else { 1 }
}

/// Does face `index` of the font file have a glyph for `ch`?
fn covers(b: &[u8], index: u32, ch: char) -> bool {
    covers_inner(b, index, ch as u32).unwrap_or(false)
}

fn covers_inner(b: &[u8], index: u32, cp: u32) -> Option<bool> {
    let base = if b.get(0..4) == Some(b"ttcf") { be32(b, 12 + 4 * index as usize)? as usize } else { 0 };
    let tables = be16(b, base + 4)? as usize;
    let mut cmap = None;
    for i in 0..tables {
        let rec = base + 12 + 16 * i;
        if b.get(rec..rec + 4)? == b"cmap" {
            cmap = Some(be32(b, rec + 8)? as usize);
        }
    }
    let cmap = cmap?;
    let n = be16(b, cmap + 2)? as usize;
    let mut found = false;
    for i in 0..n {
        let rec = cmap + 4 + 8 * i;
        let (plat, enc) = (be16(b, rec)?, be16(b, rec + 2)?);
        // Unicode tables only (3/1 BMP, 3/10 full, platform 0)
        if !(plat == 0 || (plat == 3 && (enc == 1 || enc == 10))) {
            continue;
        }
        let sub = cmap + be32(b, rec + 4)? as usize;
        match be16(b, sub)? {
            4 => {
                if cp > 0xFFFF {
                    continue;
                }
                let segs = (be16(b, sub + 6)? / 2) as usize;
                let ends = sub + 14;
                let starts = ends + 2 * segs + 2;
                let deltas = starts + 2 * segs;
                let offsets = deltas + 2 * segs;
                for s in 0..segs {
                    let end = be16(b, ends + 2 * s)? as u32;
                    if cp > end {
                        continue;
                    }
                    let start = be16(b, starts + 2 * s)? as u32;
                    if cp < start {
                        break;
                    }
                    let ro = be16(b, offsets + 2 * s)? as usize;
                    let glyph = if ro == 0 {
                        (cp as u16).wrapping_add(be16(b, deltas + 2 * s)?)
                    } else {
                        let at = offsets + 2 * s + ro + 2 * (cp - start) as usize;
                        match be16(b, at)? {
                            0 => 0,
                            g => g.wrapping_add(be16(b, deltas + 2 * s)?),
                        }
                    };
                    if glyph != 0 {
                        found = true;
                    }
                    break;
                }
            }
            12 => {
                let groups = be32(b, sub + 12)? as usize;
                for g in 0..groups.min(1 << 20) {
                    let at = sub + 16 + 12 * g;
                    let (s, e) = (be32(b, at)?, be32(b, at + 4)?);
                    if cp < s {
                        break;
                    }
                    if cp <= e {
                        found = be32(b, at + 8)? + (cp - s) != 0;
                        break;
                    }
                }
            }
            _ => {}
        }
        if found {
            return Some(true);
        }
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_character_map_of_a_real_font_is_read() {
        let p = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";
        let Ok(b) = std::fs::read(p) else { return };
        assert!(covers(&b, 0, 'a'));
        assert!(covers(&b, 0, 'ж'));
        assert!(covers(&b, 0, 'ب'));
        assert!(covers(&b, 0, '\u{240D}'));
        assert!(!covers(&b, 0, '日'));
        assert!(!covers(&b[..100], 0, 'a'));
    }

    #[test]
    fn garbage_is_not_a_font() {
        assert_eq!(face_count(&[1, 2, 3]), 1);
        assert!(!covers(&[0; 64], 0, 'a'));
        assert!(!covers(b"ttcf\0\x01\0\0\xff\xff\xff\xff", 0, 'a'));
    }
}
