//! Hộp thoại In (WO-9a): chọn máy in, trang, giấy, tỉ lệ, có xem trước.
//!
//! Mọi việc đụng tới máy in chạy ở tiến trình con (`pdfedit::print::worker`) nên máy in mạng chậm
//! hoặc driver lỗi không làm treo giao diện. Tờ giấy trong xem trước chính là kết quả dàn trang được
//! gửi đi in. In không sửa tài liệu đang mở.

use super::App;
use super::i18n::tr;
use super::pageops::parse_range;
use eframe::egui::{self, Color32, Pos2, Rect, TextureHandle, Vec2, pos2, vec2};
use pdfedit::print::plan::{self, Layout, Sheet};
use pdfedit::print::worker::{self, Event, Request, Running};
use pdfedit::print::{
    self, Content, Device, Duplex, Job, LOW_QUALITY_DPI, Orient, Permission, PrintSettings,
    PrinterInfo, Scaling, Subset,
};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Scope {
    #[default]
    All,
    Current,
    Selected,
    Range,
}

/// Điều kiện để dùng lại ảnh xem trước: (tài liệu, trang, phiên bản trang, rộng, cao, nội dung, xám).
type TexKey = (u64, usize, u64, u32, u32, Content, bool);

enum Asking {
    List,
    Info(Box<Device>),
    Props(String),
}

struct Query {
    what: Asking,
    rx: Receiver<Result<Event, String>>,
}

struct Active {
    run: Running,
    title: String,
    done: usize,
    total: usize,
    cancelled: bool,
}

#[derive(Default)]
pub struct PrintUi {
    pub open: bool,
    doc_id: u64,
    set: PrintSettings,
    scope: Scope,
    range: String,
    subset: Subset,
    reverse: bool,
    copies: u32,
    printers: Vec<String>,
    /// DEVMODE từ hộp thoại của driver: (máy in, bytes); chỉ giữ trong phiên
    devmode: Option<(String, Vec<u8>)>,
    info: Option<PrinterInfo>,
    /// thiết lập đã hỏi gần nhất (kể cả khi lỗi, để không hỏi lại liên tục)
    asked: Option<Device>,
    query: Option<Query>,
    error: Option<String>,
    sheet: usize,
    tex: Option<(TexKey, TextureHandle)>,
    job: Option<Active>,
}

impl PrintUi {
    fn device(&self) -> Option<Device> {
        let printer = self.set.printer.clone()?;
        Some(Device {
            devmode: self
                .devmode
                .as_ref()
                .filter(|(p, _)| *p == printer)
                .map(|(_, b)| b.clone()),
            printer,
            paper: self.set.paper,
            bin: self.set.bin,
            duplex: self.set.duplex,
            gray: self.set.gray,
        })
    }

    fn ask(&mut self, ctx: &egui::Context, what: Asking, req: Request) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(worker::query(&req).map_err(|e| format!("{e:#}")));
            ctx.request_repaint();
        });
        self.query = Some(Query { what, rx });
    }

    /// Nhận câu trả lời, và hỏi lại số đo giấy khi thiết lập máy in đổi.
    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(q) = &self.query {
            let r = match q.rx.try_recv() {
                Ok(r) => r,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    Err(tr("Tiến trình in dừng đột ngột", "The print process stopped").into())
                }
            };
            if let Some(q) = self.query.take() {
                self.answer(q.what, r);
            }
        }
        if let Some(d) = self.device()
            && self.asked.as_ref() != Some(&d)
        {
            self.asked = Some(d.clone());
            self.ask(ctx, Asking::Info(Box::new(d.clone())), Request::Info(d));
        }
    }

    fn answer(&mut self, what: Asking, r: Result<Event, String>) {
        match (what, r) {
            (Asking::List, Ok(Event::List(def, names))) => {
                self.error = names
                    .is_empty()
                    .then(|| tr("Máy chưa cài máy in nào.", "No printer is installed.").into());
                let known = self.set.printer.as_ref().is_some_and(|p| names.contains(p));
                if !known {
                    let pick = def.filter(|d| names.contains(d)).or(names.first().cloned());
                    self.pick_printer(pick);
                }
                self.printers = names;
            }
            (Asking::Info(d), Ok(Event::Info(i)))
                if Some(&d.printer) == self.set.printer.as_ref() =>
            {
                // khổ giấy / khay đã nhớ không có ở máy in này: về mặc định
                if self
                    .set
                    .paper
                    .is_some_and(|p| !i.papers.is_empty() && !i.papers.iter().any(|x| x.0 == p))
                {
                    self.set.paper = None;
                }
                if self
                    .set
                    .bin
                    .is_some_and(|b| !i.bins.iter().any(|x| x.0 == b))
                {
                    self.set.bin = None;
                }
                if !i.can_duplex {
                    self.set.duplex = Duplex::Off;
                }
                self.info = Some(*i);
                self.error = None;
            }
            (Asking::Props(printer), Ok(Event::Props(Some(p))))
                if Some(&printer) == self.set.printer.as_ref() =>
            {
                self.set.paper = (p.paper > 0).then_some(p.paper);
                self.set.bin = (p.bin > 0).then_some(p.bin);
                self.set.duplex = p.duplex;
                self.set.gray = p.gray;
                if p.landscape {
                    self.set.orient = Orient::Landscape;
                } else if self.set.orient == Orient::Landscape {
                    self.set.orient = Orient::Portrait;
                }
                self.copies = p.copies;
                self.devmode = Some((printer, p.devmode));
            }
            (Asking::Info(d), Err(e)) => {
                if Some(&d.printer) == self.set.printer.as_ref() {
                    self.info = None;
                    self.error = Some(e);
                }
            }
            (_, Err(e)) => self.error = Some(e),
            // trả lời cho máy in đã đổi, hoặc người dùng bấm Huỷ
            _ => {}
        }
    }

    fn pick_printer(&mut self, p: Option<String>) {
        if self.set.printer != p {
            self.set.printer = p;
            self.info = None;
            self.error = None;
        }
    }

    fn layout(&self) -> Layout {
        Layout {
            orient: self.set.orient,
            scaling: self.set.scaling,
            custom_percent: self.set.custom_percent,
            center: self.set.center,
            offset_mm: self.set.offset_mm,
            duplex: self.set.duplex != Duplex::Off,
            reverse: self.reverse,
        }
    }
}

fn scaling_label(s: Scaling) -> &'static str {
    match s {
        Scaling::Actual => tr("Kích thước thật (100%)", "Actual size (100%)"),
        Scaling::FitPaper => tr("Vừa khít tờ giấy", "Fit to paper"),
        Scaling::ReducePaper => tr("Chỉ thu nhỏ trang quá khổ", "Shrink oversized pages"),
        Scaling::FitMargins => tr("Vừa trong lề in được", "Fit to printable area"),
        Scaling::ReduceMargins => tr("Chỉ thu nhỏ vào lề in được", "Shrink to printable area"),
        Scaling::Custom => tr("Tỉ lệ tuỳ chọn", "Custom scale"),
    }
}

fn orient_label(o: Orient) -> &'static str {
    match o {
        Orient::Auto => tr("Tự xoay theo trang", "Auto-rotate"),
        Orient::Portrait => tr("Giấy dọc", "Portrait"),
        Orient::Landscape => tr("Giấy ngang", "Landscape"),
    }
}

fn duplex_label(d: Duplex) -> &'static str {
    match d {
        Duplex::Off => tr("In một mặt", "One-sided"),
        Duplex::LongEdge => tr("Hai mặt, lật cạnh dài", "Two-sided, long edge"),
        Duplex::ShortEdge => tr("Hai mặt, lật cạnh ngắn", "Two-sided, short edge"),
    }
}

fn subset_label(s: Subset) -> &'static str {
    match s {
        Subset::All => tr("Trang chẵn và lẻ", "Odd and even pages"),
        Subset::Odd => tr("Chỉ trang lẻ", "Odd pages only"),
        Subset::Even => tr("Chỉ trang chẵn", "Even pages only"),
    }
}

fn content_label(c: Content) -> &'static str {
    match c {
        Content::All => tr("Tài liệu và chú thích", "Document and markups"),
        Content::DocOnly => tr("Chỉ tài liệu (bỏ chú thích)", "Document only"),
    }
}

/// Trạng thái máy in từ cờ PRINTER_STATUS_*.
fn status_text(i: &PrinterInfo) -> (&'static str, bool) {
    let has = |m: u32| i.status & m != 0;
    if i.offline || has(0x80 | 0x1000) {
        (tr("Ngoại tuyến", "Offline"), true)
    } else if has(0x10) {
        (tr("Hết giấy", "Out of paper"), true)
    } else if has(0x8) {
        (tr("Kẹt giấy", "Paper jam"), true)
    } else if has(0x40000) {
        (tr("Hết mực", "Out of toner"), true)
    } else if has(0x400000) {
        (tr("Nắp đang mở", "Door open"), true)
    } else if has(0x1) {
        (tr("Đang tạm dừng", "Paused"), true)
    } else if has(0x2 | 0x40 | 0x100000) {
        (tr("Máy in báo lỗi", "Printer error"), true)
    } else if has(0x20000) {
        (tr("Sắp hết mực", "Toner low"), true)
    } else if has(0x200 | 0x400 | 0x4000) {
        (tr("Đang in", "Printing"), false)
    } else {
        (tr("Sẵn sàng", "Ready"), false)
    }
}

fn combo<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id: &str,
    width: f32,
    cur: &mut T,
    all: &[T],
    label: impl Fn(T) -> &'static str,
) {
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .selected_text(label(*cur))
        .show_ui(ui, |ui| {
            for &v in all {
                ui.selectable_value(cur, v, label(v));
            }
        });
}

/// Danh sách (mã, tên) với mục đầu "mặc định".
fn id_combo(
    ui: &mut egui::Ui,
    id: &str,
    width: f32,
    cur: &mut Option<i16>,
    list: &[(i16, String)],
    default: &str,
) {
    let name = cur
        .and_then(|c| list.iter().find(|x| x.0 == c))
        .map(|x| x.1.as_str())
        .unwrap_or(default);
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .selected_text(name)
        .show_ui(ui, |ui| {
            ui.selectable_value(cur, None, default);
            for (k, n) in list {
                ui.selectable_value(cur, Some(*k), n);
            }
        });
}

fn heading(ui: &mut egui::Ui, s: &str) {
    ui.add_space(4.0);
    ui.label(egui::RichText::new(s).strong());
}

impl App {
    pub(super) fn open_print(&mut self, ctx: &egui::Context) {
        let Some((tid, doc_id)) = cur_ref!(self).map(|(t, _)| (t.id, t.doc)) else {
            return;
        };
        // chữ đang gõ dở phải có mặt trên bản in
        self.flush_edits(|id| id == tid);
        let Some(doc) = self.doc(doc_id) else { return };
        if print::permission(&doc.ed) == Permission::Denied {
            self.status = tr(
                "Tài liệu này không cho phép in. Mở bằng mật khẩu chủ để in.",
                "This document does not allow printing. Open it with the owner password to print.",
            )
            .into();
            return;
        }
        let p = &mut self.print;
        if !p.open || p.doc_id != doc_id {
            p.set = self.settings.print.clone();
            p.scope = Scope::All;
            p.range.clear();
            p.subset = Subset::All;
            p.reverse = false;
            p.copies = 1;
            p.sheet = 0;
            p.doc_id = doc_id;
            p.error = None;
            p.asked = None;
            p.ask(ctx, Asking::List, Request::List);
        }
        p.open = true;
    }

    pub(super) fn print_window(&mut self, ctx: &egui::Context) {
        self.drive_print();
        if !self.print.open {
            return;
        }
        self.print.poll(ctx);
        let doc_id = self.print.doc_id;
        let view = self
            .panes
            .get(self.focus)
            .and_then(|p| p.tabs.get(p.active))
            .filter(|t| t.doc == doc_id)
            .map(|t| (t.page, t.selected_pages()));
        let Some(doc) = self.docs.iter().find(|d| d.id == doc_id) else {
            self.print.open = false;
            return;
        };
        let n = doc.ed.page_count();
        // chuyển sang tab khác khi hộp thoại đang mở: vẫn in tài liệu ban đầu
        let (cur_page, selected) = view.unwrap_or((0, vec![0]));
        let low = print::permission(&doc.ed) == Permission::LowQuality;
        let title = doc.title();
        let p = &mut self.print;

        let pages = match p.scope {
            Scope::All => (0..n).collect(),
            Scope::Current => vec![cur_page],
            Scope::Selected => selected.iter().copied().filter(|&i| i < n).collect(),
            Scope::Range => parse_range(&p.range, n),
        };
        let pages = plan::subset(&pages, p.subset);
        let mut bad_page = None;
        let sized: Vec<(usize, f32, f32)> = pages
            .iter()
            .filter_map(|&i| match doc.ed.geom(i) {
                Ok(g) => Some((i, g.disp_w, g.disp_h)),
                Err(_) => {
                    bad_page = Some(i);
                    None
                }
            })
            .collect();
        let paper = p.info.as_ref().map(|i| i.metrics).unwrap_or_default();
        let sheets = plan::plan(&sized, &paper, &p.layout());
        p.sheet = p.sheet.min(sheets.len().saturating_sub(1));
        let cut = sheets.iter().filter(|s| s.overflows(&paper)).count();

        let mut open = true;
        let mut close = false;
        let mut start = false;
        let mut props = false;
        let ready = p.info.is_some();
        let asking_props = matches!(&p.query, Some(q) if matches!(q.what, Asking::Props(_)));
        egui::Window::new(format!("{}: {title}", tr("In", "Print")))
            .id(egui::Id::unique("print_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(400.0);
                        ui.add_enabled_ui(!asking_props, |ui| {
                            props = p.controls(ui, cur_page, n, &selected, low);
                        });
                    });
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.set_width(300.0);
                        p.preview(ui, doc, &sheets, &paper);
                    });
                });
                ui.separator();
                if let Some(e) = &p.error {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                if let Some(b) = bad_page {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        format!(
                            "{} {}",
                            tr("Không đọc được trang", "Cannot read page"),
                            b + 1
                        ),
                    );
                }
                if cut > 0 {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        format!(
                            "{} {cut} {}",
                            tr("⚠ Có", "⚠"),
                            tr(
                                "mặt giấy bị cắt bớt vì trang lớn hơn khổ giấy.",
                                "side(s) will be cropped: the page is larger than the paper."
                            )
                        ),
                    );
                }
                ui.horizontal(|ui| {
                    let duplex = p.set.duplex != Duplex::Off;
                    let papers = plan::paper_count(sheets.len(), duplex) * p.copies as usize;
                    ui.label(format!(
                        "{} {} → {papers} {}",
                        sized.len(),
                        tr("trang", "page(s)"),
                        tr("tờ giấy", "sheet(s)")
                    ));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let can = ready && !sheets.is_empty() && p.job.is_none() && !asking_props;
                        let b = egui::Button::new(egui::RichText::new(tr("In", "Print")).strong())
                            .min_size(vec2(84.0, 26.0));
                        let r = ui.add_enabled(can, b);
                        if p.job.is_some() {
                            r.on_disabled_hover_text(tr(
                                "Đang in tài liệu khác, chờ xong rồi in tiếp.",
                                "Another document is printing; wait for it to finish.",
                            ));
                        } else {
                            start = r.clicked();
                        }
                        if ui.button(tr("Huỷ", "Cancel")).clicked() {
                            close = true;
                        }
                        if ui
                            .button(tr("Đặt lại", "Defaults"))
                            .on_hover_text(tr(
                                "Về thiết lập ban đầu, giữ máy in đang chọn",
                                "Reset every option, keep the selected printer",
                            ))
                            .clicked()
                        {
                            p.set = PrintSettings {
                                printer: p.set.printer.clone(),
                                ..Default::default()
                            };
                            p.devmode = None;
                            p.copies = 1;
                            p.reverse = false;
                            p.subset = Subset::All;
                        }
                        if p.query.is_some() {
                            ui.spinner();
                        }
                    });
                });
            });
        if props && let Some(device) = p.device() {
            let landscape = match p.set.orient {
                Orient::Auto => sheets.first().is_some_and(|s| s.landscape),
                o => o == Orient::Landscape,
            };
            let req = Request::Props {
                landscape,
                copies: p.copies,
                owner: owner_window(),
                device: device.clone(),
            };
            p.ask(ctx, Asking::Props(device.printer), req);
        }
        if start {
            self.start_print(ctx, sheets, low);
        } else if !open || close {
            self.print.open = false;
            self.print.tex = None;
        }
    }

    fn start_print(&mut self, ctx: &egui::Context, sheets: Vec<Sheet>, low: bool) {
        let Some(doc) = self.docs.iter().find(|d| d.id == self.print.doc_id) else {
            return;
        };
        let p = &mut self.print;
        let Some(device) = p.device() else { return };
        let title = doc.title();
        let job = Job {
            title: title.clone(),
            device,
            sheets,
            copies: p.copies,
            collate: p.set.collate,
            content: p.set.content,
            dpi: if low {
                p.set.dpi.min(LOW_QUALITY_DPI)
            } else {
                p.set.dpi
            },
            output: None,
        };
        let wake = ctx.clone();
        let r = print::document_bytes(&doc.ed)
            .and_then(|pdf| worker::start(job, pdf, move || wake.request_repaint()));
        match r {
            Ok(run) => {
                p.job = Some(Active {
                    run,
                    title,
                    done: 0,
                    total: 0,
                    cancelled: false,
                });
                p.open = false;
                p.tex = None;
                self.settings.print = p.set.clone();
                self.settings.save();
            }
            Err(e) => p.error = Some(format!("{e:#}")),
        }
    }

    /// Nhận tiến độ của lệnh in đang chạy.
    fn drive_print(&mut self) {
        let Some(j) = self.print.job.as_mut() else {
            return;
        };
        let end = loop {
            match j.run.rx.try_recv() {
                Ok(Event::Progress(done, total)) => (j.done, j.total) = (done, total),
                Ok(Event::Done(ok)) => break Ok(ok),
                Ok(Event::Error(e)) => break Err(e),
                Ok(_) => {}
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) if j.cancelled => break Ok(false),
                Err(TryRecvError::Disconnected) => {
                    break Err(tr(
                        "tiến trình in dừng đột ngột (có thể do driver máy in)",
                        "the print process stopped unexpectedly (possibly the printer driver)",
                    )
                    .into());
                }
            }
        };
        self.status = match end {
            Ok(true) => format!(
                "{} {}",
                tr("Đã gửi tới máy in:", "Sent to printer:"),
                j.title
            ),
            Ok(false) => format!("{} {}", tr("Đã huỷ in:", "Printing cancelled:"), j.title),
            Err(e) => format!("{}: {e}", tr("In lỗi", "Printing failed")),
        };
        self.print.job = None;
    }

    /// Tiến độ in và nút dừng trên thanh trạng thái.
    pub(super) fn print_status(&mut self, ui: &mut egui::Ui) {
        let Some(j) = self.print.job.as_mut() else {
            return;
        };
        let text = if j.cancelled {
            tr("Đang huỷ in…", "Cancelling…").to_string()
        } else if j.total == 0 {
            tr("Đang chuẩn bị in…", "Preparing to print…").to_string()
        } else {
            let now = (j.done + 1).min(j.total);
            format!("{} {now}/{}", tr("Đang in mặt", "Printing side"), j.total)
        };
        ui.add(
            egui::ProgressBar::new(j.done as f32 / j.total.max(1) as f32)
                .desired_width(150.0)
                .text(text),
        );
        if ui
            .add_enabled(!j.cancelled, egui::Button::new("■").small())
            .on_hover_text(tr("Dừng in", "Stop printing"))
            .clicked()
        {
            j.cancelled = true;
            j.run.cancel();
        }
    }
}

/// Cửa sổ chính, làm chủ cho hộp thoại của driver (gọi ngay khi bấm nút nên đang ở trước).
fn owner_window() -> isize {
    #[cfg(windows)]
    {
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() as isize }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

impl PrintUi {
    /// Cột thiết lập. Trả về true nếu bấm nút Thuộc tính.
    fn controls(
        &mut self,
        ui: &mut egui::Ui,
        cur_page: usize,
        n: usize,
        selected: &[usize],
        low: bool,
    ) -> bool {
        let mut props = false;
        heading(ui, tr("Máy in", "Printer"));
        ui.horizontal(|ui| {
            let mut pick = self.set.printer.clone();
            egui::ComboBox::from_id_salt("print_printer")
                .width(280.0)
                .selected_text(pick.as_deref().unwrap_or("…"))
                .show_ui(ui, |ui| {
                    for name in &self.printers {
                        ui.selectable_value(&mut pick, Some(name.clone()), name);
                    }
                });
            self.pick_printer(pick);
            props = ui
                .add_enabled(
                    self.info.is_some() && self.query.is_none(),
                    egui::Button::new(tr("Thuộc tính…", "Properties…")),
                )
                .clicked();
        });
        if let Some(i) = &self.info {
            let (s, warn) = status_text(i);
            let color = if warn {
                ui.visuals().warn_fg_color
            } else {
                ui.visuals().weak_text_color()
            };
            ui.colored_label(color, s);
        } else {
            ui.weak(if self.query.is_some() {
                tr("Đang hỏi máy in…", "Contacting the printer…")
            } else {
                " "
            });
        }
        let (can_duplex, can_color) = self
            .info
            .as_ref()
            .map_or((false, true), |i| (i.can_duplex, i.can_color));
        ui.horizontal(|ui| {
            ui.label(tr("Số bản", "Copies"));
            ui.add(egui::DragValue::new(&mut self.copies).range(1..=999));
            ui.add_enabled(
                self.copies > 1,
                egui::Checkbox::new(&mut self.set.collate, tr("Xếp theo bộ", "Collate")),
            )
            .on_hover_text(tr(
                "Bật: 1,2,3, 1,2,3. Tắt: 1,1, 2,2, 3,3.",
                "On: 1,2,3, 1,2,3. Off: 1,1, 2,2, 3,3.",
            ));
            ui.add_enabled(
                can_color,
                egui::Checkbox::new(&mut self.set.gray, tr("Thang xám", "Greyscale")),
            );
        });
        ui.add_enabled_ui(can_duplex, |ui| {
            combo(
                ui,
                "print_duplex",
                200.0,
                &mut self.set.duplex,
                &[Duplex::Off, Duplex::LongEdge, Duplex::ShortEdge],
                duplex_label,
            );
        })
        .response
        .on_disabled_hover_text(tr(
            "Máy in này không tự in hai mặt.",
            "This printer cannot print two-sided.",
        ));

        heading(ui, tr("Trang", "Pages"));
        ui.horizontal(|ui| {
            let s = &mut self.scope;
            ui.radio_value(s, Scope::All, format!("{} ({n})", tr("Tất cả", "All")));
            ui.radio_value(
                s,
                Scope::Current,
                format!("{} ({})", tr("Hiện tại", "Current"), cur_page + 1),
            );
            ui.radio_value(
                s,
                Scope::Selected,
                format!("{} ({})", tr("Đang chọn", "Selected"), selected.len()),
            );
        });
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.scope, Scope::Range, tr("Các trang:", "Pages:"));
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.range)
                    .hint_text("1-3, 5")
                    .desired_width(110.0),
            );
            if r.gained_focus() || r.changed() {
                self.scope = Scope::Range;
            }
        });
        ui.horizontal(|ui| {
            combo(
                ui,
                "print_subset",
                150.0,
                &mut self.subset,
                &[Subset::All, Subset::Odd, Subset::Even],
                subset_label,
            );
            ui.checkbox(&mut self.reverse, tr("Đảo thứ tự", "Reverse order"));
        });

        heading(ui, tr("Giấy", "Paper"));
        ui.horizontal(|ui| {
            let (papers, bins, now) = match &self.info {
                Some(i) => (&i.papers[..], &i.bins[..], i.paper),
                None => (&[][..], &[][..], 0),
            };
            // "mặc định" kèm tên khổ thật để người dùng biết sẽ in ra giấy gì
            let def = match papers.iter().find(|x| x.0 == now) {
                Some((_, name)) if self.set.paper.is_none() => {
                    format!("{name} ({})", tr("mặc định", "default"))
                }
                _ => tr("Mặc định của máy in", "Printer default").into(),
            };
            id_combo(ui, "print_paper", 180.0, &mut self.set.paper, papers, &def);
            if bins.len() > 1 {
                id_combo(
                    ui,
                    "print_bin",
                    150.0,
                    &mut self.set.bin,
                    bins,
                    tr("Khay mặc định", "Default tray"),
                );
            }
        });
        combo(
            ui,
            "print_orient",
            180.0,
            &mut self.set.orient,
            &[Orient::Auto, Orient::Portrait, Orient::Landscape],
            orient_label,
        );

        heading(ui, tr("Tỉ lệ và vị trí", "Scale and position"));
        ui.horizontal(|ui| {
            combo(
                ui,
                "print_scaling",
                220.0,
                &mut self.set.scaling,
                &Scaling::ALL,
                scaling_label,
            );
            if self.set.scaling == Scaling::Custom {
                ui.add(
                    egui::DragValue::new(&mut self.set.custom_percent)
                        .range(1.0..=1000.0)
                        .speed(0.5)
                        .max_decimals(1)
                        .suffix(" %"),
                );
            }
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.set.center, tr("Căn giữa", "Centre"));
            if !self.set.center {
                for (k, name) in ["X", "Y"].into_iter().enumerate() {
                    ui.add(
                        egui::DragValue::new(&mut self.set.offset_mm[k])
                            .range(-2000.0..=2000.0)
                            .speed(0.5)
                            .max_decimals(1)
                            .prefix(format!("{name}: "))
                            .suffix(" mm"),
                    );
                }
            }
        });

        heading(ui, tr("Nội dung và chất lượng", "Content and quality"));
        ui.horizontal(|ui| {
            combo(
                ui,
                "print_content",
                220.0,
                &mut self.set.content,
                &[Content::All, Content::DocOnly],
                content_label,
            );
            ui.add_enabled_ui(!low, |ui| {
                let dpi = if low { LOW_QUALITY_DPI } else { self.set.dpi };
                egui::ComboBox::from_id_salt("print_dpi")
                    .width(90.0)
                    .selected_text(format!("{dpi} DPI"))
                    .show_ui(ui, |ui| {
                        for d in [150, 300, 600] {
                            ui.selectable_value(&mut self.set.dpi, d, format!("{d} DPI"));
                        }
                    });
            })
            .response
            .on_disabled_hover_text(tr(
                "Tài liệu chỉ cho phép in chất lượng thấp.",
                "This document only allows low-quality printing.",
            ));
        });
        props
    }

    fn preview(
        &mut self,
        ui: &mut egui::Ui,
        doc: &super::tab::DocSlot,
        sheets: &[Sheet],
        paper: &pdfedit::print::Paper,
    ) {
        let (rect, _) = ui.allocate_exact_size(vec2(300.0, 400.0), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
        let Some(sheet) = sheets.get(self.sheet) else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                tr("Chưa chọn trang nào để in", "No pages to print"),
                egui::FontId::proportional(14.0),
                ui.visuals().weak_text_color(),
            );
            return;
        };
        let a = paper.area(sheet.landscape);
        let k = ((rect.width() - 20.0) / a.w).min((rect.height() - 20.0) / a.h);
        let page = Rect::from_center_size(rect.center(), vec2(a.w * k, a.h * k));
        painter.rect_filled(
            page.translate(vec2(2.0, 2.0)),
            0.0,
            Color32::from_black_alpha(70),
        );
        painter.rect_filled(page, 0.0, Color32::WHITE);
        let inside = painter.with_clip_rect(page.intersect(rect));
        for it in &sheet.items {
            let r = Rect::from_min_size(
                page.min + vec2(it.x * k, it.y * k),
                vec2(it.w * k, it.h * k),
            );
            match self.texture(ui, doc, it, r.size()) {
                Ok(id) => {
                    inside.add(textured(id, r, it.rotated));
                }
                Err(e) => {
                    inside.text(
                        page.center(),
                        egui::Align2::CENTER_CENTER,
                        e,
                        egui::FontId::proportional(12.0),
                        Color32::RED,
                    );
                }
            }
        }
        // vùng in được
        let margins = Rect::from_min_max(
            page.min + vec2(a.left * k, a.top * k),
            page.max - vec2(a.right * k, a.bottom * k),
        );
        inside.rect_stroke(
            margins,
            0.0,
            egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(220, 50, 50, 150)),
            egui::StrokeKind::Inside,
        );
        ui.horizontal(|ui| {
            let last = sheets.len() - 1;
            if ui
                .add_enabled(self.sheet > 0, egui::Button::new("◀"))
                .clicked()
            {
                self.sheet -= 1;
            }
            let mut s = self.sheet + 1;
            ui.add(
                egui::DragValue::new(&mut s)
                    .range(1..=sheets.len())
                    .prefix(tr("Mặt giấy ", "Side ")),
            );
            self.sheet = s.saturating_sub(1).min(last);
            ui.label(format!("/ {}", sheets.len()));
            if ui
                .add_enabled(self.sheet < last, egui::Button::new("▶"))
                .clicked()
            {
                self.sheet += 1;
            }
        });
        let mm = |v: f32| (v / print::MM).round();
        let mut line = format!("{} {} × {} mm", tr("Giấy", "Paper"), mm(a.w), mm(a.h));
        if let Some(it) = sheet.items.first() {
            line = format!(
                "{} {} · {line} · {} {:.1}%",
                tr("Trang", "Page"),
                it.page + 1,
                tr("tỉ lệ", "scale"),
                it.scale * 100.0
            );
        } else {
            line = format!("{} · {line}", tr("Mặt trắng", "Blank side"));
        }
        ui.label(egui::RichText::new(line).small());
        ui.label(
            egui::RichText::new(tr(
                "Viền đỏ: vùng máy in in được.",
                "Red outline: the printable area.",
            ))
            .small()
            .weak(),
        );
    }

    fn texture(
        &mut self,
        ui: &egui::Ui,
        doc: &super::tab::DocSlot,
        it: &pdfedit::print::Placed,
        size: Vec2,
    ) -> Result<egui::TextureId, String> {
        let ppp = ui.ctx().pixels_per_point();
        let size = if it.rotated {
            vec2(size.y, size.x)
        } else {
            size
        };
        // tỉ lệ phóng lớn: trang to hơn khung nhiều lần, không cần render quá 1600 px
        let f = (1600.0 / (size.x.max(size.y) * ppp).max(1.0)).min(1.0);
        let px = |v: f32| ((v * ppp * f).round() as u32).max(8);
        let (w, h) = (px(size.x), px(size.y));
        let ver = doc.ed.page_versions.get(it.page).copied().unwrap_or(0);
        let key = (doc.id, it.page, ver, w, h, self.set.content, self.set.gray);
        if let Some((k, t)) = &self.tex
            && *k == key
        {
            return Ok(t.id());
        }
        let img = print::render::preview(&doc.ed, it.page, w, h, key.5, key.6)
            .map_err(|e| format!("{e:#}"))?;
        let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
        let t = ui
            .ctx()
            .load_texture("print_preview", img, egui::TextureOptions::LINEAR);
        let id = t.id();
        self.tex = Some((key, t));
        Ok(id)
    }
}

/// Ảnh trang đặt vào `r`; `rotated` = xoay nội dung 90° theo chiều kim đồng hồ (như PDFium khi in).
fn textured(id: egui::TextureId, r: Rect, rotated: bool) -> egui::Shape {
    let uv: [Pos2; 4] = if rotated {
        [
            pos2(0.0, 1.0),
            pos2(0.0, 0.0),
            pos2(1.0, 0.0),
            pos2(1.0, 1.0),
        ]
    } else {
        [
            pos2(0.0, 0.0),
            pos2(1.0, 0.0),
            pos2(1.0, 1.0),
            pos2(0.0, 1.0),
        ]
    };
    let at = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
    ];
    let mut m = egui::Mesh::with_texture(id);
    for (pos, uv) in at.into_iter().zip(uv) {
        m.vertices.push(egui::epaint::Vertex {
            pos,
            uv,
            color: Color32::WHITE,
        });
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    egui::Shape::mesh(m)
}
