use crate::{
    command::{read, run, system, token},
    model::{Category, Item, Target},
    storage::mounts,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::Duration,
};

#[derive(Deserialize)]
struct ConfigList {
    configs: Vec<ConfigEntry>,
}

#[derive(Deserialize)]
struct ConfigEntry {
    config: String,
    subvolume: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Snapshot {
    number: u32,
    active: bool,
    default: bool,
    #[serde(rename = "type")]
    kind: String,
    cleanup: String,
    description: String,
    userdata: serde_json::Value,
    #[serde(default)]
    read_only: Option<bool>,
    date: Option<String>,
    used_space: Option<u64>,
}

fn listed() -> Result<Vec<String>> {
    let raw = read(system("snapper").args([
        "--jsonout",
        "list-configs",
        "--columns",
        "config,subvolume",
    ]))?;
    Ok(serde_json::from_str::<ConfigList>(&raw)?
        .configs
        .into_iter()
        .filter(|entry| entry.subvolume == "/" && token(&entry.config))
        .map(|entry| entry.config)
        .collect())
}

fn mount_ids() -> Result<BTreeSet<u64>> {
    // Check the session and system namespaces. Supplement these with every
    // readable process mount table, since containers can mount a snapshot too.
    let mut ids = BTreeSet::new();
    let mut namespaces = BTreeSet::new();
    let mut inspect = |pid: &Path| -> Result<()> {
        let namespace = fs::read_link(pid.join("ns/mnt"))?;
        if !namespaces.contains(&namespace) {
            let table = mounts(&pid.join("mountinfo"))?;
            for mount in table.into_iter().filter(|m| m.fs == "btrfs") {
                let id = mount
                    .opts
                    .split(',')
                    .find_map(|o| o.strip_prefix("subvolid="))
                    .context("Btrfs mount does not report a subvolume ID")?
                    .parse()?;
                ids.insert(id);
            }
            namespaces.insert(namespace);
        }
        Ok(())
    };
    inspect(Path::new("/proc/self"))?;
    let privileged = rustix::process::geteuid().is_root();
    if privileged {
        inspect(Path::new("/proc/1"))?;
        for entry in fs::read_dir("/proc")? {
            let entry = entry?;
            if entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
            {
                match inspect(&entry.path()) {
                    Ok(()) => {}
                    Err(e)
                        if e.downcast_ref::<std::io::Error>()
                            .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) => {}
                    Err(e) => {
                        return Err(
                            e.context("Cannot verify snapshot mounts across process namespaces")
                        );
                    }
                }
            }
        }
    }
    Ok(ids)
}

fn eligible(snap: &Snapshot) -> bool {
    snap.number > 0
        && !snap.active
        && !snap.default
        && snap.kind == "single"
        && snap.cleanup == "timeline"
        && snap.description == "timeline"
        && (snap.userdata.is_null()
            || snap
                .userdata
                .as_object()
                .is_some_and(serde_json::Map::is_empty))
        && snap.read_only == Some(true)
        && snap.date.is_some()
}

pub(super) fn scan() -> Result<Vec<Item>> {
    let configs = listed()?;
    // Do not infer which config owns a shared .snapshots directory.
    if configs.len() != 1 {
        return Ok(Vec::new());
    }
    let config = &configs[0];
    let raw = read(system("snapper").args(["--jsonout", "-c", config, "get-config"]))?;
    let settings: BTreeMap<String, String> = serde_json::from_str(&raw)?;
    if settings.get("SUBVOLUME").map(String::as_str) != Some("/")
        || settings.get("FSTYPE").map(String::as_str) != Some("btrfs")
        || ["ALLOW_USERS", "ALLOW_GROUPS"]
            .iter()
            .any(|key| settings.get(*key).is_some_and(|v| !v.is_empty()))
    {
        return Ok(Vec::new());
    }
    let raw = read(system("snapper").args([
        "--jsonout",
        "--iso",
        "--utc",
        "-c",
        config,
        "list",
        "--columns",
        "number,active,default,type,cleanup,description,userdata,read-only,date,used-space",
    ]))?;
    let mut data: BTreeMap<String, Vec<Snapshot>> = serde_json::from_str(&raw)?;
    let mut snaps = data
        .remove(config)
        .context("Snapper configuration missing from snapshot list")?;
    snaps.sort_by_key(|s| std::cmp::Reverse(s.number));
    let ids = mount_ids()?;
    let mut items = Vec::new();
    let mut timelines_seen = 0;
    for snap in snaps {
        if snap.number > 0 && snap.cleanup == "timeline" {
            timelines_seen += 1;
        }
        if timelines_seen <= 3 || !eligible(&snap) {
            continue;
        }
        let dir = std::path::PathBuf::from(format!("/.snapshots/{}", snap.number));
        if super::files::safe_dir(&dir, 0, false).is_err() {
            continue;
        }
        let subvol = dir.join("snapshot");
        if super::files::safe_dir(&subvol, 0, false).is_err() {
            continue;
        }
        let rootid: u64 = read(
            system("btrfs")
                .args(["inspect-internal", "rootid"])
                .arg(&subvol),
        )?
        .trim()
        .parse()?;
        if ids.contains(&rootid) {
            continue;
        }
        let info = fs::symlink_metadata(dir.join("info.xml"))?;
        use std::os::unix::fs::MetadataExt;
        if !info.is_file()
            || info.uid() != 0
            || info.mode() & 0o022 != 0
            || info.modified()?.elapsed().unwrap_or_default() < Duration::from_secs(7 * 86400)
        {
            continue;
        }
        items.push(Item {
            target: Target {
                category: Category::Snapshots,
                id: format!("{config}:{}", snap.number),
                stamp: format!(
                    "{rootid}:{}:{}:{}:{}",
                    info.ino(),
                    info.ctime(),
                    info.ctime_nsec(),
                    snap.date.as_deref().unwrap_or_default()
                ),
            },
            bytes: snap.used_space,
        });
    }
    Ok(items)
}

pub(super) fn remove(target: &Target) -> Result<()> {
    let (config, number) = target.id.split_once(':').context("Invalid snapshot ID")?;
    ensure!(
        token(config) && number.parse::<u32>()? > 0 && number.bytes().all(|b| b.is_ascii_digit()),
        "Invalid snapshot ID"
    );
    // Snapper independently rejects current, active, and default snapshots.
    run(
        system("snapper").args(["-c", config, "delete", "--sync", number]),
        None,
        None,
    )?;
    ensure!(
        !Path::new(&format!("/.snapshots/{number}/snapshot")).try_exists()?,
        "Snapper did not remove the snapshot"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_protected_and_non_timeline_snapshots() -> Result<()> {
        let mut snapshot: Snapshot = serde_json::from_str(
            r#"{"number":12,"active":false,"default":false,"type":"single","cleanup":"timeline","description":"timeline","userdata":null,"read-only":true,"date":"2026-02-02T10:00:00","used-space":1024}"#,
        )?;
        assert!(eligible(&snapshot));
        snapshot.userdata = serde_json::json!({"important": "yes"});
        assert!(!eligible(&snapshot));
        snapshot.userdata = serde_json::json!({});
        snapshot.default = true;
        assert!(!eligible(&snapshot));
        snapshot.default = false;
        snapshot.active = true;
        assert!(!eligible(&snapshot));
        snapshot.active = false;
        snapshot.kind = "pre".into();
        assert!(!eligible(&snapshot));
        Ok(())
    }
}
