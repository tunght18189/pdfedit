//! Hộp thoại Chuyển đổi PDF (WO-8): Word (DOCX), Excel (XLSX), TXT, Markdown, ảnh PNG/JPG.
//!
//! Theo mẫu `ocrui.rs`: mỗi khung hình luồng chính trích thô vài trang (PDFium không `Send`) và gửi
//! sang luồng nền; luồng nền dựng IR và ghi file (`pdfedit::convert::Converter`). Có tiến độ và
//! nút dừng. Chỉ đọc tài liệu đang mở: không sửa file gốc, không gửi dữ liệu ra ngoài, không ghi
//! nội dung trang ra log.

use super::App;
use super::i18n::tr;
use eframe::egui;
use pdfedit::convert::{
    self, Converter, ExtractOptions, Format, Options, Output, RawPage, Summary,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Current,
    All,
    Range,
}

/// Tin từ luồng nền.
enum Event {
    /// đã xử lý xong một trang (chỉ số, lỗi nếu có)
    Page(usize, Result<(), String>),
    /// đã ghi xong (hoặc lỗi khi tạo / ghi file)
    Done(Result<Summary, String>),
}

pub struct ConvertJob {
    doc_id: u64,
    pages: Vec<usize>,
    next: usize,
    inflight: usize,
    done: usize,
    tx: Option<Sender<RawPage>>,
    rx: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    errors: Vec<String>,
    extract: ExtractOptions,
    format: Format,
}

pub struct ConvertUi {
    pub open: bool,
    opt: Options,
    scope: Scope,
    range: String,
    job: Option<ConvertJob>,
    /// bộ OCR có trên máy (dò khi cần lần đầu)
    engines: Option<Vec<pdfedit::ocr::OcrEngine>>,
    /// ✨ AI sửa chữ OCR (WO-8e): mặc định tắt
    ai_fix: bool,
    /// người dùng đã đồng ý gửi nội dung trang ra nguồn AI ngoài máy (trong phiên này)
    ai_agreed: bool,
    /// đang hỏi đồng ý
    ai_confirm: bool,
}

impl Default for ConvertUi {
    fn default() -> Self {
        ConvertUi {
            open: false,
            opt: Options::default(),
            scope: Scope::All,
            range: String::new(),
            job: None,
            engines: None,
            ai_fix: false,
            ai_agreed: false,
            ai_confirm: false,
        }
    }
}

const DPI_PRESETS: [u32; 6] = [72, 96, 150, 200, 300, 600];

fn format_label(f: Format) -> &'static str {
    match f {
        Format::Docx => tr(
            "Word (.docx) — giữ bố cục, bảng, ảnh",
            "Word (.docx) — keeps layout, tables, images",
        ),
        Format::Xlsx => tr(
            "Excel (.xlsx) — bảng thành ô, số/ngày giữ kiểu",
            "Excel (.xlsx) — tables to cells, numbers/dates typed",
        ),
        Format::Txt => tr("Văn bản (.txt)", "Plain text (.txt)"),
        Format::Markdown => tr("Markdown (.md)", "Markdown (.md)"),
        Format::Png => tr("Ảnh PNG (mỗi trang một file)", "PNG images (one per page)"),
        Format::Jpeg => tr("Ảnh JPG (mỗi trang một file)", "JPG images (one per page)"),
    }
}

/// Gộp danh sách lỗi cho thanh trạng thái (tối đa 3 lỗi đầu).
fn errors_text(errors: &[String]) -> String {
    let mut s = errors
        .iter()
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if errors.len() > 3 {
        s.push_str(&format!(" (+{})", errors.len() - 3));
    }
    s
}

fn page_list(pages: &[usize]) -> String {
    let mut s = pages
        .iter()
        .take(10)
        .map(|p| (p + 1).to_string())
        .collect::<Vec<_>>()
        .join(", ");
    if pages.len() > 10 {
        s.push_str(", …");
    }
    s
}

impl App {
    /// Mở hộp thoại Chuyển đổi, chọn sẵn định dạng nếu có.
    pub(super) fn open_convert(&mut self, format: Option<Format>) {
        if let Some(f) = format
            && self.convert.job.is_none()
        {
            self.convert.opt.format = f;
        }
        self.convert.open = true;
    }

    pub(super) fn convert_window(&mut self, ctx: &egui::Context) {
        self.drive_convert(ctx);
        if !self.convert.open {
            return;
        }
        let n = cur_ref!(self).map(|(_, d)| d.ed.page_count()).unwrap_or(0);
        let cur_page = cur_ref!(self).map(|(t, _)| t.page).unwrap_or(0);
        let cur_size = cur_ref!(self)
            .and_then(|(t, d)| d.ed.geom(t.page).ok())
            .map(|g| (g.disp_w, g.disp_h));
        let mut open = self.convert.open;
        let mut start = false;
        let mut cancel = false;
        let mut open_ocr = false;
        let mut open_ai = false;
        let ai_on = self.settings.ai.enabled();
        let ai_desc = self.settings.ai.describe();
        let ai_remote = self.settings.ai.provider != pdfedit::ai::Provider::Local;
        egui::Window::new(tr("Chuyển đổi PDF", "Convert PDF"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(460.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                let c = &mut self.convert;
                let busy = c.job.is_some();
                ui.label(tr(
                    "Xuất chữ của tài liệu theo thứ tự đọc, hoặc xuất mỗi trang thành một ảnh. File PDF gốc không bị thay đổi; mọi xử lý chạy trên máy này.",
                    "Export the document text in reading order, or each page as an image. The original PDF is not changed; everything runs on this computer.",
                ));
                ui.separator();
                ui.add_enabled_ui(!busy, |ui| {
                    egui::Grid::new("convert_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.label(tr("Định dạng", "Format"));
                        ui.vertical(|ui| {
                            for f in Format::ALL {
                                ui.radio_value(&mut c.opt.format, f, format_label(f));
                            }
                        });
                        ui.end_row();
                        ui.label(tr("Trang", "Pages"));
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut c.scope, Scope::Current, format!("{} ({})", tr("Trang hiện tại", "Current page"), cur_page + 1));
                            ui.radio_value(&mut c.scope, Scope::All, format!("{} ({n})", tr("Tất cả", "All")));
                            ui.radio_value(&mut c.scope, Scope::Range, tr("Các trang:", "Pages:"));
                            ui.add_enabled(c.scope == Scope::Range, egui::TextEdit::singleline(&mut c.range).hint_text("1-3, 5").desired_width(70.0));
                        });
                        ui.end_row();
                        if c.opt.format.is_image() {
                            ui.label(tr("Độ phân giải", "Resolution"));
                            ui.horizontal(|ui| {
                                egui::ComboBox::from_id_salt("convert_dpi").selected_text(format!("{} DPI", c.opt.dpi)).show_ui(ui, |ui| {
                                    for d in DPI_PRESETS {
                                        ui.selectable_value(&mut c.opt.dpi, d, format!("{d} DPI"));
                                    }
                                });
                                ui.add(egui::DragValue::new(&mut c.opt.dpi).range(convert::MIN_DPI..=convert::MAX_DPI).suffix(" DPI"));
                            });
                            ui.end_row();
                            if c.opt.format == Format::Jpeg {
                                ui.label(tr("Chất lượng JPG", "JPG quality"));
                                ui.add(egui::Slider::new(&mut c.opt.jpeg_quality, 50..=100));
                                ui.end_row();
                            }
                        }
                    });
                    if c.opt.format.is_image() {
                        if let Some((w, h)) = cur_size {
                            let k = c.opt.dpi as f32 / 72.0;
                            ui.label(egui::RichText::new(format!("{}: {} × {} px", tr("Trang hiện tại", "Current page"), (w * k).round(), (h * k).round())).small().weak());
                        }
                        ui.label(egui::RichText::new(tr("Tên file: <tên tài liệu>_001.png… trong thư mục bạn chọn (file trùng tên sẽ bị ghi đè).", "File names: <document>_001.png… in the folder you pick (same-name files are overwritten).")).small().weak());
                    } else {
                        let f = c.opt.format;
                        if f == Format::Xlsx {
                            ui.checkbox(&mut c.opt.one_sheet, tr("Gộp tất cả trang vào một sheet (nối bảng kéo dài nhiều trang)", "Put all pages in one sheet (join tables spanning pages)"));
                        }
                        if f != Format::Docx && f != Format::Xlsx {
                            ui.checkbox(&mut c.opt.keep_line_breaks, tr("Giữ xuống dòng như trên trang (không nối dòng thành đoạn)", "Keep line breaks as on the page (don't reflow paragraphs)"));
                        }
                        let pb = match f {
                            Format::Txt => tr("Đánh dấu ngắt trang (ký tự form feed)", "Mark page breaks (form feed)"),
                            Format::Markdown => tr("Kẻ đường ngang giữa các trang (---)", "Horizontal rule between pages (---)"),
                            _ => tr("Mỗi trang PDF bắt đầu trang Word mới", "Start each PDF page on a new Word page"),
                        };
                        if f != Format::Xlsx {
                            ui.checkbox(&mut c.opt.page_breaks, pb);
                        }
                        ui.checkbox(&mut c.opt.tables, tr("Nhận dạng bảng", "Detect tables"));
                        ui.checkbox(&mut c.opt.drop_headers, tr("Bỏ số trang, đầu/chân trang lặp lại", "Drop page numbers and repeated headers/footers"));
                        ui.label(
                            egui::RichText::new(tr(
                                "Tự nhận dạng cột, đoạn văn, tiêu đề, danh sách, bảng và ảnh; giữ font, cỡ chữ, đậm/nghiêng, màu và căn lề.",
                                "Detects columns, paragraphs, headings, lists, tables and images; keeps fonts, sizes, bold/italic, colours and alignment.",
                            ))
                            .small()
                            .weak(),
                        );
                        if c.engines.is_none() {
                            c.engines = Some(pdfedit::ocr::detect());
                        }
                        match c.engines.as_ref().and_then(|e| e.first()) {
                            Some(e) => {
                                let label = format!("{} ({}, {})", tr("Nhận dạng chữ (OCR) cho trang scan", "Recognise text (OCR) on scanned pages"), e.name(), e.default_lang());
                                ui.checkbox(&mut c.opt.ocr, label);
                                ui.horizontal(|ui| {
                                    ui.add_enabled_ui(ai_on && c.opt.ocr, |ui| {
                                        let r = ui.checkbox(&mut c.ai_fix, tr("✨ AI sửa dấu, chữ nhận nhầm của trang scan", "✨ AI fixes accents and misread text on scanned pages")).on_hover_text(tr(
                                            "Mặc định tắt. AI soát từng dòng chữ OCR (kèm ảnh trang nếu nguồn AI đọc được ảnh). Dòng AI sửa khác quá nhiều so với chữ gốc thì giữ nguyên để tránh AI bịa chữ. Không bật thì mọi xử lý chạy trên máy.",
                                            "Off by default. The AI checks each OCR line (with the page image if supported). Lines changed too much are kept as recognised. When off, everything runs on this computer.",
                                        ));
                                        // nguồn AI ngoài máy: hỏi đồng ý trước khi bật
                                        if r.changed() && c.ai_fix && ai_remote && !c.ai_agreed {
                                            c.ai_fix = false;
                                            c.ai_confirm = true;
                                        }
                                    });
                                    if !ai_on && ui.small_button(tr("Cài đặt AI…", "AI settings…")).clicked() {
                                        open_ai = true;
                                    }
                                });
                                if c.ai_fix && ai_on && c.opt.ocr {
                                    let warn = if ai_remote { tr("⚠ Ảnh và chữ của trang scan sẽ rời khỏi máy, gửi tới:", "⚠ Scanned page images and text leave this computer, sent to:") } else { tr("Chạy trên máy:", "Runs on this computer:") };
                                    ui.label(egui::RichText::new(format!("{warn} {ai_desc}")).small().weak());
                                }
                                if !e.has_vietnamese() {
                                    ui.label(egui::RichText::new(tr("Bộ OCR chưa có tiếng Việt: chữ có dấu có thể sai. Cài Tesseract với gói “vie” để đọc tốt hơn.", "The OCR engine has no Vietnamese: accented text may be wrong. Install Tesseract with the “vie” pack for better results.")).small().weak());
                                }
                            }
                            None => {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(tr("Máy chưa có bộ OCR: trang scan chưa có lớp chữ sẽ để trống.", "No OCR engine found: scanned pages without a text layer stay empty.")).small().weak());
                                    if ui.small_button(tr("OCR…", "OCR…")).clicked() {
                                        open_ocr = true;
                                    }
                                });
                            }
                        }
                    }
                });
                ui.separator();
                match &c.job {
                    Some(j) => {
                        let total = j.pages.len().max(1);
                        ui.add(egui::ProgressBar::new(j.done as f32 / total as f32).text(format!("{} / {} {}", j.done.min(total), total, tr("trang", "pages"))).animate(true));
                        if ui.button(tr("■ Dừng", "■ Stop")).clicked() {
                            cancel = true;
                        }
                    }
                    None => {
                        ui.horizontal(|ui| {
                            let label = if c.opt.format.is_image() { tr("▶ Chọn thư mục và xuất", "▶ Choose folder and export") } else { tr("▶ Lưu thành…", "▶ Save as…") };
                            if ui.add_enabled(n > 0, egui::Button::new(label)).clicked() {
                                start = true;
                            }
                            ui.label(egui::RichText::new(tr("Có thể tiếp tục xem trong lúc chạy.", "You can keep working meanwhile.")).weak());
                        });
                    }
                }
            });
        if open_ai {
            self.ai.settings_open = true;
        }
        if self.convert.ai_confirm {
            let mut yes = false;
            let mut no = false;
            egui::Window::new(tr("Gửi nội dung trang tới AI?", "Send page content to the AI?"))
                .collapsible(false)
                .resizable(false)
                .pivot(egui::Align2::CENTER_CENTER)
                .default_pos(ctx.content_rect().center())
                .show(ctx, |ui| {
                    ui.label(format!(
                        "{}\n\n{ai_desc}\n\n{}",
                        tr(
                            "Khi bật, ảnh và chữ nhận dạng của các trang scan sẽ được gửi tới nguồn AI sau — nội dung trang rời khỏi máy:",
                            "When enabled, images and recognised text of scanned pages are sent to this AI provider — page content leaves this computer:"
                        ),
                        tr("Chỉ bật với tài liệu được phép chia sẻ. Trang có sẵn chữ (không phải scan) không bị gửi.", "Only enable for documents you may share. Pages that already have text (not scans) are not sent.")
                    ));
                    ui.horizontal(|ui| {
                        yes = ui.button(tr("Đồng ý, bật AI", "Agree, enable AI")).clicked();
                        no = ui.button(tr("Không", "No")).clicked();
                    });
                });
            if yes || no {
                self.convert.ai_confirm = false;
                self.convert.ai_agreed |= yes;
                self.convert.ai_fix = yes;
            }
        }
        if open_ocr {
            self.open_ocr(false);
        }
        if cancel && let Some(j) = &self.convert.job {
            j.cancel.store(true, Ordering::Relaxed);
        }
        if start {
            self.start_convert();
        }
        // đóng cửa sổ khi đang chạy thì việc vẫn chạy nền (như OCR); kết quả báo ở thanh trạng thái
        self.convert.open = open;
    }

    fn start_convert(&mut self) {
        let Some((n, cur_page, doc_id, src)) =
            cur_ref!(self).map(|(t, d)| (d.ed.page_count(), t.page, d.id, d.ed.path.clone()))
        else {
            return;
        };
        let c = &self.convert;
        let pages = match c.scope {
            Scope::Current => vec![cur_page],
            Scope::All => (0..n).collect(),
            Scope::Range => convert::parse_pages(&c.range, n),
        };
        if pages.is_empty() {
            self.status = tr("Chưa chọn trang để chuyển đổi.", "No pages selected.").into();
            return;
        }
        let mut opt = c.opt;
        opt.sheet_prefix = tr("Trang", "Page");
        opt.sheet_all = tr("Dữ liệu", "Data");
        let engine = c.engines.as_ref().and_then(|e| e.first()).cloned();
        opt.ocr &= engine.is_some() && !opt.format.is_image();
        let stem = src
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "PdfEdit".into());
        let dir0: Option<PathBuf> = src
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf());
        let out = if opt.format.is_image() {
            let mut dlg = rfd::FileDialog::new()
                .set_title(tr("Chọn thư mục lưu ảnh", "Choose a folder for the images"));
            if let Some(d) = &dir0 {
                dlg = dlg.set_directory(d);
            }
            let Some(dir) = dlg.pick_folder() else { return };
            Output::Dir { dir, base: stem }
        } else {
            let ext = opt.format.ext();
            let mut dlg = rfd::FileDialog::new()
                .add_filter(format_label(opt.format), &[ext])
                .set_file_name(format!("{stem}.{ext}"));
            if let Some(d) = &dir0 {
                dlg = dlg.set_directory(d);
            }
            let Some(mut p) = dlg.save_file() else { return };
            if p.extension().is_none() {
                p.set_extension(ext);
            }
            if src.as_deref().is_some_and(|s| convert::same_path(&p, s)) {
                self.status = tr(
                    "Không được ghi đè lên file PDF gốc: hãy chọn tên khác.",
                    "Cannot overwrite the original PDF: choose another name.",
                )
                .into();
                return;
            }
            Output::File(p)
        };
        let (tx, wrx) = channel::<RawPage>();
        let (wtx, rx) = channel::<Event>();
        let cancel = Arc::new(AtomicBool::new(false));
        let c2 = cancel.clone();
        let ai_cfg = (self.convert.ai_fix
            && opt.ocr
            && self.settings.ai.enabled()
            && (self.convert.ai_agreed
                || self.settings.ai.provider == pdfedit::ai::Provider::Local))
            .then(|| self.settings.ai.clone());
        std::thread::spawn(move || {
            let mut conv = match Converter::new(opt, out, src.as_deref()) {
                Ok(c) => c,
                Err(e) => {
                    let _ = wtx.send(Event::Done(Err(format!("{e:#}"))));
                    return;
                }
            };
            if opt.ocr
                && let Some(e) = engine
            {
                let lang = e.default_lang();
                conv.set_ocr(e, lang);
                if let Some(cfg) = ai_cfg {
                    conv.set_ai(cfg, c2.clone());
                }
            }
            while let Ok(raw) = wrx.recv() {
                if c2.load(Ordering::Relaxed) {
                    break;
                }
                let idx = raw.index;
                let r = conv.push(raw).map_err(|e| format!("{e:#}"));
                if wtx.send(Event::Page(idx, r)).is_err() {
                    return;
                }
            }
            let r = if c2.load(Ordering::Relaxed) {
                Err(String::new())
            } else {
                conv.finish().map_err(|e| format!("{e:#}"))
            };
            let _ = wtx.send(Event::Done(r));
        });
        self.convert.job = Some(ConvertJob {
            doc_id,
            pages,
            next: 0,
            inflight: 0,
            done: 0,
            tx: Some(tx),
            rx,
            cancel,
            errors: vec![],
            extract: opt.extract_options(),
            format: opt.format,
        });
        self.status = tr("Đang chuyển đổi…", "Converting…").into();
    }

    /// Mỗi khung hình: trích thô trang tiếp theo gửi cho luồng nền, nhận tiến độ, kết thúc việc.
    fn drive_convert(&mut self, ctx: &egui::Context) {
        let Some(job) = self.convert.job.as_mut() else {
            return;
        };
        let Some(doc) = self.docs.iter().find(|d| d.id == job.doc_id) else {
            job.cancel.store(true, Ordering::Relaxed);
            self.convert.job = None;
            self.status = tr(
                "Đã dừng chuyển đổi vì tài liệu đã đóng.",
                "Conversion stopped: the document was closed.",
            )
            .into();
            return;
        };
        let cancelled = job.cancel.load(Ordering::Relaxed);
        // render ảnh nặng: mỗi khung hình một trang để giao diện không khựng
        let mut budget = if job.extract.render_dpi.is_some()
            || job.extract.images
            || job.extract.ocr_dpi.is_some()
        {
            1
        } else {
            4
        };
        while !cancelled && budget > 0 && job.inflight < 2 && job.next < job.pages.len() {
            budget -= 1;
            let page = job.pages[job.next];
            job.next += 1;
            if page >= doc.ed.page_count() {
                job.done += 1;
                continue;
            }
            match convert::extract_page(&doc.ed, page, &job.extract) {
                Ok(raw) => {
                    if job.tx.as_ref().is_some_and(|tx| tx.send(raw).is_ok()) {
                        job.inflight += 1;
                    } else {
                        job.done += 1;
                    }
                }
                Err(e) => {
                    job.errors
                        .push(format!("{} {}: {e}", tr("trang", "page"), page + 1));
                    job.done += 1;
                }
            }
        }
        // hết trang hoặc đã dừng: đóng kênh để luồng nền ghi file / thoát
        if cancelled || job.next >= job.pages.len() {
            job.tx = None;
        }
        let mut finished: Option<Result<Summary, String>> = None;
        loop {
            match job.rx.try_recv() {
                Ok(Event::Page(p, r)) => {
                    job.inflight = job.inflight.saturating_sub(1);
                    job.done += 1;
                    if let Err(e) = r {
                        job.errors
                            .push(format!("{} {}: {e}", tr("trang", "page"), p + 1));
                    }
                }
                Ok(Event::Done(r)) => {
                    finished = Some(r);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = Some(Err(tr(
                        "Luồng chuyển đổi dừng đột ngột (xem crash.log)",
                        "Conversion thread stopped unexpectedly (see crash.log)",
                    )
                    .into()));
                    break;
                }
            }
        }
        let Some(result) = finished else {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        };
        let Some(job) = self.convert.job.take() else {
            return;
        };
        let what = if job.format.is_image() {
            tr("ảnh", "images")
        } else {
            job.format.ext()
        };
        self.status = match result {
            _ if cancelled => tr("Đã dừng chuyển đổi.", "Conversion stopped.").into(),
            Err(e) => format!("{}: {e}", tr("Chuyển đổi lỗi", "Conversion failed")),
            Ok(s) => {
                let target = match (job.format.is_image(), s.files.first()) {
                    (true, Some(f)) => f
                        .parent()
                        .map(|d| d.display().to_string())
                        .unwrap_or_default(),
                    (_, Some(f)) => f.display().to_string(),
                    _ => String::new(),
                };
                let mut msg = format!(
                    "{} {} {} → {} ({what}).",
                    tr("Đã chuyển", "Converted"),
                    s.pages,
                    tr("trang", "pages"),
                    target
                );
                if s.ai_fixed > 0 {
                    msg.push_str(&format!(
                        " {} {}.",
                        tr("AI đã sửa dòng:", "AI fixed lines:"),
                        s.ai_fixed
                    ));
                }
                if !s.ocr_pages.is_empty() {
                    msg.push_str(&format!(
                        " {} {}.",
                        tr("Đã OCR trang scan:", "OCR on scanned pages:"),
                        page_list(&s.ocr_pages)
                    ));
                }
                if !s.warnings.is_empty() {
                    msg.push_str(&format!(
                        " {}: {}",
                        tr("Cảnh báo", "Warnings"),
                        errors_text(&s.warnings)
                    ));
                }
                if !s.needs_ocr.is_empty() {
                    msg.push_str(&format!(
                        " {} {}.",
                        tr(
                            "Trang scan chưa có lớp chữ (hãy chạy OCR trước):",
                            "Scanned pages without a text layer (run OCR first):"
                        ),
                        page_list(&s.needs_ocr)
                    ));
                }
                if !job.errors.is_empty() {
                    msg.push_str(&format!(
                        " {}: {}",
                        tr("Lỗi", "Errors"),
                        errors_text(&job.errors)
                    ));
                } else {
                    self.convert.open = false;
                }
                msg
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_helpers_are_short() {
        let errs: Vec<String> = (1..=5).map(|i| format!("e{i}")).collect();
        assert_eq!(errors_text(&errs), "e1; e2; e3 (+2)");
        assert_eq!(page_list(&[0, 2]), "1, 3");
        assert!(page_list(&(0..20).collect::<Vec<_>>()).ends_with(", …"));
    }
}
