use crate::{
    command::{env_path, read, system},
    model::{Category, Item, Target},
};
use anyhow::{Context, Result, bail, ensure};
use rustix::fs::{self as fd, AtFlags, FileType, Mode, OFlags, RenameFlags, Stat};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ffi::{CString, OsStr},
    fs,
    io::Read,
    os::fd::{AsRawFd, OwnedFd},
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const WEEK: i64 = 7 * 24 * 60 * 60;
const KEEP_VERSIONS: usize = 3;
const DIRECTORY: OFlags = OFlags::DIRECTORY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

#[link(name = "alpm")]
unsafe extern "C" {
    fn alpm_pkg_vercmp(a: *const libc::c_char, b: *const libc::c_char) -> libc::c_int;
}

fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let a = CString::new(a).expect("validated version");
    let b = CString::new(b).expect("validated version");
    // Both pointers refer to live NUL-terminated strings.
    unsafe { alpm_pkg_vercmp(a.as_ptr(), b.as_ptr()) }.cmp(&0)
}

pub(super) fn basedir(key: &str, default: &str) -> Option<PathBuf> {
    env_path(key).or_else(|| env_path("HOME").map(|p| p.join(default)))
}

pub(super) fn safe_dir(path: &Path, uid: u32, shared_tmp: bool) -> Result<OwnedFd> {
    ensure!(path.is_absolute(), "Directory must be absolute");
    let mut dir = fd::open("/", DIRECTORY, Mode::empty())?;
    let check = |s: Stat| -> Result<()> {
        ensure!(
            (s.st_uid == 0 || s.st_uid == uid) && s.st_mode & 0o022 == 0,
            "Untrusted directory ownership or permissions"
        );
        Ok(())
    };
    check(fd::fstat(&dir)?)?;
    let mut prefix = PathBuf::from("/");
    for part in path.components().skip(1) {
        let Component::Normal(name) = part else {
            bail!("Invalid directory component")
        };
        dir = fd::openat(&dir, name, DIRECTORY, Mode::empty())
            .with_context(|| format!("Open {}", path.display()))?;
        prefix.push(name);
        let stat = fd::fstat(&dir)?;
        if shared_tmp && prefix == Path::new("/tmp") {
            ensure!(
                stat.st_uid == 0 && stat.st_mode & 0o1000 != 0,
                "Expected a root-owned sticky /tmp"
            );
        } else {
            check(stat)?;
        }
    }
    Ok(dir)
}

fn fd_path(dir: &OwnedFd) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
}

fn entries(dir: &OwnedFd) -> Result<impl Iterator<Item = fs::DirEntry>> {
    Ok(fs::read_dir(fd_path(dir))?.filter_map(Result::ok))
}

fn metadata(dir: &OwnedFd, name: &OsStr, uid: u32) -> Result<Stat> {
    let stat = fd::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
    ensure!(
        FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
            && stat.st_uid == uid
            && stat.st_nlink == 1
            && stat.st_mode & 0o022 == 0,
        "File must be regular, singly linked, and owned by the expected user"
    );
    Ok(stat)
}

fn stable(stat: &Stat) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}:{}:{}",
        stat.st_dev,
        stat.st_ino,
        stat.st_mode,
        stat.st_size,
        stat.st_mtime,
        stat.st_mtime_nsec,
        stat.st_uid,
        stat.st_blocks
    )
}

fn stamp(stat: &Stat) -> String {
    format!("{}:{}:{}", stable(stat), stat.st_ctime, stat.st_ctime_nsec)
}

fn item(category: Category, base: &Path, name: &str, stat: &Stat) -> Option<Item> {
    let path = base.join(name);
    let id = path.to_str()?.to_owned();
    Some(Item {
        target: Target {
            category,
            id,
            stamp: stamp(stat),
        },
        bytes: Some((stat.st_blocks.max(0) as u64).saturating_mul(512)),
    })
}

fn age_seconds(timestamp: i64) -> i64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    now.saturating_sub(timestamp)
}

fn archive(name: &str) -> Option<(&str, &str, &str)> {
    let stem = [
        ".pkg.tar.zst",
        ".pkg.tar.xz",
        ".pkg.tar.gz",
        ".pkg.tar.bz2",
        ".pkg.tar.lrz",
        ".pkg.tar.lzo",
        ".pkg.tar.lz4",
        ".pkg.tar.lz",
        ".pkg.tar.Z",
        ".pkg.tar",
    ]
    .iter()
    .find_map(|suffix| name.strip_suffix(suffix))?;
    let (prefix, arch) = stem.rsplit_once('-')?;
    let (prefix, release) = prefix.rsplit_once('-')?;
    let (pkg, version) = prefix.rsplit_once('-')?;
    if !crate::command::token(name)
        || release.is_empty()
        || version.is_empty()
        || arch.is_empty()
        || !crate::command::token(pkg)
    {
        return None;
    }
    Some((pkg, &stem[pkg.len() + 1..stem.len() - arch.len() - 1], arch))
}

fn cache_items(
    base: &Path,
    dir: &OwnedFd,
    category: Category,
    uid: u32,
    installed: &HashMap<String, String>,
) -> Result<Vec<Item>> {
    let mut groups = BTreeMap::<(String, String), BTreeMap<String, Vec<(String, Stat)>>>::new();
    for entry in entries(dir)? {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Some((pkg, version, arch)) = archive(&name) else {
            continue;
        };
        let Ok(stat) = metadata(dir, OsStr::new(&name), uid) else {
            continue;
        };
        if stat.st_size > 0 {
            groups
                .entry((pkg.into(), arch.into()))
                .or_default()
                .entry(version.into())
                .or_default()
                .push((name, stat));
        }
    }
    let mut found = Vec::new();
    for ((pkg, _), versions) in groups {
        let mut versions: Vec<_> = versions.into_iter().collect();
        versions.sort_by(|a, b| version_cmp(&b.0, &a.0).then_with(|| a.0.cmp(&b.0)));
        let installed = installed
            .get(&pkg)
            .map(|v| v.split_once(':').map_or(v.as_str(), |(_, v)| v));
        let mut newer = 0;
        let mut previous: Option<String> = None;
        for (version, files) in versions {
            if previous
                .as_ref()
                .is_some_and(|old| version_cmp(old, &version).is_gt())
            {
                newer += 1;
            }
            if newer >= KEEP_VERSIONS && installed.is_none_or(|v| !version_cmp(v, &version).is_eq())
            {
                for (name, stat) in files {
                    if let Some(archive) = item(category, base, &name, &stat) {
                        found.push(archive);
                    }
                    // Leave signatures in place so approving a signature alone cannot
                    // weaken a retained archive's rollback verification.
                }
            }
            previous = Some(version);
        }
    }
    Ok(found)
}

fn pacman_setting(name: &str) -> Result<String> {
    read(system("pacman-conf").arg(name))
}

pub(super) fn pacman_scan() -> Result<Vec<Item>> {
    let installed = super::packages::installed_versions()?;
    let mut items = Vec::new();
    let dirs: BTreeSet<_> = pacman_setting("CacheDir")?
        .lines()
        .map(PathBuf::from)
        .collect();
    for base in dirs {
        if !base.try_exists()? {
            continue;
        }
        let dir = safe_dir(&base, 0, false)?;
        items.extend(cache_items(&base, &dir, Category::Pacman, 0, &installed)?);
    }
    Ok(items)
}

pub(super) fn aur_scan() -> Result<Vec<Item>> {
    let uid = rustix::process::geteuid().as_raw();
    ensure!(uid != 0, "AUR scanning must run as the desktop user");
    let Some(cache) = basedir("XDG_CACHE_HOME", ".cache") else {
        return Ok(Vec::new());
    };
    let installed = super::packages::installed_versions()?;
    let mut items = Vec::new();
    for base in [cache.join("yay"), cache.join("paru/clone")] {
        if !base.try_exists()? {
            continue;
        }
        let dir = safe_dir(&base, uid, false)?;
        items.extend(cache_items(&base, &dir, Category::Aur, uid, &installed)?);
        for entry in entries(&dir)? {
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let repo = base.join(entry.file_name());
            if let Ok(subdir) = safe_dir(&repo, uid, false) {
                items.extend(cache_items(&repo, &subdir, Category::Aur, uid, &installed)?);
            }
        }
    }
    Ok(items)
}

fn archived_system_journal(name: &str) -> bool {
    let Some(name) = name
        .strip_prefix("system@")
        .and_then(|s| s.strip_suffix(".journal"))
    else {
        return false;
    };
    let parts: Vec<_> = name.split('-').collect();
    parts.len() == 3
        && parts
            .iter()
            .zip([32, 16, 16])
            .all(|(p, len)| p.len() == len && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn has_archived_header(dir: &OwnedFd, name: &OsStr, expected: &Stat) -> Result<bool> {
    let file = fd::openat(
        dir,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    if stamp(&fd::fstat(&file)?) != stamp(expected) {
        return Ok(false);
    }
    let mut header = [0; 17];
    fs::File::from(file).read_exact(&mut header)?;
    // Eight-byte signature, two little-endian u32 flag fields, then state.
    Ok(&header[..8] == b"LPKSHHRH" && header[16] == 2)
}

pub(super) fn journal_scan() -> Result<Vec<Item>> {
    let machine = fs::read_to_string("/etc/machine-id")?;
    let machine = machine.trim();
    ensure!(
        machine.len() == 32 && machine.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid machine ID"
    );
    let base = Path::new("/var/log/journal").join(machine);
    if !base.try_exists()? {
        return Ok(Vec::new());
    }
    let dir = safe_dir(&base, 0, false)?;
    let mut items = Vec::new();
    for entry in entries(&dir)? {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if archived_system_journal(&name)
            && let Ok(stat) = metadata(&dir, OsStr::new(&name), 0)
            && age_seconds(stat.st_mtime) >= WEEK
            && has_archived_header(&dir, OsStr::new(&name), &stat).unwrap_or(false)
            && let Some(candidate) = item(Category::Journal, &base, &name, &stat)
        {
            items.push(candidate);
        }
    }
    Ok(items)
}

pub(super) fn temporary_scan() -> Result<Vec<Item>> {
    let uid = rustix::process::geteuid().as_raw();
    ensure!(uid != 0, "Temporary scanning must run as the desktop user");
    let base = Path::new("/tmp");
    let dir = safe_dir(base, uid, true)?;
    let mut items = Vec::new();
    for entry in entries(&dir)? {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.starts_with('.') || name.chars().any(|c| c.is_control() || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
            continue;
        }
        if let Ok(stat) = metadata(&dir, OsStr::new(&name), uid)
            && age_seconds(stat.st_mtime.max(stat.st_ctime).max(stat.st_atime)) >= WEEK
            && let Some(candidate) = item(Category::Temporary, base, &name, &stat)
        {
            items.push(candidate);
        }
    }
    Ok(items)
}

pub(super) fn remove(target: &Target) -> Result<()> {
    let uid = if target.category.privileged() {
        0
    } else {
        rustix::process::geteuid().as_raw()
    };
    let path = Path::new(&target.id);
    let parent = path.parent().context("Missing parent directory")?;
    let name = path.file_name().context("Missing file name")?;
    let dir = safe_dir(parent, uid, target.category == Category::Temporary)?;
    remove_in_dir(&dir, parent, name, uid, &target.stamp)
}

fn remove_in_dir(
    dir: &OwnedFd,
    parent: &Path,
    name: &OsStr,
    uid: u32,
    approved: &str,
) -> Result<()> {
    let stat = metadata(dir, name, uid)?;
    ensure!(stamp(&stat) == approved, "File changed after review");

    // Atomically capture the approved name in a private directory on the same
    // filesystem, then verify what was moved before unlinking it.
    let quarantine = tempfile::Builder::new()
        .prefix(".diskpilot-")
        .permissions(fs::Permissions::from_mode(0o700))
        .disable_cleanup(true)
        .tempdir_in(fd_path(dir))?;
    let quarantine_name = quarantine
        .path()
        .file_name()
        .context("Missing quarantine name")?;
    let vault = fd::openat(dir, quarantine_name, DIRECTORY, Mode::empty())?;
    let vault_stat = fd::fstat(&vault)?;
    ensure!(
        vault_stat.st_uid == uid && vault_stat.st_mode & 0o077 == 0,
        "Invalid quarantine"
    );
    let parked = OsStr::new("candidate");
    if let Err(error) = fd::renameat_with(dir, name, &vault, parked, RenameFlags::NOREPLACE) {
        let _ = fd::unlinkat(dir, quarantine_name, AtFlags::REMOVEDIR);
        return Err(error.into());
    }
    let checked = metadata(&vault, parked, uid)
        .and_then(|moved| {
            ensure!(
                stable(&stat) == stable(&moved),
                "File replaced during cleanup"
            );
            Ok(())
        })
        .and_then(|()| Ok(fd::unlinkat(&vault, parked, AtFlags::empty())?));
    if let Err(error) = checked {
        if fd::renameat_with(&vault, parked, dir, name, RenameFlags::NOREPLACE).is_ok() {
            let _ = fd::unlinkat(dir, quarantine_name, AtFlags::REMOVEDIR);
            return Err(error);
        }
        bail!(
            "{error:#}; moved entry preserved in {}",
            parent.join(quarantine_name).display()
        );
    }
    if let Err(error) = fd::unlinkat(dir, quarantine_name, AtFlags::REMOVEDIR) {
        tracing::warn!(%error, "Could not remove empty quarantine directory");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_and_journal_names() {
        assert_eq!(
            archive("linux-cachyos-6.19-1-x86_64.pkg.tar.zst"),
            Some(("linux-cachyos", "6.19-1", "x86_64"))
        );
        assert!(archive("a-1-1-any.pkg.tar.zst.part").is_none());
        assert!(archive("../a-1-1-any.pkg.tar.zst").is_none());
        assert!(archived_system_journal(
            "system@0123456789abcdef0123456789abcdef-0000000000000001-0000000000000002.journal"
        ));
        assert!(!archived_system_journal("system.journal"));
        assert!(!archived_system_journal(
            "user-1000@0123456789abcdef0123456789abcdef-0000000000000001-0000000000000002.journal"
        ));
    }

    #[test]
    fn cache_retains_installed_and_three_distinct_recent_versions() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = fd::open(temp.path(), DIRECTORY, Mode::empty())?;
        for file in [
            "a-1-1-any.pkg.tar.zst",
            "a-2-1-any.pkg.tar.zst",
            "a-3-1-any.pkg.tar.zst",
            "a-4-1-any.pkg.tar.zst",
            "a-10-1-any.pkg.tar.zst",
            "a-10-1-any.pkg.tar.xz",
        ] {
            fs::write(temp.path().join(file), b"fixture")?;
        }
        let items = cache_items(
            temp.path(),
            &dir,
            Category::Aur,
            rustix::process::geteuid().as_raw(),
            &HashMap::from([("a".into(), "1:1-1".into())]),
        )?;
        assert_eq!(items.len(), 1);
        assert!(items[0].target.id.ends_with("a-2-1-any.pkg.tar.zst"));
        Ok(())
    }

    #[test]
    fn fixture_deletion_checks_stamp_symlinks_and_hardlinks() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let uid = rustix::process::geteuid().as_raw();
        let dir = fd::open(temp.path(), DIRECTORY, Mode::empty())?;
        let file = temp.path().join("old");
        fs::write(&file, "fixture")?;
        let target = item(
            Category::Temporary,
            temp.path(),
            "old",
            &metadata(&dir, OsStr::new("old"), uid)?,
        )
        .unwrap()
        .target;
        fs::hard_link(&file, temp.path().join("hard"))?;
        assert!(remove_in_dir(&dir, temp.path(), OsStr::new("old"), uid, &target.stamp).is_err());
        fs::remove_file(temp.path().join("hard"))?;
        fs::rename(&file, temp.path().join("outside"))?;
        std::os::unix::fs::symlink("outside", &file)?;
        assert!(remove_in_dir(&dir, temp.path(), OsStr::new("old"), uid, &target.stamp).is_err());
        assert!(fd::openat(&dir, "old", DIRECTORY, Mode::empty()).is_err());
        assert_eq!(fs::read(temp.path().join("outside"))?, b"fixture");
        fs::remove_file(&file)?;
        fs::write(&file, "new fixture")?;
        assert!(remove_in_dir(&dir, temp.path(), OsStr::new("old"), uid, &target.stamp).is_err());
        let fresh = item(
            Category::Temporary,
            temp.path(),
            "old",
            &metadata(&dir, OsStr::new("old"), uid)?,
        )
        .unwrap();
        remove_in_dir(
            &dir,
            temp.path(),
            OsStr::new("old"),
            uid,
            &fresh.target.stamp,
        )?;
        assert!(!file.exists());
        assert_eq!(fs::read_dir(temp.path())?.count(), 1);
        Ok(())
    }
}
