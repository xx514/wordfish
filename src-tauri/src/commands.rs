use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use rusqlite::Connection;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::db;
use crate::models::{
    AnswerResult, Config, DataDirInfo, ImportResult, LibraryOverview, SessionInfo,
    SessionStatus, Stats, StudyScope, Word,
};

/// 进行中的练习会话（内存态）：背诵与默写各自持有固定批次
#[derive(Debug, Clone)]
pub struct StudySession {
    /// recite | dictate
    pub kind: String,
    pub scope_label: String,
    pub word_ids: Vec<i64>,
    pub total: usize,
    /// 背诵：当前浏览序号；默写：已作答数
    pub answered: usize,
    pub correct_count: usize,
    /// 默写不指定数量，循环抽取直至手动结束
    pub loop_words: bool,
    /// 暂停时隐藏答题条但保留会话，可继续当前位置
    pub paused: bool,
}

impl StudySession {
    pub fn finished(&self) -> bool {
        if self.loop_words {
            return false;
        }
        self.total == 0 || self.answered >= self.total
    }

    pub fn status(&self) -> SessionStatus {
        SessionStatus {
            active: true,
            paused: self.paused,
            kind: self.kind.clone(),
            scope_label: self.scope_label.clone(),
            total: self.total,
            pool_size: self.word_ids.len(),
            answered: self.answered,
            correct_count: self.correct_count,
            finished: self.finished(),
        }
    }
}

pub fn inactive_status() -> SessionStatus {
    SessionStatus {
        active: false,
        paused: false,
        kind: String::new(),
        scope_label: String::new(),
        total: 0,
        pool_size: 0,
        answered: 0,
        correct_count: 0,
        finished: false,
    }
}

fn shuffle_ids(ids: &mut [i64]) {
    use std::time::{SystemTime, UNIX_EPOCH};
    let mut seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9e37_79b9_7f4a_7c15);
    for i in (1..ids.len()).rev() {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let j = (seed >> 33) as usize % (i + 1);
        ids.swap(i, j);
    }
}

#[derive(Debug, Clone, Default)]
pub struct RegisteredHotkeys {
    pub show: Option<String>,
    pub boss: Option<String>,
    pub recite: Option<String>,
    pub dictate: Option<String>,
    pub pause: Option<String>,
}

pub struct AppState {
    pub db: Mutex<Connection>,
    pub data_dir: Mutex<PathBuf>,
    pub registered_hotkeys: Mutex<RegisteredHotkeys>,
    pub session: Mutex<Option<StudySession>>,
    /// 托盘菜单中的暂停/继续项，增量更新文本与可用性而非重建菜单
    pub tray_pause_item: Mutex<Option<tauri::menu::MenuItem<tauri::Wry>>>,
}

fn pick_csv_path(app: &AppHandle) -> Result<Option<PathBuf>, String> {
    let chosen = app
        .dialog()
        .file()
        .add_filter("CSV 词库", &["csv"])
        .blocking_pick_file();
    match chosen {
        Some(p) => p
            .into_path()
            .map(Some)
            .map_err(|_| "所选文件路径无效".to_string()),
        None => Ok(None),
    }
}

fn save_path(
    app: &AppHandle,
    default_name: &str,
    filter_name: &str,
    ext: &str,
) -> Result<Option<PathBuf>, String> {
    let chosen = app
        .dialog()
        .file()
        .add_filter(filter_name, &[ext])
        .set_file_name(default_name)
        .blocking_save_file();
    match chosen {
        Some(p) => p
            .into_path()
            .map(Some)
            .map_err(|_| "保存路径无效".to_string()),
        None => Ok(None),
    }
}

fn data_dir_info(app: &AppHandle, state: &AppState) -> DataDirInfo {
    let current_dir = state
        .data_dir
        .lock()
        .map(|d| d.clone())
        .unwrap_or_else(|_| PathBuf::new());
    let default_dir = crate::default_data_dir(app);
    DataDirInfo {
        is_custom: current_dir != default_dir,
        current_dir: current_dir.to_string_lossy().to_string(),
        default_dir: default_dir.to_string_lossy().to_string(),
    }
}

/// 切换数据库目录：用 SQLite 备份 API 将现有词库与答题记录完整迁移到新目录后立即生效
fn switch_data_dir(
    app: &AppHandle,
    state: &AppState,
    custom: Option<PathBuf>,
) -> Result<DataDirInfo, String> {
    let target_dir = custom
        .clone()
        .unwrap_or_else(|| crate::default_data_dir(app));
    fs::create_dir_all(&target_dir)
        .map_err(|e| format!("创建数据目录失败: {e}"))?;
    let target_db = target_dir.join("vocab.sqlite");
    {
        let current = state
            .data_dir
            .lock()
            .map_err(|_| "数据目录锁异常".to_string())?;
        if target_db.exists() && *current != target_dir {
            return Err("目标目录已存在 vocab.sqlite，为避免覆盖请选择空目录".into());
        }
        if *current == target_dir {
            // 仅更新自定义指针，无需迁移
        } else {
            let old_db = current.join("vocab.sqlite");
            {
                let mut old_conn = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
                // 先将 WAL 内容完整写回主库文件，再复制，保证迁移数据一致
                old_conn
                    .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                    .map_err(|e| format!("数据库检查点失败: {e}"))?;
                fs::copy(&old_db, &target_db)
                    .map_err(|e| format!("迁移数据库失败: {e}"))?;
                let new_conn = Connection::open(&target_db)
                    .map_err(|e| format!("打开目标数据库失败: {e}"))?;
                new_conn
                    .busy_timeout(std::time::Duration::from_secs(5))
                    .map_err(|e| e.to_string())?;
                new_conn
                    .execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")
                    .map_err(|e| e.to_string())?;
                *old_conn = new_conn;
            }
        }
    }
    let pointer = crate::data_dir_pointer(app);
    if let Some(parent) = pointer.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
    }
    if custom.is_some() {
        fs::write(&pointer, target_dir.to_string_lossy().as_bytes())
            .map_err(|e| format!("保存数据目录设置失败: {e}"))?;
    } else {
        let _ = fs::remove_file(&pointer);
    }
    if let Ok(mut current) = state.data_dir.lock() {
        *current = target_dir;
    }
    Ok(data_dir_info(app, state))
}

#[tauri::command]
pub fn get_data_dir(app: AppHandle, state: State<'_, AppState>) -> Result<DataDirInfo, String> {
    Ok(data_dir_info(&app, &state))
}

#[tauri::command]
pub fn choose_data_dir(app: AppHandle, state: State<'_, AppState>) -> Result<DataDirInfo, String> {
    let chosen = app.dialog().file().blocking_pick_folder();
    match chosen.and_then(|p| p.into_path().ok()) {
        Some(path) => switch_data_dir(&app, &state, Some(path)),
        None => Ok(data_dir_info(&app, &state)),
    }
}

#[tauri::command]
pub fn reset_data_dir(app: AppHandle, state: State<'_, AppState>) -> Result<DataDirInfo, String> {
    switch_data_dir(&app, &state, None)
}

#[tauri::command]
pub fn get_config(state: State<'_, AppState>) -> Result<Config, String> {
    let db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
    db::load_config(&db)
}

#[tauri::command]
pub fn update_config(
    app: AppHandle,
    state: State<'_, AppState>,
    patch: HashMap<String, String>,
) -> Result<Config, String> {
    let (previous, cfg) = {
        let mut db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
        let previous = db::load_config(&db)?;
        let cfg = db::update_config_values(&mut db, &patch)?;
        (previous, cfg)
    };
    crate::setup::apply_bar_appearance(&app);
    if let Err(e) = crate::sync_shortcuts(&app, &state) {
        let mut db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
        let _ = db::save_config(&mut db, &previous);
        drop(db);
        let _ = crate::sync_shortcuts(&app, &state);
        return Err(e);
    }
    Ok(cfg)
}

// ---------------- 词库与 CSV 导入 ----------------

#[tauri::command]
pub fn get_library_overview(state: State<'_, AppState>) -> Result<LibraryOverview, String> {
    let db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
    db::get_library_overview(&db)
}

#[tauri::command]
pub fn rename_library(
    state: State<'_, AppState>,
    id: i64,
    name: String,
) -> Result<(), String> {
    let mut db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
    db::rename_library(&mut db, id, &name)
}

#[tauri::command]
pub fn delete_library(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    let mut db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
    db::delete_library(&mut db, id)
}

#[tauri::command]
pub fn list_words(
    state: State<'_, AppState>,
    group_id: Option<i64>,
    memorized: Option<String>,
    keyword: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<Vec<Word>, String> {
    let db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
    db::query_words(
        &db,
        group_id,
        memorized.as_deref(),
        keyword.as_deref().unwrap_or(""),
        limit,
        offset,
    )
}

#[tauri::command]
pub fn count_words(
    state: State<'_, AppState>,
    group_id: Option<i64>,
    memorized: Option<String>,
    keyword: Option<String>,
) -> Result<i64, String> {
    let db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
    db::count_words(
        &db,
        group_id,
        memorized.as_deref(),
        keyword.as_deref().unwrap_or(""),
    )
}

#[tauri::command]
pub fn import_csv(
    state: State<'_, AppState>,
    app: AppHandle,
    name: String,
) -> Result<Option<ImportResult>, String> {
    let library_name = name.trim();
    if library_name.is_empty() {
        return Err("请输入词库名称".into());
    }
    if library_name == db::BUILTIN_GROUP_NAME {
        return Err("该词库名称不可用，请换一个名称".into());
    }
    let Some(path) = pick_csv_path(&app)? else {
        return Ok(None);
    };
    let mut db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
    Ok(Some(db::import_words_from_csv(&mut db, &path, library_name)?))
}

#[tauri::command]
pub fn import_builtin_library(
    state: State<'_, AppState>,
    key: String,
) -> Result<ImportResult, String> {
    let mut db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
    db::import_builtin_library(&mut db, &key)
}

#[tauri::command]
pub fn export_sample_csv(app: AppHandle) -> Result<bool, String> {
    let Some(path) = save_path(&app, "vocab-sample.csv", "CSV 词库模板", "csv")? else {
        return Ok(false);
    };
    db::export_sample_csv(&path)?;
    Ok(true)
}

// ---------------- 练习会话 ----------------

/// 启动背诵或默写会话；统一从未掌握词随机抽取，全掌握后回退全量复习
#[tauri::command]
pub fn start_practice(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: StudyScope,
    kind: String,
    count: usize,
    batch_ids: Option<Vec<i64>>,
) -> Result<SessionInfo, String> {
    launch_practice(&app, &state, scope, kind, count, batch_ids)
}

pub fn launch_practice(
    app: &AppHandle,
    state: &AppState,
    scope: StudyScope,
    kind: String,
    count: usize,
    batch_ids: Option<Vec<i64>>,
) -> Result<SessionInfo, String> {
    if kind != "recite" && kind != "dictate" {
        return Err("练习模式只能是 recite 或 dictate".into());
    }
    let is_dictate = kind == "dictate";
    let limit = if kind == "recite" {
        Some(count.clamp(1, 1000))
    } else {
        None
    };
    let db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
    let (word_ids, scope_label) = if let Some(ids) = batch_ids.filter(|v| !v.is_empty()) {
        (ids, db::scope_label(&db, &scope)?)
    } else {
        // 背诵与默写都只抽未掌握词；范围内全掌握时回退全量随机复习，错题范围不回退
        let (mut ids, label) = db::resolve_scope_words(&db, &scope, true)?;
        if ids.is_empty() && scope.kind != "wrong" {
            ids = db::resolve_scope_words(&db, &scope, false)?.0;
        }
        if ids.is_empty() {
            return Err(if scope.kind == "wrong" {
                "暂无错题，先去背诵或默写产生错题吧".into()
            } else {
                "所选范围内没有单词，请先导入 CSV 或更换范围".into()
            });
        }
        shuffle_ids(&mut ids);
        if let Some(n) = limit {
            ids.truncate(n);
        }
        (ids, label)
    };
    if word_ids.is_empty() {
        return Err("所选范围内没有单词，请先导入 CSV 或更换范围".into());
    }

    let words: Vec<Word> = word_ids
        .iter()
        .filter_map(|id| db::get_word_by_id(&db, *id).transpose())
        .collect::<Result<Vec<_>, _>>()?;
    if words.is_empty() {
        return Err("批次内词条已不存在，请重新开启练习".into());
    }
    let total = words.len();
    let first = words.first().cloned();
    let session = StudySession {
        kind: kind.clone(),
        scope_label: scope_label.clone(),
        word_ids: words.iter().map(|w| w.id).collect(),
        total,
        answered: 0,
        correct_count: 0,
        loop_words: is_dictate,
        paused: false,
    };
    drop(db);
    let info = SessionInfo {
        kind,
        scope_label,
        total,
        pool_size: total,
        answered: 0,
        correct_count: 0,
        finished: false,
        first,
        words: if session.kind == "recite" {
            words
        } else {
            Vec::new()
        },
    };
    *state
        .session
        .lock()
        .map_err(|_| "会话锁异常".to_string())? = Some(session);
    let _ = app.emit("session-changed", ());
    crate::setup::refresh_tray_menu(&app);
    Ok(info)
}

/// 背诵/默写系统快捷键直达：全部词库范围，背诵默认 10 个，默写循环不限量。
/// 若已有暂停中或被隐藏的会话，优先从原位置继续，不重建批次、不丢失背诵进度。
pub fn quick_practice(app: &AppHandle, kind: &str) {
    let state = app.state::<AppState>();
    let existing = state
        .session
        .lock()
        .map(|g| g.clone())
        .unwrap_or(None);
    if let Some(s) = existing.filter(|s| !s.finished()) {
        if s.paused {
            set_paused(app, &state, false);
            return;
        }
        let bar_hidden = app
            .get_webview_window("bar")
            .map(|w| !w.is_visible().unwrap_or(true))
            .unwrap_or(true);
        if bar_hidden {
            crate::show_bar(app);
            return;
        }
        if s.kind == kind {
            crate::activate_bar(app);
            return;
        }
    }
    let count = if kind == "recite" { 10 } else { 0 };
    match launch_practice(
        app,
        &state,
        StudyScope {
            kind: "all".into(),
            id: None,
        },
        kind.to_string(),
        count,
        None,
    ) {
        Ok(_) => crate::show_bar(app),
        Err(e) => {
            let _ = app.dialog().message(e).title("无法开始练习").blocking_show();
        }
    }
}

/// 背诵完成后快捷进入默写：复用刚刚这一批单词
#[tauri::command]
pub fn start_dictate_from_batch(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SessionInfo, String> {
    let session = {
        let guard = state
            .session
            .lock()
            .map_err(|_| "会话锁异常".to_string())?;
        guard.clone()
    };
    let Some(s) = session.filter(|x| x.kind == "recite" && !x.word_ids.is_empty()) else {
        return Err("没有可复用的背诵批次".into());
    };
    let total = s.word_ids.len();
    let replaced = StudySession {
        kind: "dictate".into(),
        scope_label: s.scope_label.clone(),
        word_ids: s.word_ids,
        total,
        answered: 0,
        correct_count: 0,
        loop_words: true,
        paused: false,
    };
    let first = {
        let db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
        replaced
            .word_ids
            .first()
            .and_then(|id| db::get_word_by_id(&db, *id).transpose())
            .transpose()?
    };
    let info = SessionInfo {
        kind: "dictate".into(),
        scope_label: s.scope_label,
        total,
        pool_size: total,
        answered: 0,
        correct_count: 0,
        finished: false,
        first,
        words: Vec::new(),
    };
    *state
        .session
        .lock()
        .map_err(|_| "会话锁异常".to_string())? = Some(replaced);
    let _ = app.emit("session-changed", ());
    Ok(info)
}

/// 同步背诵浏览进度，便于快捷键中断后继续同一位置
#[tauri::command]
pub fn set_recite_progress(
    state: State<'_, AppState>,
    index: usize,
) -> Result<SessionStatus, String> {
    let mut guard = state
        .session
        .lock()
        .map_err(|_| "会话锁异常".to_string())?;
    let Some(session) = guard.as_mut() else {
        return Ok(inactive_status());
    };
    if session.kind == "recite" {
        session.answered = index.min(session.total);
        Ok(session.status())
    } else {
        Ok(session.status())
    }
}

/// 取当前背诵批次的完整词单（用于中断后恢复）
#[tauri::command]
pub fn get_session_words(state: State<'_, AppState>) -> Result<Vec<Word>, String> {
    let session = state
        .session
        .lock()
        .map_err(|_| "会话锁异常".to_string())?
        .clone();
    let Some(s) = session else {
        return Ok(Vec::new());
    };
    if s.kind != "recite" {
        return Ok(Vec::new());
    }
    let db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
    s.word_ids
        .iter()
        .filter_map(|id| db::get_word_by_id(&db, *id).transpose())
        .collect::<Result<Vec<_>, _>>()
}

#[tauri::command]
pub fn get_session_status(state: State<'_, AppState>) -> Result<SessionStatus, String> {
    let guard = state
        .session
        .lock()
        .map_err(|_| "会话锁异常".to_string())?;
    Ok(guard
        .as_ref()
        .map(|s| s.status())
        .unwrap_or_else(inactive_status))
}

#[tauri::command]
pub fn next_session_question(state: State<'_, AppState>) -> Result<Option<Word>, String> {
    let session = {
        let guard = state
            .session
            .lock()
            .map_err(|_| "会话锁异常".to_string())?;
        guard.clone()
    };
    let Some(s) = session else {
        return Ok(None);
    };
    if s.finished() {
        return Ok(None);
    }
    if s.word_ids.is_empty() {
        return Ok(None);
    }
    let db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
    let index = if s.loop_words {
        s.answered % s.word_ids.len()
    } else {
        s.answered
    };
    let Some(id) = s.word_ids.get(index) else {
        return Ok(None);
    };
    db::get_word_by_id(&db, *id)
}

#[tauri::command]
pub fn submit_answer(
    state: State<'_, AppState>,
    word_id: i64,
    input: String,
) -> Result<AnswerResult, String> {
    let (correct, standard_answer) = {
        let mut db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
        let cfg = db::load_config(&db)?;
        db::submit_answer(&mut db, word_id, &input, &cfg.match_mode)?
    };
    let status = {
        let mut guard = state
            .session
            .lock()
            .map_err(|_| "会话锁异常".to_string())?;
        match guard.as_mut() {
            Some(s) => {
                s.answered += 1;
                if correct {
                    s.correct_count += 1;
                }
                Some(s.status())
            }
            None => None,
        }
    };
    Ok(AnswerResult {
        correct,
        input,
        standard_answer,
        session: status,
    })
}

/// 暂停（隐藏答题条但保留会话）/ 继续（恢复当前会话位置）
pub fn set_paused(app: &AppHandle, state: &AppState, paused: bool) {
    let has_session = {
        let mut guard = match state.session.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if let Some(s) = guard.as_mut() {
            s.paused = paused;
            true
        } else {
            false
        }
    };
    if !has_session {
        return;
    }
    if paused {
        // 暂停：所有窗口从桌面消失，会话与进度保留在内存中
        crate::boss_hide(app);
    } else {
        // 继续：恢复同一条底部答题条与原题目/浏览位置
        crate::show_bar(app);
    }
    let _ = app.emit("session-changed", ());
    crate::setup::refresh_tray_menu(app);
}

#[tauri::command]
pub fn pause_practice(app: AppHandle, state: State<'_, AppState>) {
    set_paused(&app, &state, true);
}

#[tauri::command]
pub fn resume_practice(app: AppHandle, state: State<'_, AppState>) {
    set_paused(&app, &state, false);
}

#[tauri::command]
pub fn toggle_pause(app: AppHandle, state: State<'_, AppState>) {
    let paused = state
        .session
        .lock()
        .map(|g| g.as_ref().map(|s| s.paused).unwrap_or(false))
        .unwrap_or(false);
    set_paused(&app, &state, !paused);
}

#[tauri::command]
pub fn end_session(app: AppHandle, state: State<'_, AppState>) -> Result<SessionStatus, String> {
    let mut guard = state
        .session
        .lock()
        .map_err(|_| "会话锁异常".to_string())?;
    *guard = None;
    drop(guard);
    let _ = app.emit("session-changed", ());
    crate::setup::refresh_tray_menu(&app);
    Ok(inactive_status())
}

// ---------------- 统计与窗口 ----------------

#[tauri::command]
pub fn get_stats(state: State<'_, AppState>) -> Result<Stats, String> {
    let db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
    db::get_stats(&db)
}

#[tauri::command]
pub fn get_wrong_words(state: State<'_, AppState>) -> Result<Vec<Word>, String> {
    let db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
    db::get_wrong_words(&db)
}

#[tauri::command]
pub fn export_backup(app: AppHandle, state: State<'_, AppState>) -> Result<bool, String> {
    let Some(path) = save_path(&app, "wordfish-backup.json", "JSON 备份", "json")? else {
        return Ok(false);
    };
    let db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
    db::export_backup(&db, &path)?;
    Ok(true)
}

#[tauri::command]
pub fn reset_learning_records(state: State<'_, AppState>) -> Result<(), String> {
    let mut db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
    db::reset_learning_records(&mut db)
}

#[tauri::command]
pub fn activate_bar(app: AppHandle) {
    crate::activate_bar(&app);
}

#[tauri::command]
pub fn hide_bar(app: AppHandle) {
    crate::hide_bar(&app);
}

#[tauri::command]
pub fn boss_hide_bar(app: AppHandle) {
    crate::boss_hide(&app);
}

#[tauri::command]
pub fn open_manager(app: AppHandle, tab: Option<String>) {
    crate::setup::open_manager_tab(&app, tab.as_deref().unwrap_or("start"));
}

#[tauri::command]
pub fn close_manager(app: AppHandle) {
    if let Some(win) = app.get_webview_window("manager") {
        let _ = win.hide();
    }
}

#[tauri::command]
pub fn manager_ready(app: AppHandle) {
    crate::setup::manager_ready(&app);
}
