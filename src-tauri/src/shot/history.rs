//! Recent screenshots, kept on this Mac with their drawings so they stay editable.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

use super::doc::Doc;
use super::file::About;
use crate::host::AppHandle;

/// Older ones are deleted.
const KEPT: usize = 50;

#[derive(Serialize, Deserialize)]
pub struct Entry {
    pub doc: Doc,
    pub about: About,
    pub taken: DateTime<Local>,
}

pub fn folder(app: &AppHandle) -> Result<PathBuf> {
    Ok(crate::portable::app_data_dir(app).map_err(|e| anyhow::anyhow!("{e}"))?.join("screenshots"))
}

/// When history was last cleared. Holding it also keeps saving and clearing apart.
static CLEARED: Mutex<Option<DateTime<Local>>> = Mutex::new(None);

fn file_name(taken: DateTime<Local>) -> String {
    // UTC, so the order survives a change of clock or time zone.
    format!("{}.json", taken.to_utc().format("%Y%m%d-%H%M%S%3f"))
}

/// The files, oldest first.
fn files(folder: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    all.sort();
    all
}

/// Writes one entry; the same capture replaces its older version. One taken before history was
/// cleared doesn't come back.
pub fn save(folder: &Path, entry: &Entry) -> Result<()> {
    let cleared = super::lock(&CLEARED);
    if cleared.is_some_and(|at| entry.taken <= at) {
        return Ok(());
    }
    std::fs::create_dir_all(folder)?;
    let path = folder.join(file_name(entry.taken));
    let part = path.with_extension("part");
    std::fs::write(&part, serde_json::to_vec(entry)?)
        .and_then(|()| std::fs::rename(&part, &path))
        .inspect_err(|_| drop(std::fs::remove_file(&part)))
        .context("The screenshot could not be kept in history.")?;
    let all = files(folder);
    for old in &all[..all.len().saturating_sub(KEPT)] {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

pub fn read(file: &Path) -> Result<Entry> {
    Ok(serde_json::from_slice(&std::fs::read(file)?)?)
}

/// The files with the time each last changed, newest first.
pub fn newest(folder: &Path) -> Vec<(PathBuf, SystemTime)> {
    let changed = |p: &PathBuf| p.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    files(folder).into_iter().rev().map(|p| (p.clone(), changed(&p))).collect()
}

/// The capture before or after the one taken at `taken`. Files that can't be read are skipped;
/// it fails only when there are others and none can be read.
pub fn beside(folder: &Path, taken: DateTime<Local>, back: bool) -> Result<Option<Entry>> {
    let own = file_name(taken);
    let is = |p: &PathBuf, order| p.file_name().is_some_and(|n| n.to_string_lossy().as_ref().cmp(own.as_str()) == order);
    let all = files(folder);
    let others: Vec<&PathBuf> = if back {
        all.iter().rev().filter(|p| is(p, std::cmp::Ordering::Less)).collect()
    } else {
        all.iter().filter(|p| is(p, std::cmp::Ordering::Greater)).collect()
    };
    let mut failed = None;
    for file in others {
        match read(file) {
            Ok(entry) => return Ok(Some(entry)),
            Err(e) => failed = Some(e),
        }
    }
    failed.map_or(Ok(None), Err)
}

pub fn clear(folder: &Path) -> Result<()> {
    let mut cleared = super::lock(&CLEARED);
    *cleared = Some(Local::now());
    remove_parts(folder);
    for file in files(folder) {
        std::fs::remove_file(file)?;
    }
    Ok(())
}

/// Deletes what a save left behind when the app stopped in the middle of it.
pub fn remove_parts(folder: &Path) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.path().extension().is_some_and(|ending| ending == "part") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::doc::{tests::*, Kind};
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn shots_come_back_with_their_drawings() {
        let folder = std::env::temp_dir().join(format!("multitoad-history-{}", std::process::id()));
        let at = |s| Local.with_ymd_and_hms(2026, 12, 30, 10, 0, s).unwrap();
        for s in 1..=3 {
            let mut d = doc(20 + s, 10);
            d.base.scale = 2.0;
            let picture = d.base.clone();
            d.add(mark(Kind::Overlay { rect: super::super::Rect::new(1.0, 1.0, 5.0, 5.0), picture, clear: 5 }));
            save(&folder, &Entry { doc: d, about: About::default(), taken: at(s) }).unwrap();
        }
        let before = beside(&folder, at(3), true).unwrap().unwrap();
        assert_eq!((before.taken, before.doc.base.width, before.doc.base.scale), (at(2), 22, 2.0));
        assert!(matches!(before.doc.marks[0].kind, Kind::Overlay { clear: 5, .. }));
        assert!(beside(&folder, at(1), true).unwrap().is_none() && beside(&folder, at(3), false).unwrap().is_none());
        // A damaged file is passed over.
        std::fs::write(folder.join(file_name(at(2))), "{").unwrap();
        let e = beside(&folder, at(1), false).unwrap().unwrap();
        assert_eq!(e.taken, at(3));
        // With nothing readable left on that side, it says so.
        std::fs::write(folder.join(file_name(at(1))), "{").unwrap();
        assert!(beside(&folder, at(3), true).is_err());
        for s in 4..=59 {
            save(&folder, &Entry { doc: e.doc.clone(), about: About::default(), taken: at(s) }).unwrap();
        }
        assert_eq!(files(&folder).len(), KEPT);
        std::fs::write(folder.join("left.part"), "{").unwrap();
        clear(&folder).unwrap();
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        // A save that was still waiting doesn't bring a cleared one back; a new one is kept.
        let late = |taken| save(&folder, &Entry { doc: e.doc.clone(), about: About::default(), taken }).unwrap();
        late(Local::now() - chrono::Duration::seconds(5));
        assert!(files(&folder).is_empty());
        late(Local::now() + chrono::Duration::seconds(5));
        assert_eq!(files(&folder).len(), 1);
        clear(&folder).unwrap();
        *super::super::lock(&CLEARED) = None;
        std::fs::remove_dir(&folder).unwrap();
    }
}
