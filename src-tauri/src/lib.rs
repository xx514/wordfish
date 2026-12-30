mod commands;
mod db;
mod models;
mod setup;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

/// 仅当托盘主动「退出程序」时置位，避免常规窗口关闭被误判为退出
static ALLOW_EXIT: AtomicBool = AtomicBool::new(false);
/// 持有单实例互斥体句柄直至进程结束（由系统回收），防止被 Rust 提前关闭
static SINGLE_INSTANCE_MUTEX: AtomicUsize = AtomicUsize::new(0);

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::commands::{AppState, RegisteredHotkeys};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(windows)]
    let wake_receiver = match acquire_single_instance() {
        Some(rx) => Some(rx),
        None => return,
    };
    #[cfg(not(windows))]
    let wake_receiver: Option<std::sync::mpsc::Receiver<()>> = None;

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .on_menu_event(|app, event| setup::handle_menu_event(app, &event))
        .on_window_event(|window, event| {
            // 点 × 只隐藏窗口、不退出程序（程序常驻托盘）；
            // 隐藏必须推迟到关闭消息处理完成后，否则 Windows 会把窗口重新显示。
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let label = window.label();
                if label == "manager" || label == "bar" {
                    api.prevent_close();
                    if label == "bar" {
                        let _ = window.emit("bar-hidden", ());
                    }
                    // 同步隐藏窗口，仅退到托盘，不退出程序
                    let _ = window.hide();
                    #[cfg(windows)]
                    {
                        unsafe extern "system" {
                            fn ShowWindow(hwnd: *mut std::ffi::c_void, n_cmd_show: i32) -> i32;
                        }
                        if let Ok(hwnd) = window.hwnd() {
                            unsafe { ShowWindow(hwnd.0, 0); }
                        }
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_config,
            commands::update_config,
            commands::get_library_overview,
            commands::rename_library,
            commands::delete_library,
            commands::list_words,
            commands::count_words,
            commands::import_csv,
            commands::import_builtin_library,
            commands::export_sample_csv,
            commands::start_practice,
            commands::start_dictate_from_batch,
            commands::set_recite_progress,
            commands::get_session_words,
            commands::get_session_status,
            commands::next_session_question,
            commands::submit_answer,
            commands::end_session,
            commands::pause_practice,
            commands::resume_practice,
            commands::toggle_pause,
            commands::get_stats,
            commands::get_wrong_words,
            commands::export_backup,
            commands::reset_learning_records,
            commands::get_data_dir,
            commands::choose_data_dir,
            commands::reset_data_dir,
            commands::activate_bar,
            commands::hide_bar,
            commands::boss_hide_bar,
            commands::open_manager,
            commands::close_manager,
            commands::manager_ready,
        ])
        .build(tauri::generate_context!())
        .expect("failed to build application");
    // 窗口创建完成后同步初始化数据库、托盘与快捷键（不在此阶段创建 WebView 窗口）
    init_state(&app.handle()).expect("failed to initialize database");
    setup::init(&app.handle()).expect("failed to initialize tray");
    #[cfg(windows)]
    if let Some(rx) = wake_receiver {
        let handle = app.handle().clone();
        std::thread::spawn(move || {
            while rx.recv().is_ok() {
                // 等待事件循环启动后，在主线程显示已有实例的管理窗口
                std::thread::sleep(std::time::Duration::from_millis(300));
                for _ in 0..20 {
                    let h = handle.clone();
                    if handle
                        .run_on_main_thread(move || setup::open_manager_tab(&h, "start"))
                        .is_ok()
                    {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        });
    }
    app.run(|_app, event| {
        if let tauri::RunEvent::ExitRequested { api, .. } = event {
            if !ALLOW_EXIT.load(Ordering::SeqCst) {
                api.prevent_exit();
            }
        }
    });
}

/// 单实例：主进程持有命名互斥体；再次双击 exe 时唤醒已有实例并显示管理窗，然后本进程静默退出。
#[cfg(windows)]
fn acquire_single_instance() -> Option<std::sync::mpsc::Receiver<()>> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::mpsc;
    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }
    unsafe extern "system" {
        fn CreateMutexW(attrs: *mut std::ffi::c_void, initial_owner: i32, name: *const u16) -> *mut std::ffi::c_void;
        fn CreateEventW(attrs: *mut std::ffi::c_void, manual_reset: i32, initial_state: i32, name: *const u16) -> *mut std::ffi::c_void;
        fn SetEvent(handle: *mut std::ffi::c_void) -> i32;
        fn WaitForSingleObject(handle: *mut std::ffi::c_void, timeout: u32) -> u32;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
        fn GetLastError() -> u32;
    }
    let mutex_name = wide("Local\\WordFish_SingleInstance");
    unsafe {
        let mutex = CreateMutexW(std::ptr::null_mut(), 0, mutex_name.as_ptr());
        if GetLastError() == 183 {
            // ERROR_ALREADY_EXISTS：已有实例在运行
            let event = CreateEventW(std::ptr::null_mut(), 0, 0, wide("Local\\WordFish_WakeManager").as_ptr());
            if !event.is_null() {
                SetEvent(event);
                CloseHandle(event);
            }
            if !mutex.is_null() {
                CloseHandle(mutex);
            }
            return None;
        }
        // 互斥体句柄需随主进程存活，切勿在此关闭（进程退出时由系统回收）
        SINGLE_INSTANCE_MUTEX.store(mutex as usize, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        let event_name = wide("Local\\WordFish_WakeManager");
        std::thread::spawn(move || {
            let event = CreateEventW(std::ptr::null_mut(), 0, 0, event_name.as_ptr());
            if event.is_null() {
                return;
            }
            loop {
                if WaitForSingleObject(event, 0xFFFFFFFF) == 0 && tx.send(()).is_err() {
                    break;
                }
            }
        });
        Some(rx)
    }
}

/// 托盘「退出程序」：放行退出并结束进程。
/// 全局热键与托盘图标由 Windows / Tauri 在进程退出时自动清理，
/// 不在菜单回调内做额外的同步注销，减少退出路径上的阻塞点。
pub fn request_exit(app: &AppHandle) {
    ALLOW_EXIT.store(true, Ordering::SeqCst);
    if let Some(state) = app.try_state::<AppState>() {
        if let Ok(mut guard) = state.registered_hotkeys.lock() {
            *guard = Default::default();
        }
    }
    // 兜底：极端情况下若事件循环未能及时退出，强制结束进程，避免托盘「退出程序」失效
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(2));
        std::process::exit(0);
    });
    app.exit(0);
}

/// 唤起答题条：显示窗口并立即聚焦，前端收到 bar-shown 后自动启用输入框。
pub fn show_bar(app: &AppHandle) {
    setup::apply_bar_appearance(app);
    if let Some(win) = app.get_webview_window("bar") {
        #[cfg(any(windows, target_os = "macos"))]
        let _ = win.set_focusable(true);
        let _ = win.show();
        let _ = win.set_focus();
        let _ = win.emit("bar-shown", ());
    }
}

/// 点击答题条任意位置时请求激活输入。
pub fn activate_bar(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("bar") {
        let _ = win.show();
        #[cfg(any(windows, target_os = "macos"))]
        let _ = win.set_focusable(true);
        let _ = win.set_focus();
        let _ = win.emit("bar-activated", ());
    }
}

pub fn hide_bar(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("bar") {
        let _ = win.emit("bar-hidden", ());
        let _ = win.hide();
    }
}

pub fn boss_hide(app: &AppHandle) {
    hide_bar(app);
    if let Some(win) = app.get_webview_window("manager") {
        let _ = win.hide();
    }
}

/// 唤起练习：存在会话时继续当前会话（背诵/默写共用底部答题条）；
/// 无会话时打开「练习」页。
pub fn toggle_bar(app: &AppHandle) {
    let state = app.state::<AppState>();
    let (has_session, paused) = state
        .session
        .lock()
        .map(|guard| {
            guard
                .as_ref()
                .map(|s| (true, s.paused))
                .unwrap_or((false, false))
        })
        .unwrap_or((false, false));
    // 暂停中的会话按唤起键直接继续，不再只是显示窗口
    if paused {
        commands::set_paused(app, &state, false);
        return;
    }
    if let Some(win) = app.get_webview_window("bar") {
        if win.is_visible().unwrap_or(false) {
            hide_bar(app);
            return;
        }
    }
    if has_session {
        show_bar(app);
    } else {
        setup::open_manager_tab(app, "start");
    }
}

/// 默认数据目录固定在系统应用数据目录，与代码所在位置解耦：
/// 无论更新代码、覆盖解压还是换目录运行，都不会丢失或更换词库与学习记录。
pub fn default_data_dir(app: &AppHandle) -> PathBuf {
    app.path()
        .app_data_dir()
        .unwrap_or_else(|_| PathBuf::from("storage"))
}

/// 仅保存用户自定义目录路径的小配置文件（不含任何词库数据）
pub fn data_dir_pointer(app: &AppHandle) -> PathBuf {
    app.path()
        .app_data_dir()
        .map(|d| d.join("data_dir.txt"))
        .unwrap_or_else(|_| PathBuf::from("data_dir.txt"))
}

pub fn resolve_data_dir(app: &AppHandle) -> PathBuf {
    if let Ok(text) = std::fs::read_to_string(data_dir_pointer(app)) {
        let custom = text.trim();
        let path = PathBuf::from(custom);
        if !custom.is_empty() && path.is_absolute() {
            return path;
        }
    }
    default_data_dir(app)
}

pub fn init_state(app: &AppHandle) -> Result<(), String> {
    let data_dir = resolve_data_dir(app);
    let db_path = data_dir.join("vocab.sqlite");
    let conn = db::init_db(&db_path)?;
    app.manage(AppState {
        db: Mutex::new(conn),
        data_dir: Mutex::new(data_dir),
        registered_hotkeys: Mutex::new(RegisteredHotkeys::default()),
        session: Mutex::new(None),
        tray_pause_item: Mutex::new(None),
    });
    Ok(())
}

fn register_one<F>(
    app: &AppHandle,
    slot: &mut Option<String>,
    combo: &str,
    label: &str,
    handler: F,
) -> Result<(), String>
where
    F: Fn(&AppHandle) + Send + Sync + 'static,
{
    if slot.as_deref() == Some(combo) {
        return Ok(());
    }
    let shortcut: Shortcut = combo
        .parse()
        .map_err(|e| format!("{label}快捷键格式无效 {combo}: {e:?}"))?;
    let handle = app.clone();
    app.global_shortcut()
        .on_shortcut(shortcut, move |_app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                handler(&handle);
            }
        })
        .map_err(|e| format!("注册{label}快捷键 {combo} 失败（可能被其他程序占用）: {e}"))?;
    if let Some(old) = slot.take() {
        if let Ok(parsed) = old.parse::<Shortcut>() {
            let _ = app.global_shortcut().unregister(parsed);
        }
    }
    *slot = Some(combo.to_string());
    Ok(())
}

/// 注册五个系统级快捷键组合（唤起 / 老板键 / 背诵 / 默写 / 暂停）。
pub fn sync_shortcuts(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let cfg = {
        let db = state.db.lock().map_err(|_| "数据库锁异常".to_string())?;
        db::load_config(&db)?
    };
    let mut guard = state
        .registered_hotkeys
        .lock()
        .map_err(|_| "快捷键锁异常".to_string())?;

    register_one(app, &mut guard.show, &cfg.hotkey_show, "唤起", toggle_bar)?;
    register_one(app, &mut guard.boss, &cfg.hotkey_boss, "老板键", boss_hide)?;
    register_one(app, &mut guard.recite, &cfg.hotkey_recite, "背诵", |h| {
        commands::quick_practice(h, "recite");
    })?;
    register_one(app, &mut guard.dictate, &cfg.hotkey_dictate, "默写", |h| {
        commands::quick_practice(h, "dictate");
    })?;
    register_one(app, &mut guard.pause, &cfg.hotkey_pause, "暂停/继续", |h| {
        commands::toggle_pause(h.clone(), h.state::<AppState>());
    })?;
    Ok(())
}
