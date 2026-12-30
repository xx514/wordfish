use serde::{Deserialize, Serialize};

pub const APP_NAME: &str = "WordFish";
pub const APP_VERSION: &str = "1.0.0";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: i64,
    pub name: String,
    pub word_count: i64,
    pub built_in: bool,
    pub created_at: String,
}

/// 界面展示的词库条目（含掌握进度）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Library {
    pub id: i64,
    pub name: String,
    pub word_count: i64,
    pub mastered_count: i64,
    pub mastery_percent: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Word {
    pub id: i64,
    pub group_id: i64,
    pub group_name: String,
    pub question: String,
    pub answer: String,
    pub note: String,
    pub phonetic: String,
    pub error_count: i64,
    pub last_answer_time: Option<String>,
    /// 至少有一次正确作答记录即为已背诵
    pub memorized: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub always_on_top: bool,
    pub opacity: f64,
    pub match_mode: String,
    pub hotkey_show: String,
    pub hotkey_boss: String,
    pub hotkey_recite: String,
    pub hotkey_dictate: String,
    pub hotkey_pause: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            always_on_top: true,
            opacity: 0.94,
            match_mode: "loose".into(),
            hotkey_show: if cfg!(target_os = "macos") {
                "Cmd+Shift+M".into()
            } else {
                "Ctrl+Shift+M".into()
            },
            hotkey_boss: if cfg!(target_os = "macos") {
                "Cmd+Shift+K".into()
            } else {
                "Ctrl+Shift+K".into()
            },
            hotkey_recite: if cfg!(target_os = "macos") {
                "Cmd+Alt+R".into()
            } else {
                "Ctrl+Alt+R".into()
            },
            hotkey_dictate: if cfg!(target_os = "macos") {
                "Cmd+Alt+D".into()
            } else {
                "Ctrl+Alt+D".into()
            },
            hotkey_pause: if cfg!(target_os = "macos") {
                "Cmd+Alt+P".into()
            } else {
                "Ctrl+Alt+P".into()
            },
        }
    }
}

/// 答题范围：全部词库（不限定） / 指定词库
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudyScope {
    /// all | library | wrong
    pub kind: String,
    pub id: Option<i64>,
}

/// 本次练习会话（仅内存态，程序退出后不保留）
/// kind: recite（背诵）| dictate（默写）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub kind: String,
    pub scope_label: String,
    /// 本批次固定词数
    pub total: usize,
    pub pool_size: usize,
    /// 背诵时为当前浏览位置，默写时为已作答数
    pub answered: usize,
    pub correct_count: usize,
    pub finished: bool,
    /// 默写首题；背诵时为首词
    pub first: Option<Word>,
    /// 背诵模式下的完整批次词单
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStatus {
    pub active: bool,
    pub paused: bool,
    pub kind: String,
    pub scope_label: String,
    pub total: usize,
    pub pool_size: usize,
    pub answered: usize,
    pub correct_count: usize,
    pub finished: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnswerResult {
    pub correct: bool,
    pub input: String,
    pub standard_answer: String,
    pub session: Option<SessionStatus>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub today_count: i64,
    pub total_count: i64,
    pub wrong_word_count: i64,
    pub memorized_word_count: i64,
    pub word_count: i64,
    pub library_count: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub imported: usize,
    pub skipped_empty: usize,
    pub errors: Vec<String>,
    pub library_name: String,
    pub created_library: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryOverview {
    pub libraries: Vec<Library>,
    pub word_count: i64,
}

/// 数据库存储目录信息（设置页展示与自定义）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DataDirInfo {
    pub current_dir: String,
    pub default_dir: String,
    pub is_custom: bool,
}
