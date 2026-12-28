use diskpilot::{
    model::{Category, ScanState},
    storage::bytes,
};

#[derive(Clone, Copy)]
pub struct Text(pub bool);

impl Text {
    pub fn get<'a>(self, english: &'a str, hebrew: &'a str) -> &'a str {
        if self.0 { hebrew } else { english }
    }

    pub fn name(self, c: Category) -> &'static str {
        match c {
            Category::Pacman => self.get("Pacman cache", "מטמון Pacman"),
            Category::Aur => self.get("AUR build cache", "מטמון בנייה של AUR"),
            Category::Snapshots => self.get("Btrfs snapshots", "תמונות מצב של Btrfs"),
            Category::Journal => self.get("System journal", "יומן המערכת"),
            Category::Temporary => self.get("Temporary files", "קבצים זמניים"),
            Category::Orphans => self.get("Unused packages", "חבילות שאינן בשימוש"),
            Category::Docker => self.get("Docker images", "תמונות Docker"),
            Category::Podman => self.get("Podman images", "תמונות Podman"),
        }
    }

    pub fn policy(self, c: Category) -> &'static str {
        match c {
            Category::Pacman => self.get("Keeps three newer versions and the installed version. Older archives may still be useful offline.", "שלוש גרסאות חדשות יותר והגרסה המותקנת נשמרות. ארכיונים ישנים עשויים עדיין להועיל ללא חיבור לרשת."),
            Category::Aur => self.get("Keeps three newer versions and the installed version. Removes eligible build archives from the standard yay and paru caches.", "שלוש גרסאות חדשות יותר והגרסה המותקנת נשמרות. ארכיוני בנייה מתאימים מוסרים מהמטמונים הרגילים של yay ושל paru."),
            Category::Snapshots => self.get("Removes eligible Snapper timeline restore points for the root filesystem. Space estimates depend on Btrfs quotas.", "הסרת נקודות שחזור מתאימות של Snapper במערכת הקבצים הראשית. הערכת השטח תלויה במכסות Btrfs."),
            Category::Journal => self.get("Removes archived system logs older than seven days. Older troubleshooting records will be lost.", "הסרת יומני מערכת מהארכיון לאחר שבעה ימים. רשומות ישנות לפתרון תקלות יאבדו."),
            Category::Temporary => self.get("Review your top-level /tmp files, untouched for at least seven days. A file can still be useful to an app.", "בדיקת הקבצים שלך ישירות בתיקיית ‎/tmp‎ שלא נגעת בהם לפחות שבעה ימים. ייתכן שיישום כלשהו עדיין זקוק לקובץ."),
            Category::Orphans => self.get("Removes packages installed as dependencies that no installed package requires or optionally uses. Review scripts and tools you use directly.", "הסרת חבילות שהותקנו כתלויות ושום חבילה מותקנת לא זקוקה להן, גם לא באופן אופציונלי. יש לבדוק סקריפטים וכלים שבשימוש ישיר."),
            Category::Docker | Category::Podman => self.get("Removes untagged, unreferenced local images. Shared layers can reduce the space freed.", "הסרת תמונות מקומיות ללא תגיות וללא הפניות. שכבות משותפות עשויות להקטין את השטח שיתפנה."),
        }
    }

    pub fn status(self, s: ScanState) -> &'static str {
        match s {
            ScanState::Ready => self.get("Ready", "מוכן"),
            ScanState::MissingTool => self.get("Tool missing", "חסר כלי"),
            ScanState::Unsupported => self.get("Unsupported filesystem", "מערכת הקבצים אינה נתמכת"),
            ScanState::Access => self.get("System access required", "נדרשת גישה למערכת"),
            ScanState::Failed => self.get("Unavailable", "לא זמין"),
        }
    }

    pub fn number(self, value: impl std::fmt::Display) -> String {
        if self.0 {
            format!("\u{2066}{value}\u{2069}")
        } else {
            value.to_string()
        }
    }

    pub fn size(self, size: u64, unknown: bool) -> String {
        match (size, unknown) {
            (0, true) => self.get("Unknown estimate", "הערכה לא זמינה").into(),
            (_, true) => format!(
                "{} {}",
                self.number(bytes(size)),
                self.get("+ unmeasured items", "+ פריטים ללא הערכה")
            ),
            (_, false) => self.number(bytes(size)),
        }
    }

    pub fn delta(self, delta: Option<i64>) -> String {
        match delta {
            Some(value) if value >= 0 => self.number(format!("+{}", bytes(value as u64))),
            Some(value) => self.number(format!("−{}", bytes(value.unsigned_abs()))),
            None => self.get("Unavailable", "לא זמין").into(),
        }
    }
}
