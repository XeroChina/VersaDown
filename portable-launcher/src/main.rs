//! Root launcher for the portable layout. It starts `Program\VersaDown.exe`
//! with the forwarded arguments, waits for it and forwards the exit code.
//! Portable mode itself is activated by the `portable` marker file at the
//! root, which the desktop application and the CLI detect independently.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::{Command, ExitCode};

const TITLE: &str = "VersaDown";
const PROGRAM_RELATIVE_PATH: &str = r"Program\VersaDown.exe";

fn program_executable() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let root = exe.parent()?;
    let candidate = root.join(PROGRAM_RELATIVE_PATH);
    candidate.is_file().then_some(candidate)
}

#[cfg(windows)]
fn alert(message: &str) {
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, kind: u32) -> i32;
    }
    let wide = |value: &str| -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    };
    unsafe {
        MessageBoxW(0, wide(message).as_ptr(), wide(TITLE).as_ptr(), 0x10);
    }
}

#[cfg(not(windows))]
fn alert(message: &str) {
    eprintln!("{TITLE}: {message}");
}

fn run() -> Result<i32, String> {
    let program = program_executable().ok_or_else(|| {
        format!("未找到 {PROGRAM_RELATIVE_PATH}，请保持 VersaDown 便携目录结构完整。")
    })?;
    let status = Command::new(&program)
        .args(std::env::args_os().skip(1))
        .spawn()
        .and_then(|mut child| child.wait())
        .map_err(|error| format!("无法启动 {PROGRAM_RELATIVE_PATH}：{error}"))?;
    Ok(status.code().unwrap_or(1))
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code.clamp(0, 255) as u8),
        Err(message) => {
            alert(&message);
            ExitCode::from(1)
        }
    }
}
