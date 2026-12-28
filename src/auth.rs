use crate::{
    command::{request_lines, run, system},
    model::{Category, Inventory, MAX_REQUEST, Outcome, Target},
    providers,
};
use anyhow::{Context, Result, ensure};
use std::{collections::HashSet, path::Path, time::Duration};

pub const HELPER: &str = "/usr/lib/diskpilot/diskpilot-helper";

pub fn available() -> bool {
    Path::new(HELPER).is_file() && crate::command::installed("pkexec")
}

fn call(verb: &str, input: Option<Vec<u8>>, timeout: Option<Duration>) -> Result<Vec<u8>> {
    ensure!(
        available(),
        "DiskPilot's installed Polkit helper is unavailable"
    );
    run(
        system("pkexec").args(["--disable-internal-agent", HELPER, verb]),
        timeout,
        input,
    )
    .context("Polkit request failed")
}

pub fn scan() -> Result<Vec<Inventory>> {
    let output = call("inspect", None, Some(Duration::from_secs(180)))?;
    let scans: Vec<Inventory> = serde_json::from_slice(&output)?;
    let categories: HashSet<_> = scans.iter().map(|s| s.category).collect();
    ensure!(
        categories.len() == scans.len()
            && categories
                == Category::ALL
                    .into_iter()
                    .filter(|c| c.privileged())
                    .collect(),
        "Unexpected privileged scan results"
    );
    Ok(scans)
}

pub fn execute(targets: &[Target], mut on_result: impl FnMut(Outcome)) -> Result<()> {
    providers::validate(targets, true)?;
    ensure!(
        available(),
        "DiskPilot's installed Polkit helper is unavailable"
    );
    let input = serde_json::to_vec(targets)?;
    ensure!(input.len() <= MAX_REQUEST, "Selection is too large");
    let mut pending: HashSet<_> = targets.iter().collect();
    request_lines(
        system("pkexec").args(["--disable-internal-agent", HELPER, "clean"]),
        input,
        |line| {
            let outcome: Outcome = serde_json::from_slice(line)?;
            ensure!(
                pending.remove(&outcome.target),
                "Unexpected privileged cleanup result"
            );
            on_result(outcome);
            Ok(())
        },
    )
    .context("Polkit cleanup request failed")?;
    ensure!(pending.is_empty(), "Missing privileged cleanup results");
    Ok(())
}
