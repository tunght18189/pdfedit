//! Thao tác trang (giống Bluebeam Revu): chèn trang trắng, chèn trang từ file, tách, thay, xoá,
//! xoay, nhân đôi, cắt / chép / dán trang, xuất ảnh, gộp (flatten). Dùng chung cho menu chuột phải
//! của thumbnails, menu Trang và phím tắt.

use super::i18n::tr;
use super::{App, OPEN_EXT};
use eframe::egui;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageAction {
    InsertBlank,
    InsertPages,
    Extract,
    Replace,
    Delete,
    RotateCw,
    RotateCcw,
    Rotate180,
    Duplicate,
    Cut,
    Copy,
    PasteBefore,
    PasteAfter,
    Export,
    Flatten,
    SelectAll,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Where {
    Before,
    After,
    First,
    Last,
}

/// Hộp thoại thao tác trang đang mở.
pub enum PageDlg {
    Insert {
        path: PathBuf,
        count: usize,
        range: String,
        at: Where,
    },
    Blank {
        count: usize,
        at: Where,
    },
    Extract {
        range: String,
        separate: bool,
        delete_after: bool,
    },
    Replace {
        targets: String,
        path: PathBuf,
        count: usize,
        src_from: usize,
    },
    Export {
        range: String,
        dpi: f32,
        jpeg: bool,
    },
}

/// "1-3, 5" -> [0, 1, 2, 4] (bỏ trang ngoài 1..=n)
pub fn parse_range(s: &str, n: usize) -> Vec<usize> {
    let mut v = vec![];
    for part in s.split([',', ';']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (
                a.trim().parse::<usize>().ok(),
                b.trim().parse::<usize>().ok().or(Some(n)),
            ),
            None => (part.parse().ok(), part.parse().ok()),
        };
        if let (Some(a), Some(b)) = (a, b) {
            for p in a.min(b)..=a.max(b) {
                if p >= 1 && p <= n && !v.contains(&(p - 1)) {
                    v.push(p - 1);
                }
            }
        }
    }
    v
}

/// [0, 1, 2, 4] -> "1-3, 5"
pub fn format_range(pages: &[usize]) -> String {
    let mut v = pages.to_vec();
    v.sort_unstable();
    v.dedup();
    let mut out: Vec<String> = vec![];
    let mut i = 0;
    while i < v.len() {
        let mut j = i;
        while j + 1 < v.len() && v[j + 1] == v[j] + 1 {
            j += 1;
        }
        out.push(if j > i {
            format!("{}-{}", v[i] + 1, v[j] + 1)
        } else {
            format!("{}", v[i] + 1)
        });
        i = j + 1;
    }
    out.join(", ")
}

/// Các mục menu thao tác trang. Trả về thao tác được chọn.
pub fn menu_items(ui: &mut egui::Ui, has_doc: bool, has_clip: bool) -> Option<PageAction> {
    let mut a = None;
    fn item(
        ui: &mut egui::Ui,
        a: &mut Option<PageAction>,
        enabled: bool,
        text: &str,
        key: &str,
        act: PageAction,
    ) {
        if ui
            .add_enabled(enabled, egui::Button::new(text).shortcut_text(key))
            .clicked()
        {
            *a = Some(act);
        }
    }
    item(
        ui,
        &mut a,
        has_doc,
        tr("✂ Cắt trang", "✂ Cut Pages"),
        "",
        PageAction::Cut,
    );
    item(
        ui,
        &mut a,
        has_doc,
        tr("⎘ Chép trang", "⎘ Copy Pages"),
        "",
        PageAction::Copy,
    );
    item(
        ui,
        &mut a,
        has_doc && has_clip,
        tr("Dán trang trước trang chọn", "Paste Pages Before"),
        "",
        PageAction::PasteBefore,
    );
    item(
        ui,
        &mut a,
        has_doc && has_clip,
        tr("📋 Dán trang sau trang chọn", "📋 Paste Pages After"),
        "",
        PageAction::PasteAfter,
    );
    ui.separator();
    item(
        ui,
        &mut a,
        has_doc,
        tr("📄 Chèn trang trắng...", "📄 Insert Blank Page..."),
        "Ctrl+Shift+N",
        PageAction::InsertBlank,
    );
    item(
        ui,
        &mut a,
        has_doc,
        tr("📥 Chèn trang từ file...", "📥 Insert Pages..."),
        "Ctrl+Shift+I",
        PageAction::InsertPages,
    );
    item(
        ui,
        &mut a,
        has_doc,
        tr("📤 Tách trang...", "📤 Extract Pages..."),
        "Ctrl+Shift+X",
        PageAction::Extract,
    );
    item(
        ui,
        &mut a,
        has_doc,
        tr("🔁 Thay trang...", "🔁 Replace Pages..."),
        "Ctrl+Shift+Y",
        PageAction::Replace,
    );
    item(
        ui,
        &mut a,
        has_doc,
        tr("🗑 Xoá trang", "🗑 Delete Pages"),
        "Ctrl+Shift+D",
        PageAction::Delete,
    );
    item(
        ui,
        &mut a,
        has_doc,
        tr("⧉ Nhân đôi trang", "⧉ Duplicate Pages"),
        "",
        PageAction::Duplicate,
    );
    ui.menu_button(tr("⟳ Xoay trang", "⟳ Rotate Pages"), |ui| {
        if ui
            .add_enabled(
                has_doc,
                egui::Button::new(tr("⟳ 90° theo chiều kim đồng hồ", "⟳ 90° clockwise"))
                    .shortcut_text("Ctrl+Shift+R"),
            )
            .clicked()
        {
            a = Some(PageAction::RotateCw);
            ui.close();
        }
        if ui
            .add_enabled(
                has_doc,
                egui::Button::new(tr(
                    "⟲ 90° ngược chiều kim đồng hồ",
                    "⟲ 90° counterclockwise",
                )),
            )
            .clicked()
        {
            a = Some(PageAction::RotateCcw);
            ui.close();
        }
        if ui
            .add_enabled(has_doc, egui::Button::new(tr("↻ 180°", "↻ 180°")))
            .clicked()
        {
            a = Some(PageAction::Rotate180);
            ui.close();
        }
    });
    ui.separator();
    item(
        ui,
        &mut a,
        has_doc,
        tr("🖼 Xuất trang thành ảnh...", "🖼 Export Pages as Images..."),
        "",
        PageAction::Export,
    );
    item(
        ui,
        &mut a,
        has_doc,
        tr("Gộp đối tượng vào trang (Flatten)", "Flatten Pages"),
        "Ctrl+Shift+M",
        PageAction::Flatten,
    );
    item(
        ui,
        &mut a,
        has_doc,
        tr("Chọn mọi trang", "Select All Pages"),
        "Ctrl+A",
        PageAction::SelectAll,
    );
    a
}

fn where_ui(ui: &mut egui::Ui, at: &mut Where, sel: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.radio_value(
            at,
            Where::Before,
            format!("{} {sel}", tr("Trước trang", "Before page")),
        );
        ui.radio_value(
            at,
            Where::After,
            format!("{} {sel}", tr("Sau trang", "After page")),
        );
        ui.radio_value(at, Where::First, tr("Đầu tài liệu", "At the beginning"));
        ui.radio_value(at, Where::Last, tr("Cuối tài liệu", "At the end"));
    });
}

impl App {
    pub(super) fn page_menu_items(&mut self, ui: &mut egui::Ui) -> Option<PageAction> {
        let r = menu_items(ui, self.has_doc(), self.page_clip.is_some());
        if r.is_some() {
            ui.close();
        }
        r
    }

    /// Vị trí chèn tương ứng với lựa chọn "trước / sau trang chọn, đầu / cuối".
    fn insert_pos(&self, at: Where) -> usize {
        let Some((tab, doc)) = cur_ref!(self) else {
            return 0;
        };
        let sel = tab.selected_pages();
        match at {
            Where::Before => sel.first().copied().unwrap_or(0),
            Where::After => sel.last().map(|p| p + 1).unwrap_or(0),
            Where::First => 0,
            Where::Last => doc.ed.page_count(),
        }
    }

    pub(super) fn page_action(&mut self, a: PageAction) {
        let Some((tab, doc)) = cur!(self) else { return };
        let sel = tab.selected_pages();
        let n = doc.ed.page_count();
        let range = format_range(&sel);
        match a {
            PageAction::InsertBlank => {
                self.page_dlg = Some(PageDlg::Blank {
                    count: 1,
                    at: Where::After,
                })
            }
            PageAction::InsertPages => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter(tr("PDF / Ảnh", "PDF / Images"), &OPEN_EXT)
                    .pick_file()
                {
                    let count = doc.ed.file_page_count(&path).unwrap_or(1);
                    self.page_dlg = Some(PageDlg::Insert {
                        path,
                        count,
                        range: format!("1-{count}"),
                        at: Where::After,
                    });
                }
            }
            PageAction::Extract => {
                self.page_dlg = Some(PageDlg::Extract {
                    range,
                    separate: false,
                    delete_after: false,
                })
            }
            PageAction::Replace => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter(tr("PDF / Ảnh", "PDF / Images"), &OPEN_EXT)
                    .pick_file()
                {
                    let count = doc.ed.file_page_count(&path).unwrap_or(1);
                    self.page_dlg = Some(PageDlg::Replace {
                        targets: range,
                        path,
                        count,
                        src_from: 1,
                    });
                }
            }
            PageAction::Export => {
                self.page_dlg = Some(PageDlg::Export {
                    range,
                    dpi: 150.0,
                    jpeg: false,
                })
            }
            PageAction::Delete => self.delete_pages(),
            PageAction::RotateCw | PageAction::RotateCcw | PageAction::Rotate180 => {
                let r = match a {
                    PageAction::Rotate180 => doc.ed.rotate_pages_180(&sel),
                    _ => doc.ed.rotate_pages(&sel, a == PageAction::RotateCw),
                };
                tab.after_doc_change(&doc.ed);
                self.report(r);
            }
            PageAction::Duplicate => {
                let r = doc.ed.duplicate_pages(&sel);
                tab.after_doc_change(&doc.ed);
                if let Ok(at) = r {
                    tab.goto(at, doc.ed.page_count());
                    tab.thumb_sel = (at..at + sel.len()).collect();
                }
                self.report(r);
            }
            PageAction::Copy | PageAction::Cut => match doc.ed.pages_to_bytes(&sel) {
                Ok(b) => {
                    self.page_clip = Some(b);
                    self.status = format!(
                        "{} {} {}.",
                        if a == PageAction::Cut {
                            tr("Đã cắt", "Cut")
                        } else {
                            tr("Đã chép", "Copied")
                        },
                        sel.len(),
                        tr("trang", "page(s)")
                    );
                    if a == PageAction::Cut {
                        self.delete_pages();
                    }
                }
                Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
            },
            PageAction::PasteBefore | PageAction::PasteAfter => {
                let Some(bytes) = self.page_clip.clone() else {
                    return;
                };
                let at = if a == PageAction::PasteBefore {
                    sel.first().copied().unwrap_or(0)
                } else {
                    sel.last().map(|p| p + 1).unwrap_or(0)
                };
                match doc.ed.insert_pdf_bytes(bytes, None, at) {
                    Ok(k) => {
                        tab.after_doc_change(&doc.ed);
                        tab.goto(at, doc.ed.page_count());
                        tab.thumb_sel = (at..at + k).collect();
                        self.status =
                            format!("{} {k} {}.", tr("Đã dán", "Pasted"), tr("trang", "page(s)"));
                    }
                    Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
                }
            }
            PageAction::Flatten => {
                let mut total = 0;
                let mut err = None;
                for &p in &sel {
                    match doc.ed.flatten_page(p) {
                        Ok(k) => total += k,
                        Err(e) => err = Some(e),
                    }
                }
                tab.after_doc_change(&doc.ed);
                self.status = match err {
                    Some(e) => format!("{}: {e}", tr("Lỗi", "Error")),
                    None => format!(
                        "{} {total} {}.",
                        tr("Đã gộp", "Flattened"),
                        tr("đối tượng", "object(s)")
                    ),
                };
            }
            PageAction::SelectAll => tab.thumb_sel = (0..n).collect(),
        }
    }

    /// Hộp thoại thao tác trang.
    pub(super) fn page_dialog(&mut self, ctx: &egui::Context) {
        let Some(dlg) = self.page_dlg.as_mut() else {
            return;
        };
        let n = cur_ref!(self).map(|(_, d)| d.ed.page_count()).unwrap_or(0);
        let sel = cur_ref!(self)
            .map(|(t, _)| format_range(&t.selected_pages()))
            .unwrap_or_default();
        let title = match dlg {
            PageDlg::Insert { .. } => tr("Chèn trang từ file", "Insert Pages"),
            PageDlg::Blank { .. } => tr("Chèn trang trắng", "Insert Blank Pages"),
            PageDlg::Extract { .. } => tr("Tách trang", "Extract Pages"),
            PageDlg::Replace { .. } => tr("Thay trang", "Replace Pages"),
            PageDlg::Export { .. } => tr("Xuất trang thành ảnh", "Export Pages as Images"),
        };
        let mut open = true;
        let mut ok = false;
        let mut cancel = false;
        egui::Window::new(title)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.set_min_width(380.0);
                match dlg {
                    PageDlg::Insert {
                        path,
                        count,
                        range,
                        at,
                    } => {
                        ui.label(format!(
                            "{}: {} ({count} {})",
                            tr("File", "File"),
                            path.file_name()
                                .map(|f| f.to_string_lossy())
                                .unwrap_or_default(),
                            tr("trang", "pages")
                        ));
                        ui.horizontal(|ui| {
                            ui.label(tr("Các trang của file:", "Pages of the file:"));
                            ui.add(
                                egui::TextEdit::singleline(range)
                                    .desired_width(120.0)
                                    .hint_text("1-3, 5"),
                            );
                        });
                        ui.label(tr("Vị trí chèn:", "Insert:"));
                        where_ui(ui, at, &sel);
                    }
                    PageDlg::Blank { count, at } => {
                        ui.horizontal(|ui| {
                            ui.label(tr("Số trang:", "Number of pages:"));
                            ui.add(egui::DragValue::new(count).range(1..=500));
                        });
                        ui.label(tr(
                            "Vị trí chèn (cùng khổ với trang chọn):",
                            "Insert (same size as the selected page):",
                        ));
                        where_ui(ui, at, &sel);
                    }
                    PageDlg::Extract {
                        range,
                        separate,
                        delete_after,
                    } => {
                        ui.horizontal(|ui| {
                            ui.label(format!("{} (1–{n}):", tr("Các trang", "Pages")));
                            ui.add(
                                egui::TextEdit::singleline(range)
                                    .desired_width(140.0)
                                    .hint_text("1-3, 5"),
                            );
                        });
                        ui.checkbox(separate, tr("Mỗi trang một file", "One file per page"));
                        ui.checkbox(
                            delete_after,
                            tr(
                                "Xoá các trang này khỏi tài liệu sau khi tách",
                                "Delete these pages after extracting",
                            ),
                        );
                    }
                    PageDlg::Replace {
                        targets,
                        path,
                        count,
                        src_from,
                    } => {
                        ui.horizontal(|ui| {
                            ui.label(format!(
                                "{} (1–{n}):",
                                tr("Thay các trang", "Replace pages")
                            ));
                            ui.add(
                                egui::TextEdit::singleline(targets)
                                    .desired_width(140.0)
                                    .hint_text("1-3, 5"),
                            );
                        });
                        ui.label(format!(
                            "{}: {} ({count} {})",
                            tr("bằng các trang của", "with pages of"),
                            path.file_name()
                                .map(|f| f.to_string_lossy())
                                .unwrap_or_default(),
                            tr("trang", "pages")
                        ));
                        ui.horizontal(|ui| {
                            ui.label(tr("bắt đầu từ trang", "starting at page"));
                            ui.add(egui::DragValue::new(src_from).range(1..=(*count).max(1)));
                        });
                    }
                    PageDlg::Export { range, dpi, jpeg } => {
                        ui.horizontal(|ui| {
                            ui.label(format!("{} (1–{n}):", tr("Các trang", "Pages")));
                            ui.add(
                                egui::TextEdit::singleline(range)
                                    .desired_width(140.0)
                                    .hint_text("1-3, 5"),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label(tr("Độ phân giải:", "Resolution:"));
                            for d in [96.0, 150.0, 200.0, 300.0] {
                                ui.radio_value(dpi, d, format!("{d:.0} dpi"));
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.radio_value(jpeg, false, "PNG");
                            ui.radio_value(jpeg, true, "JPEG");
                        });
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(tr("✔ Đồng ý", "✔ OK")).clicked() {
                        ok = true;
                    }
                    if ui.button(tr("Huỷ", "Cancel")).clicked() {
                        cancel = true;
                    }
                });
            });
        if !open || cancel {
            self.page_dlg = None;
            return;
        }
        if ok {
            let dlg = self.page_dlg.take().unwrap();
            self.run_page_dlg(dlg);
        }
    }

    fn run_page_dlg(&mut self, dlg: PageDlg) {
        match dlg {
            PageDlg::Blank { count, at } => {
                let pos = self.insert_pos(at);
                let Some((tab, doc)) = cur!(self) else { return };
                let mut r = Ok(());
                for k in 0..count {
                    r = doc.ed.insert_blank(pos + k);
                    if r.is_err() {
                        break;
                    }
                }
                tab.after_doc_change(&doc.ed);
                tab.goto(pos, doc.ed.page_count());
                tab.thumb_sel = (pos..pos + count).collect();
                self.report(r);
            }
            PageDlg::Insert {
                path,
                count,
                range,
                at,
            } => {
                let pos = self.insert_pos(at);
                let Some((tab, doc)) = cur!(self) else { return };
                let pages = parse_range(&range, count);
                let all = pages.len() == count;
                let r = doc
                    .ed
                    .insert_file_pages(&path, if all { None } else { Some(&pages) }, pos);
                tab.after_doc_change(&doc.ed);
                match r {
                    Ok(k) => {
                        tab.goto(pos, doc.ed.page_count());
                        tab.thumb_sel = (pos..pos + k).collect();
                        self.status = format!(
                            "{} {k} {}.",
                            tr("Đã chèn", "Inserted"),
                            tr("trang", "page(s)")
                        );
                    }
                    Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
                }
            }
            PageDlg::Extract {
                range,
                separate,
                delete_after,
            } => {
                let Some((_, doc)) = cur_ref!(self) else {
                    return;
                };
                let n = doc.ed.page_count();
                let pages = parse_range(&range, n);
                if pages.is_empty() {
                    self.status = tr("Chưa chọn trang.", "No pages selected.").into();
                    return;
                }
                let stem = doc
                    .ed
                    .path
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "pages".into());
                let r: anyhow::Result<usize> = if separate {
                    let Some(dir) = rfd::FileDialog::new().pick_folder() else {
                        return;
                    };
                    (|| {
                        for &p in &pages {
                            doc.ed.extract_pages(
                                &[p],
                                &dir.join(format!("{stem}_{:03}.pdf", p + 1)),
                            )?;
                        }
                        Ok(pages.len())
                    })()
                } else {
                    let Some(path) = rfd::FileDialog::new()
                        .add_filter("PDF", &["pdf"])
                        .set_file_name(format!("{stem}_{}.pdf", range.replace([',', ' '], "_")))
                        .save_file()
                    else {
                        return;
                    };
                    doc.ed.extract_pages(&pages, &path).map(|_| pages.len())
                };
                match r {
                    Ok(k) => {
                        self.status = format!(
                            "{} {k} {}.",
                            tr("Đã tách", "Extracted"),
                            tr("trang", "page(s)")
                        );
                        if delete_after {
                            if pages.len() >= n {
                                self.status.push_str(tr(
                                    " Không xoá vì không thể xoá mọi trang.",
                                    " Not deleted: cannot delete all pages.",
                                ));
                            } else if let Some((tab, doc)) = cur!(self) {
                                let r = doc.ed.delete_pages(&pages);
                                tab.page = pages[0].min(doc.ed.page_count().saturating_sub(1));
                                tab.after_doc_change(&doc.ed);
                                tab.thumb_sel = [tab.page].into();
                                if let Err(e) = r {
                                    self.status = format!("{}: {e}", tr("Lỗi", "Error"));
                                }
                            }
                        }
                    }
                    Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
                }
            }
            PageDlg::Replace {
                targets,
                path,
                count,
                src_from,
            } => {
                let Some((tab, doc)) = cur!(self) else { return };
                let t = parse_range(&targets, doc.ed.page_count());
                let src: Vec<usize> = (src_from.saturating_sub(1)..count).collect();
                match doc.ed.replace_pages(&t, &path, &src) {
                    Ok(k) => {
                        tab.after_doc_change(&doc.ed);
                        self.status = format!(
                            "{} {k} {}.",
                            tr("Đã thay", "Replaced"),
                            tr("trang", "page(s)")
                        );
                    }
                    Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
                }
            }
            PageDlg::Export { range, dpi, jpeg } => {
                let Some((_, doc)) = cur_ref!(self) else {
                    return;
                };
                let pages = parse_range(&range, doc.ed.page_count());
                let Some(dir) = rfd::FileDialog::new().pick_folder() else {
                    return;
                };
                let stem = doc
                    .ed
                    .path
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "page".into());
                match doc.ed.export_page_images(&pages, &dir, &stem, dpi, jpeg) {
                    Ok(k) => {
                        self.status = format!(
                            "{} {k} {} → {}",
                            tr("Đã xuất", "Exported"),
                            tr("ảnh", "image(s)"),
                            dir.display()
                        )
                    }
                    Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ranges() {
        assert_eq!(super::parse_range("1-3, 5", 10), vec![0, 1, 2, 4]);
        assert_eq!(super::parse_range("8-", 10), vec![7, 8, 9]);
        assert_eq!(super::format_range(&[0, 1, 2, 4, 6, 7]), "1-3, 5, 7-8");
    }
}
