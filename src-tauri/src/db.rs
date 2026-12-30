use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use tauri_plugin_global_shortcut::Shortcut;

use crate::models::{
    Config, Group, ImportResult, Library, LibraryOverview, Stats, StudyScope, Word,
};

/// 底层保留的原始保留行 id/name；界面不展示，也不对其做迁移或删除
pub const BUILTIN_GROUP_NAME: &str = "未分组";
pub const BUILTIN_GROUP_ID: i64 = 1;

/// 示例模板词条：question,answer,note,phonetic
const DEMO_WORDS: &[(&str, &str, &str, &str)] = &[
    ("苹果", "apple", "水果", "ˈæpl"),
    ("香蕉", "banana", "水果", "bəˈnænə"),
    ("猫", "cat", "动物", "kæt"),
    ("狗", "dog", "动物", "dɔːɡ"),
    ("书", "book", "物品", "bʊk"),
    ("水", "water", "饮品", "ˈwɔːtər"),
    ("太阳", "sun", "自然", "sʌn"),
    ("月亮", "moon", "自然", "muːn"),
    ("天空", "sky", "自然", "skaɪ"),
    ("朋友", "friend", "人物", "frend"),
    ("老师", "teacher", "人物", "ˈtiːtʃər"),
    ("学校", "school", "地点", "skuːl"),
    ("城市", "city", "地点", "ˈsɪti"),
    ("快乐", "happy", "形容词", "ˈhæpi"),
    ("快速", "quick", "形容词", "kwɪk"),
    ("学习", "learn", "动词", "lɜːrn"),
    ("阅读", "read", "动词", "riːd"),
    ("写作", "write", "动词", "raɪt"),
    ("计算机", "computer", "物品", "kəmˈpjuːtər"),
    ("键盘", "keyboard", "物品", "ˈkiːbɔːrd"),
];

const WORD_SELECT: &str = "\
SELECT w.id, w.group_id, COALESCE(g.name, ''), w.question, w.answer, w.note, w.phonetic, \
       w.error_count, w.last_answer_time, \
       EXISTS(SELECT 1 FROM answer_records ar WHERE ar.word_id = w.id AND ar.is_correct = 1) \
FROM words w LEFT JOIN groups g ON g.id = w.group_id";

fn now_local_string() -> String {
    let conn = Connection::open_in_memory().expect("sqlite memory db");
    conn.query_row(
        "SELECT strftime('%Y-%m-%d %H:%M:%S', 'now', 'localtime')",
        [],
        |r| r.get(0),
    )
    .unwrap_or_default()
}

fn map_word(row: &rusqlite::Row<'_>) -> rusqlite::Result<Word> {
    let group_id: i64 = row.get(1)?;
    let group_name: String = row.get(2)?;
    Ok(Word {
        id: row.get(0)?,
        group_id,
        group_name: if group_id == BUILTIN_GROUP_ID {
            String::new()
        } else {
            group_name
        },
        question: row.get(3)?,
        answer: row.get(4)?,
        note: row.get(5)?,
        phonetic: row.get(6)?,
        error_count: row.get(7)?,
        last_answer_time: row.get(8)?,
        memorized: row.get::<_, i64>(9)? != 0,
    })
}

fn create_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS groups (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL UNIQUE,
            created_at TEXT NOT NULL
        );
        INSERT OR IGNORE INTO groups (id, name, created_at)
            VALUES (1, '未分组', strftime('%Y-%m-%d %H:%M:%S', 'now', 'localtime'));
        CREATE TABLE IF NOT EXISTS words (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            group_id INTEGER NOT NULL DEFAULT 1 REFERENCES groups(id),
            question TEXT NOT NULL,
            answer TEXT NOT NULL,
            note TEXT NOT NULL DEFAULT '',
            phonetic TEXT NOT NULL DEFAULT '',
            error_count INTEGER NOT NULL DEFAULT 0,
            last_answer_time TEXT,
            UNIQUE(group_id, question)
        );
        CREATE INDEX IF NOT EXISTS idx_words_group ON words(group_id);
        CREATE INDEX IF NOT EXISTS idx_words_error_count ON words(error_count DESC);
        CREATE TABLE IF NOT EXISTS config (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS answer_records (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            word_id INTEGER NOT NULL REFERENCES words(id) ON DELETE CASCADE,
            is_correct INTEGER NOT NULL,
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_answer_records_created_at ON answer_records(created_at);
        CREATE INDEX IF NOT EXISTS idx_answer_records_word_correct ON answer_records(word_id, is_correct);
        ",
    )
    .map_err(|e| format!("初始化数据库表失败: {e}"))
}

pub fn init_db(path: &Path) -> Result<Connection, String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建数据目录失败: {e}"))?;
    }
    let conn = Connection::open(path).map_err(|e| format!("打开 SQLite 数据库失败: {e}"))?;
    // 等待并发实例释放锁，避免双击启动第二个实例时直接失败
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    // 已是 WAL 时不再重复切换，避免多实例启动时争抢写锁
    let journal: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap_or_default();
    if !journal.eq_ignore_ascii_case("wal") {
        conn.execute_batch("PRAGMA journal_mode = WAL;")
            .map_err(|e| e.to_string())?;
    }
    conn.execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(|e| e.to_string())?;
    create_schema(&conn)?;
    // 兼容已有旧库：仅补充新增的音标列，既有列与数据全部原样保留
    let has_phonetic = {
        let mut stmt = conn
            .prepare("PRAGMA table_info(words)")
            .map_err(|e| e.to_string())?;
        let cols = stmt
            .query_map([], |r| Ok(r.get::<_, String>(1)?))
            .map_err(|e| e.to_string())?;
        cols.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
            .iter()
            .any(|c| c == "phonetic")
    };
    if !has_phonetic {
        conn.execute(
            "ALTER TABLE words ADD COLUMN phonetic TEXT NOT NULL DEFAULT ''",
            [],
        )
        .map_err(|e| format!("补充音标字段失败: {e}"))?;
    }
    Ok(conn)
}

fn get_raw_config(conn: &Connection) -> Result<HashMap<String, String>, String> {
    let mut stmt = conn
        .prepare("SELECT key, value FROM config")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?;
    let mut map = HashMap::new();
    for row in rows {
        let (k, v) = row.map_err(|e| e.to_string())?;
        map.insert(k, v);
    }
    Ok(map)
}

pub fn load_config(conn: &Connection) -> Result<Config, String> {
    let raw = get_raw_config(conn)?;
    let d = Config::default();
    let get = |key: &str, fallback: &str| -> String {
        raw.get(key).cloned().unwrap_or_else(|| fallback.to_string())
    };
    let parse_bool = |key: &str, fallback: bool| -> bool {
        raw.get(key)
            .and_then(|v| v.parse::<bool>().ok())
            .unwrap_or(fallback)
    };
    let parse_f64 = |key: &str, fallback: f64| -> f64 {
        raw.get(key)
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(fallback)
    };

    Ok(Config {
        always_on_top: parse_bool("always_on_top", d.always_on_top),
        opacity: parse_f64("opacity", d.opacity).clamp(0.25, 1.0),
        match_mode: get("match_mode", &d.match_mode),
        hotkey_show: get("hotkey_show", &d.hotkey_show),
        hotkey_boss: get("hotkey_boss", &d.hotkey_boss),
        hotkey_recite: get("hotkey_recite", &d.hotkey_recite),
        hotkey_dictate: get("hotkey_dictate", &d.hotkey_dictate),
        hotkey_pause: get("hotkey_pause", &d.hotkey_pause),
    })
}

pub fn save_config(conn: &mut Connection, cfg: &Config) -> Result<(), String> {
    // 旧 config 行（如 feedback_duration_ms）保留不删除，仅写入当前生效的配置项
    let pairs: Vec<(&str, String)> = vec![
        ("always_on_top", cfg.always_on_top.to_string()),
        ("opacity", cfg.opacity.to_string()),
        ("match_mode", cfg.match_mode.clone()),
        ("hotkey_show", cfg.hotkey_show.clone()),
        ("hotkey_boss", cfg.hotkey_boss.clone()),
        ("hotkey_recite", cfg.hotkey_recite.clone()),
        ("hotkey_dictate", cfg.hotkey_dictate.clone()),
        ("hotkey_pause", cfg.hotkey_pause.clone()),
    ];
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    for (k, v) in &pairs {
        tx.execute(
            "INSERT OR REPLACE INTO config (key, value) VALUES (?1, ?2)",
            params![k, v],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn update_config_values(
    conn: &mut Connection,
    patch: &HashMap<String, String>,
) -> Result<Config, String> {
    let mut cfg = load_config(conn)?;
    for (key, value) in patch {
        let v = value.trim();
        match key.as_str() {
            "alwaysOnTop" | "always_on_top" => {
                cfg.always_on_top = v
                    .parse::<bool>()
                    .map_err(|_| "置顶开关必须是 true 或 false".to_string())?;
            }
            "opacity" => {
                let n = v
                    .parse::<f64>()
                    .map_err(|_| "透明度必须是 0.25 ~ 1.0 之间的数字".to_string())?;
                if !(0.25..=1.0).contains(&n) {
                    return Err("透明度需在 0.25 ~ 1.0 之间".into());
                }
                cfg.opacity = n;
            }
            "matchMode" | "match_mode" => {
                if v != "strict" && v != "loose" {
                    return Err("匹配模式只能是 strict 或 loose".into());
                }
                cfg.match_mode = v.to_string();
            }
            "hotkeyShow" | "hotkey_show" => cfg.hotkey_show = v.to_string(),
            "hotkeyBoss" | "hotkey_boss" => cfg.hotkey_boss = v.to_string(),
            "hotkeyRecite" | "hotkey_recite" => cfg.hotkey_recite = v.to_string(),
            "hotkeyDictate" | "hotkey_dictate" => cfg.hotkey_dictate = v.to_string(),
            "hotkeyPause" | "hotkey_pause" => cfg.hotkey_pause = v.to_string(),
            "blurAutoHide" | "blurHideDelayMs" | "blur_auto_hide" | "blur_hide_delay_ms"
            | "feedbackDurationMs" | "feedback_duration_ms" => {}
            _ => return Err(format!("未知配置项: {key}")),
        }
    }
    let hotkeys = [
        ("唤起", cfg.hotkey_show.as_str()),
        ("老板键", cfg.hotkey_boss.as_str()),
        ("背诵", cfg.hotkey_recite.as_str()),
        ("默写", cfg.hotkey_dictate.as_str()),
        ("暂停/继续", cfg.hotkey_pause.as_str()),
    ];
    for (i, (label_a, a)) in hotkeys.iter().enumerate() {
        validate_shortcut_string(a)?;
        for (label_b, b) in hotkeys.iter().skip(i + 1) {
            if a.eq_ignore_ascii_case(b) {
                return Err(format!("「{label_a}」与「{label_b}」的全局快捷键不能相同"));
            }
        }
    }
    save_config(conn, &cfg)?;
    Ok(cfg)
}

pub fn validate_shortcut_string(value: &str) -> Result<(), String> {
    value
        .parse::<Shortcut>()
        .map(|_| ())
        .map_err(|_| format!("快捷键格式无效: {value}（示例：Ctrl+Shift+M / Cmd+Shift+K）"))
}

// ---------------- 词库管理 ----------------

/// 词库名称校验；底层保留行的原名称不作为自定义词库名
fn validate_library_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("请输入词库名称".into());
    }
    if name.len() > 60 {
        return Err("词库名称不能超过 60 个字符".into());
    }
    if name == BUILTIN_GROUP_NAME {
        return Err("该词库名称不可用，请换一个名称".into());
    }
    Ok(name.to_string())
}

fn map_library(row: &rusqlite::Row<'_>) -> rusqlite::Result<Library> {
    let word_count: i64 = row.get(2)?;
    let mastered_count: i64 = row.get(3)?;
    let mastery_percent = if word_count > 0 {
        let pct = ((mastered_count as f64 / word_count as f64) * 100.0).round() as i64;
        if mastered_count > 0 { pct.max(1) } else { 0 }
    } else {
        0
    };
    Ok(Library {
        id: row.get(0)?,
        name: row.get(1)?,
        word_count,
        mastered_count,
        mastery_percent,
        created_at: row.get(4)?,
    })
}

/// 界面展示的词库列表：仅含已有词条的自定义词库；底层保留行与空词库不展示
pub fn list_libraries(conn: &Connection) -> Result<Vec<Library>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT g.id, g.name, \
                (SELECT COUNT(*) FROM words w WHERE w.group_id = g.id), \
                (SELECT COUNT(DISTINCT ar.word_id) \
                   FROM answer_records ar \
                   JOIN words w ON w.id = ar.word_id \
                  WHERE w.group_id = g.id AND ar.is_correct = 1), \
                g.created_at \
             FROM groups g \
             WHERE g.id != ?1 \
               AND EXISTS (SELECT 1 FROM words w WHERE w.group_id = g.id) \
             ORDER BY g.id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![BUILTIN_GROUP_ID], map_library)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// 全量表查询（供备份导出使用），只读，不改写任何数据
pub fn list_groups(conn: &Connection) -> Result<Vec<Group>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT g.id, g.name, \
                (SELECT COUNT(*) FROM words w WHERE w.group_id = g.id), \
                g.created_at \
             FROM groups g ORDER BY g.id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            let id: i64 = r.get(0)?;
            let name: String = r.get(1)?;
            Ok(Group {
                id,
                name: name.clone(),
                word_count: r.get(2)?,
                built_in: id == BUILTIN_GROUP_ID || name == BUILTIN_GROUP_NAME,
                created_at: r.get(3)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// 在事务内按名称查找已有词库；不存在则自动新建，返回 (id, 是否为新建)
fn find_or_create_library(
    tx: &rusqlite::Transaction<'_>,
    name: &str,
) -> Result<(i64, bool), String> {
    let existing: Option<i64> = tx
        .query_row(
            "SELECT id FROM groups WHERE name = ?1 AND id != ?2",
            params![name, BUILTIN_GROUP_ID],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(id) = existing {
        return Ok((id, false));
    }
    tx.execute(
        "INSERT INTO groups (name, created_at) VALUES (?1, ?2)",
        params![name, now_local_string()],
    )
    .map_err(|e| format!("新建词库失败: {e}"))?;
    Ok((tx.last_insert_rowid(), true))
}

pub fn rename_library(conn: &mut Connection, id: i64, name: &str) -> Result<(), String> {
    if id == BUILTIN_GROUP_ID {
        return Err("词库不存在".into());
    }
    let exists: Option<String> = conn
        .query_row(
            "SELECT name FROM groups WHERE id = ?1 AND id != ?2",
            params![id, BUILTIN_GROUP_ID],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if exists.is_none() {
        return Err("词库不存在".into());
    }
    let name = validate_library_name(name)?;
    conn.execute("UPDATE groups SET name = ?1 WHERE id = ?2", params![name, id])
        .map_err(|e| {
            if e.to_string().contains("UNIQUE") {
                "已存在同名词库".to_string()
            } else {
                format!("重命名词库失败: {e}")
            }
        })?;
    Ok(())
}

/// 直接删除该词库以及词库内全部单词（答题流水按外键级联删除）
pub fn delete_library(conn: &mut Connection, id: i64) -> Result<(), String> {
    if id == BUILTIN_GROUP_ID {
        return Err("词库不存在".into());
    }
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let exists = tx
        .query_row(
            "SELECT 1 FROM groups WHERE id = ?1 AND id != ?2",
            params![id, BUILTIN_GROUP_ID],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if exists.is_none() {
        return Err("词库不存在".into());
    }
    tx.execute("DELETE FROM words WHERE group_id = ?1", params![id])
        .map_err(|e| format!("删除词库单词失败: {e}"))?;
    tx.execute("DELETE FROM groups WHERE id = ?1", params![id])
        .map_err(|e| format!("删除词库失败: {e}"))?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn get_library_overview(conn: &Connection) -> Result<LibraryOverview, String> {
    Ok(LibraryOverview {
        libraries: list_libraries(conn)?,
        word_count: get_word_count(conn)?,
    })
}

// ---------------- 词条与出题 ----------------

fn word_filter_sql(
    group_id: Option<i64>,
    memorized: Option<&str>,
    keyword: &str,
) -> (String, Vec<String>) {
    let mut sql = String::from(" WHERE 1 = 1");
    let mut args: Vec<String> = Vec::new();
    if let Some(gid) = group_id {
        sql.push_str(" AND w.group_id = ?");
        args.push(gid.to_string());
    }
    match memorized.unwrap_or("all") {
        "memorized" => sql.push_str(
            " AND EXISTS(SELECT 1 FROM answer_records ar WHERE ar.word_id = w.id AND ar.is_correct = 1)",
        ),
        "unmemorized" => sql.push_str(
            " AND NOT EXISTS(SELECT 1 FROM answer_records ar WHERE ar.word_id = w.id AND ar.is_correct = 1)",
        ),
        _ => {}
    }
    let kw = keyword.trim();
    if !kw.is_empty() {
        sql.push_str(
            " AND (w.question LIKE ? ESCAPE '\\' OR w.answer LIKE ? ESCAPE '\\' OR w.phonetic LIKE ? ESCAPE '\\')",
        );
        let like = format!("%{}%", kw.replace('%', "\\%").replace('_', "\\_"));
        args.push(like.clone());
        args.push(like.clone());
        args.push(like);
    }
    (sql, args)
}

/// 按条件查询词条，可选分页（limit / offset）以避免一次性加载上万行
pub fn query_words(
    conn: &Connection,
    group_id: Option<i64>,
    memorized: Option<&str>,
    keyword: &str,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<Vec<Word>, String> {
    let (where_sql, mut args) = word_filter_sql(group_id, memorized, keyword);
    let mut sql = format!("{WORD_SELECT}{where_sql} ORDER BY w.group_id, w.id");
    if let Some(n) = limit {
        sql.push_str(" LIMIT ?");
        args.push(n.max(0).to_string());
    }
    if let Some(n) = offset {
        if limit.is_none() {
            sql.push_str(" LIMIT -1");
        }
        sql.push_str(" OFFSET ?");
        args.push(n.max(0).to_string());
    }

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let refs: Vec<&dyn rusqlite::ToSql> = args.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
    let rows = stmt
        .query_map(refs.as_slice(), map_word)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn list_words(
    conn: &Connection,
    group_id: Option<i64>,
    memorized: Option<&str>,
    keyword: &str,
) -> Result<Vec<Word>, String> {
    query_words(conn, group_id, memorized, keyword, None, None)
}

/// 按同一筛选条件统计词条总数，供分页器使用
pub fn count_words(
    conn: &Connection,
    group_id: Option<i64>,
    memorized: Option<&str>,
    keyword: &str,
) -> Result<i64, String> {
    let (where_sql, args) = word_filter_sql(group_id, memorized, keyword);
    let sql = format!("SELECT COUNT(*) FROM words w{where_sql}");
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let refs: Vec<&dyn rusqlite::ToSql> = args.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
    stmt.query_row(refs.as_slice(), |r| r.get::<_, i64>(0))
        .map_err(|e| e.to_string())
}

pub fn get_word_by_id(conn: &Connection, id: i64) -> Result<Option<Word>, String> {
    let sql = format!("{WORD_SELECT} WHERE w.id = ?1");
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    stmt.query_row(params![id], map_word)
        .optional()
        .map_err(|e| e.to_string())
}

/// 练习范围文案
pub fn scope_label(conn: &Connection, scope: &StudyScope) -> Result<String, String> {
    match scope.kind.as_str() {
        "all" => Ok("全部词库".into()),
        "wrong" => Ok("错题".into()),
        "library" => {
            let lid = scope.id.ok_or("按词库练习需要选择词库")?;
            let name: String = conn
                .query_row(
                    "SELECT name FROM groups WHERE id = ?1 AND id != ?2",
                    params![lid, BUILTIN_GROUP_ID],
                    |r| r.get(0),
                )
                .map_err(|_| "所选词库不存在".to_string())?;
            Ok(format!("词库「{name}」"))
        }
        _ => Err("无效的练习范围".into()),
    }
}

/// 根据练习范围解析候选词条 ID（保持自然顺序）；unmastered_only 时排除已掌握词条
pub fn resolve_scope_words(
    conn: &Connection,
    scope: &StudyScope,
    unmastered_only: bool,
) -> Result<(Vec<i64>, String), String> {
    let label = scope_label(conn, scope)?;
    let unmastered = if unmastered_only {
        " AND NOT EXISTS (SELECT 1 FROM answer_records ar WHERE ar.word_id = words.id AND ar.is_correct = 1)"
    } else {
        ""
    };
    let sql = match scope.kind.as_str() {
        "all" => format!(
            "SELECT words.id FROM words WHERE 1 = 1{unmastered} ORDER BY words.group_id, words.id"
        ),
        "wrong" => format!(
            "SELECT words.id FROM words WHERE words.error_count > 0{unmastered} ORDER BY words.group_id, words.id"
        ),
        "library" => format!(
            "SELECT words.id FROM words WHERE words.group_id = {}{unmastered} ORDER BY words.id",
            scope.id.unwrap_or(0)
        ),
        _ => return Err("无效的练习范围".into()),
    };
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let ids = stmt
        .query_map([], |r| r.get::<_, i64>(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok((ids, label))
}

pub fn submit_answer(
    conn: &mut Connection,
    word_id: i64,
    input: &str,
    match_mode: &str,
) -> Result<(bool, String), String> {
    let word = get_word_by_id(conn, word_id)?
        .ok_or_else(|| "题目不存在（词库可能已更新）".to_string())?;

    let correct = if match_mode == "strict" {
        input == word.answer
    } else {
        input.trim().to_lowercase() == word.answer.trim().to_lowercase()
    };

    let now = now_local_string();
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE words SET error_count = error_count + ?1, last_answer_time = ?2 WHERE id = ?3",
        params![i64::from(!correct), now, word_id],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO answer_records (word_id, is_correct, created_at) VALUES (?1, ?2, ?3)",
        params![word_id, i64::from(correct), now],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok((correct, word.answer))
}

pub fn get_stats(conn: &Connection) -> Result<Stats, String> {
    let today_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM answer_records \
             WHERE substr(created_at, 1, 10) = strftime('%Y-%m-%d', 'now', 'localtime')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let total_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM answer_records", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let wrong_word_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM words WHERE error_count > 0", [], |r| {
            r.get(0)
        })
        .map_err(|e| e.to_string())?;
    let memorized_word_count: i64 = conn
        .query_row(
            "SELECT COUNT(DISTINCT word_id) FROM answer_records WHERE is_correct = 1",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let word_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM words", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let library_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM groups g \
             WHERE g.id != ?1 AND EXISTS (SELECT 1 FROM words w WHERE w.group_id = g.id)",
            params![BUILTIN_GROUP_ID],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(Stats {
        today_count,
        total_count,
        wrong_word_count,
        memorized_word_count,
        word_count,
        library_count,
    })
}

pub fn get_wrong_words(conn: &Connection) -> Result<Vec<Word>, String> {
    let sql = format!(
        "{WORD_SELECT} WHERE w.error_count > 0 \
         ORDER BY w.error_count DESC, w.last_answer_time DESC"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], map_word).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn get_word_count(conn: &Connection) -> Result<i64, String> {
    conn.query_row("SELECT COUNT(*) FROM words", [], |r| r.get(0))
        .map_err(|e| e.to_string())
}

// ---------------- CSV 导入与备份 ----------------

fn decode_csv_bytes(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::GBK.decode(bytes).0.into_owned(),
    }
}

/// 按词库名称导入 CSV 文件（支持 UTF-8 / GBK）
pub fn import_words_from_csv(
    conn: &mut Connection,
    path: &Path,
    name: &str,
) -> Result<ImportResult, String> {
    let bytes = fs::read(path).map_err(|e| format!("读取 CSV 文件失败: {e}"))?;
    let text = decode_csv_bytes(&bytes);
    import_words_from_csv_text(conn, &text, name)
}

/// 随项目发布的内置四 / 六级词库（打包进二进制，可离线一键初始化）
pub fn import_builtin_library(conn: &mut Connection, key: &str) -> Result<ImportResult, String> {
    let (name, text) = match key {
        "cet4" => ("CET4_四级", include_str!("../../data/cet4.csv")),
        "cet6" => ("CET6_六级", include_str!("../../data/cet6.csv")),
        _ => return Err("未知的内置词库".into()),
    };
    import_words_from_csv_text(conn, text, name)
}

/// 按词库名称导入 CSV 内容：同名词库存在则追加（跳过重复题干），不存在则自动新建后导入。
/// 表头 question,answer,note,phonetic（note、phonetic 可选，音标列也支持中文「音标」）；
/// 校验失败时不创建空词库。
pub fn import_words_from_csv_text(
    conn: &mut Connection,
    text: &str,
    name: &str,
) -> Result<ImportResult, String> {
    let library_name = validate_library_name(name)?;
    let blank_lines = text.lines().filter(|line| line.trim().is_empty()).count();
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());

    let mut records = Vec::new();
    for (idx, record) in reader.records().enumerate() {
        let rec = record.map_err(|e| format!("CSV 第 {} 行解析失败: {e}", idx + 1))?;
        records.push((idx + 1, rec));
    }
    if records.is_empty() {
        return Err("CSV 文件为空".into());
    }

    let header = &records[0].1;
    let header_fields: Vec<String> = header
        .iter()
        .map(|h| h.trim().trim_start_matches('\u{feff}').to_lowercase())
        .collect();
    let q_idx = header_fields
        .iter()
        .position(|h| h == "question" || h == "题干" || h == "释义(词性::中文)");
    let a_idx = header_fields
        .iter()
        .position(|h| h == "answer" || h == "标准答案" || h == "单词");
    let n_idx = header_fields.iter().position(|h| h == "note" || h == "备注");
    let p_idx = header_fields
        .iter()
        .position(|h| h == "phonetic" || h == "音标" || h == "美音");
    let (Some(q_idx), Some(a_idx)) = (q_idx, a_idx) else {
        return Err(
            "CSV 表头格式异常：必须包含 question,answer，例如：question,answer,note,phonetic".into(),
        );
    };
    let max_cols = header_fields.len();
    let mut errors: Vec<String> = Vec::new();
    let known_cols = 2 + usize::from(n_idx.is_some()) + usize::from(p_idx.is_some());
    if max_cols > known_cols {
        errors.push(format!(
            "提示：表头中多余的 {} 列已忽略",
            max_cols - known_cols
        ));
    }

    let mut parsed: Vec<(String, String, String, String)> = Vec::new();
    let mut seen = HashSet::new();
    let mut skipped_empty = 0usize;

    for (line_no, rec) in records.iter().skip(1) {
        if rec.iter().all(|f| f.trim().is_empty()) {
            skipped_empty += 1;
            continue;
        }
        if rec.len() > max_cols {
            if errors.len() < 200 {
                errors.push(format!(
                    "第 {line_no} 行：列数超过表头（{} > {max_cols}），已跳过",
                    rec.len()
                ));
            }
            continue;
        }
        let q = rec.get(q_idx).unwrap_or("").trim();
        let a = rec.get(a_idx).unwrap_or("").trim();
        if q.is_empty() || a.is_empty() {
            if errors.len() < 200 {
                errors.push(format!("第 {line_no} 行：question 或 answer 为空，已跳过"));
            }
            continue;
        }
        if !seen.insert(q.to_string()) {
            if errors.len() < 200 {
                errors.push(format!("第 {line_no} 行：题面「{q}」在本次 CSV 中重复，已跳过"));
            }
            continue;
        }
        let note = n_idx
            .and_then(|i| rec.get(i))
            .unwrap_or("")
            .trim()
            .to_string();
        let phonetic = p_idx
            .and_then(|i| rec.get(i))
            .unwrap_or("")
            .trim()
            .to_string();
        parsed.push((q.to_string(), a.to_string(), note, phonetic));
    }

    if parsed.is_empty() {
        return Err(format!(
            "未找到有效词条，未导入「{library_name}」。校验提示 {} 条，请检查 CSV 内容",
            errors.len()
        ));
    }

    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let (group_id, created_library) = find_or_create_library(&tx, &library_name)?;
    let mut imported = 0usize;
    for (q, a, note, phonetic) in &parsed {
        let rows = tx
            .execute(
                "INSERT OR IGNORE INTO words (group_id, question, answer, note, phonetic) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![group_id, q, a, note, phonetic],
            )
            .map_err(|e| format!("写入词条「{q}」失败: {e}"))?;
        if rows > 0 {
            imported += 1;
        } else if errors.len() < 200 {
            errors.push(format!("题面「{q}」已存在于「{library_name}」，已跳过重复题干"));
        }
    }
    tx.commit().map_err(|e| e.to_string())?;

    if errors.len() > 200 {
        errors.push(format!("……其余 {} 条提示未展示", errors.len() - 200));
    }
    Ok(ImportResult {
        imported,
        skipped_empty: skipped_empty.max(blank_lines),
        errors,
        library_name,
        created_library,
    })
}

pub fn export_sample_csv(path: &Path) -> Result<(), String> {
    let mut wtr = csv::WriterBuilder::new().from_path(path).map_err(|e| e.to_string())?;
    wtr.write_record(["question", "answer", "note", "phonetic"])
        .map_err(|e| e.to_string())?;
    for (q, a, note, phonetic) in DEMO_WORDS.iter().take(8) {
        wtr.write_record([q, a, note, phonetic])
            .map_err(|e| e.to_string())?;
    }
    wtr.flush().map_err(|e| e.to_string())?;
    // Windows Excel 打开 UTF-8 CSV 时添加 BOM 更友好
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let mut with_bom = Vec::with_capacity(bytes.len() + 3);
    with_bom.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    with_bom.extend_from_slice(&bytes);
    fs::write(path, with_bom).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn export_backup(conn: &Connection, path: &Path) -> Result<(), String> {
    let config = get_raw_config(conn)?;
    let groups = list_groups(conn)?;
    let words = list_words(conn, None, None, "")?;

    let mut stmt = conn
        .prepare("SELECT id, word_id, is_correct, created_at FROM answer_records ORDER BY id")
        .map_err(|e| e.to_string())?;
    let records: Vec<serde_json::Value> = stmt
        .query_map([], |r| {
            Ok(serde_json::json!({
                "id": r.get::<_, i64>(0)?,
                "wordId": r.get::<_, i64>(1)?,
                "isCorrect": r.get::<_, i64>(2)?,
                "createdAt": r.get::<_, String>(3)?,
            }))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    let backup = serde_json::json!({
        "app": crate::models::APP_NAME,
        "version": crate::models::APP_VERSION,
        "exportedAt": now_local_string(),
        "groups": groups,
        "words": words,
        "config": config,
        "answerRecords": records,
    });
    fs::write(path, serde_json::to_string_pretty(&backup).map_err(|e| e.to_string())?)
        .map_err(|e| format!("写入备份文件失败: {e}"))?;
    Ok(())
}

pub fn reset_learning_records(conn: &mut Connection) -> Result<(), String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM answer_records", [])
        .map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE words SET error_count = 0, last_answer_time = NULL",
        [],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("wordfish_test_{}_{}.sqlite", name, std::process::id()));
        let _ = fs::remove_file(&p);
        p
    }

    fn csv_path(name: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("wordfish_test_{}_{}.csv", name, std::process::id()));
        let _ = fs::remove_file(&p);
        p
    }

    fn all_ids(conn: &Connection) -> Vec<i64> {
        conn.prepare("SELECT id FROM words ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    }

    fn first_word(conn: &Connection) -> Word {
        let id = all_ids(conn)[0];
        get_word_by_id(conn, id).unwrap().unwrap()
    }

    #[test]
    fn empty_initial_state_and_stats() {
        let p = temp_path("seed");
        let mut conn = init_db(&p).unwrap();
        assert_eq!(get_word_count(&conn).unwrap(), 0);
        assert!(list_libraries(&conn).unwrap().is_empty());
        let s = get_stats(&conn).unwrap();
        assert_eq!(s.word_count, 0);
        assert_eq!(s.library_count, 0);
        assert_eq!(s.today_count, 0);
        assert_eq!(s.total_count, 0);

        let c = csv_path("seed");
        fs::write(&c, "question,answer,note\n苹果,apple,水果\n猫,cat,动物\n").unwrap();
        let r = import_words_from_csv(&mut conn, &c, "考研英语").unwrap();
        assert_eq!(r.imported, 2);
        assert_eq!(r.library_name, "考研英语");
        assert!(r.created_library);
        assert_eq!(list_libraries(&conn).unwrap().len(), 1);
        assert_eq!(get_stats(&conn).unwrap().library_count, 1);

        let word = first_word(&conn);
        let (ok, _) = submit_answer(&mut conn, word.id, &word.answer, "loose").unwrap();
        assert!(ok);
        let (wrong, std_ans) = submit_answer(&mut conn, word.id, "wrong-answer", "loose").unwrap();
        assert!(!wrong);
        assert_eq!(std_ans, word.answer);

        let s = get_stats(&conn).unwrap();
        assert_eq!(s.today_count, 2);
        assert_eq!(s.total_count, 2);
        assert_eq!(s.wrong_word_count, 1);
        assert_eq!(s.memorized_word_count, 1);
        assert_eq!(get_wrong_words(&conn).unwrap()[0].error_count, 1);
        assert_eq!(list_words(&conn, None, Some("memorized"), "").unwrap().len(), 1);
        assert_eq!(list_words(&conn, None, Some("unmemorized"), "").unwrap().len(), 1);

        reset_learning_records(&mut conn).unwrap();
        let s = get_stats(&conn).unwrap();
        assert_eq!(s.total_count, 0);
        assert_eq!(s.wrong_word_count, 0);
        assert_eq!(s.memorized_word_count, 0);
        assert_eq!(get_word_count(&conn).unwrap(), 2);
        assert_eq!(list_libraries(&conn).unwrap().len(), 1);
        let _ = fs::remove_file(&c);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn import_auto_create_append_rename_delete() {
        let p = temp_path("libraries");
        let mut conn = init_db(&p).unwrap();
        let c = csv_path("libraries");
        fs::write(&c, "question,answer,note\napple,苹果,水果\nbook,书,物品\n").unwrap();

        let r1 = import_words_from_csv(&mut conn, &c, "考研英语").unwrap();
        assert_eq!(r1.imported, 2);
        assert!(r1.created_library);
        let r2 = import_words_from_csv(&mut conn, &c, "考研英语").unwrap();
        assert_eq!(r2.imported, 0);
        assert!(!r2.created_library);
        assert_eq!(r2.errors.len(), 2); // 重复题干提示
        assert_eq!(list_libraries(&conn).unwrap().len(), 1);

        fs::write(&c, "question,answer\ncity,城市\n").unwrap();
        let r3 = import_words_from_csv(&mut conn, &c, "考研英语").unwrap();
        assert_eq!(r3.imported, 1);
        assert!(!r3.created_library);
        assert_eq!(list_libraries(&conn).unwrap()[0].word_count, 3);

        assert!(import_words_from_csv(&mut conn, &c, "").is_err());
        assert!(import_words_from_csv(&mut conn, &c, BUILTIN_GROUP_NAME).is_err());
        fs::write(&c, "wrong_header,answer\nfoo,bar\n").unwrap();
        assert!(import_words_from_csv(&mut conn, &c, "不会出现").is_err());
        assert_eq!(list_libraries(&conn).unwrap().len(), 1);

        let lib = list_libraries(&conn).unwrap()[0].clone();
        let (ids, label) = resolve_scope_words(
            &conn,
            &StudyScope {
                kind: "library".into(),
                id: Some(lib.id),
            },
            false,
        )
        .unwrap();
        assert_eq!(ids.len(), 3);
        assert_eq!(label, "词库「考研英语」");
        let first = get_word_by_id(&conn, ids[0]).unwrap().unwrap();
        assert_eq!(first.note, "水果");

        rename_library(&mut conn, lib.id, "英语核心").unwrap();
        assert_eq!(list_libraries(&conn).unwrap()[0].name, "英语核心");
        assert!(rename_library(&mut conn, BUILTIN_GROUP_ID, "改名").is_err());
        assert!(delete_library(&mut conn, BUILTIN_GROUP_ID).is_err());

        fs::write(&c, "question,answer\nzzz,zed\n").unwrap();
        let other = import_words_from_csv(&mut conn, &c, "临时词库").unwrap();
        assert!(other.created_library);
        delete_library(&mut conn, lib.id).unwrap();
        assert_eq!(list_libraries(&conn).unwrap().len(), 1);
        assert_eq!(get_word_count(&conn).unwrap(), 1);
        let remaining_id = list_libraries(&conn).unwrap()[0].id;
        delete_library(&mut conn, remaining_id).unwrap();
        assert_eq!(get_word_count(&conn).unwrap(), 0);
        assert!(list_libraries(&conn).unwrap().is_empty());
        let _ = fs::remove_file(&c);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn library_mastery_progress_and_word_list() {
        let p = temp_path("mastery");
        let mut conn = init_db(&p).unwrap();
        let c = csv_path("mastery");
        fs::write(&c, "question,answer,note\n苹果,apple,水果\n香蕉,banana,水果\n猫,cat,动物\n").unwrap();
        import_words_from_csv(&mut conn, &c, "考研英语").unwrap();
        let lib = list_libraries(&conn).unwrap()[0].clone();
        assert_eq!(lib.word_count, 3);
        assert_eq!(lib.mastered_count, 0);
        assert_eq!(lib.mastery_percent, 0);

        let words = list_words(&conn, Some(lib.id), None, "").unwrap();
        assert_eq!(words.len(), 3);
        assert!(words.iter().all(|w| !w.memorized));
        submit_answer(&mut conn, words[0].id, &words[0].answer, "strict").unwrap();
        submit_answer(&mut conn, words[1].id, "wrong", "strict").unwrap();

        let lib = list_libraries(&conn).unwrap()[0].clone();
        assert_eq!(lib.mastered_count, 1);
        assert_eq!(lib.mastery_percent, 33);
        let mastered = list_words(&conn, Some(lib.id), Some("memorized"), "").unwrap();
        assert_eq!(mastered.len(), 1);
        assert!(mastered[0].memorized);
        assert_eq!(list_words(&conn, Some(lib.id), Some("unmemorized"), "香").unwrap().len(), 1);
        assert_eq!(list_words(&conn, Some(lib.id), None, "香蕉").unwrap()[0].note, "水果");

        let _ = fs::remove_file(&c);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn match_modes_and_csv_validation() {
        let p = temp_path("csv");
        let mut conn = init_db(&p).unwrap();
        let c = csv_path("csv");
        fs::write(
            &c,
            "\u{feff}question,answer,note\n梨,pear,水果\n\n,missing-q,空题干\n香蕉,banana,水果,extra\n苹果,apple,水果\n",
        )
        .unwrap();
        let res = import_words_from_csv(&mut conn, &c, "导入测试").unwrap();
        assert_eq!(res.imported, 2); // 梨 + 苹果（香蕉列数超出被跳过）
        assert_eq!(res.skipped_empty, 1);
        assert_eq!(res.errors.len(), 2); // 1 条空题干 + 1 条列数超出
        let lib = list_libraries(&conn).unwrap()[0].clone();
        assert_eq!(list_words(&conn, Some(lib.id), None, "").unwrap().len(), 2);

        let word = first_word(&conn);
        let padded = format!("  {}  ", word.answer.to_uppercase());
        assert!(submit_answer(&mut conn, word.id, &padded, "loose").unwrap().0);
        assert!(!submit_answer(&mut conn, word.id, &padded, "strict").unwrap().0);

        // GBK 编码兼容
        let (gbk_bytes, _, _) = encoding_rs::GBK.encode("question,answer\n猫,cat\n");
        fs::write(&c, gbk_bytes).unwrap();
        let gbk_res = import_words_from_csv(&mut conn, &c, "GBK 词库").unwrap();
        assert_eq!(gbk_res.imported, 1);
        let _ = fs::remove_file(&c);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn existing_tables_fields_and_data_preserved() {
        let p = temp_path("preserve");
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch(
                "
                CREATE TABLE groups (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, created_at TEXT NOT NULL);
                CREATE TABLE words (
                  id INTEGER PRIMARY KEY AUTOINCREMENT,
                  group_id INTEGER NOT NULL DEFAULT 1 REFERENCES groups(id),
                  question TEXT NOT NULL,
                  answer TEXT NOT NULL,
                  note TEXT NOT NULL DEFAULT '',
                  error_count INTEGER NOT NULL DEFAULT 0,
                  last_answer_time TEXT,
                  UNIQUE(group_id, question)
                );
                CREATE TABLE config (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE answer_records (
                  id INTEGER PRIMARY KEY AUTOINCREMENT,
                  word_id INTEGER NOT NULL REFERENCES words(id) ON DELETE CASCADE,
                  is_correct INTEGER NOT NULL,
                  created_at TEXT NOT NULL
                );
                INSERT INTO groups VALUES (1, '未分组', '2026-12-28 10:00:00');
                INSERT INTO groups VALUES (4, '历史词库', '2026-12-28 10:00:00');
                INSERT INTO words (id, group_id, question, answer, note, error_count, last_answer_time)
                  VALUES (7, 4, '猫', 'cat', '动物', 2, '2026-12-28 10:00:00');
                INSERT INTO answer_records (word_id, is_correct, created_at) VALUES (7, 0, '2026-12-28 10:00:00');
                INSERT INTO config VALUES ('blur_auto_hide', 'true');
                INSERT INTO config VALUES ('feedback_duration_ms', '1800');
                ",
            )
            .unwrap();
        }
        let mut conn = init_db(&p).unwrap();
        // 原有表、字段、数据全部保留，无迁移、无改写、无清理
        assert_eq!(get_word_count(&conn).unwrap(), 1);
        let old = get_word_by_id(&conn, 7).unwrap().unwrap();
        assert_eq!(old.question, "猫");
        assert_eq!(old.note, "动物");
        assert_eq!(old.phonetic, "");
        assert_eq!(old.error_count, 2);
        assert_eq!(old.group_name, "历史词库");
        assert!(!old.memorized);
        assert_eq!(get_stats(&conn).unwrap().total_count, 1);
        assert_eq!(get_stats(&conn).unwrap().library_count, 1);
        assert_eq!(get_raw_config(&conn).unwrap().get("blur_auto_hide").map(String::as_str), Some("true"));
        let groups = list_groups(&conn).unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].id, BUILTIN_GROUP_ID);
        assert_eq!(list_libraries(&conn).unwrap().len(), 1);
        assert_eq!(list_libraries(&conn).unwrap()[0].id, 4);

        let mut patch = HashMap::new();
        patch.insert("opacity".into(), "0.75".into());
        patch.insert("hotkeyShow".into(), "Ctrl+Shift+A".into());
        let cfg = update_config_values(&mut conn, &patch).unwrap();
        assert!((cfg.opacity - 0.75).abs() < f64::EPSILON);
        assert_eq!(cfg.hotkey_show, "Ctrl+Shift+A");
        assert_eq!(get_raw_config(&conn).unwrap().get("blur_auto_hide").map(String::as_str), Some("true"));
        assert_eq!(get_raw_config(&conn).unwrap().get("feedback_duration_ms").map(String::as_str), Some("1800"));
        let defaults = Config::default();
        assert!(!defaults.hotkey_recite.is_empty());
        assert!(!defaults.hotkey_dictate.is_empty());
        assert_ne!(defaults.hotkey_recite, defaults.hotkey_dictate);
        assert!(!defaults.hotkey_pause.is_empty());
        let mut duplicate = HashMap::new();
        duplicate.insert("hotkeyDictate".into(), "Ctrl+Shift+A".into());
        assert!(update_config_values(&mut conn, &duplicate).is_err());
        let mut duplicate_pause = HashMap::new();
        duplicate_pause.insert("hotkeyPause".into(), defaults.hotkey_dictate.clone());
        assert!(update_config_values(&mut conn, &duplicate_pause).is_err());
        let mut shortcuts = HashMap::new();
        shortcuts.insert("hotkeyRecite".into(), "Ctrl+Alt+R".into());
        shortcuts.insert("hotkeyDictate".into(), "Ctrl+Alt+D".into());
        shortcuts.insert("hotkeyPause".into(), "Ctrl+Alt+P".into());
        let cfg = update_config_values(&mut conn, &shortcuts).unwrap();
        assert_eq!(cfg.hotkey_recite, "Ctrl+Alt+R");
        assert_eq!(cfg.hotkey_dictate, "Ctrl+Alt+D");
        assert_eq!(cfg.hotkey_pause, "Ctrl+Alt+P");
        assert_eq!(get_raw_config(&conn).unwrap().get("feedback_duration_ms").map(String::as_str), Some("1800"));
        assert!(validate_shortcut_string("Cmd+Shift+K").is_ok());
        assert!(validate_shortcut_string("NotAKey").is_err());
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn csv_import_phonetic_column() {
        let p = temp_path("phonetic");
        let mut conn = init_db(&p).unwrap();
        let c = csv_path("phonetic");
        fs::write(
            &c,
            "\u{feff}question,answer,note,phonetic\n放弃,abandon,,ə'bændən\n苹果,apple,水果,ˈæpl\n",
        )
        .unwrap();
        let res = import_words_from_csv(&mut conn, &c, "音标测试").unwrap();
        assert_eq!(res.imported, 2);
        let lib = list_libraries(&conn).unwrap()[0].clone();
        let words = list_words(&conn, Some(lib.id), None, "").unwrap();
        assert_eq!(words[0].phonetic, "ə'bændən");
        assert_eq!(words[1].phonetic, "ˈæpl");
        assert_eq!(list_words(&conn, Some(lib.id), None, "bænd").unwrap().len(), 1);
        let _ = fs::remove_file(&c);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn paginated_word_query_and_count() {
        let p = temp_path("pagination");
        let mut conn = init_db(&p).unwrap();
        let c = csv_path("pagination");
        let mut csv = String::from("question,answer,note,phonetic\n");
        for i in 1..=25 {
            csv.push_str(&format!("释义{i},word{i},,w{i}\n"));
        }
        fs::write(&c, csv).unwrap();
        assert_eq!(import_words_from_csv(&mut conn, &c, "分页测试").unwrap().imported, 25);
        let lib = list_libraries(&conn).unwrap()[0].clone();

        assert_eq!(count_words(&conn, Some(lib.id), None, "").unwrap(), 25);
        assert_eq!(count_words(&conn, Some(lib.id), None, "word1").unwrap(), 11);
        let p1 = query_words(&conn, Some(lib.id), None, "", Some(20), Some(0)).unwrap();
        let p2 = query_words(&conn, Some(lib.id), None, "", Some(20), Some(20)).unwrap();
        assert_eq!(p1.len(), 20);
        assert_eq!(p2.len(), 5);
        assert_eq!(p1[0].answer, "word1");
        assert_eq!(p2[0].answer, "word21");
        let filtered = query_words(&conn, Some(lib.id), None, "word2", Some(2), Some(1)).unwrap();
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].answer, "word20");
        let _ = fs::remove_file(&c);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn unmastered_only_scope_words() {
        let p = temp_path("unmastered");
        let mut conn = init_db(&p).unwrap();
        let c = csv_path("unmastered");
        let mut csv = String::from("question,answer,note,phonetic\n");
        for i in 1..=4 {
            csv.push_str(&format!("释义{i},word{i},,\n"));
        }
        fs::write(&c, csv).unwrap();
        assert_eq!(import_words_from_csv(&mut conn, &c, "进度测试").unwrap().imported, 4);
        let scope = StudyScope { kind: "all".into(), id: None };
        let all = resolve_scope_words(&conn, &scope, false).unwrap().0;
        assert_eq!(all.len(), 4);

        // 前两个已掌握：顺序取词应自动跳过，落到后两个
        assert!(submit_answer(&mut conn, all[0], "word1", "strict").unwrap().0);
        assert!(submit_answer(&mut conn, all[1], "word2", "strict").unwrap().0);
        let remaining = resolve_scope_words(&conn, &scope, true).unwrap().0;
        assert_eq!(remaining, vec![all[2], all[3]]);

        // 全部掌握后未掌握池为空，由调用方回退全量复习
        assert!(submit_answer(&mut conn, all[2], "word3", "strict").unwrap().0);
        assert!(submit_answer(&mut conn, all[3], "word4", "strict").unwrap().0);
        assert!(resolve_scope_words(&conn, &scope, true).unwrap().0.is_empty());
        assert_eq!(resolve_scope_words(&conn, &scope, false).unwrap().0.len(), 4);
        let _ = fs::remove_file(&c);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn builtin_cet4_cet6_datasets() {
        let p = temp_path("builtin");
        let mut conn = init_db(&p).unwrap();
        let r4 = import_builtin_library(&mut conn, "cet4").unwrap();
        assert_eq!(r4.library_name, "CET4_四级");
        assert_eq!(r4.imported, 7354);
        let r6 = import_builtin_library(&mut conn, "cet6").unwrap();
        assert_eq!(r6.library_name, "CET6_六级");
        assert_eq!(r6.imported, 5559);
        assert_eq!(get_word_count(&conn).unwrap(), 12913);
        assert_eq!(list_libraries(&conn).unwrap().len(), 2);
        assert!(import_builtin_library(&mut conn, "unknown").is_err());
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn wrong_scope_words_exclude_mastered() {
        let p = temp_path("wrong_scope");
        let mut conn = init_db(&p).unwrap();
        let c = csv_path("wrong_scope");
        let mut csv = String::from("question,answer,note,phonetic\n");
        for i in 1..=4 {
            csv.push_str(&format!("释义{i},word{i},,\n"));
        }
        fs::write(&c, csv).unwrap();
        assert_eq!(import_words_from_csv(&mut conn, &c, "错题测试").unwrap().imported, 4);
        let scope = StudyScope { kind: "wrong".into(), id: None };
        let all = resolve_scope_words(&conn, &StudyScope { kind: "all".into(), id: None }, false).unwrap().0;
        assert!(resolve_scope_words(&conn, &scope, true).unwrap().0.is_empty());

        assert!(!submit_answer(&mut conn, all[0], "错", "strict").unwrap().0);
        assert!(!submit_answer(&mut conn, all[1], "错", "strict").unwrap().0);
        assert!(submit_answer(&mut conn, all[2], "word3", "strict").unwrap().0);
        assert_eq!(resolve_scope_words(&conn, &scope, true).unwrap().0, vec![all[0], all[1]]);

        // 错题答对后自动移出错题池
        assert!(submit_answer(&mut conn, all[0], "word1", "strict").unwrap().0);
        assert_eq!(resolve_scope_words(&conn, &scope, true).unwrap().0, vec![all[1]]);
        assert_eq!(resolve_scope_words(&conn, &scope, false).unwrap().0, vec![all[0], all[1]]);
        let _ = fs::remove_file(&c);
        let _ = fs::remove_file(&p);
    }
}
