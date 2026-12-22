//! Hộp thoại Nhận dạng chữ (OCR): chọn bộ OCR, ngôn ngữ, trang; chạy nền từng trang và ghi lớp chữ.

use super::App;
use super::i18n::tr;
use eframe::egui::{self, Color32};
use image::RgbaImage;
use pdfedit::ocr::{self, OcrEngine, OcrResult};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Current,
    All,
    Range,
}

pub struct OcrJob {
    pub doc_id: u64,
    pages: Vec<usize>,
    next: usize,
    inflight: usize,
    pub done: usize,
    lines: usize,
    tx: Option<Sender<(usize, RgbaImage)>>,
    rx: Receiver<(usize, anyhow::Result<OcrResult>, AiNote)>,
    cancel: Arc<AtomicBool>,
    errors: Vec<String>,
    replace: bool,
    ai: bool,
    ai_fixed: usize,
    ai_errors: Vec<String>,
}

/// Kết quả bước AI sửa chữ của một trang: (số dòng đã sửa, lỗi AI nếu có).
type AiNote = (usize, Option<String>);

pub struct OcrUi {
    pub open: bool,
    engines: Option<Vec<OcrEngine>>,
    engine: usize,
    lang: String,
    scope: Scope,
    range: String,
    replace: bool,
    /// sửa dấu / chính tả bằng AI sau khi nhận dạng
    pub ai_fix: bool,
    pub job: Option<OcrJob>,
}

impl Default for OcrUi {
    fn default() -> Self {
        OcrUi {
            open: false,
            engines: None,
            engine: 0,
            lang: String::new(),
            scope: Scope::Current,
            range: String::new(),
            replace: true,
            ai_fix: false,
            job: None,
        }
    }
}

impl OcrUi {
    pub fn scope_current(&mut self) {
        self.scope = Scope::Current;
    }
}

/// "1-3, 5" -> [0, 1, 2, 4]
fn parse_range(s: &str, n: usize) -> Vec<usize> {
    let mut v = vec![];
    for part in s.split([',', ';']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (
                a.trim().parse::<usize>().ok(),
                b.trim().parse::<usize>().ok(),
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

impl App {
    /// Mở hộp thoại OCR (đặt phạm vi là trang hiện tại).
    pub(super) fn open_ocr(&mut self, current_page_only: bool) {
        self.ocr.open = true;
        if current_page_only {
            self.ocr.scope = Scope::Current;
        }
    }

    pub(super) fn ocr_window(&mut self, ctx: &egui::Context) {
        self.drive_ocr(ctx);
        if !self.ocr.open {
            return;
        }
        if self.ocr.engines.is_none() {
            let e = ocr::detect();
            self.ocr.lang = e.first().map(|e| e.default_lang()).unwrap_or_default();
            self.ocr.engines = Some(e);
        }
        let n = cur_ref!(self).map(|(_, d)| d.ed.page_count()).unwrap_or(0);
        let cur_page = cur_ref!(self).map(|(t, _)| t.page).unwrap_or(0);
        let mut open = self.ocr.open;
        let mut start = false;
        let mut cancel = false;
        let mut redetect = false;
        let mut open_ai = false;
        let ai_on = self.settings.ai.enabled();
        let ai_desc = self.settings.ai.describe();
        egui::Window::new(tr("🔍 Nhận dạng chữ (OCR)", "🔍 Text recognition (OCR)")).open(&mut open).collapsible(false).resizable(false).default_width(460.0).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            let o = &mut self.ocr;
            let engines = o.engines.clone().unwrap_or_default();
            ui.label(tr(
                "Nhận dạng chữ trên trang scan / ảnh và thêm lớp chữ ẩn đúng vị trí: tìm kiếm, chép chữ được, và sửa chữ trên ảnh bằng công cụ Sửa chữ (T).",
                "Recognise text on scanned / image pages and add a hidden text layer in place: text becomes searchable and copyable, and editable on the image with the Edit Text tool (T).",
            ));
            ui.separator();
            if engines.is_empty() {
                ui.colored_label(Color32::from_rgb(230, 160, 40), tr("Chưa tìm thấy bộ nhận dạng chữ trên máy.", "No OCR engine found on this computer."));
                ui.label(tr(
                    "Cách 1 – Tesseract (miễn phí, đọc tiếng Việt tốt): cài bản Windows của UB Mannheim, khi cài nhớ chọn thêm ngôn ngữ Vietnamese. Hoặc chép thư mục Tesseract-OCR (bản portable) vào cạnh PdfEdit.exe, đặt tên \"tesseract\".",
                    "Option 1 – Tesseract (free, good with Vietnamese): install the UB Mannheim Windows build and tick the Vietnamese language data. Or copy a portable Tesseract-OCR folder next to PdfEdit.exe, named \"tesseract\".",
                ));
                ui.hyperlink_to("github.com/UB-Mannheim/tesseract/wiki", "https://github.com/UB-Mannheim/tesseract/wiki");
                ui.label(tr(
                    "Cách 2 – OCR có sẵn của Windows 10/11: Settings → Time & language → Language & region → thêm Vietnamese (có mục Optical character recognition).",
                    "Option 2 – built-in Windows 10/11 OCR: Settings → Time & language → Language & region → add Vietnamese (with Optical character recognition).",
                ));
                if ui.button(tr("↻ Tìm lại", "↻ Detect again")).clicked() {
                    redetect = true;
                }
                return;
            }
            egui::Grid::new("ocr_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label(tr("Bộ nhận dạng", "Engine"));
                egui::ComboBox::from_id_salt("ocr_engine").selected_text(engines.get(o.engine).map(|e| e.name()).unwrap_or_default()).show_ui(ui, |ui| {
                    for (i, e) in engines.iter().enumerate() {
                        if ui.selectable_label(o.engine == i, e.name()).clicked() {
                            o.engine = i;
                            o.lang = e.default_lang();
                        }
                    }
                });
                ui.end_row();
                let e = &engines[o.engine.min(engines.len() - 1)];
                ui.label(tr("Ngôn ngữ", "Language"));
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("ocr_lang").selected_text(o.lang.clone()).show_ui(ui, |ui| {
                        let mut opts: Vec<String> = vec![e.default_lang()];
                        opts.extend(e.langs().iter().cloned());
                        opts.dedup();
                        for l in opts {
                            if ui.selectable_label(o.lang == l, &l).clicked() {
                                o.lang = l;
                            }
                        }
                    });
                    if matches!(e, OcrEngine::Tesseract { .. }) {
                        ui.add(egui::TextEdit::singleline(&mut o.lang).desired_width(90.0)).on_hover_text(tr("Có thể ghép: vie+eng", "Combine like: vie+eng"));
                    }
                });
                ui.end_row();
                ui.label(tr("Trang", "Pages"));
                ui.horizontal(|ui| {
                    ui.radio_value(&mut o.scope, Scope::Current, format!("{} ({})", tr("Trang hiện tại", "Current page"), cur_page + 1));
                    ui.radio_value(&mut o.scope, Scope::All, format!("{} ({n})", tr("Tất cả", "All")));
                    ui.radio_value(&mut o.scope, Scope::Range, tr("Các trang:", "Pages:"));
                    ui.add_enabled(o.scope == Scope::Range, egui::TextEdit::singleline(&mut o.range).hint_text("1-3, 5").desired_width(70.0));
                });
                ui.end_row();
            });
            ui.checkbox(&mut o.replace, tr("Thay lớp chữ OCR cũ (nếu trang đã nhận dạng trước đó)", "Replace an existing OCR text layer"));
            ui.horizontal(|ui| {
                ui.add_enabled_ui(ai_on, |ui| {
                    ui.checkbox(&mut o.ai_fix, egui::RichText::new(tr("✨ AI sửa dấu tiếng Việt, chính tả sau khi nhận dạng", "✨ AI fixes Vietnamese accents & spelling afterwards")))
                        .on_hover_text(tr(
                            "AI soát từng dòng chữ OCR (kèm ảnh trang nếu nguồn AI đọc được ảnh) và sửa dấu, chữ nhận nhầm. Dòng nào AI sửa khác quá nhiều so với chữ gốc thì giữ nguyên để tránh AI tự bịa chữ.",
                            "The AI checks every OCR line (with the page image if supported) and fixes accents and misread characters. Lines changed too much are kept as recognised.",
                        ));
                });
                if !ai_on && ui.small_button(tr("Cài đặt AI…", "AI settings…")).clicked() {
                    open_ai = true;
                }
            });
            if ai_on && o.ai_fix {
                ui.label(egui::RichText::new(&ai_desc).small().weak());
            }
            let e = &engines[o.engine.min(engines.len() - 1)];
            if !e.has_vietnamese() {
                ui.colored_label(
                    Color32::from_rgb(230, 160, 40),
                    tr("Bộ này chưa có tiếng Việt: chữ có dấu sẽ nhận sai. Xem hướng dẫn cài ngôn ngữ Vietnamese ở trên trang Tesseract / Windows.", "This engine has no Vietnamese data: accented text will be misread."),
                );
            }
            ui.separator();
            match &o.job {
                Some(j) => {
                    let total = j.pages.len().max(1);
                    ui.add(egui::ProgressBar::new(j.done as f32 / total as f32).text(format!("{} / {} {}", j.done, total, tr("trang", "pages"))).animate(true));
                    if ui.button(tr("■ Dừng", "■ Stop")).clicked() {
                        cancel = true;
                    }
                }
                None => {
                    ui.horizontal(|ui| {
                        if ui.add_enabled(n > 0, egui::Button::new(tr("▶ Nhận dạng", "▶ Recognise"))).clicked() {
                            start = true;
                        }
                        ui.label(egui::RichText::new(tr("Mỗi trang mất vài giây; có thể tiếp tục xem trong lúc chạy.", "A few seconds per page; you can keep working meanwhile.")).weak());
                    });
                }
            }
        });
        if redetect {
            self.ocr.engines = None;
        }
        if open_ai {
            self.ai.settings_open = true;
        }
        if cancel && let Some(j) = &self.ocr.job {
            j.cancel.store(true, Ordering::Relaxed);
        }
        if start {
            let pages = match self.ocr.scope {
                Scope::Current => vec![cur_page],
                Scope::All => (0..n).collect(),
                Scope::Range => parse_range(&self.ocr.range, n),
            };
            if pages.is_empty() {
                self.status = tr("Chưa chọn trang để nhận dạng.", "No pages selected.").into();
            } else {
                self.start_ocr(pages);
            }
        }
        self.ocr.open = open;
    }

    fn start_ocr(&mut self, pages: Vec<usize>) {
        let Some(engine) = self
            .ocr
            .engines
            .as_ref()
            .and_then(|e| e.get(self.ocr.engine).or(e.first()))
            .cloned()
        else {
            return;
        };
        let Some((_, doc)) = cur_ref!(self) else {
            return;
        };
        let doc_id = doc.id;
        let lang = self.ocr.lang.clone();
        let (tx, wrx) = channel::<(usize, RgbaImage)>();
        let (wtx, rx) = channel::<(usize, anyhow::Result<OcrResult>, AiNote)>();
        let cancel = Arc::new(AtomicBool::new(false));
        let c2 = cancel.clone();
        let ai_cfg =
            (self.ocr.ai_fix && self.settings.ai.enabled()).then(|| self.settings.ai.clone());
        let use_ai = ai_cfg.is_some();
        std::thread::spawn(move || {
            let mut ep: Option<pdfedit::ai::Endpoint> = None;
            let mut ai_dead: Option<String> = None;
            while let Ok((page, img)) = wrx.recv() {
                if c2.load(Ordering::Relaxed) {
                    break;
                }
                let mut r = ocr::recognize(&engine, &img, &lang);
                let mut note: AiNote = (0, None);
                if let (Some(cfg), Ok(res)) = (&ai_cfg, r.as_mut())
                    && !res.lines.is_empty()
                {
                    if let Some(e) = &ai_dead {
                        note.1 = Some(e.clone());
                    } else {
                        let vision = cfg.vision();
                        if ep.is_none() {
                            match cfg.endpoint(vision) {
                                Ok(e) => ep = Some(e),
                                Err(e) => {
                                    ai_dead = Some(format!("{e:#}"));
                                    note.1 = ai_dead.clone();
                                }
                            }
                        }
                        if let Some(e) = &ep {
                            let part = if e.vision {
                                pdfedit::ai::encode_image(
                                    &img,
                                    if cfg.provider == pdfedit::ai::Provider::Local {
                                        1280
                                    } else {
                                        2000
                                    },
                                )
                                .ok()
                            } else {
                                None
                            };
                            let c3 = c2.clone();
                            match pdfedit::ai::tasks::fix_ocr(e, res, part.as_ref(), &move || {
                                c3.load(Ordering::Relaxed)
                            }) {
                                Ok(n) => note.0 = n,
                                Err(err) => note.1 = Some(format!("{err:#}")),
                            }
                        }
                    }
                }
                if wtx.send((page, r, note)).is_err() {
                    break;
                }
            }
        });
        self.ocr.job = Some(OcrJob {
            doc_id,
            pages,
            next: 0,
            inflight: 0,
            done: 0,
            lines: 0,
            tx: Some(tx),
            rx,
            cancel,
            errors: vec![],
            replace: self.ocr.replace,
            ai: use_ai,
            ai_fixed: 0,
            ai_errors: vec![],
        });
        self.status = tr("Đang nhận dạng chữ…", "Recognising text…").into();
    }

    /// Mỗi khung hình: gửi ảnh trang tiếp theo cho luồng OCR, ghi kết quả đã xong vào tài liệu.
    fn drive_ocr(&mut self, ctx: &egui::Context) {
        let Some(job) = self.ocr.job.as_mut() else {
            return;
        };
        let Some(doc) = self.docs.iter_mut().find(|d| d.id == job.doc_id) else {
            self.ocr.job = None;
            return;
        };
        let cancelled = job.cancel.load(Ordering::Relaxed);
        // giữ luồng OCR luôn có việc: tối đa 2 trang chờ
        while !cancelled && job.inflight < 2 && job.next < job.pages.len() {
            let page = job.pages[job.next];
            job.next += 1;
            if page >= doc.ed.page_count() {
                job.done += 1;
                continue;
            }
            match doc.ed.ocr_image(page, 300.0) {
                Ok(img) => {
                    if let Some(tx) = &job.tx {
                        let _ = tx.send((page, img));
                        job.inflight += 1;
                    }
                }
                Err(e) => {
                    job.errors
                        .push(format!("{} {}: {e}", tr("trang", "page"), page + 1));
                    job.done += 1;
                }
            }
        }
        loop {
            let (page, r, note) = match job.rx.try_recv() {
                Ok(v) => v,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    // luồng OCR đã chết (panic hoặc thoát sớm): kết thúc việc, không để thanh tiến trình treo
                    if !cancelled && job.done < job.pages.len() {
                        job.errors.push(
                            tr(
                                "Luồng nhận dạng dừng đột ngột (xem crash.log)",
                                "Recognition thread stopped unexpectedly (see crash.log)",
                            )
                            .into(),
                        );
                        job.done = job.pages.len();
                    }
                    job.inflight = 0;
                    break;
                }
            };
            job.inflight = job.inflight.saturating_sub(1);
            job.done += 1;
            if cancelled {
                continue;
            }
            job.ai_fixed += note.0;
            if let Some(e) = note.1
                && !job.ai_errors.contains(&e)
            {
                job.ai_errors.push(e);
            }
            match r.and_then(|res| doc.ed.apply_ocr(page, &res, job.replace)) {
                Ok(n) => job.lines += n,
                Err(e) => job
                    .errors
                    .push(format!("{} {}: {e}", tr("trang", "page"), page + 1)),
            }
        }
        let finished = job.done >= job.pages.len() || (cancelled && job.inflight == 0);
        if finished {
            let Some(job) = self.ocr.job.take() else {
                return;
            };
            for p in &mut self.panes {
                for t in &mut p.tabs {
                    if t.doc == job.doc_id {
                        t.sel = None;
                        t.asel = None;
                    }
                }
            }
            self.status = if cancelled {
                tr("Đã dừng nhận dạng chữ.", "Text recognition stopped.").into()
            } else if !job.errors.is_empty() {
                format!(
                    "{}: {}",
                    tr("Nhận dạng chữ có lỗi", "Text recognition errors"),
                    job.errors.join("; ")
                )
            } else {
                let ai = if !job.ai {
                    String::new()
                } else if !job.ai_errors.is_empty() {
                    format!(
                        " {} {}",
                        tr("AI không sửa được:", "AI correction failed:"),
                        job.ai_errors.join("; ")
                    )
                } else {
                    format!(
                        " {} {} {}.",
                        tr("AI đã sửa", "AI corrected"),
                        job.ai_fixed,
                        tr("dòng", "lines")
                    )
                };
                format!(
                    "{} {} {}, {} {}.{ai} {}",
                    tr("Đã nhận dạng", "Recognised"),
                    job.pages.len(),
                    tr("trang", "pages"),
                    job.lines,
                    tr("dòng chữ", "text lines"),
                    tr(
                        "Dùng công cụ Sửa chữ (T) để sửa chữ trên ảnh.",
                        "Use the Edit Text tool (T) to edit the text on the image."
                    )
                )
            };
            if !cancelled && job.errors.is_empty() {
                self.ocr.open = false;
            }
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}
