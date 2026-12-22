//! Giao diện AI: Cài đặt AI (ngoại tuyến / Gemini / máy chủ khác), Trợ lý AI (tóm tắt, hỏi đáp, dịch),
//! và AI trong ô sửa chữ.

use super::App;
use super::i18n::tr;
use eframe::egui::{self, Color32, RichText};
use pdfedit::ai::local::{self, PackRequest, Progress};
use pdfedit::ai::tasks::{self, DocContext, DocTask, TextTask};
use pdfedit::ai::{self, AiConfig, ChatOpts, Msg, Provider};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

const ORANGE: Color32 = Color32::from_rgb(230, 140, 30);
const RED: Color32 = Color32::from_rgb(220, 70, 60);
const GREEN: Color32 = Color32::from_rgb(70, 170, 90);

/// Chạy việc ở luồng nền; nếu panic thì trả lỗi để giao diện nhận kết quả, không chờ mãi.
/// (Chi tiết panic đã được ghi vào crash.log bởi panic hook.)
fn guard_bg<T>(f: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| {
        Err(anyhow::anyhow!(
            "{}",
            tr(
                "Lỗi nội bộ ở luồng AI (xem crash.log).",
                "Internal error in the AI thread (see crash.log)."
            )
        ))
    })
}

enum Ev {
    Delta(String),
    Done(anyhow::Result<String>),
}

struct ChatJob {
    rx: Receiver<Ev>,
    cancel: Arc<AtomicBool>,
    started: Instant,
    got_first: bool,
}

struct Line {
    user: bool,
    text: String,
    error: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Page,
    Doc,
}

pub struct AiUi {
    pub settings_open: bool,
    pub panel_open: bool,
    dl: Option<Arc<Progress>>,
    dl_vision: bool,
    dl_msg: Option<(bool, String)>,
    test: Option<(Instant, Receiver<anyhow::Result<String>>)>,
    test_msg: Option<(bool, String)>,
    models: Option<Receiver<anyhow::Result<Vec<String>>>>,
    model_list: Vec<String>,
    show_key: bool,

    scope: Scope,
    lines: Vec<Line>,
    history: Vec<Msg>,
    /// (tài liệu, phạm vi, trang) của ngữ cảnh đang hỏi
    ctx_key: Option<(u64, bool, usize)>,
    input: String,
    job: Option<ChatJob>,
    focus_input: bool,
    /// việc AI cho ô sửa chữ: (số thứ tự ô sửa, kết quả)
    text_job: Option<(u64, Receiver<anyhow::Result<String>>)>,
    /// việc AI vừa chọn trong ô sửa chữ (chạy ở khung hình này)
    pub pending_text: Option<TextTask>,
    /// khung hình trước có đang mở Trợ lý AI / OCR có AI không (để nạp trước mô hình một lần)
    prev_want: bool,
}

impl Default for AiUi {
    fn default() -> Self {
        AiUi {
            settings_open: false,
            panel_open: false,
            dl: None,
            dl_vision: false,
            dl_msg: None,
            test: None,
            test_msg: None,
            models: None,
            model_list: vec![],
            show_key: false,
            scope: Scope::Page,
            lines: vec![],
            history: vec![],
            ctx_key: None,
            input: String::new(),
            job: None,
            focus_input: false,
            text_job: None,
            pending_text: None,
            prev_want: false,
        }
    }
}

fn gb(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.2} GB", n as f64 / (1u64 << 30) as f64)
    } else {
        format!("{:.0} MB", n as f64 / (1u64 << 20) as f64)
    }
}

fn text_task_label(t: TextTask) -> &'static str {
    match t {
        TextTask::Spelling => tr("Sửa chính tả, dấu", "Fix spelling"),
        TextTask::Rewrite => tr("Viết lại cho mượt", "Rewrite"),
        TextTask::Shorter => tr("Viết gọn hơn", "Make shorter"),
        TextTask::Formal => tr("Văn phong trang trọng", "Make formal"),
        TextTask::ToEnglish => tr("Dịch sang tiếng Anh", "Translate to English"),
        TextTask::ToVietnamese => tr("Dịch sang tiếng Việt", "Translate to Vietnamese"),
    }
}

/// Menu AI trong thanh của ô sửa chữ. Trả về việc được chọn.
pub fn text_menu(ui: &mut egui::Ui, busy: bool) -> Option<TextTask> {
    if busy {
        ui.add(egui::Spinner::new());
        ui.label(RichText::new(tr("AI đang viết…", "AI working…")).small());
        return None;
    }
    let mut pick = None;
    ui.menu_button(RichText::new("✨ AI").color(ORANGE), |ui| {
        for t in TextTask::ALL {
            if ui.button(text_task_label(t)).clicked() {
                pick = Some(t);
                ui.close();
            }
        }
    })
    .response
    .on_hover_text(tr(
        "Sửa chính tả, viết lại hoặc dịch đoạn chữ đang sửa bằng AI",
        "Fix, rewrite or translate the text being edited with AI",
    ));
    pick
}

impl App {
    /// Mở khung Trợ lý AI và đặt con trỏ vào ô hỏi.
    pub(super) fn ai_open_assistant(&mut self) {
        self.ai.panel_open = true;
        self.ai.focus_input = true;
    }

    /// Chạy một việc AI trên tài liệu (`whole`: cả tài liệu, ngược lại chỉ trang hiện tại).
    pub(super) fn ai_run_doc_task(&mut self, t: DocTask, whole: bool) {
        self.ai.panel_open = true;
        self.ai.scope = if whole { Scope::Doc } else { Scope::Page };
        self.ai_send(doc_task_question(t));
    }

    pub(super) fn ai_menu(&mut self, ui: &mut egui::Ui) {
        let has_doc = self.has_doc();
        if ui
            .button(tr(
                "💬 Trợ lý AI (hỏi, tóm tắt, dịch)...",
                "💬 AI assistant (ask, summarise, translate)...",
            ))
            .clicked()
        {
            self.ai_open_assistant();
            ui.close();
        }
        ui.separator();
        let acts = [
            (
                DocTask::Summary,
                true,
                tr("📝 Tóm tắt cả tài liệu", "📝 Summarise document"),
            ),
            (
                DocTask::KeyPoints,
                true,
                tr("📌 Liệt kê ý chính, số liệu", "📌 Key points & figures"),
            ),
            (
                DocTask::TranslateVi,
                false,
                tr(
                    "🌐 Dịch trang này sang tiếng Việt",
                    "🌐 Translate this page to Vietnamese",
                ),
            ),
            (
                DocTask::TranslateEn,
                false,
                tr(
                    "🌐 Dịch trang này sang tiếng Anh",
                    "🌐 Translate this page to English",
                ),
            ),
        ];
        for (t, whole, label) in acts {
            if ui.add_enabled(has_doc, egui::Button::new(label)).clicked() {
                self.ai_run_doc_task(t, whole);
                ui.close();
            }
        }
        if ui
            .add_enabled(
                has_doc,
                egui::Button::new(tr(
                    "🔍 OCR + AI sửa dấu tiếng Việt...",
                    "🔍 OCR + AI accent correction...",
                )),
            )
            .clicked()
        {
            self.ocr.ai_fix = true;
            self.open_ocr(false);
            ui.close();
        }
        ui.separator();
        if ui
            .button(tr("⚙ Cài đặt AI...", "⚙ AI settings..."))
            .clicked()
        {
            self.ai.settings_open = true;
            ui.close();
        }
        ui.label(RichText::new(self.settings.ai.describe()).small().weak());
    }

    pub(super) fn ai_windows(&mut self, ctx: &egui::Context) {
        if let Some(t) = self.ai.pending_text.take() {
            self.ai_text_task(t);
        }
        // mở Trợ lý AI hoặc OCR có AI: nạp trước mô hình ngoại tuyến ở luồng nền
        let want = self.ai.panel_open || (self.ocr.open && self.ocr.ai_fix);
        if want && !self.ai.prev_want {
            local::preload(&self.settings.ai);
        }
        self.ai.prev_want = want;
        self.drive_ai(ctx);
        self.ai_settings_window(ctx);
        self.ai_panel(ctx);
    }

    /// Mỗi khung hình: nhận kết quả các việc AI đang chạy.
    fn drive_ai(&mut self, ctx: &egui::Context) {
        let mut busy = false;
        if let Some(j) = self.ai.job.as_mut() {
            busy = true;
            loop {
                match j.rx.try_recv() {
                    Ok(Ev::Delta(d)) => {
                        j.got_first = true;
                        if let Some(l) = self.ai.lines.last_mut().filter(|l| !l.user) {
                            l.text.push_str(&d);
                        }
                    }
                    Ok(Ev::Done(r)) => {
                        match r {
                            Ok(full) => {
                                if let Some(l) = self.ai.lines.last_mut().filter(|l| !l.user) {
                                    l.text = full.clone();
                                    if full.is_empty() {
                                        l.text = tr("(AI không trả lời)", "(no answer)").into();
                                    }
                                }
                                self.ai.history.push(Msg::assistant(full));
                            }
                            Err(e) => {
                                // câu hỏi không được trả lời: bỏ khỏi lịch sử để hỏi lại được
                                self.ai.history.pop();
                                if self.ai.history.is_empty() {
                                    self.ai.ctx_key = None;
                                }
                                if let Some(l) = self.ai.lines.last_mut().filter(|l| !l.user) {
                                    l.text = format!("{e:#}");
                                    l.error = true;
                                }
                            }
                        }
                        self.ai.job = None;
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.ai.job = None;
                        break;
                    }
                }
            }
        }
        if let Some((serial, rx)) = &self.ai.text_job {
            busy = true;
            if let Ok(r) = rx.try_recv() {
                let serial = *serial;
                self.ai.text_job = None;
                if let Some(st) = self.text_edit.as_mut().filter(|s| s.serial() == serial) {
                    st.ai_busy = false;
                    match r {
                        Ok(t) if !t.trim().is_empty() => {
                            st.buf = if st.para.is_some() {
                                t
                            } else {
                                t.split_whitespace().collect::<Vec<_>>().join(" ")
                            };
                            self.status = tr("AI đã viết lại chữ. Kiểm tra rồi bấm ✔ (Enter) để áp dụng, hoặc ✖ (Esc) để giữ chữ cũ.", "AI rewrote the text. Check it, then press ✔ (Enter) to apply, or ✖ (Esc) to keep the old text.").into();
                        }
                        Ok(_) => {
                            self.status = tr("AI không trả về chữ.", "AI returned no text.").into()
                        }
                        Err(e) => self.status = format!("AI: {e:#}"),
                    }
                }
            }
        }
        if self.ai.test.is_some() || self.ai.models.is_some() || self.ai.dl.is_some() {
            busy = true;
        }
        if busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
    }

    /// Chạy một việc AI trên đoạn chữ của ô sửa chữ.
    fn ai_text_task(&mut self, task: TextTask) {
        let Some(st) = self.text_edit.as_mut() else {
            return;
        };
        if st.buf.trim().is_empty() {
            self.status = tr("Ô sửa chưa có chữ.", "The edit box is empty.").into();
            return;
        }
        if !self.settings.ai.enabled() {
            self.ai.settings_open = true;
            self.status = tr(
                "Chưa bật AI: chọn nguồn AI trong Cài đặt AI.",
                "AI is not set up: choose an AI source in AI settings.",
            )
            .into();
            return;
        }
        st.ai_busy = true;
        let text = st.buf.clone();
        let serial = st.serial();
        let cfg = self.settings.ai.clone();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = guard_bg(|| {
                cfg.endpoint(false)
                    .and_then(|ep| tasks::transform_text(&ep, task, &text))
            });
            let _ = tx.send(r);
        });
        self.ai.text_job = Some((serial, rx));
        self.status = format!("AI: {}…", text_task_label(task));
    }

    /// Nội dung tài liệu đang mở để gửi cho AI.
    fn ai_doc_context(&self, scope: Scope) -> Option<(u64, usize, DocContext)> {
        let (tab, doc) = cur_ref!(self)?;
        let cfg = &self.settings.ai;
        let ed = &doc.ed;
        let n = ed.page_count();
        let pages: Vec<usize> = match scope {
            Scope::Page => vec![tab.page.min(n.saturating_sub(1))],
            Scope::Doc => (0..n).collect(),
        };
        let limit = cfg.max_input_chars();
        let vision = cfg.vision();
        let max_images = match cfg.provider {
            Provider::Local => 1,
            _ => 20,
        };
        let mut total = 0;
        let mut ctx = DocContext {
            name: doc.title().trim_end_matches('*').to_string(),
            pages: vec![],
            images: vec![],
            truncated: false,
        };
        for p in pages {
            if total >= limit {
                ctx.truncated = true;
                break;
            }
            let mut t = ed.page_text(p);
            let squashed = t.split_whitespace().count();
            if squashed < 3 && ed.page_is_scan(p) {
                if vision && ctx.images.len() < max_images {
                    let dpi = if cfg.provider == Provider::Local {
                        110.0
                    } else {
                        150.0
                    };
                    if let Ok(img) = ed.ocr_image(p, dpi)
                        && let Ok(part) = ai::encode_image(
                            &img,
                            if cfg.provider == Provider::Local {
                                1280
                            } else {
                                2000
                            },
                        )
                    {
                        ctx.images.push((p + 1, part));
                    }
                }
                continue;
            }
            if total + t.len() > limit {
                let keep = limit.saturating_sub(total);
                let mut cut = keep.min(t.len());
                while !t.is_char_boundary(cut) {
                    cut -= 1;
                }
                t.truncate(cut);
                ctx.truncated = true;
            }
            total += t.len();
            ctx.pages.push((p + 1, t));
        }
        Some((doc.id, tab.page, ctx))
    }

    /// Gửi câu hỏi cho trợ lý (kèm nội dung tài liệu nếu là câu đầu của ngữ cảnh mới).
    pub(super) fn ai_send(&mut self, question: String) {
        let question = question.trim().to_string();
        if question.is_empty() || self.ai.job.is_some() {
            return;
        }
        if !self.settings.ai.enabled() {
            self.ai.settings_open = true;
            self.ai.lines.push(Line { user: false, text: tr("Chưa bật AI. Chọn nguồn AI (ngoại tuyến hoặc Gemini) trong Cài đặt AI rồi hỏi lại.", "AI is not set up. Choose an AI source (offline or Gemini) in AI settings, then ask again.").into(), error: true });
            return;
        }
        let scope = self.ai.scope;
        let key = cur_ref!(self).map(|(t, d)| {
            (
                d.id,
                scope == Scope::Doc,
                if scope == Scope::Doc { 0 } else { t.page },
            )
        });
        if key != self.ai.ctx_key || self.ai.history.is_empty() {
            self.ai.history.clear();
            self.ai.ctx_key = None;
            match self.ai_doc_context(scope) {
                Some((_, _, c)) if !c.is_empty() => {
                    let what = match scope {
                        Scope::Page => format!(
                            "{} {}",
                            tr("trang", "page"),
                            c.pages
                                .first()
                                .map(|p| p.0)
                                .or(c.images.first().map(|p| p.0))
                                .unwrap_or(1)
                        ),
                        Scope::Doc => format!(
                            "{} {} {}",
                            c.pages.len() + c.images.len(),
                            tr("trang", "pages"),
                            if c.truncated {
                                tr("(đã lược bớt phần cuối)", "(end truncated)")
                            } else {
                                ""
                            }
                        ),
                    };
                    if !self.ai.lines.is_empty() {
                        self.ai.lines.push(Line {
                            user: false,
                            text: format!("— {} {what} —", tr("Ngữ cảnh mới:", "New context:")),
                            error: false,
                        });
                    }
                    self.ai.history.push(Msg::system(tasks::ASSISTANT_SYSTEM));
                    self.ai.history.push(tasks::first_message(&c, &question));
                    self.ai.ctx_key = key;
                }
                Some(_) => {
                    let msg = if self.settings.ai.vision() {
                        tr(
                            "Không lấy được nội dung trang.",
                            "Could not read the page content.",
                        )
                    } else {
                        tr(
                            "Trang này là ảnh scan chưa có chữ. Hãy chạy OCR (Công cụ → Nhận dạng chữ) trước, hoặc dùng Gemini / tải thêm phần đọc ảnh cho AI ngoại tuyến để AI đọc thẳng ảnh.",
                            "This page is a scan without text. Run OCR first, or use Gemini / download the image reader for offline AI so it can read the image directly.",
                        )
                    };
                    self.ai.lines.push(Line {
                        user: true,
                        text: question,
                        error: false,
                    });
                    self.ai.lines.push(Line {
                        user: false,
                        text: msg.into(),
                        error: true,
                    });
                    return;
                }
                None => {
                    // không có tài liệu: hỏi tự do
                    self.ai.history.push(Msg::system(tasks::ASSISTANT_SYSTEM));
                    self.ai.history.push(Msg::user(question.clone()));
                }
            }
        } else {
            self.ai.history.push(Msg::user(question.clone()));
        }
        self.ai.lines.push(Line {
            user: true,
            text: question,
            error: false,
        });
        self.ai.lines.push(Line {
            user: false,
            text: String::new(),
            error: false,
        });
        let cfg = self.settings.ai.clone();
        let msgs = self.ai.history.clone();
        let want_vision = msgs
            .iter()
            .any(|m| m.parts.iter().any(|p| matches!(p, ai::Part::Image { .. })));
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let c2 = cancel.clone();
        std::thread::spawn(move || {
            let r = guard_bg(|| {
                cfg.endpoint(want_vision).and_then(|ep| {
                    ai::chat(&ep, &msgs, &ChatOpts::default(), &mut |d| {
                        let _ = tx.send(Ev::Delta(d.to_string()));
                        !c2.load(Ordering::Relaxed)
                    })
                })
            });
            let _ = tx.send(Ev::Done(r));
        });
        self.ai.job = Some(ChatJob {
            rx,
            cancel,
            started: Instant::now(),
            got_first: false,
        });
    }

    fn ai_panel(&mut self, ctx: &egui::Context) {
        if !self.ai.panel_open {
            return;
        }
        let mut open = true;
        let mut send: Option<String> = None;
        let mut new_chat = false;
        let mut stop = false;
        let mut open_settings = false;
        let cur_page = cur_ref!(self).map(|(t, _)| t.page + 1).unwrap_or(1);
        let n = cur_ref!(self).map(|(_, d)| d.ed.page_count()).unwrap_or(0);
        let enabled = self.settings.ai.enabled();
        let describe = self.settings.ai.describe();
        let local_starting = self.settings.ai.provider == Provider::Local && !local::is_running();
        let preloading = self.settings.ai.provider == Provider::Local
            && local::is_starting()
            && self.ai.job.is_none();
        if preloading {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        egui::Window::new(tr("💬 Trợ lý AI", "💬 AI assistant"))
            .open(&mut open)
            .default_size([460.0, 560.0])
            .min_width(340.0)
            .resizable(true)
            .collapsible(true)
            .default_pos(ctx.content_rect().right_top() + egui::vec2(-480.0, 70.0))
            .show(ctx, |ui| {
                let a = &mut self.ai;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&describe).small().color(if enabled { GREEN } else { ORANGE }));
                    if preloading {
                        ui.add(egui::Spinner::new().size(10.0));
                        ui.label(RichText::new(tr("đang nạp mô hình…", "loading model…")).small().weak());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("⚙").on_hover_text(tr("Cài đặt AI", "AI settings")).clicked() {
                            open_settings = true;
                        }
                        if ui.small_button(tr("🗑 Mới", "🗑 New")).on_hover_text(tr("Bắt đầu cuộc hội thoại mới", "Start a new conversation")).clicked() {
                            new_chat = true;
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.label(tr("Hỏi về:", "About:"));
                    ui.radio_value(&mut a.scope, Scope::Page, format!("{} {cur_page}", tr("Trang", "Page")));
                    ui.radio_value(&mut a.scope, Scope::Doc, format!("{} ({n} {})", tr("Cả tài liệu", "Whole document"), tr("trang", "pages")));
                });
                ui.horizontal_wrapped(|ui| {
                    let busy = a.job.is_some();
                    for (t, label) in [
                        (DocTask::Summary, tr("📝 Tóm tắt", "📝 Summarise")),
                        (DocTask::KeyPoints, tr("📌 Ý chính", "📌 Key points")),
                        (DocTask::TranslateVi, tr("🌐 Dịch → Việt", "🌐 → Vietnamese")),
                        (DocTask::TranslateEn, tr("🌐 Dịch → Anh", "🌐 → English")),
                    ] {
                        if ui.add_enabled(!busy && n > 0, egui::Button::new(label).small()).clicked() {
                            send = Some(doc_task_question(t));
                        }
                    }
                });
                ui.separator();
                let input_h = 64.0;
                let width = ui.available_width();
                egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).max_height((ui.available_height() - input_h).max(80.0)).show(ui, |ui| {
                    ui.set_max_width(width);
                    let inner = ui.available_width().min(width);
                    if a.lines.is_empty() {
                        ui.label(RichText::new(tr(
                            "Hỏi bất cứ điều gì về trang hoặc tài liệu đang mở: tóm tắt, tìm số liệu, giải thích điều khoản, dịch… AI đọc chữ của tài liệu (và ảnh trang scan nếu nguồn AI đọc được ảnh).",
                            "Ask anything about the open page or document: summaries, figures, clauses, translation… The AI reads the document text (and scanned page images if the AI source supports images).",
                        )).weak());
                    }
                    let last = a.lines.len().saturating_sub(1);
                    for (i, l) in a.lines.iter().enumerate() {
                        if l.user {
                            ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                                egui::Frame::new().fill(ui.visuals().selection.bg_fill.gamma_multiply(0.35)).corner_radius(6).inner_margin(6).show(ui, |ui| {
                                    ui.set_max_width(inner * 0.85);
                                    ui.add(egui::Label::new(&l.text).wrap());
                                });
                            });
                        } else if l.text.starts_with("— ") {
                            ui.vertical_centered(|ui| ui.label(RichText::new(&l.text).small().weak()));
                        } else {
                            egui::Frame::new().fill(ui.visuals().faint_bg_color).corner_radius(6).inner_margin(6).show(ui, |ui| {
                                ui.set_width((inner - 14.0).max(50.0));
                                if l.text.is_empty() && i == last {
                                    if let Some(j) = &a.job {
                                        ui.horizontal(|ui| {
                                            ui.add(egui::Spinner::new());
                                            let secs = j.started.elapsed().as_secs();
                                            ui.label(RichText::new(if local_starting && !j.got_first {
                                                format!("{} {secs}s", tr("Đang nạp mô hình AI ngoại tuyến (10–60 giây)…", "Loading the offline AI model (10–60 s)…"))
                                            } else {
                                                format!("{} {secs}s", tr("Đang đọc tài liệu…", "Reading the document…"))
                                            }).weak());
                                        });
                                    }
                                } else if l.error {
                                    ui.add(egui::Label::new(RichText::new(&l.text).color(RED)).wrap());
                                } else {
                                    ui.add(egui::Label::new(&l.text).selectable(true).wrap());
                                    if !(a.job.is_some() && i == last)
                                        && ui.small_button(tr("📋 Chép", "📋 Copy")).clicked() {
                                            ui.ctx().copy_text(l.text.clone());
                                        }
                                }
                            });
                        }
                        ui.add_space(4.0);
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    let busy = a.job.is_some();
                    let w = (ui.available_width() - 96.0).max(120.0);
                    let r = ui.add_enabled(!busy, egui::TextEdit::multiline(&mut a.input).desired_rows(2).desired_width(w).hint_text(tr("Hỏi về tài liệu… (Enter để gửi)", "Ask about the document… (Enter to send)")));
                    if a.focus_input {
                        r.request_focus();
                        a.focus_input = false;
                    }
                    let enter = r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
                    if busy {
                        if ui.button(tr("■ Dừng", "■ Stop")).clicked() {
                            stop = true;
                        }
                    } else if ui.button(tr("Gửi ➤", "Send ➤")).clicked() || enter {
                        let q = a.input.trim().to_string();
                        if !q.is_empty() {
                            send = Some(q);
                            a.input.clear();
                            a.focus_input = true;
                        } else {
                            a.input.clear();
                        }
                    }
                });
            });
        if stop && let Some(j) = &self.ai.job {
            j.cancel.store(true, Ordering::Relaxed);
        }
        if new_chat {
            if let Some(j) = self.ai.job.take() {
                j.cancel.store(true, Ordering::Relaxed);
            }
            self.ai.lines.clear();
            self.ai.history.clear();
            self.ai.ctx_key = None;
        }
        if open_settings {
            self.ai.settings_open = true;
        }
        if let Some(q) = send {
            self.ai_send(q);
        }
        if !open && let Some(j) = self.ai.job.take() {
            j.cancel.store(true, Ordering::Relaxed);
        }
        self.ai.panel_open = open;
    }

    fn ai_settings_window(&mut self, ctx: &egui::Context) {
        if !self.ai.settings_open {
            return;
        }
        // kết quả tải gói / thử kết nối / danh sách mô hình
        if let Some(p) = &self.ai.dl
            && p.finished.load(Ordering::Relaxed)
        {
            self.ai.dl_msg = Some(
                match p.error.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    Some(e) => (false, e),
                    None => (
                        true,
                        tr(
                            "Đã tải xong gói AI ngoại tuyến.",
                            "Offline AI pack downloaded.",
                        )
                        .into(),
                    ),
                },
            );
            self.ai.dl = None;
            if self.settings.ai.provider == Provider::Off {
                self.settings.ai.provider = Provider::Local;
            }
            local::reset_gpu_failed();
        }
        if let Some((t0, rx)) = &self.ai.test
            && let Ok(r) = rx.try_recv()
        {
            let secs = t0.elapsed().as_secs_f32();
            self.ai.test_msg = Some(match r {
                Ok(a) => (
                    true,
                    format!(
                        "{} ({secs:.1}s): {}",
                        tr("Kết nối tốt", "Connected"),
                        a.chars().take(120).collect::<String>()
                    ),
                ),
                Err(e) => (false, format!("{e:#}")),
            });
            self.ai.test = None;
        }
        if let Some(rx) = &self.ai.models
            && let Ok(r) = rx.try_recv()
        {
            match r {
                Ok(v) => {
                    self.ai.model_list = v;
                    self.ai.test_msg = Some((
                        true,
                        format!(
                            "{} {} {}",
                            tr("Có", "Found"),
                            self.ai.model_list.len(),
                            tr("mô hình.", "models.")
                        ),
                    ));
                }
                Err(e) => self.ai.test_msg = Some((false, format!("{e:#}"))),
            }
            self.ai.models = None;
        }

        let before = self.settings.ai.clone();
        let mut open = true;
        let mut start_dl: Option<PackRequest> = None;
        let mut cancel_dl = false;
        let mut test = false;
        let mut fetch_models = false;
        let mut remove = false;
        egui::Window::new(tr("⚙ Cài đặt AI", "⚙ AI settings"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                let a = &mut self.ai;
                let c = &mut self.settings.ai;
                ui.label(tr(
                    "AI giúp sửa dấu tiếng Việt sau khi OCR, tóm tắt, hỏi đáp, dịch tài liệu, và viết lại chữ trong ô sửa chữ.",
                    "AI fixes Vietnamese accents after OCR, summarises, answers questions, translates, and rewrites text in the edit box.",
                ));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr("Nguồn AI:", "AI source:")).strong());
                    ui.radio_value(&mut c.provider, Provider::Off, tr("Tắt", "Off"));
                    ui.radio_value(&mut c.provider, Provider::Local, tr("🖥 Ngoại tuyến", "🖥 Offline"));
                    ui.radio_value(&mut c.provider, Provider::Gemini, "✦ Gemini");
                    ui.radio_value(&mut c.provider, Provider::Custom, tr("Máy chủ khác", "Other server"));
                });
                ui.separator();
                match c.provider {
                    Provider::Off => {
                        ui.label(RichText::new(tr("Chọn một nguồn AI ở trên để dùng các tính năng AI.", "Pick an AI source above to use AI features.")).weak());
                    }
                    Provider::Local => local_section(ui, a, c, &mut start_dl, &mut cancel_dl, &mut remove),
                    Provider::Gemini => {
                        ui.label(tr(
                            "Dùng mô hình Gemini của Google qua Internet: đọc ảnh scan, bảng biểu và tài liệu dài rất tốt. Cần API key (miễn phí ở Google AI Studio).",
                            "Use Google's Gemini models over the Internet: very good with scans, tables and long documents. Needs an API key (free at Google AI Studio).",
                        ));
                        ui.hyperlink_to(tr("🔑 Lấy API key miễn phí: aistudio.google.com/apikey", "🔑 Get a free API key: aistudio.google.com/apikey"), "https://aistudio.google.com/apikey");
                        egui::Grid::new("gem_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                            ui.label("API key");
                            ui.horizontal(|ui| {
                                ui.add(egui::TextEdit::singleline(&mut c.gemini_key).password(!a.show_key).desired_width(300.0).hint_text("AIza…"));
                                if ui.small_button(if a.show_key { "🙈" } else { "👁" }).clicked() {
                                    a.show_key = !a.show_key;
                                }
                            });
                            ui.end_row();
                            ui.label(tr("Mô hình", "Model"));
                            model_picker(ui, "gem_model", &mut c.gemini_model, &a.model_list, &mut fetch_models, a.models.is_some());
                            ui.end_row();
                        });
                        ui.label(RichText::new(tr(
                            "Lưu ý: nội dung tài liệu được gửi lên máy chủ Google. Với key miễn phí, Google có thể dùng dữ liệu để cải thiện sản phẩm — tài liệu mật nên dùng AI ngoại tuyến hoặc key trả phí. API key được lưu trong settings.json của PdfEdit.",
                            "Note: document content is sent to Google. With a free key Google may use the data to improve its products — use offline AI or a paid key for confidential files. The API key is stored in PdfEdit's settings.json.",
                        )).small().color(ORANGE));
                    }
                    Provider::Custom => {
                        ui.label(tr(
                            "Máy chủ bất kỳ theo chuẩn OpenAI: Ollama (http://localhost:11434/v1), LM Studio (http://localhost:1234/v1), llama-server, OpenAI, OpenRouter…",
                            "Any OpenAI-compatible server: Ollama (http://localhost:11434/v1), LM Studio (http://localhost:1234/v1), llama-server, OpenAI, OpenRouter…",
                        ));
                        egui::Grid::new("custom_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                            ui.label(tr("Địa chỉ", "URL"));
                            ui.add(egui::TextEdit::singleline(&mut c.custom_url).desired_width(330.0));
                            ui.end_row();
                            ui.label(tr("API key", "API key"));
                            ui.add(egui::TextEdit::singleline(&mut c.custom_key).password(true).desired_width(330.0).hint_text(tr("(nếu cần)", "(if needed)")));
                            ui.end_row();
                            ui.label(tr("Mô hình", "Model"));
                            model_picker(ui, "custom_model", &mut c.custom_model, &a.model_list, &mut fetch_models, a.models.is_some());
                            ui.end_row();
                            ui.label("");
                            ui.checkbox(&mut c.custom_vision, tr("Mô hình đọc được ảnh (gửi kèm ảnh trang scan)", "Model accepts images (send scanned page images)"));
                            ui.end_row();
                        });
                    }
                }
                if c.provider != Provider::Off {
                    ui.separator();
                    ui.horizontal(|ui| {
                        let can = c.enabled() && a.test.is_none() && a.dl.is_none();
                        if ui.add_enabled(can, egui::Button::new(tr("▶ Thử kết nối", "▶ Test connection"))).clicked() {
                            test = true;
                        }
                        if a.test.is_some() {
                            ui.add(egui::Spinner::new());
                            ui.label(RichText::new(if c.provider == Provider::Local { tr("Đang khởi động và hỏi thử…", "Starting and asking…") } else { tr("Đang hỏi thử…", "Asking…") }).weak());
                        }
                    });
                    if let Some((ok, m)) = &a.test_msg {
                        ui.colored_label(if *ok { GREEN } else { RED }, m);
                    }
                }
            });
        if test {
            let cfg = self.settings.ai.clone();
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let r = guard_bg(|| {
                    cfg.endpoint(false).and_then(|ep| {
                        ai::ask(
                            &ep,
                            &[Msg::user(
                                "Trả lời đúng một câu ngắn bằng tiếng Việt: Xin chào, bạn là ai?",
                            )],
                            &ChatOpts {
                                temperature: 0.2,
                                max_tokens: Some(60),
                            },
                        )
                    })
                });
                let _ = tx.send(r);
            });
            self.ai.test = Some((Instant::now(), rx));
            self.ai.test_msg = None;
        }
        if fetch_models {
            let mut cfg = self.settings.ai.clone();
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                if cfg.provider == Provider::Gemini && cfg.gemini_model.is_empty() {
                    cfg.gemini_model = ai::GEMINI_DEFAULT_MODEL.into();
                }
                let gem = cfg.provider == Provider::Gemini;
                let r = guard_bg(|| {
                    cfg.endpoint(false)
                        .and_then(|ep| ai::list_models(&ep))
                        .map(|v| {
                            if gem {
                                v.into_iter()
                                    .filter(|m| {
                                        m.contains("gemini")
                                            && !m.contains("embedding")
                                            && !m.contains("tts")
                                            && !m.contains("image")
                                    })
                                    .collect()
                            } else {
                                v
                            }
                        })
                });
                let _ = tx.send(r);
            });
            self.ai.models = Some(rx);
        }
        if let Some(req) = start_dl {
            let p = Arc::new(Progress::default());
            let p2 = p.clone();
            std::thread::spawn(move || local::download_pack(p2, req));
            self.ai.dl = Some(p);
            self.ai.dl_msg = None;
        }
        if cancel_dl && let Some(p) = &self.ai.dl {
            p.cancel.store(true, Ordering::Relaxed);
        }
        if remove {
            self.ai.dl_msg = Some(match local::remove_pack() {
                Ok(()) => (
                    true,
                    tr("Đã xoá gói AI ngoại tuyến.", "Offline AI pack removed.").into(),
                ),
                Err(e) => (false, format!("{e:#}")),
            });
        }
        if self.settings.ai.provider != before.provider {
            self.ai.model_list.clear();
            self.ai.test_msg = None;
            if before.provider == Provider::Local {
                local::shutdown();
            }
        }
        if self.settings.ai.use_gpu != before.use_gpu {
            local::reset_gpu_failed();
        }
        if self.settings.ai != before {
            self.settings.save();
        }
        self.ai.settings_open = open;
    }
}

fn doc_task_question(t: DocTask) -> String {
    t.prompt().to_string()
}

fn model_picker(
    ui: &mut egui::Ui,
    id: &str,
    model: &mut String,
    list: &[String],
    fetch: &mut bool,
    fetching: bool,
) {
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(model)
                .desired_width(220.0)
                .hint_text(tr("(mặc định)", "(default)")),
        );
        if !list.is_empty() {
            egui::ComboBox::from_id_salt(id)
                .selected_text("▾")
                .width(30.0)
                .show_ui(ui, |ui| {
                    for m in list {
                        if ui.selectable_label(model == m, m).clicked() {
                            *model = m.clone();
                        }
                    }
                });
        }
        if fetching {
            ui.add(egui::Spinner::new());
        } else if ui
            .small_button(tr("↻ Danh sách", "↻ List"))
            .on_hover_text(tr(
                "Lấy danh sách mô hình từ máy chủ",
                "Fetch the model list from the server",
            ))
            .clicked()
        {
            *fetch = true;
        }
    });
}

fn local_section(
    ui: &mut egui::Ui,
    a: &mut AiUi,
    c: &mut AiConfig,
    start: &mut Option<PackRequest>,
    cancel: &mut bool,
    remove: &mut bool,
) {
    ui.label(tr(
        "Chạy AI ngay trên máy, không cần Internet, tài liệu không rời khỏi máy. Dùng llama-server (llama.cpp) với mô hình Qwen3.5-2B (~1,3 GB), chạy được trên máy văn phòng RAM 8 GB; có card đồ hoạ thì nhanh hơn.",
        "Runs AI on this computer, no Internet needed, documents never leave the machine. Uses llama-server (llama.cpp) with the Qwen3.5-2B model (~1.3 GB); runs on an 8 GB office PC, faster with a graphics card.",
    ));
    let server = local::server_exe();
    let model = local::model_path(c);
    let mmproj = local::mmproj_path(c);
    let ok = |b: bool| {
        if b {
            RichText::new("✔").color(GREEN)
        } else {
            RichText::new("✖").color(RED)
        }
    };
    egui::Grid::new("local_grid")
        .num_columns(2)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            ui.label(ok(server.is_some()));
            ui.label(match &server {
                Some(p) => {
                    let v = p
                        .ancestors()
                        .find_map(|d| std::fs::read_to_string(d.join("VERSION.txt")).ok())
                        .unwrap_or_default();
                    format!(
                        "llama-server {}",
                        v.trim()
                            .trim_start_matches("llama-")
                            .split("-bin")
                            .next()
                            .unwrap_or("")
                    )
                }
                None => tr("Chưa có llama-server", "llama-server missing").into(),
            });
            ui.end_row();
            ui.label(ok(model.is_some()));
            ui.label(match &model {
                Some(p) => format!(
                    "{} ({})",
                    p.file_name()
                        .map(|f| f.to_string_lossy().to_string())
                        .unwrap_or_default(),
                    gb(local::file_size(p))
                ),
                None => tr("Chưa có mô hình", "No model").into(),
            });
            ui.end_row();
            ui.label(if mmproj.is_some() {
                RichText::new("✔").color(GREEN)
            } else {
                RichText::new("–").weak()
            });
            ui.label(match &mmproj {
                Some(p) => format!(
                    "{} – {}",
                    tr("Đọc được ảnh trang scan", "Can read scanned page images"),
                    p.file_name()
                        .map(|f| f.to_string_lossy().to_string())
                        .unwrap_or_default()
                ),
                None => tr(
                    "Chưa có phần đọc ảnh (tuỳ chọn)",
                    "No image reader (optional)",
                )
                .into(),
            });
            ui.end_row();
        });
    if let Some(s) = local::status_line() {
        ui.label(RichText::new(s).small().color(GREEN));
    }
    if local::gpu_failed() && c.use_gpu {
        ui.label(
            RichText::new(tr(
                "Card đồ hoạ không chạy được AI, đang dùng CPU.",
                "The graphics card could not run the AI; using the CPU.",
            ))
            .small()
            .color(ORANGE),
        );
    }
    ui.add_space(4.0);
    match &a.dl {
        Some(p) => {
            let stage = p.stage();
            let done = p.done.load(Ordering::Relaxed);
            let total = p.total.load(Ordering::Relaxed);
            let text = if total > 0 {
                format!("{stage}: {} / {}", gb(done), gb(total))
            } else {
                stage
            };
            ui.add(
                egui::ProgressBar::new(p.fraction().unwrap_or(0.0))
                    .text(text)
                    .animate(true),
            );
            if ui.button(tr("■ Huỷ tải", "■ Cancel")).clicked() {
                *cancel = true;
            }
        }
        None => {
            ui.horizontal(|ui| {
                let need = server.is_none() || model.is_none() || (a.dl_vision && mmproj.is_none());
                let label = if server.is_none() && model.is_none() { tr("⬇ Tải gói AI ngoại tuyến (~1,4 GB)", "⬇ Download offline AI pack (~1.4 GB)") } else { tr("⬇ Tải phần còn thiếu", "⬇ Download missing parts") };
                if ui.add_enabled(need, egui::Button::new(RichText::new(label).strong())).clicked() {
                    *start = Some(PackRequest { server: server.is_none(), model: model.is_none() && c.local_model.is_empty(), vision: a.dl_vision && mmproj.is_none(), gpu: c.use_gpu });
                }
                ui.checkbox(&mut a.dl_vision, tr("kèm phần đọc ảnh (+0,7 GB)", "with image reader (+0.7 GB)"))
                    .on_hover_text(tr("Cho AI ngoại tuyến đọc thẳng ảnh trang scan (hỏi đáp trang scan chưa OCR, soát chữ OCR theo ảnh). Cần thêm RAM.", "Lets offline AI read scanned page images directly. Needs more RAM."));
            });
            ui.horizontal(|ui| {
                if ui
                    .button(tr("🔄 Cập nhật llama-server", "🔄 Update llama-server"))
                    .on_hover_text(tr(
                        "Tải bản llama-server mới nhất",
                        "Download the latest llama-server",
                    ))
                    .clicked()
                {
                    *start = Some(PackRequest {
                        server: true,
                        model: false,
                        vision: false,
                        gpu: c.use_gpu,
                    });
                }
                if ui
                    .button(tr(
                        "📂 Dùng file .gguf khác...",
                        "📂 Use another .gguf file...",
                    ))
                    .clicked()
                    && let Some(p) = rfd::FileDialog::new()
                        .add_filter("GGUF", &["gguf"])
                        .pick_file()
                {
                    c.local_model = p.to_string_lossy().to_string();
                }
                if !c.local_model.is_empty()
                    && ui
                        .small_button(tr("↺ Mô hình mặc định", "↺ Default model"))
                        .clicked()
                {
                    c.local_model.clear();
                }
                if ui
                    .small_button(tr("📁 Mở thư mục", "📁 Open folder"))
                    .clicked()
                {
                    let d = local::ai_dir();
                    let _ = std::fs::create_dir_all(&d);
                    let _ = open_folder(&d);
                }
                if (server.is_some() || model.is_some())
                    && ui
                        .small_button(RichText::new(tr("🗑 Xoá gói", "🗑 Remove")).color(RED))
                        .clicked()
                {
                    *remove = true;
                }
            });
        }
    }
    if let Some((ok, m)) = &a.dl_msg {
        ui.colored_label(if *ok { GREEN } else { RED }, m);
    }
    ui.collapsing(tr("Tuỳ chọn nâng cao", "Advanced"), |ui| {
        ui.checkbox(&mut c.use_gpu, tr("Dùng card đồ hoạ (Vulkan) nếu có", "Use the graphics card (Vulkan) if available"))
            .on_hover_text(tr("Bỏ chọn nếu máy bị treo hoặc lỗi khi chạy AI. Đổi lựa chọn này cần tải lại llama-server (🔄 Cập nhật).", "Untick if the computer hangs or errors when running AI."));
        if c.use_gpu {
            ui.colored_label(RED, tr("⚠ Cần card từ 4 GB VRAM trở lên. Card yếu (ví dụ 2 GB) có thể làm PdfEdit đóng đột ngột.", "⚠ Needs a graphics card with 4 GB+ VRAM. Weaker cards (e.g. 2 GB) can make PdfEdit close suddenly."));
        }
        let mut keep = c.idle_min == 0;
        if ui
            .checkbox(&mut keep, tr("Không nhả RAM: giữ mô hình luôn sẵn sàng (máy nhiều RAM)", "Never free RAM: keep the model loaded (plenty of RAM)"))
            .on_hover_text(tr("Mô hình nằm trong RAM (~1,5–2 GB) cho tới khi đóng PdfEdit, AI luôn trả lời ngay.", "The model stays in RAM (~1.5–2 GB) until PdfEdit closes, so AI always answers right away."))
            .changed()
        {
            c.idle_min = if keep { 0 } else { 3 };
        }
        ui.add_enabled_ui(!keep, |ui| {
            ui.horizontal(|ui| {
                ui.label(tr("Giải phóng RAM sau", "Free RAM after"));
                let mut v = c.idle_min.max(1);
                if ui.add(egui::DragValue::new(&mut v).range(1..=120).suffix(tr(" phút không dùng", " idle minutes"))).changed() && !keep {
                    c.idle_min = v;
                }
            });
        });
        ui.horizontal(|ui| {
            ui.label(tr("Độ dài ngữ cảnh", "Context length"));
            egui::ComboBox::from_id_salt("ai_ctx").selected_text(format!("{} token", c.ctx)).show_ui(ui, |ui| {
                for v in [4096u32, 8192, 16384, 32768] {
                    ui.selectable_value(&mut c.ctx, v, format!("{v} token"));
                }
            });
            ui.label(RichText::new(tr("(dài hơn đọc được nhiều trang hơn, tốn RAM hơn)", "(longer reads more pages, uses more RAM)")).small().weak());
        });
        ui.label(RichText::new(format!("{}: {}", tr("Thư mục", "Folder"), local::ai_dir().display())).small().weak());
    });
}

fn open_folder(p: &std::path::Path) -> std::io::Result<std::process::Child> {
    if cfg!(windows) {
        std::process::Command::new("explorer").arg(p).spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(p).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(p).spawn()
    }
}
