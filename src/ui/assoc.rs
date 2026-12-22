//! Liên kết file PDF với PdfEdit (Windows, chỉ ghi vào HKCU – không cần quyền quản trị, chạy được
//! cả với bản portable): đăng ký kiểu tài liệu "PdfEdit.Document" có biểu tượng file PDF riêng
//! (biểu tượng thứ 2 nhúng trong exe), thêm PdfEdit vào "Open with" và vào Default apps của Windows.
//! Windows 10/11 không cho chương trình tự đặt làm mặc định: PdfEdit mở trang Default apps để người
//! dùng bấm chọn.

#[cfg(windows)]
mod imp {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const PROGID: &str = "PdfEdit.Document";

    fn reg(args: &[&str]) -> bool {
        Command::new("reg")
            .args(args)
            .creation_flags(0x0800_0000)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    fn set(key: &str, name: Option<&str>, value: &str) -> bool {
        let mut a = vec!["add", key];
        match name {
            Some(n) => {
                a.push("/v");
                a.push(n);
            }
            None => a.push("/ve"),
        }
        a.extend(["/t", "REG_SZ", "/d", value, "/f"]);
        reg(&a)
    }
    fn query(key: &str, name: Option<&str>) -> Option<String> {
        let mut a = vec!["query", key];
        match name {
            Some(n) => {
                a.push("/v");
                a.push(n);
            }
            None => a.push("/ve"),
        }
        let o = Command::new("reg")
            .args(&a)
            .creation_flags(0x0800_0000)
            .output()
            .ok()?;
        if !o.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&o.stdout).to_string();
        text.lines()
            .find_map(|l| l.split_once("REG_SZ").map(|(_, v)| v.trim().to_string()))
    }

    fn exe() -> Option<(String, String)> {
        let p = std::env::current_exe().ok()?;
        let name = p.file_name()?.to_string_lossy().to_string();
        Some((p.to_string_lossy().to_string(), name))
    }

    fn notify() {
        unsafe {
            use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
            SHChangeNotify(
                SHCNE_ASSOCCHANGED as i32,
                SHCNF_IDLIST,
                std::ptr::null(),
                std::ptr::null(),
            );
        }
    }

    pub fn register() -> bool {
        let Some((exe, name)) = exe() else {
            return false;
        };
        let cmd = format!("\"{exe}\" \"%1\"");
        let doc_icon = format!("\"{exe}\",1");
        let app_icon = format!("\"{exe}\",0");
        let c = r"HKCU\Software\Classes";
        let mut ok = true;
        ok &= set(&format!(r"{c}\{PROGID}"), None, "PDF Document");
        ok &= set(
            &format!(r"{c}\{PROGID}"),
            Some("FriendlyTypeName"),
            "PDF Document (PdfEdit)",
        );
        ok &= set(&format!(r"{c}\{PROGID}\DefaultIcon"), None, &doc_icon);
        ok &= set(&format!(r"{c}\{PROGID}\shell\open\command"), None, &cmd);
        ok &= set(&format!(r"{c}\.pdf\OpenWithProgids"), Some(PROGID), "");
        let app = format!(r"{c}\Applications\{name}");
        ok &= set(&app, Some("FriendlyAppName"), "PdfEdit");
        ok &= set(&format!(r"{app}\DefaultIcon"), None, &doc_icon);
        ok &= set(&format!(r"{app}\shell\open\command"), None, &cmd);
        ok &= set(&format!(r"{app}\SupportedTypes"), Some(".pdf"), "");
        let cap = r"HKCU\Software\PdfEdit\Capabilities";
        ok &= set(cap, Some("ApplicationName"), "PdfEdit");
        ok &= set(
            cap,
            Some("ApplicationDescription"),
            "PdfEdit – PDF editor for scanned / image PDFs",
        );
        ok &= set(cap, Some("ApplicationIcon"), &app_icon);
        ok &= set(&format!(r"{cap}\FileAssociations"), Some(".pdf"), PROGID);
        ok &= set(
            r"HKCU\Software\RegisteredApplications",
            Some("PdfEdit"),
            r"Software\PdfEdit\Capabilities",
        );
        notify();
        ok
    }

    pub fn unregister() {
        let c = r"HKCU\Software\Classes";
        let name = exe().map(|e| e.1).unwrap_or_else(|| "PdfEdit.exe".into());
        reg(&["delete", &format!(r"{c}\{PROGID}"), "/f"]);
        reg(&[
            "delete",
            &format!(r"{c}\.pdf\OpenWithProgids"),
            "/v",
            PROGID,
            "/f",
        ]);
        reg(&[
            "delete",
            &format!(r"{c}\Applications\{name}\DefaultIcon"),
            "/f",
        ]);
        reg(&["delete", r"HKCU\Software\PdfEdit\Capabilities", "/f"]);
        reg(&[
            "delete",
            r"HKCU\Software\RegisteredApplications",
            "/v",
            "PdfEdit",
            "/f",
        ]);
        notify();
    }

    pub fn is_registered() -> bool {
        query(
            &format!(r"HKCU\Software\Classes\{PROGID}\shell\open\command"),
            None,
        )
        .is_some()
    }

    /// Bản portable bị chuyển chỗ: cập nhật đường dẫn trong liên kết đã đăng ký.
    pub fn refresh_if_moved() {
        let Some((exe, _)) = exe() else { return };
        if let Some(cmd) = query(
            &format!(r"HKCU\Software\Classes\{PROGID}\shell\open\command"),
            None,
        ) && !cmd.to_lowercase().contains(&exe.to_lowercase())
        {
            register();
        }
    }

    pub fn open_default_apps() {
        let _ = Command::new("explorer")
            .arg("ms-settings:defaultapps?registeredAppUser=PdfEdit")
            .spawn();
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn register() -> bool {
        false
    }
    pub fn unregister() {}
    pub fn is_registered() -> bool {
        false
    }
    pub fn refresh_if_moved() {}
    pub fn open_default_apps() {}
}

pub use imp::*;
