//! Vị trí lưu dữ liệu và chế độ portable.
//!
//! Chế độ PORTABLE được bật khi một trong các điều kiện sau đúng:
//!   - cạnh file exe có thư mục `PdfEdit-data`
//!   - cạnh file exe có file `portable.txt`
//!   - tên file exe có chữ "portable" (ví dụ `PdfEdit-Portable.exe`)
//!
//! Khi đó mọi dữ liệu (thư viện chữ ký, pdfium.dll giải nén) nằm trong `PdfEdit-data`,
//! không ghi gì vào máy. Ngược lại dữ liệu nằm trong %APPDATA%\PdfEdit.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const PORTABLE_DIR: &str = "PdfEdit-data";

#[derive(Clone, Debug)]
pub struct AppPaths {
    pub portable: bool,
    pub exe: PathBuf,
    pub exe_dir: PathBuf,
    /// dữ liệu người dùng (thư viện chữ ký...)
    pub data_dir: PathBuf,
    /// nơi giải nén thư viện chạy kèm (pdfium.dll)
    pub runtime_dir: PathBuf,
}

impl AppPaths {
    pub fn signatures_dir(&self) -> PathBuf {
        self.data_dir.join("signatures")
    }
}

pub fn exe_is_portable(exe: &Path) -> bool {
    let dir = exe.parent().unwrap_or(Path::new("."));
    let name = exe
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    dir.join(PORTABLE_DIR).is_dir()
        || dir.join("portable.txt").is_file()
        || name.contains("portable")
}

fn compute() -> AppPaths {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("PdfEdit.exe"));
    let exe_dir = exe
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let portable = exe_is_portable(&exe);
    let (data_dir, runtime_dir) = if portable {
        let d = exe_dir.join(PORTABLE_DIR);
        (d.clone(), d.join("runtime"))
    } else {
        let roaming = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| exe_dir.clone());
        let local = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
            .unwrap_or_else(|| exe_dir.clone());
        (
            roaming.join("PdfEdit"),
            local.join("PdfEdit").join("runtime"),
        )
    };
    AppPaths {
        portable,
        exe,
        exe_dir,
        data_dir,
        runtime_dir,
    }
}

pub fn paths() -> &'static AppPaths {
    static P: OnceLock<AppPaths> = OnceLock::new();
    P.get_or_init(compute)
}

/// File ghi lỗi nghiêm trọng (panic) của app, nằm trong thư mục dữ liệu.
pub fn crash_log_path() -> PathBuf {
    paths().data_dir.join("crash.log")
}

/// Bật chế độ portable: tạo `PdfEdit-data` cạnh exe và chép thư viện chữ ký sang.
/// Có tác dụng từ lần chạy sau.
pub fn enable_portable() -> std::io::Result<PathBuf> {
    let p = paths();
    let target = p.exe_dir.join(PORTABLE_DIR);
    std::fs::create_dir_all(target.join("signatures"))?;
    copy_dir(&p.signatures_dir(), &target.join("signatures"))?;
    Ok(target)
}

/// Tắt chế độ portable: chép chữ ký về %APPDATA%\PdfEdit, đổi tên thư mục portable
/// thành `PdfEdit-data.off` (không xoá dữ liệu). Có tác dụng từ lần chạy sau.
pub fn disable_portable() -> std::io::Result<PathBuf> {
    let p = paths();
    let src = p.exe_dir.join(PORTABLE_DIR);
    let roaming = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| p.exe_dir.clone());
    let dst = roaming.join("PdfEdit").join("signatures");
    std::fs::create_dir_all(&dst)?;
    copy_dir(&src.join("signatures"), &dst)?;
    let off = p.exe_dir.join(format!("{PORTABLE_DIR}.off"));
    let _ = std::fs::remove_dir_all(&off);
    if src.is_dir() {
        std::fs::rename(&src, &off)?;
    }
    let _ = std::fs::remove_file(p.exe_dir.join("portable.txt"));
    Ok(dst)
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    if !src.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let to = dst.join(e.file_name());
        if e.path().is_file() && !to.exists() {
            std::fs::copy(e.path(), to)?;
        }
    }
    Ok(())
}
