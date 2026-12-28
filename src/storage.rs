use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Volume {
    pub key: String,
    pub mount: PathBuf,
    pub filesystem: String,
    pub total: u64,
    pub free: u64,
}

pub(crate) fn unescape(field: &str) -> PathBuf {
    let bytes = field.as_bytes();
    let mut decoded = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1..=i + 3]
                .iter()
                .all(|b| (b'0'..=b'7').contains(b))
        {
            let a = bytes[i + 1] - b'0';
            if a < 4 {
                decoded.push(a * 64 + (bytes[i + 2] - b'0') * 8 + bytes[i + 3] - b'0');
                i += 4;
                continue;
            }
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    std::ffi::OsString::from_vec(decoded).into()
}

#[derive(Debug)]
pub(crate) struct Mount {
    pub mount: PathBuf,
    pub fs: String,
    pub dev: String,
    pub source: PathBuf,
    pub opts: String,
}

pub(crate) fn mounts(path: &Path) -> Result<Vec<Mount>> {
    fs::read_to_string(path)?
        .lines()
        .map(|line| {
            let (before, after) = line
                .split_once(" - ")
                .ok_or_else(|| anyhow::anyhow!("Malformed mountinfo"))?;
            let fields: Vec<_> = before.split_ascii_whitespace().collect();
            let tail: Vec<_> = after.split_ascii_whitespace().collect();
            ensure!(
                fields.len() >= 6 && tail.len() >= 3,
                "Malformed mountinfo record"
            );
            Ok(Mount {
                mount: unescape(fields[4]),
                fs: tail[0].into(),
                dev: fields[2].into(),
                source: unescape(tail[1]),
                opts: tail[2].into(),
            })
        })
        .collect()
}

pub fn volumes() -> Result<Vec<Volume>> {
    let mut mounts = mounts(Path::new("/proc/self/mountinfo"))?;
    mounts.sort_by_key(|m| {
        (
            m.mount != Path::new("/"),
            m.mount.components().count(),
            m.mount.clone(),
        )
    });
    let mut volumes = Vec::new();
    let mut seen = HashSet::new();
    for m in mounts {
        if m.mount != Path::new("/")
            && !(m.mount == Path::new("/tmp") && m.fs == "tmpfs")
            && !matches!(
                m.fs.as_str(),
                "btrfs"
                    | "ext2"
                    | "ext3"
                    | "ext4"
                    | "xfs"
                    | "f2fs"
                    | "zfs"
                    | "bcachefs"
                    | "vfat"
                    | "exfat"
                    | "ntfs3"
            )
        {
            continue;
        }
        let Ok(stat) = rustix::fs::statvfs(&m.mount) else {
            continue;
        };
        let visible = stat
            .f_blocks
            .saturating_sub(stat.f_bfree.saturating_sub(stat.f_bavail));
        let total = visible.saturating_mul(stat.f_frsize);
        if total == 0 {
            continue;
        }
        // Btrfs can report different statfs IDs across subvolumes. Use the
        // mount source for the physical pool.
        let key = if m.fs == "btrfs" {
            let source = m.source.canonicalize().unwrap_or(m.source);
            format!("{}:{}", m.fs, source.display())
        } else {
            format!("{}:{}:{:x}", m.fs, m.dev, stat.f_fsid)
        };
        if seen.insert(key.clone()) {
            volumes.push(Volume {
                key,
                mount: m.mount,
                filesystem: m.fs,
                total,
                free: stat.f_bavail.saturating_mul(stat.f_frsize),
            });
        }
    }
    Ok(volumes)
}

pub fn free_delta(before: &[Volume], after: &[Volume]) -> Option<i64> {
    let previous: HashMap<_, _> = before.iter().map(|v| (&v.key, v)).collect();
    let mut comparable = false;
    let mut total = 0i128;
    for volume in after {
        if let Some(old) = previous.get(&volume.key) {
            comparable = true;
            total += i128::from(volume.free) - i128::from(old.free);
        }
    }
    comparable.then_some(total.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64)
}

pub fn bytes(n: u64) -> String {
    let mut value = n as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if unit == "EiB" || value < 1024.0 {
            return if unit == "B" {
                format!("{n} B")
            } else {
                format!("{value:.1} {unit}")
            };
        }
        value /= 1024.0;
    }
    unreachable!()
}

pub fn percent_free(m: &Volume) -> f64 {
    (m.free as f64 / m.total as f64).clamp(0.0, 1.0)
}
