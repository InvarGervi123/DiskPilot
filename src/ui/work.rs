use diskpilot::{
    auth,
    model::{Category, Inventory, Item, Outcome, Target},
    providers,
    state::Store,
    storage::{Volume, free_delta, volumes},
};
use std::{collections::HashSet, sync::mpsc::Sender};

pub enum ScanEvent {
    Volume(Vec<Volume>),
    Provider(Inventory),
    Error(String),
}

pub fn scan(system: bool, events: Sender<ScanEvent>) {
    let send = |event| {
        let _ = events.send(event);
    };
    if system {
        match auth::scan() {
            Ok(scans) => scans.into_iter().for_each(|s| send(ScanEvent::Provider(s))),
            Err(error) => send(ScanEvent::Error(format!("{error:#}"))),
        }
        return;
    }
    match volumes() {
        Ok(volumes) => {
            if let Err(error) = Store::open().and_then(|mut s| s.sample(&volumes)) {
                send(ScanEvent::Error(format!("{error:#}")));
            }
            send(ScanEvent::Volume(volumes));
        }
        Err(error) => send(ScanEvent::Error(format!("{error:#}"))),
    }
    // Run independent provider scans concurrently, while the UI renders
    // completed results as they arrive.
    std::thread::scope(|thread| {
        for category in Category::ALL {
            let events = &events;
            thread.spawn(move || {
                let _ = events.send(ScanEvent::Provider(providers::scan(category)));
            });
        }
    });
}

pub enum CleanEvent {
    Progress(usize),
    System,
    Done {
        delta: Option<i64>,
        outcomes: Vec<Outcome>,
        warnings: Vec<String>,
    },
    Error(String),
}

pub fn clean(items: Vec<Item>, events: Sender<CleanEvent>) {
    let send = |event| {
        let _ = events.send(event);
    };
    let before = volumes().unwrap_or_default();
    let mut store = match Store::open() {
        Ok(store) => store,
        Err(e) => {
            send(CleanEvent::Error(format!("{e:#}")));
            return;
        }
    };
    let (system, user): (Vec<_>, Vec<_>) = items
        .iter()
        .map(|i| i.target.clone())
        .partition(|t| t.category.privileged());
    let valid = (|| {
        if !system.is_empty() {
            providers::validate(&system, true)?;
        }
        if !user.is_empty() {
            providers::validate(&user, false)?;
        }
        anyhow::ensure!(
            items.len() <= diskpilot::model::MAX_ITEMS,
            "Too many items in one cleanup"
        );
        Ok(())
    })();
    let id = match valid.and_then(|()| store.begin(&items)) {
        Ok(id) => id,
        Err(e) => {
            send(CleanEvent::Error(format!("{e:#}")));
            return;
        }
    };
    let mut outcomes = Vec::new();
    let mut warnings = Vec::new();
    let failure = |target: Target, error: &str| Outcome {
        target,
        success: false,
        error: Some(error.to_owned()),
    };
    let mut authorized = true;
    if !system.is_empty() {
        send(CleanEvent::System);
        if let Err(e) = auth::execute(&system, |outcome| {
            outcomes.push(outcome);
            send(CleanEvent::Progress(outcomes.len()));
            if outcomes.len().is_multiple_of(50)
                && let Err(e) = store.checkpoint(id, &outcomes)
                && warnings.is_empty()
            {
                warnings.push(format!("{e:#}"));
            }
        }) {
            authorized = false;
            let error = format!("{e:#}");
            let reported: HashSet<_> = outcomes.iter().map(|o| &o.target).collect();
            let missed: Vec<_> = system
                .into_iter()
                .filter(|t| !reported.contains(t))
                .map(|t| failure(t, &error))
                .collect();
            outcomes.extend(missed);
        }
        send(CleanEvent::Progress(outcomes.len()));
        if let Err(e) = store.checkpoint(id, &outcomes) {
            warnings.push(format!("{e:#}"));
        }
    }
    if !authorized {
        outcomes.extend(
            user.into_iter()
                .map(|t| failure(t, "System authorization or reporting failed")),
        );
    } else if !user.is_empty()
        && let Err(e) = providers::execute(&user, false, |outcome| {
            outcomes.push(outcome.clone());
            send(CleanEvent::Progress(outcomes.len()));
        })
    {
        let error = format!("{e:#}");
        outcomes.extend(user.into_iter().map(|t| failure(t, &error)));
    }
    let after = volumes().unwrap_or_default();
    let delta = free_delta(&before, &after);
    if let Err(e) = store.finish(id, delta, &outcomes) {
        warnings.push(format!("{e:#}"));
    }
    if !after.is_empty()
        && let Err(e) = store.sample(&after)
    {
        warnings.push(format!("{e:#}"));
    }
    send(CleanEvent::Done {
        delta,
        outcomes,
        warnings,
    });
}
