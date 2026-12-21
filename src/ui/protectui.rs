//! Mật khẩu PDF (WO-7a): hộp thoại nhập mật khẩu khi mở PDF có mật khẩu, và lệnh "Gỡ mật khẩu" (lưu bản mới).
//!
//! Mật khẩu chỉ nằm trong `Zeroizing<String>`, bị xoá ngay sau mỗi lần thử; không lưu vào `settings.json`,
//! session hay log. Khôi phục phiên gặp file có mật khẩu thì hỏi lại. Lõi ở `pdfedit::protect`.

use super::i18n::tr;
use super::App;
use eframe::egui::{self, Color32};
use pdfedit::engine::Editor;
use pdfedit::protect;
use std::path::{Path, PathBuf};
use zeroize::{Zeroize, Zeroizing};

/// Hàng đợi các file đang chờ mật khẩu (hỏi lần lượt từng file).
#[derive(Default)]
pub struct ProtectUi {
    queue: Vec<PathBuf>,
    password: Zeroizing<String>,
    /// lần thử trước bị từ chối
    wrong: bool,
    /// đặt con trỏ vào ô mật khẩu ở khung hình kế
    focus: bool,
}

impl ProtectUi {
    /// Xếp file vào hàng đợi hỏi mật khẩu (bỏ qua nếu đã có trong hàng).
    pub fn ask_open(&mut self, p: PathBuf) {
        if !self.queue.contains(&p) {
            self.queue.push(p);
        }
        if self.queue.len() == 1 {
            self.reset_input();
        }
    }

    fn reset_input(&mut self) {
        self.password.zeroize();
        self.wrong = false;
        self.focus = true;
    }

    /// Xong với file đầu hàng.
    fn finish_current(&mut self) {
        if !self.queue.is_empty() {
            self.queue.remove(0);
        }
        self.reset_input();
    }
}

enum Act {
    None,
    Open,
    Skip,
}

impl App {
    pub(super) fn protect_window(&mut self, ctx: &egui::Context) {
        let Some(path) = self.protect.queue.first().cloned() else {
            return;
        };
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut act = Act::None;
        let mut open = true;
        egui::Window::new(tr("🔒 PDF có mật khẩu", "🔒 Password-protected PDF"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(format!(
                    "{} {name}",
                    tr("Nhập mật khẩu để mở:", "Enter the password to open:")
                ));
                ui.add_space(4.0);
                let r = ui.add(
                    egui::TextEdit::singleline(&mut *self.protect.password)
                        .password(true)
                        .desired_width(300.0)
                        .hint_text(tr("Mật khẩu", "Password")),
                );
                if self.protect.focus {
                    r.request_focus();
                    self.protect.focus = false;
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if self.protect.wrong {
                    ui.colored_label(
                        Color32::from_rgb(210, 70, 60),
                        tr(
                            "Sai mật khẩu (hoặc file bị hỏng). Hãy thử lại.",
                            "Wrong password (or the file is damaged). Try again.",
                        ),
                    );
                }
                if self.protect.queue.len() > 1 {
                    ui.weak(format!(
                        "{} {}",
                        self.protect.queue.len() - 1,
                        tr("file khác đang chờ", "more file(s) waiting")
                    ));
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let can = !self.protect.password.is_empty();
                    if ui
                        .add_enabled(can, egui::Button::new(tr("Mở", "Open")))
                        .clicked()
                        || (enter && can)
                    {
                        act = Act::Open;
                    }
                    if ui.button(tr("Bỏ qua", "Skip")).clicked() {
                        act = Act::Skip;
                    }
                });
            });
        if !open {
            act = Act::Skip;
        }
        match act {
            Act::None => {}
            Act::Skip => {
                self.protect.finish_current();
                self.status = tr(
                    "Đã bỏ qua file có mật khẩu.",
                    "Skipped the password-protected file.",
                )
                .into();
            }
            Act::Open => self.protect_try_open(&path),
        }
    }

    /// Thử mở `path` bằng mật khẩu đang nhập. Đúng: mở tab; sai: giữ hộp thoại và báo; lỗi khác: báo và bỏ file.
    fn protect_try_open(&mut self, path: &Path) {
        let Some(pdfium) = self.pdfium else {
            self.protect.finish_current();
            return;
        };
        // chuyển bộ đệm mật khẩu sang một Zeroizing riêng, ô nhập được làm trống
        let pw = Zeroizing::new(std::mem::take(&mut *self.protect.password));
        let r = Editor::open_with_password(pdfium, path, Some(pw.as_str()));
        drop(pw);
        match r {
            Ok(ed) => {
                self.protect.finish_current();
                let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                self.attach_opened(path, canon, ed);
            }
            Err(e) if protect::password_required(&e).is_some() => {
                self.protect.wrong = true;
                self.protect.focus = true;
            }
            Err(e) => {
                self.protect.finish_current();
                self.status = format!("{}: {e:#}", tr("Lỗi", "Error"));
            }
        }
    }

    /// Lệnh "Gỡ mật khẩu": hỏi nơi lưu rồi ghi bản KHÔNG mật khẩu (file mới, không ghi đè file gốc).
    pub(super) fn unlock_copy(&mut self) {
        let Some((src, encrypted)) =
            cur_ref!(self).map(|(_, d)| (d.ed.path.clone(), d.ed.encrypted))
        else {
            return;
        };
        if !encrypted {
            self.status = tr(
                "Tài liệu này không có mật khẩu.",
                "This document is not password-protected.",
            )
            .into();
            return;
        }
        let mut dlg = rfd::FileDialog::new().add_filter("PDF", &["pdf"]);
        if let Some(p) = &src {
            if let Some(dir) = p.parent() {
                dlg = dlg.set_directory(dir);
            }
            dlg = dlg.set_file_name(unlocked_name(p));
        }
        let Some(mut target) = dlg.save_file() else {
            return;
        };
        if target.extension().is_none() {
            target.set_extension("pdf");
        }
        if let Some(msg) = unlock_block_msg(&target, src.as_deref()) {
            self.status = msg.into();
            return;
        }
        let Some(r) = cur_ref!(self).map(|(_, d)| protect::save_unprotected_copy(&d.ed, &target))
        else {
            return;
        };
        if self.report(r).is_some() {
            self.status = format!(
                "{} {}",
                tr(
                    "Đã lưu bản không mật khẩu:",
                    "Saved a copy without password:"
                ),
                target.display()
            );
        }
    }
}

/// `a.pdf` -> `a_unlocked.pdf`, `a_unlocked2.pdf`... (chưa tồn tại): tên gợi ý mặc định, không trùng file có sẵn.
fn unlocked_name(src: &Path) -> String {
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "document".into());
    let dir = src.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut name = format!("{stem}_unlocked.pdf");
    let mut n = 2;
    while dir.join(&name).exists() {
        name = format!("{stem}_unlocked{n}.pdf");
        n += 1;
    }
    name
}

/// Lý do không được ghi bản gỡ mật khẩu vào `target` (None = được): không ghi đè file gốc, không ghi đè
/// file đã có chữ ký số (cùng chốt chặn như lúc lưu thường, xem `signui::signed_file_block_msg`).
fn unlock_block_msg(target: &Path, src: Option<&Path>) -> Option<&'static str> {
    if let Some(s) = src {
        let same = match (std::fs::canonicalize(s), std::fs::canonicalize(target)) {
            (Ok(a), Ok(b)) => a == b,
            _ => s == target,
        };
        if same {
            return Some(tr(
                "Hãy chọn tên file khác: bản không mật khẩu không được ghi đè file gốc.",
                "Choose a different file name: the copy without password must not overwrite the original.",
            ));
        }
    }
    super::signui::signed_file_block_msg(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlock_never_overwrites_source_or_signed_file() {
        let dir = std::env::temp_dir().join(format!("pdfedit-wo7a-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("tạo thư mục tạm");
        let plain = dir.join("plain.pdf");
        let other = dir.join("other.pdf");
        let signed = dir.join("signed.pdf");
        std::fs::write(&plain, b"%PDF-1.4\n%%EOF").expect("ghi");
        std::fs::write(&other, b"%PDF-1.4\n%%EOF").expect("ghi");
        // dấu hiệu chữ ký số mà `sign::has_signature` nhận ra
        std::fs::write(
            &signed,
            b"%PDF-1.4\n<< /Type /Sig /ByteRange [0 1 2 3] /Contents <00> >>\n%%EOF",
        )
        .expect("ghi");

        assert!(
            unlock_block_msg(&plain, Some(&plain)).is_some(),
            "không ghi đè file gốc"
        );
        assert!(
            unlock_block_msg(&signed, None).is_some(),
            "không ghi đè file đã ký số"
        );
        assert!(unlock_block_msg(&signed, Some(&plain)).is_some());
        assert!(unlock_block_msg(&other, Some(&plain)).is_none());
        assert!(unlock_block_msg(&dir.join("new.pdf"), Some(&plain)).is_none());

        // tên gợi ý không trùng file có sẵn
        assert_eq!(unlocked_name(&plain), "plain_unlocked.pdf");
        std::fs::write(dir.join("plain_unlocked.pdf"), b"x").expect("ghi");
        assert_eq!(unlocked_name(&plain), "plain_unlocked2.pdf");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
