//! File names, saving, and the clipboard.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Local};
use objc2_app_kit::{NSPasteboard, NSPasteboardTypePNG, NSPasteboardTypeString};
use objc2_foundation::{NSData, NSString};

use super::Picture;

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    #[default]
    Png,
    /// PNG for screens and drawings, JPEG for photos.
    Auto,
}

pub const DEFAULT_NAME: &str = "Screenshot %Y-%m-%d at %H.%M.%S";

/// What a name can hold about the shot.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct About {
    pub app: String,
    pub title: String,
}

/// The file name (without its ending) that `template` gives. `%n` is the app, `%t` the window's
/// title and `%Q` a short code that sorts by time; the rest are the usual date codes.
pub fn name(template: &str, at: DateTime<Local>, about: &About) -> String {
    let mut out = String::new();
    let mut letters = template.chars();
    while let Some(c) = letters.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match letters.next() {
            Some('n') => out.push_str(&about.app),
            Some('t') => out.push_str(&about.title),
            Some('Q') => out.push_str(&time_code(at.timestamp())),
            Some(code) if "YmdHIMSpjAaWbBy".contains(code) => {
                out.push_str(&at.format(&format!("%{code}")).to_string());
            }
            Some('%') | None => out.push('%'),
            Some(other) => out.extend(['%', other]),
        }
    }
    let clean = clean(&out);
    if clean.is_empty() {
        name(DEFAULT_NAME, at, about)
    } else {
        clean
    }
}

/// Seconds since 2020 as seven letters, so names sort by time.
fn time_code(seconds: i64) -> String {
    let mut left = (seconds - 1_577_836_800).max(0);
    let mut code = [b'a'; 7];
    for letter in code.iter_mut().rev() {
        *letter = b'a' + (left % 26) as u8;
        left /= 26;
    }
    code.iter().map(|b| char::from(*b)).collect()
}

/// Removes what a file name can't have, and keeps room for " (2).png" in the 255 byte limit.
fn clean(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| if c == '/' || c == ':' || c == '\\' { '-' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    let mut short = safe.trim().trim_start_matches('.').trim();
    while short.len() > 200 {
        let last = short.char_indices().next_back().map_or(0, |(at, _)| at);
        short = &short[..last];
    }
    short.trim_end().to_string()
}

/// The bytes to save and the file ending they need.
pub fn encode(picture: &Picture, format: Format, plain_size: bool) -> Result<(Vec<u8>, &'static str)> {
    let smaller;
    let picture = if plain_size && picture.scale > 1.0 {
        let to = |v: u32| ((v as f32 / picture.scale).round() as u32).max(1);
        smaller = picture.resized(to(picture.width), to(picture.height), 1.0)?;
        &smaller
    } else {
        picture
    };
    let png = picture.png()?;
    if format == Format::Auto && png.len() > 300_000 && picture.is_opaque() {
        let jpeg = picture.jpeg()?;
        // Flat screens stay sharp as PNG; only a photo shrinks this much.
        if jpeg.len() * 3 < png.len() {
            return Ok((jpeg, "jpg"));
        }
    }
    Ok((png, "png"))
}

/// Writes a new file and never replaces one; a taken name gets " (2)".
pub fn save(folder: &Path, name: &str, ending: &str, bytes: &[u8]) -> Result<PathBuf> {
    std::fs::create_dir_all(folder)
        .with_context(|| format!("The folder {} can't be used.", folder.display()))?;
    for count in 1..10_000 {
        let extra = if count == 1 { String::new() } else { format!(" ({count})") };
        let path = folder.join(format!("{name}{extra}.{ending}"));
        let mut file = match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(e).with_context(|| format!("Can't save in {}.", folder.display()))
            }
        };
        if let Err(e) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            // Half a picture is worse than none.
            let _ = std::fs::remove_file(&path);
            return Err(e).context("The picture could not be saved.");
        }
        return Ok(path);
    }
    bail!("Too many files have this name.")
}

/// Puts the picture on the clipboard. The data is handed over at once, so it stays after the
/// editor or the app closes.
pub fn copy(picture: &Picture) -> Result<()> {
    let png = NSData::with_bytes(&picture.png()?);
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    // SAFETY: a constant AppKit always exports.
    if !board.setData_forType(Some(&png), unsafe { NSPasteboardTypePNG }) {
        bail!("The picture could not be copied.");
    }
    Ok(())
}

pub fn copy_text(text: &str) -> Result<()> {
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    // SAFETY: a constant AppKit always exports.
    if !board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString }) {
        bail!("The text could not be copied.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 30, 9, 5, 7).unwrap()
    }

    #[test]
    fn names_follow_the_template() {
        let about = About {
            app: "A/B: Player".into(),
            title: "..\nHidden".into(),
        };
        assert_eq!(name(DEFAULT_NAME, at(), &about), "Screenshot 2026-12-30 at 09.05.07");
        assert_eq!(name("%n %y%b %%", at(), &about), "A-B- Player 26Dec %");
        assert_eq!(name("%t", at(), &about), "Hidden");
        assert_eq!(name("50% %z %", at(), &about), "50% %z %");
    }

    #[test]
    fn a_name_is_never_empty_or_too_long() {
        let about = About {
            title: "हिन्दी ".repeat(80),
            ..About::default()
        };
        assert!(name("%t", at(), &about).len() <= 200);
        assert!(name("%n", at(), &about).starts_with("Screenshot"));
        assert!(name("///", at(), &about).starts_with("---"));
    }

    #[test]
    fn time_codes_sort_by_time() {
        assert!(time_code(1_800_000_000) < time_code(1_800_000_001));
        assert_eq!(time_code(0), "aaaaaaa");
    }

    #[test]
    fn saving_never_replaces_a_file() {
        let folder = tempfile::tempdir().unwrap();
        let deep = folder.path().join("new/folder");
        let first = save(&deep, "a", "png", b"1").unwrap();
        let second = save(&deep, "a", "png", b"2").unwrap();
        assert_eq!(second.file_name().unwrap(), "a (2).png");
        assert_eq!(std::fs::read(first).unwrap(), b"1");
        assert!(save(&deep.join("a.png"), "b", "png", b"3").is_err());
    }

    #[test]
    fn half_size_and_photos() {
        // Noise stands in for a photo, a flat colour for a screen.
        let mut seed = 7u32;
        let noise: Vec<u8> = (0..600 * 600 * 4)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                if i % 4 == 3 { 255 } else { (seed >> 27) as u8 + 100 }
            })
            .collect();
        let photo = Picture::new(600, 600, 2.0, noise).unwrap();
        assert_eq!(encode(&photo, Format::Png, false).unwrap().1, "png");
        let flat = Picture::new(600, 600, 2.0, vec![255; 600 * 600 * 4]).unwrap();
        let (bytes, ending) = encode(&flat, Format::Auto, true).unwrap();
        let back = Picture::decode(&bytes).unwrap();
        assert_eq!((ending, back.width, back.scale), ("png", 300, 1.0));
    }
}
