mod containers;
mod files;
mod packages;
mod snapshots;

use crate::{
    command::installed,
    model::{Category, Inventory, MAX_ITEMS, Outcome, ScanState, Target},
};
use anyhow::{Result, ensure};
use std::collections::HashSet;

pub fn scan(category: Category) -> Inventory {
    if matches!(
        category,
        Category::Pacman | Category::Aur | Category::Orphans
    ) && !installed("pacman-conf")
    {
        return Inventory::status(category, ScanState::MissingTool, "pacman-conf");
    }
    if category == Category::Snapshots {
        if crate::storage::volumes().ok().is_none_or(|v| {
            !v.iter()
                .any(|m| m.mount == std::path::Path::new("/") && m.filesystem == "btrfs")
        }) {
            return Inventory::status(category, ScanState::Unsupported, "Btrfs root");
        }
        for name in ["snapper", "btrfs"] {
            if !installed(name) {
                return Inventory::status(category, ScanState::MissingTool, name);
            }
        }
    }
    for (engine, name) in [(Category::Docker, "docker"), (Category::Podman, "podman")] {
        if category == engine && !installed(name) {
            return Inventory::status(category, ScanState::MissingTool, name);
        }
    }
    let result = match category {
        Category::Pacman => files::pacman_scan(),
        Category::Aur => files::aur_scan(),
        Category::Snapshots => snapshots::scan(),
        Category::Journal => files::journal_scan(),
        Category::Temporary => files::temporary_scan(),
        Category::Orphans => packages::scan(),
        Category::Docker | Category::Podman => containers::scan(category),
    };
    match result {
        Ok(mut items) if items.len() <= MAX_ITEMS => {
            items.sort_unstable_by(|a, b| a.target.id.cmp(&b.target.id));
            Inventory::ready(category, items)
        }
        Ok(_) => Inventory::status(
            category,
            ScanState::Failed,
            "Too many items to review safely",
        ),
        Err(error) => {
            let detail = crate::command::clip(&format!("{error:#}"));
            tracing::warn!(?category, error = %detail, "Provider scan unavailable");
            let state = if category.privileged() && !rustix::process::geteuid().is_root() {
                ScanState::Access
            } else {
                ScanState::Failed
            };
            Inventory::status(category, state, detail)
        }
    }
}

pub fn validate(targets: &[Target], privileged: bool) -> Result<()> {
    ensure!(
        !targets.is_empty() && targets.len() <= MAX_ITEMS,
        "Invalid selection size"
    );
    let mut seen = HashSet::new();
    for target in targets {
        ensure!(
            target.category.privileged() == privileged
                && !target.id.is_empty()
                && target.id.len() <= 4096
                && !target.stamp.is_empty()
                && target.stamp.len() <= 4096
                && !target.id.chars().any(char::is_control)
                && !target.stamp.chars().any(char::is_control)
                && seen.insert((target.category, &target.id)),
            "Invalid or duplicate target"
        );
    }
    Ok(())
}

fn outcome(target: &Target, result: Result<()>) -> Outcome {
    let error = result
        .err()
        .map(|err| crate::command::clip(&format!("{err:#}")));
    Outcome {
        target: target.clone(),
        success: error.is_none(),
        error,
    }
}

fn plan(category: Category) -> Result<HashSet<Target>> {
    let inventory = scan(category);
    ensure!(
        matches!(inventory.state, ScanState::Ready),
        "{}",
        inventory
            .detail
            .unwrap_or_else(|| "Provider unavailable".into())
    );
    Ok(inventory.items.into_iter().map(|i| i.target).collect())
}

fn execute_group(
    category: Category,
    targets: &[Target],
    progress: &mut impl FnMut(&Outcome),
) -> Result<()> {
    if category == Category::Orphans {
        let result = packages::remove(targets).err().map(|e| format!("{e:#}"));
        for target in targets {
            progress(&outcome(
                target,
                result
                    .as_ref()
                    .map_or(Ok(()), |e| Err(anyhow::anyhow!("{e}"))),
            ));
        }
        return Ok(());
    }
    let mut apply = || -> Result<()> {
        let baseline = plan(category)?;
        for target in targets {
            let result = (|| {
                ensure!(
                    baseline.contains(target),
                    "Item is no longer eligible or has changed"
                );
                match category {
                    Category::Snapshots => {
                        ensure!(
                            plan(category)?.contains(target),
                            "Snapshot eligibility changed"
                        );
                        snapshots::remove(target)
                    }
                    Category::Docker | Category::Podman => {
                        ensure!(
                            plan(category)?.contains(target),
                            "Image eligibility changed"
                        );
                        containers::remove(target)
                    }
                    _ => files::remove(target),
                }
            })();
            progress(&outcome(target, result));
        }
        Ok(())
    };
    if category == Category::Pacman {
        packages::with_package_lock(apply)
    } else {
        apply()
    }
}

/// Caller must supply a selection captured in a completed review. Each
/// provider independently intersects the selection with fresh eligibility.
pub fn execute(
    targets: &[Target],
    privileged: bool,
    mut progress: impl FnMut(&Outcome),
) -> Result<()> {
    validate(targets, privileged)?;
    ensure!(
        rustix::process::geteuid().is_root() == privileged,
        "Wrong execution identity"
    );
    for category in Category::ALL {
        let group: Vec<_> = targets
            .iter()
            .filter(|t| t.category == category)
            .cloned()
            .collect();
        if group.is_empty() {
            continue;
        }
        if let Err(error) = execute_group(category, &group, &mut progress) {
            for target in group {
                progress(&outcome(&target, Err(anyhow::anyhow!("{error:#}"))));
            }
        }
    }
    Ok(())
}
