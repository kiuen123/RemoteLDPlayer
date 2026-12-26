//! Files LDPlayer keeps under `vms/`.
use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
};

use serde::Serialize;
use serde_json::Value;

use super::InstanceId;

const KEEP_BACKUPS: usize = 5;

#[derive(Debug, PartialEq, Serialize)]
pub struct Macro {
    pub name: String,
    pub duration_ms: u64,
}

/// The recorded macros of one LDPlayer install, by file name without `.record`.
pub fn list_macros(root: &Path) -> Vec<Macro> {
    let entries = fs::read_dir(root.join("vms/operationRecords"));
    let mut found: Vec<Macro> = entries
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            if path.extension() != Some(OsStr::new("record")) {
                return None;
            }
            let record: Value = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
            Some(Macro {
                name: path.file_stem()?.to_str()?.to_owned(),
                duration_ms: record["recordInfo"]["circleDuration"].as_u64()?,
            })
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// A macro from the list, or None. The name is only compared, never made into a path.
pub fn read_macro(root: &Path, name: &str) -> Option<Vec<u8>> {
    fs::read_dir(root.join("vms/operationRecords")).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        let same = path.file_stem() == Some(OsStr::new(name));
        (same && path.extension() == Some(OsStr::new("record"))).then(|| fs::read(path).ok())?
    })
}

fn config_path(root: &Path, id: InstanceId) -> PathBuf {
    root.join(format!("vms/config/leidian{}.config", id.index))
}

/// Size of the instance's config, without opening it.
pub fn config_len(root: &Path, id: InstanceId) -> Option<u64> {
    fs::metadata(config_path(root, id)).ok().map(|m| m.len())
}

/// Copies the config of a stopped instance to `dir` and keeps the newest five copies.
/// LDPlayer has been seen to replace this file with defaults during a launch. This copy is the
/// only time the agent opens a file in `vms/config`. A config of less than half the size of a copy
/// is taken for a broken one and not copied, so that it never pushes out the good copies.
pub fn backup_config(root: &Path, dir: &Path, id: InstanceId, now_ms: u128) -> io::Result<()> {
    let source = config_path(root, id);
    if !source.exists() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    let prefix = format!("{}-", id.to_string().replace(':', "-"));
    let mut copies: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.file_name().and_then(OsStr::to_str).is_some_and(|n| n.starts_with(&prefix)))
        .collect();
    copies.sort(); // the timestamps all have 13 digits
    let sizes = copies.iter().filter_map(|copy| Some(fs::metadata(copy).ok()?.len()));
    if fs::metadata(&source)?.len() < sizes.max().unwrap_or(0) / 2 {
        tracing::warn!("{id}: the config looks broken; the copies in config-backup are kept");
        return Ok(());
    }
    let copy = dir.join(format!("{prefix}{now_ms}.config"));
    fs::copy(source, &copy)?;
    copies.push(copy);
    let old = copies.len().saturating_sub(KEEP_BACKUPS);
    copies[..old].iter().try_for_each(fs::remove_file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_macros_with_their_length_and_skips_broken_files() {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/ld9"));
        assert_eq!(
            list_macros(root),
            [
                Macro { name: "Thợ xây".into(), duration_ms: 2400 },
                Macro { name: "short".into(), duration_ms: 1500 },
            ]
        );
        assert!(list_macros(Path::new("nowhere")).is_empty());
    }

    #[test]
    fn keeps_five_config_backups_per_instance() {
        let tmp = std::env::temp_dir().join(format!("ldr-backup-{}", std::process::id()));
        let (root, dir) = (tmp.join("ld"), tmp.join("backup"));
        fs::create_dir_all(root.join("vms/config")).unwrap();
        fs::write(root.join("vms/config/leidian1.config"), "one").unwrap();
        fs::write(root.join("vms/config/leidian12.config"), "twelve").unwrap();
        let ids: [InstanceId; 2] = ["ld9:1".parse().unwrap(), "ld9:12".parse().unwrap()];
        for n in 0..7u128 {
            for id in ids {
                backup_config(&root, &dir, id, 1_800_000_000_000 + n).unwrap();
            }
        }
        let mut names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names.len(), 10);
        assert_eq!(names[0], "ld9-1-1800000000002.config");
        assert_eq!(fs::read_to_string(dir.join(&names[0])).unwrap(), "one");
        assert_eq!(config_len(&root, ids[1]), Some(6));
        backup_config(&root, &dir, "ld9:5".parse().unwrap(), 0).unwrap();
        fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn a_broken_config_does_not_push_out_the_good_copy() {
        let tmp = std::env::temp_dir().join(format!("ldr-broken-{}", std::process::id()));
        let (root, dir) = (tmp.join("ld"), tmp.join("backup"));
        let config = root.join("vms/config/leidian1.config");
        fs::create_dir_all(root.join("vms/config")).unwrap();
        let id: InstanceId = "ld9:1".parse().unwrap();
        let back_up = |n: u128| backup_config(&root, &dir, id, 1_800_000_000_000 + n).unwrap();
        let sizes = || -> Vec<u64> {
            fs::read_dir(&dir).unwrap().map(|e| e.unwrap().metadata().unwrap().len()).collect()
        };
        fs::write(&config, "x".repeat(100)).unwrap();
        back_up(0);
        fs::write(&config, "x".repeat(40)).unwrap();
        (1..8).for_each(back_up);
        assert_eq!(sizes(), [100]);
        fs::write(&config, "x".repeat(60)).unwrap();
        back_up(8);
        assert_eq!(sizes().len(), 2, "a smaller but whole config is copied");
        // A broken copy from earlier days does not make the next broken config look right.
        fs::write(dir.join("ld9-1-1800000000009.config"), "x").unwrap();
        fs::write(&config, "x").unwrap();
        (10..18).for_each(back_up);
        assert_eq!(sizes().len(), 3);
        fs::remove_dir_all(tmp).unwrap();
    }
}
