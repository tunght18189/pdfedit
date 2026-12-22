//! Tự cài đặt / gỡ cài đặt cho Windows, không cần quyền Administrator.
//!
//! Cài vào   %LOCALAPPDATA%\Programs\PdfEdit\PdfEdit.exe
//! Tạo lối tắt Start Menu (tuỳ chọn thêm Desktop), đăng ký "Mở bằng PdfEdit" cho .pdf
//! và mục gỡ cài đặt trong Settings → Apps. Mọi khoá registry đều nằm trong HKCU.

use std::path::PathBuf;

pub const APP_ID: &str = "PdfEdit";

pub fn install_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Programs").join(APP_ID))
}

pub fn installed_exe() -> Option<PathBuf> {
    install_dir().map(|d| d.join("PdfEdit.exe"))
}

/// Chương trình đang chạy có phải bản đã cài không.
pub fn is_running_installed() -> bool {
    match (installed_exe(), std::env::current_exe()) {
        (Some(a), Ok(b)) => same_path(&a, &b),
        _ => false,
    }
}

pub fn is_installed() -> bool {
    installed_exe().map(|p| p.is_file()).unwrap_or(false)
}

fn same_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn run(program: &str, args: &[&str]) -> Result<(), String> {
        let out = Command::new(program)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("{program}: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "{program} lỗi: {}",
                String::from_utf8_lossy(&out.stderr)
            ))
        }
    }

    fn reg_add(key: &str, name: Option<&str>, value: &str) -> Result<(), String> {
        let mut args = vec!["add", key];
        match name {
            Some(n) => {
                args.push("/v");
                args.push(n);
            }
            None => args.push("/ve"),
        }
        args.extend(["/t", "REG_SZ", "/d", value, "/f"]);
        run("reg", &args)
    }

    fn ps_quote(p: &std::path::Path) -> String {
        format!("'{}'", p.display().to_string().replace('\'', "''"))
    }

    fn shortcut(lnk: &std::path::Path, target: &std::path::Path) -> Result<(), String> {
        let script = format!(
            "$s=(New-Object -ComObject WScript.Shell).CreateShortcut({}); $s.TargetPath={}; $s.WorkingDirectory={}; $s.IconLocation={}; $s.Save()",
            ps_quote(lnk),
            ps_quote(target),
            ps_quote(target.parent().unwrap()),
            ps_quote(target)
        );
        run(
            "powershell",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                script.as_str(),
            ],
        )
    }

    fn start_menu_lnk() -> Option<PathBuf> {
        std::env::var_os("APPDATA").map(|a| {
            PathBuf::from(a)
                .join("Microsoft\\Windows\\Start Menu\\Programs")
                .join("PdfEdit.lnk")
        })
    }

    fn desktop_lnk() -> Option<PathBuf> {
        std::env::var_os("USERPROFILE")
            .map(|u| PathBuf::from(u).join("Desktop").join("PdfEdit.lnk"))
    }

    pub fn install(desktop: bool) -> Result<PathBuf, String> {
        let dir = install_dir().ok_or("Không tìm thấy %LOCALAPPDATA%")?;
        let exe = dir.join("PdfEdit.exe");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        if !same_path(&me, &exe) {
            std::fs::copy(&me, &exe)
                .map_err(|e| format!("Không chép được file (PdfEdit đang mở ở nơi khác?): {e}"))?;
        }
        let exe_s = exe.display().to_string();

        if let Some(l) = start_menu_lnk() {
            shortcut(&l, &exe)?;
        }
        if desktop && let Some(l) = desktop_lnk() {
            shortcut(&l, &exe)?;
        }

        // "Mở bằng" cho PDF và ảnh
        let open_cmd = format!("\"{exe_s}\" \"%1\"");
        let app_key = r"HKCU\Software\Classes\Applications\PdfEdit.exe";
        reg_add(&format!(r"{app_key}\shell\open\command"), None, &open_cmd)?;
        reg_add(app_key, Some("FriendlyAppName"), "PdfEdit")?;
        for ext in [".pdf", ".png", ".jpg", ".jpeg", ".tif", ".tiff"] {
            reg_add(&format!(r"{app_key}\SupportedTypes"), Some(ext), "")?;
            reg_add(
                &format!(r"HKCU\Software\Classes\{ext}\OpenWithList\PdfEdit.exe"),
                None,
                "",
            )?;
        }

        // mục gỡ cài đặt trong Settings → Apps
        let un = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\PdfEdit";
        reg_add(un, Some("DisplayName"), "PdfEdit")?;
        reg_add(un, Some("DisplayVersion"), env!("CARGO_PKG_VERSION"))?;
        reg_add(un, Some("Publisher"), "PdfEdit")?;
        reg_add(un, Some("DisplayIcon"), &exe_s)?;
        reg_add(un, Some("InstallLocation"), &dir.display().to_string())?;
        reg_add(
            un,
            Some("UninstallString"),
            &format!("\"{exe_s}\" --uninstall"),
        )?;
        Ok(exe)
    }

    pub fn uninstall() -> Result<(), String> {
        for l in [start_menu_lnk(), desktop_lnk()].into_iter().flatten() {
            let _ = std::fs::remove_file(l);
        }
        let _ = run(
            "reg",
            &[
                "delete",
                r"HKCU\Software\Classes\Applications\PdfEdit.exe",
                "/f",
            ],
        );
        for ext in [".pdf", ".png", ".jpg", ".jpeg", ".tif", ".tiff"] {
            let key = format!(r"HKCU\Software\Classes\{ext}\OpenWithList\PdfEdit.exe");
            let _ = run("reg", &["delete", key.as_str(), "/f"]);
        }
        let _ = run(
            "reg",
            &[
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\PdfEdit",
                "/f",
            ],
        );
        // xoá thư mục cài sau khi chương trình thoát (không xoá được file đang chạy)
        if let Some(dir) = install_dir() {
            let cmd = format!(
                "ping 127.0.0.1 -n 3 > nul & rmdir /s /q \"{}\"",
                dir.display()
            );
            let _ = Command::new("cmd")
                .args(["/C", cmd.as_str()])
                .current_dir(std::env::temp_dir())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
        Ok(())
    }

    pub fn open_folder(p: &std::path::Path) {
        let _ = Command::new("explorer").arg(p).spawn();
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn install(_desktop: bool) -> Result<PathBuf, String> {
        Err("Chức năng cài đặt chỉ có trên Windows.".into())
    }
    pub fn uninstall() -> Result<(), String> {
        Err("Chức năng gỡ cài đặt chỉ có trên Windows.".into())
    }
    pub fn open_folder(p: &std::path::Path) {
        let _ = std::process::Command::new("xdg-open").arg(p).spawn();
    }
}

pub use imp::{install, open_folder, uninstall};
