//! Hộp thoại KÝ SỐ PDF (chứng thư .pfx/.p12) và xác minh chữ ký. KHÁC `sigtool.rs` (chữ ký ảnh).
//!
//! Mật khẩu chỉ nằm trong `Zeroizing<String>`, bị xoá ngay sau mỗi lần ký; không lưu vào
//! `settings.json`, không ghi log. Bản đã ký là FILE MỚI (không đè file gốc) và được mở ở tab mới;
//! từ đó `save_doc` chặn lưu đè lên file có chữ ký số (xem `App::save_blocked_by_signature`).

use super::App;
use super::i18n::tr;
use eframe::egui::{self, Color32, RichText};
use pdfedit::sign::{self, Identity, SigReport, SigStatus, SignError, SignOptions};
use std::path::{Path, PathBuf};
use zeroize::{Zeroize, Zeroizing};

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum SignTab {
    #[default]
    Sign,
    Verify,
}

#[derive(Default)]
pub struct SignUi {
    pub open: bool,
    tab: SignTab,
    pfx: Option<PathBuf>,
    password: Zeroizing<String>,
    reason: String,
    location: String,
    contact: String,
    /// đường dẫn file đã ký sẽ ghi, và file nguồn mà nó được tính cho
    out: Option<(PathBuf, PathBuf)>,
    /// thông báo gần nhất: (thành công?, nội dung)
    msg: Option<(bool, String)>,
    /// kết quả xác minh: (tên file, các chữ ký)
    verified: Option<(String, Vec<SigReport>)>,
    verify_pending: bool,
}

impl SignUi {
    pub fn show(&mut self, tab: SignTab) {
        self.open = true;
        self.tab = tab;
        self.msg = None;
        self.verify_pending = tab == SignTab::Verify;
    }
}

/// `a.pdf` -> `a_signed.pdf`, `a_signed2.pdf`... (chưa tồn tại).
fn default_out(src: &Path) -> PathBuf {
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "document".into());
    let dir = src.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut p = dir.join(format!("{stem}_signed.pdf"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{stem}_signed{n}.pdf"));
        n += 1;
    }
    p
}

pub fn error_text(e: &SignError) -> String {
    match e {
        SignError::NotPdf => tr("Không phải file PDF.", "Not a PDF file.").into(),
        SignError::Encrypted => tr(
            "PDF có mật khẩu/mã hoá: chưa hỗ trợ ký. Hãy dùng Bảo vệ > Gỡ mật khẩu để lưu bản không mật khẩu, rồi ký bản đó.",
            "Encrypted PDF: signing is not supported. Use Protect > Remove password to save an unprotected copy, then sign that copy.",
        )
        .into(),
        SignError::NeedResave => tr(
            "Cấu trúc file chưa phù hợp để ký. Hãy lưu lại bằng PdfEdit (Ctrl+S) rồi ký lại.",
            "The file structure is not suitable for signing. Save it with PdfEdit (Ctrl+S) and sign again.",
        )
        .into(),
        SignError::Certified => tr(
            "Tài liệu có chữ ký chứng nhận (cấm thay đổi), không thể ký thêm.",
            "The document has a certifying signature (no changes allowed); it cannot be signed again.",
        )
        .into(),
        SignError::Pkcs12 => tr(
            "Không mở được chứng thư: sai mật khẩu hoặc file .pfx/.p12 bị hỏng.",
            "Cannot open the certificate: wrong password or damaged .pfx/.p12 file.",
        )
        .into(),
        SignError::NoPrivateKey => tr(
            "File chứng thư không chứa khoá riêng.",
            "The certificate file has no private key.",
        )
        .into(),
        SignError::NoMatchingCert => tr(
            "Không tìm thấy chứng thư khớp với khoá riêng.",
            "No certificate matches the private key.",
        )
        .into(),
        SignError::UnsupportedKey => tr(
            "Chỉ hỗ trợ khoá RSA hoặc ECDSA P-256.",
            "Only RSA or ECDSA P-256 keys are supported.",
        )
        .into(),
        SignError::TooLarge => tr(
            "Chuỗi chứng thư quá lớn để nhúng vào chữ ký.",
            "The certificate chain is too large to embed in the signature.",
        )
        .into(),
        SignError::Malformed(m) | SignError::Unsupported(m) => format!(
            "{}: {m}",
            tr(
                "Cấu trúc PDF không hỗ trợ",
                "Unsupported PDF structure"
            )
        ),
        SignError::Cms(m) => format!("{}: {m}", tr("Lỗi tạo chữ ký", "Signature error")),
    }
}

fn status_line(r: &SigReport) -> (bool, String) {
    match &r.status {
        SigStatus::Valid => {
            let mut s = tr(
                "✓ Chữ ký hợp lệ: nội dung được ký không bị thay đổi.",
                "✓ Signature is valid: the signed content is unchanged.",
            )
            .to_string();
            if !r.covers_whole_file {
                s.push(' ');
                s.push_str(tr(
                    "Sau chữ ký này tài liệu còn được nối thêm nội dung (ví dụ chữ ký khác).",
                    "Content was appended after this signature (for example another signature).",
                ));
            }
            (true, s)
        }
        SigStatus::DocumentModified => (
            false,
            tr(
                "✗ Tài liệu đã bị thay đổi sau khi ký.",
                "✗ The document was modified after signing.",
            )
            .into(),
        ),
        SigStatus::BadSignature => (
            false,
            tr("✗ Chữ ký không hợp lệ.", "✗ The signature is not valid.").into(),
        ),
        SigStatus::Malformed(m) | SigStatus::Unsupported(m) => (
            false,
            format!(
                "{} ({m})",
                tr(
                    "! Không kiểm tra được chữ ký này",
                    "! Could not check this signature"
                )
            ),
        ),
    }
}

/// Chặn lưu đè lên file đã có chữ ký số: PDFium ghi lại cả file sẽ làm chữ ký mất hiệu lực.
/// Trả về thông báo nếu `target` đang là file có chữ ký số.
pub(super) fn signed_file_block_msg(target: &Path) -> Option<&'static str> {
    let signed = std::fs::read(target)
        .map(|b| sign::has_signature(&b))
        .unwrap_or(false);
    signed.then(|| {
        tr(
            "File này có chữ ký số: lưu đè sẽ làm chữ ký mất hiệu lực nên đã bị chặn. Dùng \"Lưu thành...\" để tạo bản sao (bản sao không còn chữ ký hợp lệ).",
            "This file has a digital signature: overwriting it would invalidate the signature, so it was blocked. Use \"Save as...\" to make a copy (the copy will not keep a valid signature).",
        )
    })
}

impl App {
    pub(super) fn sign_window(&mut self, ctx: &egui::Context) {
        if !self.sign.open {
            return;
        }
        let mut open = true;
        egui::Window::new(tr("🔏 Ký số PDF", "🔏 Digital signature"))
            .open(&mut open)
            .default_width(500.0)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.sign.tab, SignTab::Sign, tr("Ký số", "Sign"));
                    ui.selectable_value(
                        &mut self.sign.tab,
                        SignTab::Verify,
                        tr("Kiểm tra chữ ký", "Verify signatures"),
                    );
                });
                ui.separator();
                match self.sign.tab {
                    SignTab::Sign => self.sign_form(ui),
                    SignTab::Verify => self.verify_form(ui),
                }
                if let Some((ok, m)) = &self.sign.msg {
                    ui.add_space(6.0);
                    let c = if *ok {
                        Color32::from_rgb(40, 150, 70)
                    } else {
                        Color32::from_rgb(210, 70, 60)
                    };
                    ui.colored_label(c, m.as_str());
                }
            });
        if !open {
            self.sign.open = false;
            self.sign.password.zeroize();
        }
    }

    /// (id, đường dẫn, chưa lưu) của tài liệu đang xem.
    fn sign_doc_info(&self) -> Option<(u64, Option<PathBuf>, bool)> {
        cur_ref!(self).map(|(_, d)| (d.id, d.ed.path.clone(), d.ed.dirty))
    }

    fn sign_form(&mut self, ui: &mut egui::Ui) {
        let Some((id, path, dirty)) = self.sign_doc_info() else {
            ui.label(tr(
                "Hãy mở một tài liệu PDF trước.",
                "Open a PDF document first.",
            ));
            return;
        };
        // File mã hoá: không ký được (WO-7d). Báo ngay, kèm đường ra, thay vì để người dùng chọn chứng thư rồi mới bị từ chối.
        if cur_ref!(self).is_some_and(|(_, d)| d.ed.encrypted) {
            ui.colored_label(
                Color32::from_rgb(210, 140, 30),
                tr(
                    "Tài liệu này có mật khẩu/mã hoá nên chưa ký số được. (Đặt mật khẩu lên file đã ký cũng làm chữ ký mất hiệu lực, nên hãy ký bản không mật khẩu.)",
                    "This document is password-protected, so it cannot be signed yet. (Protecting an already signed file also invalidates its signature, so sign an unprotected copy.)",
                ),
            );
            if ui
                .button(tr(
                    "🔓 Gỡ mật khẩu (lưu bản mới)...",
                    "🔓 Remove password (save a copy)...",
                ))
                .clicked()
            {
                self.unlock_copy();
            }
            return;
        }
        let pdf_path = path
            .clone()
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")));
        let Some(src) = pdf_path else {
            ui.label(tr(
                "Tài liệu chưa được lưu thành file PDF. Hãy lưu (Ctrl+S) rồi ký.",
                "The document is not saved as a PDF file yet. Save it (Ctrl+S) and then sign.",
            ));
            if ui.button(tr("💾 Lưu ngay", "💾 Save now")).clicked() {
                self.save_doc(id, false);
            }
            return;
        };
        if dirty {
            ui.colored_label(
                Color32::from_rgb(210, 140, 30),
                tr(
                    "Tài liệu có thay đổi chưa lưu. Phải lưu trước khi ký.",
                    "The document has unsaved changes. Save before signing.",
                ),
            );
            if ui.button(tr("💾 Lưu ngay", "💾 Save now")).clicked() {
                self.save_doc(id, false);
            }
            ui.separator();
        }

        egui::Grid::new("sign_grid").num_columns(2).show(ui, |ui| {
            ui.label(tr("Chứng thư (.pfx/.p12):", "Certificate (.pfx/.p12):"));
            ui.horizontal(|ui| {
                let picked = if ui.button(tr("📂 Chọn...", "📂 Choose...")).clicked() {
                    rfd::FileDialog::new()
                        .add_filter(tr("Chứng thư", "Certificate"), &["pfx", "p12"])
                        .pick_file()
                } else {
                    None
                };
                if let Some(p) = picked {
                    self.sign.pfx = Some(p);
                }
                let name = self
                    .sign
                    .pfx
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| tr("(chưa chọn)", "(none)").into());
                ui.label(name);
            });
            ui.end_row();

            ui.label(tr("Mật khẩu:", "Password:"));
            ui.add(
                egui::TextEdit::singleline(&mut *self.sign.password)
                    .password(true)
                    .desired_width(220.0),
            )
            .on_hover_text(tr(
                "Chỉ dùng cho lần ký này, không được lưu.",
                "Used for this signing only; it is never stored.",
            ));
            ui.end_row();

            ui.label(tr("Lý do:", "Reason:"));
            ui.add(egui::TextEdit::singleline(&mut self.sign.reason).desired_width(300.0));
            ui.end_row();
            ui.label(tr("Địa điểm:", "Location:"));
            ui.add(egui::TextEdit::singleline(&mut self.sign.location).desired_width(300.0));
            ui.end_row();
            ui.label(tr("Liên hệ:", "Contact:"));
            ui.add(egui::TextEdit::singleline(&mut self.sign.contact).desired_width(300.0));
            ui.end_row();

            ui.label(tr("Lưu bản đã ký thành:", "Save signed copy as:"));
            if self.sign.out.as_ref().map(|(_, s)| s) != Some(&src) {
                self.sign.out = Some((default_out(&src), src.clone()));
            }
            ui.horizontal(|ui| {
                let chosen = if ui.button(tr("Đổi...", "Change...")).clicked() {
                    super::util::save_dialog(self.sign.out.as_ref().map(|(o, _)| o.as_path()))
                        .add_filter("PDF", &["pdf"])
                        .set_file_name(
                            self.sign
                                .out
                                .as_ref()
                                .and_then(|(o, _)| o.file_name())
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default(),
                        )
                        .save_file()
                } else {
                    None
                };
                if let Some(mut p) = chosen {
                    if p.extension().is_none() {
                        p.set_extension("pdf");
                    }
                    self.sign.out = Some((p, src.clone()));
                }
                if let Some((o, _)) = &self.sign.out {
                    ui.label(o.display().to_string());
                }
            });
            ui.end_row();
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(tr(
                "Chữ ký là file MỚI, file gốc không bị đổi. Sau khi ký, không lưu đè lên bản đã ký bằng PdfEdit (sẽ làm mất chữ ký). Chứng thư tự ký sẽ hiện \"chưa tin cậy\" ở trình đọc PDF: đó là bình thường.",
                "The signed copy is a NEW file; the original is untouched. After signing, do not overwrite the signed copy with PdfEdit (it would break the signature). A self-signed certificate shows as \"not trusted\" in PDF readers: that is normal.",
            ))
            .small()
            .weak(),
        );
        ui.add_space(4.0);
        let can = !dirty && self.sign.pfx.is_some() && self.sign.out.is_some();
        if ui
            .add_enabled(can, egui::Button::new(tr("🔏 Ký số", "🔏 Sign")))
            .clicked()
        {
            self.do_sign(&src);
        }
    }

    fn do_sign(&mut self, src: &Path) {
        // ghi nốt ô đang gõ rồi kiểm lại cờ "chưa lưu"
        self.flush_edits(|_| true);
        if self.sign_doc_info().is_some_and(|(_, _, d)| d) {
            self.sign.msg = Some((
                false,
                tr(
                    "Tài liệu có thay đổi chưa lưu. Hãy lưu rồi ký.",
                    "The document has unsaved changes. Save and then sign.",
                )
                .into(),
            ));
            return;
        }
        let (Some(pfx), Some((out, _))) = (self.sign.pfx.clone(), self.sign.out.clone()) else {
            return;
        };
        let opts = SignOptions {
            reason: self.sign.reason.trim().to_string(),
            location: self.sign.location.trim().to_string(),
            contact: self.sign.contact.trim().to_string(),
        };
        let r = sign_to_file(src, &pfx, &self.sign.password, &opts, &out);
        // mật khẩu chỉ dùng một lần
        self.sign.password.zeroize();
        match r {
            Ok(()) => {
                let msg = format!(
                    "{} {}",
                    tr("Đã ký và lưu:", "Signed and saved:"),
                    out.display()
                );
                self.status = msg.clone();
                self.sign.msg = Some((true, msg));
                self.sign.out = None;
                self.settings.add_recent(&out);
                self.open_tab(&out, true);
            }
            Err(m) => self.sign.msg = Some((false, m)),
        }
    }

    fn verify_form(&mut self, ui: &mut egui::Ui) {
        let Some((_, path, dirty)) = self.sign_doc_info() else {
            ui.label(tr(
                "Hãy mở một tài liệu PDF trước.",
                "Open a PDF document first.",
            ));
            return;
        };
        let Some(path) = path else {
            ui.label(tr(
                "Tài liệu chưa được lưu thành file nên chưa có chữ ký để kiểm.",
                "The document is not saved yet, so there are no signatures to check.",
            ));
            return;
        };
        if dirty {
            ui.label(
                RichText::new(tr(
                    "Có thay đổi chưa lưu: kết quả là của bản đã lưu trên đĩa.",
                    "There are unsaved changes: the result is for the saved file on disk.",
                ))
                .small()
                .weak(),
            );
        }
        if ui
            .button(tr("🔎 Kiểm tra file này", "🔎 Check this file"))
            .clicked()
            || std::mem::take(&mut self.sign.verify_pending)
        {
            self.sign.msg = None;
            match std::fs::read(&path) {
                Ok(b) => {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    self.sign.verified = Some((name, sign::verify_pdf(&b)));
                }
                Err(e) => {
                    self.sign.verified = None;
                    self.sign.msg =
                        Some((false, format!("{}: {e}", tr("Lỗi đọc file", "Read error"))));
                }
            }
        }
        match &self.sign.verified {
            None => {}
            Some((name, v)) if v.is_empty() => {
                ui.label(format!(
                    "{name}: {}",
                    tr("không có chữ ký số.", "no digital signatures.")
                ));
            }
            Some((name, v)) => {
                ui.label(RichText::new(name).strong());
                for (i, r) in v.iter().enumerate() {
                    ui.separator();
                    let (ok, line) = status_line(r);
                    ui.label(format!(
                        "{} {}: {}",
                        tr("Chữ ký", "Signature"),
                        i + 1,
                        if r.signer.is_empty() { "?" } else { &r.signer }
                    ));
                    if let Some(t) = &r.signing_time {
                        ui.label(format!("{}: {t}", tr("Thời điểm ký", "Signing time")));
                    }
                    ui.colored_label(
                        if ok {
                            Color32::from_rgb(40, 150, 70)
                        } else {
                            Color32::from_rgb(210, 70, 60)
                        },
                        line,
                    );
                    ui.label(
                        RichText::new(if r.self_signed {
                            tr(
                                "Chứng thư tự ký: chưa được tin cậy.",
                                "Self-signed certificate: not trusted.",
                            )
                        } else {
                            tr(
                                "Chưa kiểm tra chuỗi tin cậy / thu hồi của chứng thư.",
                                "Certificate trust chain / revocation not checked.",
                            )
                        })
                        .small()
                        .weak(),
                    );
                }
            }
        }
    }
}

/// Đọc file nguồn + chứng thư, ký, ghi file đích (qua file tạm rồi đổi tên). Lỗi trả về thành chữ cho người dùng.
fn sign_to_file(
    src: &Path,
    pfx: &Path,
    password: &str,
    opts: &SignOptions,
    out: &Path,
) -> Result<(), String> {
    let io = |e: std::io::Error| format!("{}: {e}", tr("Lỗi file", "File error"));
    if std::fs::canonicalize(out).ok() == std::fs::canonicalize(src).ok() || out == src {
        return Err(tr(
            "Phải lưu bản đã ký thành file khác file gốc.",
            "The signed copy must be a different file from the original.",
        )
        .into());
    }
    let original = std::fs::read(src).map_err(io)?;
    // kiểm file trước khi đụng tới chứng thư/mật khẩu: lý do từ chối (vd. file mã hoá) không bị lỗi mật khẩu che mất
    sign::check_signable(&original).map_err(|e| error_text(&e))?;
    let pfx_bytes = Zeroizing::new(std::fs::read(pfx).map_err(io)?);
    let id = Identity::from_pkcs12(&pfx_bytes, password).map_err(|e| error_text(&e))?;
    let signed = sign::sign_pdf(&original, &id, opts).map_err(|e| error_text(&e))?;
    let tmp = out.with_extension("pdf.tmp");
    std::fs::write(&tmp, &signed).map_err(io)?;
    std::fs::rename(&tmp, out).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io(e)
    })?;
    Ok(())
}
