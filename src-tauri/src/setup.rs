use std::error::Error;

use tauri::image::Image;
use tauri::menu::{IsMenuItem, Menu, MenuBuilder, MenuEvent, MenuItemBuilder, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Position, Size, Wry};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::commands::{self, AppState};
use crate::models::APP_NAME;
use crate::{boss_hide, db, sync_shortcuts, toggle_bar};

const BAR_HEIGHT: f64 = 68.0;

pub fn init(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    apply_bar_appearance(app);
    {
        let state = app.state::<AppState>();
        // 某个快捷键被系统/其他程序占用时不影响软件启动，仅跳过该组合
        if let Err(e) = sync_shortcuts(app, &state) {
            eprintln!("快捷键注册提示: {e}");
        }
    }
    build_tray(app)?;
    Ok(())
}

/// 前端管理页加载完成后调用：此时事件循环已启动，可安全设置窗体位置与焦点
pub fn manager_ready(app: &AppHandle) {
    apply_bar_appearance(app);
    if let Some(win) = app.get_webview_window("manager") {
        let _ = win.show();
        let _ = win.set_focus();
    }
}

pub fn apply_bar_appearance(app: &AppHandle) {
    let cfg = {
        let state = app.state::<crate::commands::AppState>();
        let loaded = match state.db.lock() {
            Ok(db) => db::load_config(&db).unwrap_or_default(),
            Err(_) => return,
        };
        loaded
    };
    if let Some(win) = app.get_webview_window("bar") {
        if let Ok(Some(monitor)) = app.primary_monitor() {
            let scale = monitor.scale_factor();
            let pos = monitor.position().to_logical::<f64>(scale);
            let size = monitor.size().to_logical::<f64>(scale);
            let _ = win.set_size(Size::Logical(LogicalSize::new(size.width, BAR_HEIGHT)));
            let _ = win.set_position(Position::Logical(LogicalPosition::new(
                pos.x,
                pos.y + size.height - BAR_HEIGHT,
            )));
        }
        let _ = win.set_always_on_top(cfg.always_on_top);
        // 透明度由前端 CSS 变量控制（纯色 rgba，不做毛玻璃）
        let _ = win.emit("bar-opacity", cfg.opacity);
    }
}

/// 托盘菜单只构建一次；暂停/继续项通过 set_text / set_enabled 增量更新，
/// 避免反复 set_menu 重建导致 Windows 托盘菜单事件失效。
fn build_tray_menu(app: &AppHandle) -> Result<Menu<Wry>, Box<dyn Error>> {
    let (has_session, paused) = app
        .try_state::<AppState>()
        .map(|state| {
            state
                .session
                .lock()
                .map(|guard| {
                    guard
                        .as_ref()
                        .map(|s| (true, s.paused))
                        .unwrap_or((false, false))
                })
                .unwrap_or((false, false))
        })
        .unwrap_or((false, false));

    let manager = MenuItemBuilder::with_id("open_manager", "打开管理窗口").build(app)?;
    let show = MenuItemBuilder::with_id("show_bar", "继续练习 / 唤起答题条").build(app)?;
    let boss = MenuItemBuilder::with_id("boss_hide", "老板键：立刻隐藏").build(app)?;
    let pause_label = if paused {
        "继续练习（恢复答题条）"
    } else {
        "暂停练习（隐藏答题条）"
    };
    let toggle_pause = MenuItemBuilder::with_id("toggle_pause", pause_label)
        .enabled(has_session)
        .build(app)?;
    let separator1 = PredefinedMenuItem::separator(app)?;
    let start = MenuItemBuilder::with_id("open_start", "练习…").build(app)?;
    let library = MenuItemBuilder::with_id("open_library", "词库管理…").build(app)?;
    let stats = MenuItemBuilder::with_id("show_stats", "学习统计与错题本…").build(app)?;
    let settings = MenuItemBuilder::with_id("open_settings", "设置…").build(app)?;
    let separator2 = PredefinedMenuItem::separator(app)?;
    let backup = MenuItemBuilder::with_id("export_backup", "导出数据备份…").build(app)?;
    let reset = MenuItemBuilder::with_id("reset_records", "重置学习记录（保留词库与词条）").build(app)?;
    let separator3 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItemBuilder::with_id("quit", "退出程序").build(app)?;

    if let Some(state) = app.try_state::<AppState>() {
        if let Ok(mut slot) = state.tray_pause_item.lock() {
            *slot = Some(toggle_pause.clone());
        }
    }

    let items: Vec<&dyn IsMenuItem<Wry>> = vec![
        &manager,
        &show,
        &boss,
        &toggle_pause,
        &separator1,
        &start,
        &library,
        &stats,
        &settings,
        &separator2,
        &backup,
        &reset,
        &separator3,
        &quit,
    ];
    Ok(MenuBuilder::new(app).items(&items).build()?)
}

/// 会话开始 / 暂停 / 继续 / 结束时仅更新暂停项文本与可用性，不重建菜单
pub fn refresh_tray_menu(app: &AppHandle) {
    let (has_session, paused) = app
        .try_state::<AppState>()
        .map(|state| {
            state
                .session
                .lock()
                .map(|guard| {
                    guard
                        .as_ref()
                        .map(|s| (true, s.paused))
                        .unwrap_or((false, false))
                })
                .unwrap_or((false, false))
        })
        .unwrap_or((false, false));
    let item = app
        .try_state::<AppState>()
        .and_then(|state| state.tray_pause_item.lock().ok().and_then(|g| g.clone()));
    if let Some(item) = item {
        let label = if paused {
            "继续练习（恢复答题条）"
        } else {
            "暂停练习（隐藏答题条）"
        };
        if let Err(e) = item.set_text(label).and_then(|_| item.set_enabled(has_session)) {
            eprintln!("更新托盘暂停项失败: {e}");
        }
    }
}

/// 统一处理托盘菜单事件：注册在 Builder 全局菜单监听上，确保菜单项始终可响应
pub fn handle_menu_event(app: &AppHandle, event: &MenuEvent) {
    match event.id().as_ref() {
        "open_manager" => open_manager_tab(app, "start"),
        "show_bar" => toggle_bar(app),
        "boss_hide" => boss_hide(app),
        "toggle_pause" => {
            if app
                .state::<AppState>()
                .session
                .lock()
                .map(|g| g.as_ref().map(|s| s.paused).unwrap_or(false))
                .unwrap_or(false)
            {
                commands::resume_practice(app.clone(), app.state::<AppState>());
            } else {
                commands::pause_practice(app.clone(), app.state::<AppState>());
            }
        }
        "open_start" => open_manager_tab(app, "start"),
        "open_library" => open_manager_tab(app, "libraries"),
        "show_stats" => open_manager_tab(app, "stats"),
        "open_settings" => open_manager_tab(app, "settings"),
        "export_backup" => {
            let chosen = app
                .dialog()
                .file()
                .add_filter("JSON 备份", &["json"])
                .set_file_name("wordfish-backup.json")
                .blocking_save_file();
            if let Some(path) = chosen.and_then(|p| p.into_path().ok()) {
                let state = app.state::<AppState>();
                if let Ok(db) = state.db.lock() {
                    if let Err(e) = db::export_backup(&db, &path) {
                        let _ = app
                            .dialog()
                            .message(e)
                            .title("导出失败")
                            .kind(MessageDialogKind::Error)
                            .blocking_show();
                    }
                };
            }
        }
        "reset_records" => {
            let yes = app
                .dialog()
                .message("确定要清空全部答题流水与错误次数吗？词库与词条内容会保留。")
                .title("重置学习记录")
                .kind(MessageDialogKind::Warning)
                .buttons(MessageDialogButtons::OkCancel)
                .blocking_show();
            if yes {
                let state = app.state::<AppState>();
                if let Ok(mut db) = state.db.lock() {
                    let _ = db::reset_learning_records(&mut db);
                };
            }
        }
        "quit" => crate::request_exit(app),
        _ => {}
    }
}

fn build_tray(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    let menu = build_tray_menu(app)?;
    let icon = Image::from_bytes(include_bytes!("../icons/32x32.png"))?;
    TrayIconBuilder::with_id("main")
        .icon(icon)
        .tooltip(APP_NAME)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_bar(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

pub fn open_manager_tab(app: &AppHandle, tab: &str) {
    let existing = app.get_webview_window("manager");
    let created = existing.is_none();
    let win = match existing {
        Some(win) => win,
        None => match tauri::WebviewWindowBuilder::new(
            app,
            "manager",
            tauri::WebviewUrl::App(format!("manager.html?tab={tab}").into()),
        )
        .title(APP_NAME)
        .inner_size(1280.0, 760.0)
        .min_inner_size(960.0, 560.0)
        .background_color("#151a21".parse().expect("invalid background color"))
        .resizable(true)
        .center()
        .build()
        {
            Ok(win) => win,
            Err(e) => {
                eprintln!("创建管理窗口失败: {e}");
                return;
            }
        },
    };
    let _ = win.show();
    let _ = win.set_focus();
    if !created {
        let _ = win.emit("manager-open-tab", tab);
    }
}
