use crate::{
    model::{Item, Outcome},
    storage::Volume,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    time::Duration,
};

const DAY: i64 = 86_400;
pub const DESKTOP_NAME: &str = "io.github.diskpilot.DiskPilot.desktop";
const DESKTOP: &str = include_str!("../packaging/autostart.desktop");

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub threshold: u8,
    pub autostart: bool,
    pub low_only: bool,
    pub hebrew: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let language = ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"]
            .iter()
            .find_map(|key| std::env::var(key).ok().filter(|v| !v.is_empty()))
            .unwrap_or_default();
        Self {
            threshold: 15,
            autostart: true,
            low_only: false,
            hebrew: language.starts_with("he"),
        }
    }
}

#[derive(Debug)]
pub struct History {
    pub id: i64,
    pub started: i64,
    pub selected: i64,
    pub succeeded: Option<i64>,
    pub delta: Option<i64>,
    pub detail: Vec<Outcome>,
}

#[derive(Debug)]
pub struct Trend {
    pub sampled: i64,
    pub volume: Volume,
}

pub struct Store(Connection);

fn private_dir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    Ok(())
}

fn location(key: &str, relative: &str) -> Result<PathBuf> {
    crate::command::env_path(key)
        .or_else(|| crate::command::env_path("HOME").map(|p| p.join(relative)))
        .context("No XDG directory or absolute home directory")
}

pub fn sync_autostart(enabled: bool) -> Result<()> {
    let dir = location("XDG_CONFIG_HOME", ".config")?.join("autostart");
    private_dir(&dir)?;
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    file.write_all(DESKTOP.as_bytes())?;
    if !enabled {
        file.write_all(b"Hidden=true\n")?;
    }
    file.as_file().sync_all()?;
    file.persist(dir.join(DESKTOP_NAME))?;
    Ok(())
}

impl Store {
    pub fn open() -> Result<Self> {
        let dir = location("XDG_STATE_HOME", ".local/state")?.join("diskpilot");
        private_dir(&dir)?;
        Self::at(&dir.join("diskpilot.sqlite3"))
    }

    pub fn at(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(3))?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        ensure!(
            version <= 1,
            "DiskPilot database belongs to a newer version"
        );
        conn.execute_batch("
            PRAGMA journal_mode = WAL;
            BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS settings (id INTEGER PRIMARY KEY CHECK(id=1), json TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS usage (
                volume TEXT NOT NULL, day INTEGER NOT NULL, sampled INTEGER NOT NULL,
                json TEXT NOT NULL, PRIMARY KEY(volume, day)
            );
            CREATE TABLE IF NOT EXISTS cleanup (
                id INTEGER PRIMARY KEY, started INTEGER NOT NULL, finished INTEGER,
                selected INTEGER NOT NULL, succeeded INTEGER, delta INTEGER, plan TEXT NOT NULL,
                detail TEXT
            );
            PRAGMA user_version = 1;
            COMMIT;
        ")?;
        Ok(Self(conn))
    }

    pub fn settings(&self) -> Result<Settings> {
        let mut stmt = self.0.prepare("SELECT json FROM settings WHERE id=1")?;
        let mut rows = stmt.query([])?;
        if let Some(row) = rows.next()? {
            let mut settings: Settings = serde_json::from_str(&row.get::<_, String>(0)?)?;
            settings.threshold = settings.threshold.clamp(1, 99);
            Ok(settings)
        } else {
            Ok(Settings::default())
        }
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        ensure!(
            (1..100).contains(&settings.threshold),
            "Invalid storage threshold"
        );
        self.0.execute(
            "INSERT INTO settings VALUES(1, ?1) ON CONFLICT(id) DO UPDATE SET json=excluded.json",
            [serde_json::to_string(settings)?],
        )?;
        Ok(())
    }

    pub fn sample(&mut self, volumes: &[Volume]) -> Result<()> {
        let tx = self.0.transaction()?;
        let now = unix_now();
        for volume in volumes {
            tx.execute(
                "INSERT INTO usage VALUES(?1,?2,?3,?4) ON CONFLICT(volume,day)
                DO UPDATE SET sampled=excluded.sampled, json=excluded.json",
                params![volume.key, now / DAY, now, serde_json::to_string(volume)?],
            )?;
        }
        tx.execute("DELETE FROM usage WHERE day < ?1", [now / DAY - 365])?;
        tx.commit()?;
        Ok(())
    }

    pub fn trends(&self, key: &str) -> Result<Vec<Trend>> {
        let mut stmt = self.0.prepare(
            "SELECT sampled,json FROM usage WHERE volume=?1
            ORDER BY day DESC LIMIT 30",
        )?;
        let mut rows = stmt.query([key])?;
        let mut values = Vec::new();
        while let Some(row) = rows.next()? {
            values.push(Trend {
                sampled: row.get(0)?,
                volume: serde_json::from_str(&row.get::<_, String>(1)?)?,
            });
        }
        Ok(values)
    }

    pub fn begin(&self, items: &[Item]) -> Result<i64> {
        self.0.execute(
            "INSERT INTO cleanup(started,selected,plan) VALUES(?1,?2,?3)",
            params![
                unix_now(),
                items.len() as i64,
                serde_json::to_string(items)?
            ],
        )?;
        Ok(self.0.last_insert_rowid())
    }

    pub fn checkpoint(&self, id: i64, outcomes: &[Outcome]) -> Result<()> {
        self.0.execute(
            "UPDATE cleanup SET detail=?2 WHERE id=?1 AND finished IS NULL",
            params![id, serde_json::to_string(outcomes)?],
        )?;
        Ok(())
    }

    pub fn finish(&self, id: i64, delta: Option<i64>, outcomes: &[Outcome]) -> Result<()> {
        let successes = outcomes.iter().filter(|o| o.success).count() as i64;
        let changed = self.0.execute(
            "UPDATE cleanup SET finished=?2,succeeded=?3,delta=?4,detail=?5
            WHERE id=?1 AND finished IS NULL",
            params![
                id,
                unix_now(),
                successes,
                delta,
                serde_json::to_string(outcomes)?
            ],
        )?;
        ensure!(changed == 1, "No pending cleanup record");
        Ok(())
    }

    pub fn history(&self) -> Result<Vec<History>> {
        let mut stmt = self.0.prepare(
            "SELECT id,started,selected,succeeded,delta,detail
            FROM cleanup ORDER BY id DESC LIMIT 100",
        )?;
        let mut rows = stmt.query([])?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next()? {
            let detail: Option<String> = row.get(5)?;
            entries.push(History {
                id: row.get(0)?,
                started: row.get(1)?,
                selected: row.get(2)?,
                succeeded: row.get(3)?,
                delta: row.get(4)?,
                detail: detail
                    .map(|j| serde_json::from_str(&j))
                    .transpose()?
                    .unwrap_or_default(),
            });
        }
        Ok(entries)
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
