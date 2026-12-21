//! Mật khẩu PDF (WO-7): hộp thoại nhập mật khẩu khi mở PDF có mật khẩu (7a), lệnh "Gỡ mật khẩu" (lưu bản mới, 7a)
//! và hộp thoại "Đặt mật khẩu" (mã hoá AES-256, 7c; chính sách với file có chữ ký số, 7d).
//!
//! Mật khẩu chỉ nằm trong `Zeroizing<String>`, bị xoá ngay sau mỗi lần thử/lưu; không lưu vào `settings.json`,
//! session hay log. Khôi phục phiên gặp file có mật khẩu thì hỏi lại. Lõi ở `pdfedit::protect`.

use super::App;
use super::i18n::tr;
use eframe::egui::{self, Color32};
use pdfedit::engine::Editor;
use pdfedit::protect::{self, EncryptOptions, Perms, ProtectError};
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
    /// hộp thoại "Đặt mật khẩu"
    set: SetPw,
}

/// Trạng thái hộp thoại "Đặt mật khẩu". Bốn ô mật khẩu đều là `Zeroizing`, bị xoá khi đóng hoặc lưu xong.
#[derive(Default)]
struct SetPw {
    open: bool,
    user: Zeroizing<String>,
    user2: Zeroizing<String>,
    owner: Zeroizing<String>,
    owner2: Zeroizing<String>,
    perms: Perms,
    show: bool,
    /// tài liệu đang xem có chữ ký số: bản mã hoá sẽ KHÔNG còn chữ ký hợp lệ (cần xác nhận)
    src_signed: bool,
    /// chữ ký chứng nhận (`/DocMDP`, cấm mọi thay đổi)
    src_certified: bool,
    /// người dùng đã tick xác nhận mất chữ ký (`accept_signature_loss`)
    ack_signed: bool,
    /// thông báo gần nhất: (thành công?, nội dung)
    msg: Option<(bool, String)>,
}

impl SetPw {
    fn clear_secrets(&mut self) {
        self.user.zeroize();
        self.user2.zeroize();
        self.owner.zeroize();
        self.owner2.zeroize();
    }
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
        self.set_password_window(ctx);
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
            dlg = dlg.set_file_name(copy_name(p, "unlocked"));
        }
        let Some(mut target) = dlg.save_file() else {
            return;
        };
        if target.extension().is_none() {
            target.set_extension("pdf");
        }
        if let Some(msg) = copy_block_msg(&target, src.as_deref()) {
            self.status = msg.into();
            return;
        }
        let Some(r) = cur_ref!(self).map(|(_, d)| protect::save_unprotected_copy(&d.ed, &target))
        else {
            return;
        };
        if self.report(r).is_some() {
            // bản chép trang không mang theo chữ ký số: nói rõ để người dùng không nhầm là còn hiệu lực
            let signed = src
                .as_deref()
                .and_then(|p| std::fs::read(p).ok())
                .is_some_and(|b| pdfedit::sign::has_signature(&b));
            self.status = format!(
                "{} {}{}",
                tr(
                    "Đã lưu bản không mật khẩu:",
                    "Saved a copy without password:"
                ),
                target.display(),
                if signed {
                    tr(
                        " (bản này không còn chữ ký số hợp lệ)",
                        " (this copy has no valid digital signature)",
                    )
                } else {
                    ""
                }
            );
        }
    }
}

/// Một hàng "nhãn + ô nhập mật khẩu" của hộp thoại đặt mật khẩu.
fn pw_field(ui: &mut egui::Ui, label: &str, buf: &mut Zeroizing<String>, show: bool) {
    ui.label(label);
    ui.add(
        egui::TextEdit::singleline(&mut **buf)
            .password(!show)
            .desired_width(240.0),
    );
    ui.end_row();
}

/// Thông báo lỗi đặt mật khẩu bằng tiếng Việt/Anh (không chứa mật khẩu).
fn protect_error_text(e: &ProtectError) -> String {
    match e {
        ProtectError::NoPassword => tr(
            "Hãy nhập ít nhất một mật khẩu (mật khẩu mở file hoặc mật khẩu chủ).",
            "Enter at least one password (open password or owner password).",
        )
        .into(),
        ProtectError::TooLong { owner } => format!(
            "{} {}",
            if *owner {
                tr("Mật khẩu chủ", "The owner password")
            } else {
                tr("Mật khẩu mở file", "The open password")
            },
            tr(
                "dài quá 127 byte (UTF-8): Adobe Acrobat sẽ cắt bớt và không mở được file. Hãy rút ngắn (ký tự có dấu chiếm 2–3 byte).",
                "is longer than 127 bytes (UTF-8): Adobe Acrobat would truncate it and could not open the file. Shorten it (accented characters take 2-3 bytes).",
            )
        ),
        ProtectError::NeedOwner => tr(
            "Muốn hạn chế quyền thì phải đặt mật khẩu chủ KHÁC mật khẩu mở file (nếu trùng thì người mở file cũng có đủ quyền).",
            "To restrict permissions, set an owner password DIFFERENT from the open password (otherwise anyone who opens the file has full rights).",
        )
        .into(),
        ProtectError::Signed { certified: true } => tr(
            "Tài liệu có chữ ký CHỨNG NHẬN (cấm mọi thay đổi). Đặt mật khẩu ghi lại cả file nên chữ ký sẽ mất hiệu lực. Hãy tick ô xác nhận nếu vẫn muốn tạo bản này.",
            "The document has a CERTIFYING signature (no changes allowed). Protecting rewrites the file, so the signature will become invalid. Tick the confirmation box if you still want this copy.",
        )
        .into(),
        ProtectError::Signed { certified: false } => tr(
            "Tài liệu có chữ ký số. Đặt mật khẩu ghi lại cả file nên chữ ký ở bản mới sẽ mất hiệu lực. Hãy tick ô xác nhận nếu vẫn muốn tạo bản này.",
            "The document has a digital signature. Protecting rewrites the file, so the signature in the new copy will become invalid. Tick the confirmation box if you still want this copy.",
        )
        .into(),
        ProtectError::Failed(m) => format!("{}: {m}", tr("Lỗi", "Error")),
    }
}

/// File có chứa chữ ký chứng nhận (`/DocMDP`) không (dò thô theo byte).
fn bytes_certified(b: &[u8]) -> bool {
    b.windows(7).any(|w| w == b"/DocMDP")
}

impl App {
    /// Lệnh "Đặt mật khẩu...": mở hộp thoại cho tài liệu đang xem.
    pub(super) fn open_set_password(&mut self) {
        let Some(src) = cur_ref!(self).map(|(_, d)| d.ed.path.clone()) else {
            return;
        };
        let disk = src.as_deref().and_then(|p| std::fs::read(p).ok());
        let signed = disk.as_deref().is_some_and(pdfedit::sign::has_signature);
        let certified = signed && disk.as_deref().is_some_and(bytes_certified);
        // thay cả trạng thái cũ: các ô mật khẩu cũ tự bị xoá khi bỏ
        self.protect.set = SetPw {
            open: true,
            src_signed: signed,
            src_certified: certified,
            ..Default::default()
        };
    }

    fn set_password_window(&mut self, ctx: &egui::Context) {
        if !self.protect.set.open {
            return;
        }
        let mut open = true;
        let mut save = false;
        egui::Window::new(tr("🔒 Đặt mật khẩu cho PDF", "🔒 Set a PDF password"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                let s = &mut self.protect.set;
                egui::Grid::new("setpw_grid").num_columns(2).show(ui, |ui| {
                    let show = s.show;
                    pw_field(ui, tr("Mật khẩu mở file:", "Open password:"), &mut s.user, show);
                    pw_field(ui, tr("Nhập lại:", "Repeat:"), &mut s.user2, show);
                    pw_field(ui, tr("Mật khẩu chủ (quyền):", "Owner password:"), &mut s.owner, show);
                    pw_field(ui, tr("Nhập lại:", "Repeat:"), &mut s.owner2, show);
                });
                ui.checkbox(&mut s.show, tr("Hiện mật khẩu", "Show passwords"));
                ui.weak(tr(
                    "Bỏ trống mật khẩu mở file = ai cũng mở được (chỉ áp quyền). Bỏ trống mật khẩu chủ = dùng luôn mật khẩu mở file.",
                    "Empty open password = anyone can open (only permissions apply). Empty owner password = the open password is used.",
                ));
                ui.separator();
                ui.label(tr(
                    "Người mở file bằng mật khẩu mở được phép:",
                    "A reader using the open password may:",
                ));
                ui.checkbox(&mut s.perms.print, tr("In", "Print"));
                ui.checkbox(&mut s.perms.copy, tr("Sao chép chữ và ảnh", "Copy text and images"));
                ui.checkbox(
                    &mut s.perms.modify,
                    tr("Sửa nội dung, thêm/xoá/xoay trang", "Edit content, insert/delete/rotate pages"),
                );
                ui.checkbox(
                    &mut s.perms.annotate,
                    tr("Chú thích và điền biểu mẫu", "Annotate and fill forms"),
                );
                ui.add_space(4.0);
                ui.colored_label(
                    Color32::from_rgb(210, 140, 30),
                    tr(
                        "Quên mật khẩu thì không có cách khôi phục. Bản mã hoá là FILE MỚI, file gốc không đổi.",
                        "A forgotten password cannot be recovered. The protected copy is a NEW file; the original is untouched.",
                    ),
                );
                if s.src_signed {
                    ui.separator();
                    if s.src_certified {
                        ui.colored_label(
                            Color32::from_rgb(210, 70, 60),
                            tr(
                                "⚠ Tài liệu có chữ ký CHỨNG NHẬN (cấm mọi thay đổi). Bản mã hoá sẽ KHÔNG còn chữ ký hợp lệ.",
                                "⚠ The document has a CERTIFYING signature (no changes allowed). The protected copy will NOT keep a valid signature.",
                            ),
                        );
                    } else {
                        ui.colored_label(
                            Color32::from_rgb(210, 140, 30),
                            tr(
                                "⚠ Tài liệu có chữ ký số. Bản mã hoá sẽ KHÔNG còn chữ ký hợp lệ.",
                                "⚠ The document has a digital signature. The protected copy will NOT keep a valid signature.",
                            ),
                        );
                    }
                    ui.weak(tr(
                        "File gốc giữ nguyên chữ ký. PdfEdit chưa hỗ trợ file vừa ký số vừa mã hoá (ký file mã hoá bị từ chối).",
                        "The original keeps its signature. PdfEdit does not support files that are both signed and encrypted (signing an encrypted file is refused).",
                    ));
                    ui.checkbox(
                        &mut s.ack_signed,
                        tr(
                            "Tôi hiểu chữ ký số sẽ mất hiệu lực ở bản mã hoá",
                            "I understand the digital signature will become invalid in the protected copy",
                        ),
                    );
                }
                if let Some((ok, m)) = &s.msg {
                    let c = if *ok {
                        Color32::from_rgb(40, 150, 70)
                    } else {
                        Color32::from_rgb(210, 70, 60)
                    };
                    ui.colored_label(c, m.as_str());
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(tr("💾 Lưu bản mã hoá...", "💾 Save protected copy..."))
                        .clicked()
                    {
                        save = true;
                    }
                });
            });
        if !open {
            self.protect.set.open = false;
            self.protect.set.clear_secrets();
            return;
        }
        if save {
            self.protect_save_copy();
        }
    }

    /// Kiểm tra lựa chọn, hỏi nơi lưu rồi ghi bản đã mã hoá (FILE MỚI, không ghi đè file gốc hay file đã ký số).
    /// File có chữ ký số: chưa tick xác nhận thì không hỏi nơi lưu và không ghi gì cả.
    fn protect_save_copy(&mut self) {
        let check: Result<(), String> = {
            let s = &self.protect.set;
            if *s.user != *s.user2 || *s.owner != *s.owner2 {
                Err(tr(
                    "Hai lần nhập mật khẩu không giống nhau.",
                    "The two entries of a password do not match.",
                )
                .into())
            } else if s.src_signed && !s.ack_signed {
                Err(protect_error_text(&ProtectError::Signed {
                    certified: s.src_certified,
                }))
            } else {
                protect::validate(&EncryptOptions {
                    user: s.user.as_str(),
                    owner: s.owner.as_str(),
                    perms: s.perms,
                    accept_signature_loss: s.ack_signed,
                })
                .map_err(|e| protect_error_text(&e))
            }
        };
        if let Err(m) = check {
            self.protect.set.msg = Some((false, m));
            return;
        }
        let Some(src) = cur_ref!(self).map(|(_, d)| d.ed.path.clone()) else {
            return;
        };
        let mut dlg = rfd::FileDialog::new().add_filter("PDF", &["pdf"]);
        if let Some(p) = &src {
            if let Some(dir) = p.parent() {
                dlg = dlg.set_directory(dir);
            }
            dlg = dlg.set_file_name(copy_name(p, "protected"));
        }
        let Some(mut target) = dlg.save_file() else {
            return;
        };
        if target.extension().is_none() {
            target.set_extension("pdf");
        }
        if let Some(msg) = copy_block_msg(&target, src.as_deref()) {
            self.protect.set.msg = Some((false, msg.into()));
            return;
        }
        let r = cur_ref!(self).map(|(_, d)| {
            let s = &self.protect.set;
            protect::save_protected_copy(
                &d.ed,
                &target,
                &EncryptOptions {
                    user: s.user.as_str(),
                    owner: s.owner.as_str(),
                    perms: s.perms,
                    accept_signature_loss: s.ack_signed,
                },
            )
        });
        match r {
            Some(Ok(())) => {
                self.protect.set.open = false;
                self.protect.set.clear_secrets();
                self.status = format!(
                    "{} {}",
                    tr(
                        "Đã lưu bản có mật khẩu:",
                        "Saved a password-protected copy:"
                    ),
                    target.display()
                );
            }
            Some(Err(e)) => {
                // lõi phát hiện chữ ký mà giao diện chưa biết (vd. chữ ký nằm trong bản đang sửa): hiện ô xác nhận
                if let ProtectError::Signed { certified } = &e {
                    self.protect.set.src_signed = true;
                    self.protect.set.src_certified |= *certified;
                }
                self.protect.set.msg = Some((false, protect_error_text(&e)));
            }
            None => {}
        }
    }
}

/// `a.pdf` -> `a_<tag>.pdf`, `a_<tag>2.pdf`... (chưa tồn tại): tên gợi ý mặc định, không trùng file có sẵn.
fn copy_name(src: &Path, tag: &str) -> String {
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "document".into());
    let dir = src.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut name = format!("{stem}_{tag}.pdf");
    let mut n = 2;
    while dir.join(&name).exists() {
        name = format!("{stem}_{tag}{n}.pdf");
        n += 1;
    }
    name
}

/// Lý do không được ghi bản sao (gỡ/đặt mật khẩu) vào `target` (None = được): không ghi đè file gốc, không
/// ghi đè file đã có chữ ký số (cùng chốt chặn như lúc lưu thường, xem `signui::signed_file_block_msg`).
fn copy_block_msg(target: &Path, src: Option<&Path>) -> Option<&'static str> {
    if let Some(s) = src {
        let same = match (std::fs::canonicalize(s), std::fs::canonicalize(target)) {
            (Ok(a), Ok(b)) => a == b,
            _ => s == target,
        };
        if same {
            return Some(tr(
                "Hãy chọn tên file khác: bản sao không được ghi đè file gốc.",
                "Choose a different file name: the copy must not overwrite the original.",
            ));
        }
    }
    super::signui::signed_file_block_msg(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_never_overwrite_source_or_signed_file() {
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
            copy_block_msg(&plain, Some(&plain)).is_some(),
            "không ghi đè file gốc"
        );
        assert!(
            copy_block_msg(&signed, None).is_some(),
            "không ghi đè file đã ký số"
        );
        assert!(copy_block_msg(&signed, Some(&plain)).is_some());
        assert!(copy_block_msg(&other, Some(&plain)).is_none());
        assert!(copy_block_msg(&dir.join("new.pdf"), Some(&plain)).is_none());

        // tên gợi ý không trùng file có sẵn
        assert_eq!(copy_name(&plain, "unlocked"), "plain_unlocked.pdf");
        std::fs::write(dir.join("plain_unlocked.pdf"), b"x").expect("ghi");
        assert_eq!(copy_name(&plain, "unlocked"), "plain_unlocked2.pdf");
        assert_eq!(copy_name(&plain, "protected"), "plain_protected.pdf");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn signed_error_texts_are_distinct_and_certified_is_detected() {
        let a = protect_error_text(&ProtectError::Signed { certified: false });
        let b = protect_error_text(&ProtectError::Signed { certified: true });
        assert!(!a.is_empty() && !b.is_empty() && a != b);
        assert!(bytes_certified(b"<< /TransformMethod /DocMDP >>"));
        assert!(!bytes_certified(b"<< /Type /Sig >>"));
    }
}
