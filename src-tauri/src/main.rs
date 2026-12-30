// Windows 下不分配控制台窗口，启动只显示软件界面（debug/release 一致）。
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    std::panic::set_hook(Box::new(|info| {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        fn wide(s: &str) -> Vec<u16> {
            OsStr::new(s).encode_wide().chain(Some(0)).collect()
        }
        unsafe extern "system" {
            fn MessageBoxW(
                hwnd: *mut std::ffi::c_void,
                text: *const u16,
                caption: *const u16,
                kind: u32,
            ) -> i32;
        }
        let msg = format!("WordFish 启动失败：\n{info}");
        unsafe {
            let _ = MessageBoxW(
                std::ptr::null_mut(),
                wide(&msg).as_ptr(),
                wide("WordFish").as_ptr(),
                0x10,
            );
        }
    }));
    wordfish_lib::run()
}
