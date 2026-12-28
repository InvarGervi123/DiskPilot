use serde::{Deserialize, Serialize};

pub const MAX_ITEMS: usize = 20_000;
pub const MAX_REQUEST: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Pacman,
    Aur,
    Snapshots,
    Journal,
    Temporary,
    Orphans,
    Docker,
    Podman,
}

impl Category {
    pub const ALL: [Self; 8] = [
        Self::Pacman,
        Self::Aur,
        Self::Snapshots,
        Self::Journal,
        Self::Temporary,
        Self::Orphans,
        Self::Docker,
        Self::Podman,
    ];

    pub fn privileged(self) -> bool {
        matches!(
            self,
            Self::Pacman | Self::Snapshots | Self::Journal | Self::Orphans
        )
    }

    pub fn caution(self) -> bool {
        !matches!(self, Self::Pacman | Self::Aur)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub category: Category,
    pub id: String,
    pub stamp: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub target: Target,
    pub bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanState {
    Ready,
    MissingTool,
    Unsupported,
    Access,
    Failed,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Inventory {
    pub category: Category,
    pub items: Vec<Item>,
    pub state: ScanState,
    pub detail: Option<String>,
}

impl Inventory {
    pub fn ready(category: Category, items: Vec<Item>) -> Self {
        Self {
            category,
            items,
            state: ScanState::Ready,
            detail: None,
        }
    }

    pub fn status(category: Category, state: ScanState, detail: impl Into<String>) -> Self {
        Self {
            category,
            items: vec![],
            state,
            detail: Some(detail.into()),
        }
    }

    pub fn size(&self) -> (u64, bool) {
        estimate(&self.items)
    }
}

pub fn estimate(items: &[Item]) -> (u64, bool) {
    (
        items
            .iter()
            .filter_map(|i| i.bytes)
            .fold(0, u64::saturating_add),
        items.iter().any(|i| i.bytes.is_none()),
    )
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Outcome {
    pub target: Target,
    pub success: bool,
    pub error: Option<String>,
}
