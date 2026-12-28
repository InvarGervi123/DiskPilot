use crate::{
    command::{env_path, read, run, system},
    model::{Category, Item, Target},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{collections::BTreeSet, fs, os::unix::fs::FileTypeExt, path::PathBuf, process::Command};

fn cli(category: Category) -> Result<Command> {
    ensure!(
        !rustix::process::geteuid().is_root(),
        "Container providers must run as the desktop user"
    );
    let mut cmd = match category {
        Category::Docker => {
            let has_socket =
                |path: &PathBuf| fs::metadata(path).is_ok_and(|m| m.file_type().is_socket());
            let socket = env_path("XDG_RUNTIME_DIR")
                .map(|p| p.join("docker.sock"))
                .filter(has_socket)
                .or_else(|| {
                    let path = PathBuf::from("/run/docker.sock");
                    has_socket(&path).then_some(path)
                })
                .context("No local Docker socket")?;
            let mut cmd = system("docker");
            cmd.arg("--host")
                .arg(format!("unix://{}", socket.display()));
            cmd
        }
        Category::Podman => {
            let mut cmd = system("podman");
            cmd.arg("--remote=false");
            cmd
        }
        _ => bail!("Invalid container engine"),
    };
    for key in [
        "HOME",
        "XDG_RUNTIME_DIR",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
    ] {
        if let Some(path) = env_path(key) {
            cmd.env(key, path);
        }
    }
    Ok(cmd)
}

fn id(raw: &str) -> Option<&str> {
    let raw = raw.strip_prefix("sha256:").unwrap_or(raw);
    (raw.len() == 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
    .then_some(raw)
}

fn ids(raw: &str) -> Result<Vec<&str>> {
    raw.lines()
        .map(|line| id(line.trim()).context("Engine did not return a full SHA-256 identifier"))
        .collect()
}

fn inspected(category: Category, object: &str, ids: &[&str]) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    for chunk in ids.chunks(64) {
        let raw = read(cli(category)?.args([object, "inspect"]).args(chunk))?;
        let values: Vec<Value> = serde_json::from_str(&raw)?;
        ensure!(
            values.len() == chunk.len(),
            "Unexpected engine inspect result count"
        );
        rows.extend(values);
    }
    Ok(rows)
}

fn tags_clear(row: &Value) -> bool {
    // Podman may serialize an empty tags list as null.
    row.get("RepoTags")
        .is_some_and(|v| v.is_null() || v.as_array().is_some_and(Vec::is_empty))
        && row
            .get("RepoDigests")
            .is_some_and(|v| v.is_null() || v.as_array().is_some_and(Vec::is_empty))
}

pub(super) fn scan(category: Category) -> Result<Vec<Item>> {
    let dangling = read(cli(category)?.args([
        "image",
        "ls",
        "--filter",
        "dangling=true",
        "--no-trunc",
        "--quiet",
    ]))?;
    let images: Vec<_> = ids(&dangling)?
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if images.is_empty() {
        return Ok(Vec::new());
    }
    let containers =
        read(cli(category)?.args(["container", "ls", "--all", "--no-trunc", "--quiet"]))?;
    let used: BTreeSet<_> = inspected(category, "container", &ids(&containers)?)?
        .iter()
        .map(|row| {
            row.get("Image")
                .and_then(Value::as_str)
                .and_then(id)
                .map(str::to_owned)
                .context("Cannot determine image used by container")
        })
        .collect::<Result<_>>()?;

    let mut items = Vec::new();
    for row in inspected(category, "image", &images)? {
        let image = row
            .get("Id")
            .or_else(|| row.get("ID"))
            .and_then(Value::as_str)
            .and_then(id)
            .context("Missing image ID")?;
        if !tags_clear(&row) || used.contains(image) || images.binary_search(&image).is_err() {
            continue;
        }
        let created = row
            .get("Created")
            .and_then(Value::as_str)
            .context("Missing image creation time")?;
        items.push(Item {
            target: Target {
                category,
                id: format!("sha256:{image}"),
                stamp: created.to_owned(),
            },
            // Image size includes shared layers and is an upper bound.
            bytes: row.get("Size").and_then(Value::as_u64),
        });
    }
    Ok(items)
}

pub(super) fn remove(target: &Target) -> Result<()> {
    ensure!(id(&target.id).is_some(), "Invalid image identifier");
    run(
        cli(target.category)?.args(["image", "rm", "--no-prune", &target.id]),
        None,
        None,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn image_requires_no_named_references_and_full_identifier() {
        assert!(tags_clear(&json!({"RepoTags": null, "RepoDigests": []})));
        assert!(!tags_clear(
            &json!({"RepoTags": ["app:latest"], "RepoDigests": []})
        ));
        assert!(!tags_clear(&json!({"RepoTags": []})));
        assert!(id(&format!("sha256:{}", "a".repeat(64))).is_some());
        assert!(id("sha256:deadbeef").is_none());
    }
}
