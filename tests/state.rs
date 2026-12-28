use diskpilot::{
    model::{Category, Item, Outcome, Target},
    providers,
    state::{Settings, Store},
    storage::{Volume, free_delta},
};

fn item(category: Category, id: &str) -> Item {
    Item {
        target: Target {
            category,
            id: id.into(),
            stamp: "fixture".into(),
        },
        bytes: Some(4096),
    }
}

#[test]
fn history_and_daily_measurements_survive_restart() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("state.sqlite");
    let mut state = Store::at(&db)?;
    let prefs = Settings {
        threshold: 20,
        hebrew: true,
        ..Settings::default()
    };
    state.save_settings(&prefs)?;
    let before = Volume {
        key: "fixture".into(),
        mount: "/fixture".into(),
        filesystem: "ext4".into(),
        total: 100_000,
        free: 30_000,
    };
    let after = Volume {
        free: 34_096,
        ..before.clone()
    };
    state.sample(std::slice::from_ref(&before))?;
    state.sample(std::slice::from_ref(&after))?;
    let selected = item(Category::Temporary, "/fixture/tmp/old-log");
    let id = state.begin(std::slice::from_ref(&selected))?;
    assert_eq!(state.history()?[0].succeeded, None);
    let outcome = Outcome {
        target: selected.target,
        success: true,
        error: None,
    };
    state.checkpoint(id, std::slice::from_ref(&outcome))?;
    assert_eq!(state.history()?[0].detail.len(), 1);
    let delta = free_delta(&[before], std::slice::from_ref(&after));
    state.finish(id, delta, std::slice::from_ref(&outcome))?;
    assert!(state.finish(id, delta, &[]).is_err());
    drop(state);

    let state = Store::at(&db)?;
    let history = state.history()?;
    assert_eq!(history[0].succeeded, Some(1));
    assert_eq!(history[0].delta, Some(4096));
    assert_eq!(history[0].detail[0].target, outcome.target);
    assert_eq!(state.settings()?.threshold, 20);
    let trends = state.trends(&after.key)?;
    assert_eq!(trends.len(), 1);
    assert_eq!(trends[0].volume.free, after.free);
    assert_eq!(free_delta(&[], &[after]), None);
    Ok(())
}

#[test]
fn privilege_and_duplicates_rejected_before_execution() {
    let system = item(Category::Pacman, "/fixture/old-pkg").target;
    let user = item(Category::Temporary, "/fixture/file").target;
    assert!(providers::validate(std::slice::from_ref(&system), false).is_err());
    assert!(providers::validate(std::slice::from_ref(&user), true).is_err());
    assert!(providers::validate(&[user.clone(), user], false).is_err());
    let mut stamped = system.clone();
    stamped.stamp = "different".into();
    assert!(providers::validate(&[system, stamped], true).is_err());
}

#[test]
fn helper_refuses_unprivileged_invocation() -> anyhow::Result<()> {
    if !rustix::process::geteuid().is_root() {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_diskpilot-helper"))
            .env_remove("PKEXEC_UID")
            .arg("inspect")
            .output()?;
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
    Ok(())
}
