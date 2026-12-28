use crate::{
    command::{read, system, token},
    model::{Category, Item, Target},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{HashMap, HashSet},
    ffi::{CStr, CString, c_char, c_int, c_void},
    path::Path,
    ptr::{self, NonNull},
};

enum Handle {}
enum Database {}
enum Package {}

#[repr(C)]
struct List {
    data: *mut c_void,
    previous: *mut List,
    next: *mut List,
}

#[link(name = "alpm")]
unsafe extern "C" {
    fn alpm_initialize(root: *const c_char, db: *const c_char, error: *mut c_int) -> *mut Handle;
    fn alpm_release(handle: *mut Handle) -> c_int;
    fn alpm_strerror(error: c_int) -> *const c_char;
    fn alpm_errno(handle: *mut Handle) -> c_int;
    fn alpm_get_localdb(handle: *mut Handle) -> *mut Database;
    fn alpm_db_get_pkgcache(db: *mut Database) -> *mut List;
    fn alpm_pkg_get_name(pkg: *mut Package) -> *const c_char;
    fn alpm_pkg_get_version(pkg: *mut Package) -> *const c_char;
    fn alpm_pkg_get_isize(pkg: *mut Package) -> libc::off_t;
    fn alpm_pkg_get_installdate(pkg: *mut Package) -> i64;
    fn alpm_pkg_get_reason(pkg: *mut Package) -> c_int;
    fn alpm_pkg_get_groups(pkg: *mut Package) -> *mut List;
    fn alpm_pkg_compute_requiredby(pkg: *mut Package) -> *mut List;
    fn alpm_pkg_compute_optionalfor(pkg: *mut Package) -> *mut List;
    fn alpm_list_free_inner(list: *mut List, free: unsafe extern "C" fn(*mut c_void));
    fn alpm_list_free(list: *mut List);
    fn alpm_depmissing_free(missing: *mut c_void);
    fn alpm_option_set_logfile(handle: *mut Handle, path: *const c_char) -> c_int;
    fn alpm_option_add_hookdir(handle: *mut Handle, path: *const c_char) -> c_int;
    fn alpm_option_set_usesyslog(handle: *mut Handle, value: c_int) -> c_int;
    fn alpm_trans_init(handle: *mut Handle, flags: c_int) -> c_int;
    fn alpm_trans_get_remove(handle: *mut Handle) -> *mut List;
    fn alpm_remove_pkg(handle: *mut Handle, pkg: *mut Package) -> c_int;
    fn alpm_trans_prepare(handle: *mut Handle, data: *mut *mut List) -> c_int;
    fn alpm_trans_commit(handle: *mut Handle, data: *mut *mut List) -> c_int;
    fn alpm_trans_release(handle: *mut Handle) -> c_int;
}

// References into libalpm are consumed while the owning handle is alive.
unsafe fn nodes(mut list: *mut List) -> impl Iterator<Item = *mut c_void> {
    std::iter::from_fn(move || {
        let node = unsafe { list.as_ref()? };
        list = node.next;
        Some(node.data)
    })
}

fn text(value: *const c_char) -> Result<String> {
    ensure!(!value.is_null(), "libalpm returned a null string");
    Ok(unsafe { CStr::from_ptr(value) }.to_str()?.into())
}

fn conf(key: &str) -> Result<Vec<String>> {
    Ok(read(system("pacman-conf").arg(key))?
        .lines()
        .map(str::to_owned)
        .collect())
}

fn setting(key: &str) -> Result<String> {
    let mut values = conf(key)?;
    ensure!(
        values.len() == 1,
        "Expected exactly one pacman setting for {key}"
    );
    Ok(values.remove(0))
}

struct Alpm(NonNull<Handle>);

impl Alpm {
    fn open() -> Result<Self> {
        ensure!(
            setting("RootDir")? == "/",
            "Pacman RootDir is not the running system"
        );
        let db = setting("DBPath")?;
        super::files::safe_dir(Path::new(&db), 0, false)?;
        Self::open_paths(Path::new("/"), Path::new(&db))
    }

    fn open_paths(root: &Path, db: &Path) -> Result<Self> {
        let root = CString::new(root.as_os_str().as_encoded_bytes())?;
        let db = CString::new(db.as_os_str().as_encoded_bytes())?;
        let mut code = 0;
        // libalpm copies the path strings. Drop below releases the handle.
        NonNull::new(unsafe { alpm_initialize(root.as_ptr(), db.as_ptr(), &mut code) })
            .map(Self)
            .with_context(|| {
                text(unsafe { alpm_strerror(code) })
                    .unwrap_or_else(|_| format!("libalpm error {code}"))
            })
    }

    fn ptr(&self) -> *mut Handle {
        self.0.as_ptr()
    }

    fn check(&self, result: c_int) -> Result<()> {
        ensure!(
            result == 0,
            "{}",
            text(unsafe { alpm_strerror(alpm_errno(self.ptr())) })?
        );
        Ok(())
    }

    fn local(&self) -> Result<impl Iterator<Item = *mut Package> + '_> {
        let db = unsafe { alpm_get_localdb(self.ptr()) };
        ensure!(!db.is_null(), "No local package database");
        let list = unsafe { alpm_db_get_pkgcache(db) };
        ensure!(
            !list.is_null(),
            "Local package database unavailable or empty"
        );
        Ok(unsafe { nodes(list) }.map(|p| p.cast()))
    }

    fn lock(&self) -> Result<Transaction<'_>> {
        self.check(unsafe { alpm_trans_init(self.ptr(), 0) })?;
        Ok(Transaction(self))
    }

    fn prepare_removal(&self) -> Result<()> {
        let mut missing = ptr::null_mut();
        let status = unsafe { alpm_trans_prepare(self.ptr(), &mut missing) };
        // A removal-only transaction returns a list of alpm_depmissing_t on
        // an unsatisfied dependency. There are no add targets to validate.
        if !missing.is_null() {
            unsafe {
                alpm_list_free_inner(missing, alpm_depmissing_free);
                alpm_list_free(missing);
            }
        }
        self.check(status)
    }

    fn configure_removal(&self) -> Result<()> {
        let log = setting("LogFile")?;
        super::files::safe_dir(
            Path::new(&log)
                .parent()
                .context("Invalid pacman log file")?,
            0,
            false,
        )?;
        let log = CString::new(log)?;
        self.check(unsafe { alpm_option_set_logfile(self.ptr(), log.as_ptr()) })?;
        for dir in conf("HookDir")? {
            if Path::new(&dir).try_exists()? {
                super::files::safe_dir(Path::new(&dir), 0, false)?;
            }
            let dir = CString::new(dir)?;
            self.check(unsafe { alpm_option_add_hookdir(self.ptr(), dir.as_ptr()) })?;
        }
        if !conf("UseSyslog")?.is_empty() {
            self.check(unsafe { alpm_option_set_usesyslog(self.ptr(), 1) })?;
        }
        Ok(())
    }
}

impl Drop for Alpm {
    fn drop(&mut self) {
        unsafe { alpm_release(self.ptr()) };
    }
}

struct Transaction<'a>(&'a Alpm);

impl Drop for Transaction<'_> {
    fn drop(&mut self) {
        unsafe { alpm_trans_release(self.0.ptr()) };
    }
}

pub(super) fn with_package_lock<T>(action: impl FnOnce() -> Result<T>) -> Result<T> {
    let alpm = Alpm::open()?;
    let _lock = alpm.lock()?;
    action()
}

pub(super) fn installed_versions() -> Result<HashMap<String, String>> {
    let alpm = Alpm::open()?;
    alpm.local()?
        .map(|p| {
            Ok((
                text(unsafe { alpm_pkg_get_name(p) })?,
                text(unsafe { alpm_pkg_get_version(p) })?,
            ))
        })
        .collect()
}

fn matches(values: &[String], name: &str) -> bool {
    CString::new(name).is_ok_and(|name| {
        values
            .iter()
            .filter_map(|pattern| CString::new(pattern.as_str()).ok())
            .any(|pattern| unsafe { libc::fnmatch(pattern.as_ptr(), name.as_ptr(), 0) == 0 })
    })
}

fn orphan_items(alpm: &Alpm) -> Result<Vec<(Item, *mut Package)>> {
    let mut hold = conf("HoldPkg")?;
    hold.extend(conf("IgnorePkg")?);
    let groups = conf("IgnoreGroup")?;
    eligible_packages(alpm, &hold, &groups)
}

fn eligible_packages(
    alpm: &Alpm,
    hold: &[String],
    groups: &[String],
) -> Result<Vec<(Item, *mut Package)>> {
    let mut items = Vec::new();
    for p in alpm.local()? {
        // ALPM_PKG_REASON_DEPEND is 1 in the public ABI.
        if unsafe { alpm_pkg_get_reason(p) } != 1 {
            continue;
        }
        let name = text(unsafe { alpm_pkg_get_name(p) })?;
        if !token(&name)
            || matches(hold, &name)
            || matches!(
                name.as_str(),
                "diskpilot"
                    | "pacman"
                    | "glibc"
                    | "filesystem"
                    | "systemd"
                    | "polkit"
                    | "gtk4"
                    | "libadwaita"
                    | "sqlite"
            )
        {
            continue;
        }
        let protected_group = unsafe { nodes(alpm_pkg_get_groups(p)) }
            .any(|g| text(g.cast()).map_or(true, |g| matches(groups, &g)));
        if protected_group {
            continue;
        }

        let has_reference = |list: *mut List| {
            if !list.is_null() {
                unsafe {
                    alpm_list_free_inner(list, libc::free);
                    alpm_list_free(list);
                }
                true
            } else {
                false
            }
        };
        if has_reference(unsafe { alpm_pkg_compute_requiredby(p) })
            || has_reference(unsafe { alpm_pkg_compute_optionalfor(p) })
        {
            continue;
        }
        let version = text(unsafe { alpm_pkg_get_version(p) })?;
        let date = unsafe { alpm_pkg_get_installdate(p) };
        items.push((
            Item {
                target: Target {
                    category: Category::Orphans,
                    id: name,
                    stamp: format!("{version}@{date}"),
                },
                bytes: Some(unsafe { alpm_pkg_get_isize(p) }.max(0) as u64),
            },
            p,
        ));
    }
    Ok(items)
}

pub(super) fn scan() -> Result<Vec<Item>> {
    Ok(orphan_items(&Alpm::open()?)?
        .into_iter()
        .map(|(item, _)| item)
        .collect())
}

pub(super) fn remove(targets: &[Target]) -> Result<()> {
    let alpm = Alpm::open()?;
    alpm.configure_removal()?;
    let _transaction = alpm.lock()?;
    let available: HashMap<_, _> = orphan_items(&alpm)?
        .into_iter()
        .map(|(item, package)| (item.target, package))
        .collect();
    for target in targets {
        let pkg = *available
            .get(target)
            .with_context(|| format!("{} is no longer an eligible orphan", target.id))?;
        alpm.check(unsafe { alpm_remove_pkg(alpm.ptr(), pkg) })?;
    }
    // No recursion, cascade, force, or dependency bypass. Check the final set
    // while the system package database lock is still held.
    alpm.prepare_removal()?;
    let prepared: HashSet<_> = unsafe { nodes(alpm_trans_get_remove(alpm.ptr())) }
        .map(|p| text(unsafe { alpm_pkg_get_name(p.cast()) }))
        .collect::<Result<_>>()?;
    ensure!(
        prepared == targets.iter().map(|t| t.id.clone()).collect(),
        "Package transaction differs from review"
    );
    let mut data = ptr::null_mut();
    alpm.check(unsafe { alpm_trans_commit(alpm.ptr(), &mut data) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn native_transaction_prepares_only_eligible_fixture_packages() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let db = temp.path().join("database");
        let local = db.join("local");
        fs::create_dir_all(&local)?;
        fs::write(local.join("ALPM_DB_VERSION"), "9\n")?;
        for (name, reason, depends) in [
            (
                "application",
                0,
                "%DEPENDS%\nrequired\n\n%OPTDEPENDS%\noptional: feature\n\n",
            ),
            ("required", 1, ""),
            ("optional", 1, ""),
            ("held", 1, ""),
            ("orphan", 1, ""),
        ] {
            let dir = local.join(format!("{name}-1-1"));
            fs::create_dir(&dir)?;
            fs::write(
                dir.join("desc"),
                format!(
                    "%NAME%\n{name}\n\n%VERSION%\n1-1\n\n%REASON%\n{reason}\n\n%SIZE%\n4096\n\n{depends}"
                ),
            )?;
            fs::write(dir.join("files"), "")?;
        }
        let alpm = Alpm::open_paths(temp.path(), &db)?;
        let transaction = alpm.lock()?;
        let eligible = eligible_packages(&alpm, &["held".into()], &[])?;
        assert_eq!(eligible.len(), 1);
        let (item, ptr) = &eligible[0];
        assert_eq!(item.target.id, "orphan");
        alpm.check(unsafe { alpm_remove_pkg(alpm.ptr(), *ptr) })?;
        alpm.prepare_removal()?;
        let names = unsafe { nodes(alpm_trans_get_remove(alpm.ptr())) }
            .map(|p| text(unsafe { alpm_pkg_get_name(p.cast()) }))
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(names, ["orphan"]);
        drop(transaction);
        assert!(!db.join("db.lck").exists());
        assert!(local.join("orphan-1-1/desc").exists());
        Ok(())
    }
}
