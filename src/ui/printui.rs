//! Hộp thoại In (WO-9): chọn máy in, trang, giấy, bố cục, có xem trước.
//!
//! Mọi việc đụng tới máy in chạy ở tiến trình con (`pdfedit::print::worker`) nên máy in mạng chậm
//! hoặc driver lỗi không làm treo giao diện. Tờ giấy trong xem trước chính là kết quả dàn trang được
//! gửi đi in. In không sửa tài liệu đang mở.

use super::App;
use super::i18n::tr;
use super::pageops::parse_range;
use super::view;
use eframe::egui::{self, Color32, Pos2, Rect, TextureHandle, Vec2, pos2, vec2};
use pdfedit::engine::Editor;
use pdfedit::print::plan::{
    self, Align, Arrange, Layout, Mark, Mode, Note, Order, Papers, Shape, Sheet, Src, Summary,
};
use pdfedit::print::worker::{self, Event, Request, Running};
use pdfedit::print::{
    self, Content, Device, Duplex, Job, LOW_QUALITY_DPI, Look, Orient, Permission, PrintSettings,
    PrinterInfo, Scaling, Subset,
};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Scope {
    #[default]
    All,
    Current,
    Selected,
    Range,
}

/// Điều kiện để dùng lại ảnh xem trước: (tài liệu, trang, phiên bản trang, rộng, cao, cách vẽ).
type TexKey = (u64, usize, u64, u32, u32, Look);

type NotesKey = (u64, u64, Vec<usize>);
/// Lệnh in, bytes PDF, và mặt sau nếu in hai mặt thủ công.
type Prepared = (Job, Arc<Vec<u8>>, Option<Back>);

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
    /// hai mặt thủ công: mặt sau cần in sau lệnh này
    back: Option<Back>,
    /// lệnh này chính là lượt in mặt sau
    is_back: bool,
    to_file: Option<PathBuf>,
}

/// Tài liệu in thêm trong cùng một lượt.
struct Extra {
    src: Source,
    name: String,
    pages: usize,
    /// các khổ trang khác nhau, để tự chọn khổ giấy
    sizes: Vec<(f32, f32)>,
    /// khoảng trang; rỗng = tất cả
    range: String,
}

#[derive(Clone, PartialEq)]
enum Source {
    /// tài liệu đang mở
    Doc(u64),
    File(PathBuf),
}

/// Các tài liệu còn chờ in, với thiết lập chụp lại lúc bấm In.
struct Batch {
    cfg: Box<PrintUi>,
    queue: VecDeque<Extra>,
    total: usize,
    done: usize,
    failed: Vec<String>,
}

/// Mặt sau đang chờ người dùng lật giấy.
#[derive(Clone)]
struct Back {
    /// `sheets` theo thứ tự mặt trước, chưa đảo / xoay
    job: Job,
    papers: Papers,
    pdf: Arc<Vec<u8>>,
}

#[derive(Default)]
pub struct PrintUi {
    pub open: bool,
    /// hộp thoại tạm ẩn để người dùng kéo khung vùng in trên trang
    pub picking: bool,
    /// vùng in: [trái, trên, phải, dưới], point, toạ độ hiển thị của trang
    region: Option<[f32; 4]>,
    doc_id: u64,
    set: PrintSettings,
    scope: Scope,
    range: String,
    subset: Subset,
    shape: Shape,
    reverse: bool,
    copies: u32,
    printers: Vec<String>,
    /// DEVMODE từ hộp thoại của driver: (máy in, bytes); chỉ giữ trong phiên
    devmode: Option<(String, Vec<u8>)>,
    info: Option<PrinterInfo>,
    /// Khả năng in hai mặt của máy in đang chọn. Giữ lại cả khi hỏi `info` bị lỗi: nếu mất theo
    /// `info`, thiết lập đổi qua lại giữa một mặt / hai mặt và app hỏi máy in mãi không dừng.
    can_duplex: bool,
    /// thiết lập đã hỏi gần nhất (kể cả khi lỗi, để không hỏi lại liên tục)
    asked: Option<(Device, Vec<i16>)>,
    query: Option<Query>,
    error: Option<String>,
    sheet: usize,
    /// ảnh các trang trên mặt giấy đang xem
    tex: Vec<(TexKey, TextureHandle)>,
    job: Option<Active>,
    back: Option<Back>,
    /// tài liệu in kèm, và những thứ đang chờ đọc để thêm vào
    more: Vec<Extra>,
    adding: VecDeque<Source>,
    add_errors: Vec<String>,
    batch: Option<Batch>,
    /// kết quả lượt in nhiều file khi có lỗi
    report: Option<String>,
    /// ghi lệnh in ra file thay vì gửi tới máy in
    to_file: bool,
    presets: Vec<(String, PrintSettings)>,
    presets_changed: bool,
    preset_name: String,
    /// bảng tổng hợp đã đọc: (tài liệu, phiên bản, các trang) -> nội dung
    notes: Option<(NotesKey, Arc<Vec<Note>>)>,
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
            duplex: match self.duplex() {
                Duplex::Manual => Duplex::Off,
                d => d,
            },
            gray: self.set.gray,
        })
    }

    /// Kiểu in hai mặt thực sự dùng: tuỳ bố cục và khả năng của máy in.
    fn duplex(&self) -> Duplex {
        let can = self.can_duplex;
        match (self.set.arrange.mode, self.set.duplex) {
            (Mode::Tile, _) => Duplex::Off,
            (_, Duplex::Manual) => Duplex::Manual,
            // tờ giấy ngang gấp đôi: phải lật cạnh ngắn thì mặt sau mới cùng chiều
            (Mode::Booklet, _) if can => Duplex::ShortEdge,
            (Mode::Booklet, _) => Duplex::Manual,
            (_, d) if can => d,
            _ => Duplex::Off,
        }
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

    /// Số đo giấy đang có ứng đúng với thiết lập hiện tại.
    fn settled(&self) -> bool {
        self.info.is_some()
            && self.query.is_none()
            && self.asked.as_ref().map(|a| &a.0) == self.device().as_ref()
    }

    /// Nhận câu trả lời, và hỏi lại số đo giấy khi thiết lập máy in đổi.
    /// `want`: các khổ giấy cần thêm số đo.
    fn poll(&mut self, ctx: &egui::Context, want: Vec<i16>) {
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
        if let Some((d, want)) = self.next_info(want) {
            self.ask(
                ctx,
                Asking::Info(Box::new(d.clone())),
                Request::Info(d, want),
            );
        }
    }

    /// Câu hỏi số đo giấy tiếp theo; None = câu trả lời đang có vẫn đúng với thiết lập hiện tại.
    fn next_info(&mut self, mut want: Vec<i16>) -> Option<(Device, Vec<i16>)> {
        let d = self.device()?;
        // cắt trước khi so: nếu không, quá 32 khổ thì không bao giờ khớp và hỏi lại mãi
        want.truncate(32);
        if matches!(&self.asked, Some((a, had)) if *a == d && want.iter().all(|w| had.contains(w)))
        {
            return None;
        }
        self.asked = Some((d.clone(), want.clone()));
        Some((d, want))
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
                if !i.can_duplex && self.set.duplex != Duplex::Manual {
                    self.set.duplex = Duplex::Off;
                }
                self.can_duplex = i.can_duplex;
                self.info = Some(*i);
                self.error = None;
            }
            (Asking::Props(printer), Ok(Event::Props(Some(p))))
                if Some(&printer) == self.set.printer.as_ref() =>
            {
                self.set.paper = (p.paper > 0).then_some(p.paper);
                self.set.bin = (p.bin > 0).then_some(p.bin);
                if p.duplex != Duplex::Off || self.set.duplex != Duplex::Manual {
                    self.set.duplex = p.duplex;
                }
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
            self.can_duplex = false;
            self.error = None;
        }
    }

    /// Các trang sẽ in kèm kích thước, đã lọc chẵn / lẻ và dọc / ngang; trang không đọc được trả riêng.
    fn sized(&self, ed: &Editor, pages: &[usize]) -> (Vec<Src>, Option<usize>) {
        let mut bad = None;
        let v = plan::subset(pages, self.subset)
            .into_iter()
            .filter_map(|i| match ed.geom(i) {
                Ok(g) => Some((i, g.disp_w, g.disp_h)),
                Err(_) => {
                    bad = Some(i);
                    None
                }
            })
            .filter(|&(_, w, h)| self.shape.keeps(w, h))
            .collect();
        (v, bad)
    }

    /// Các khổ giấy cần dùng khi tự chọn khổ theo trang.
    fn wanted(&self, sizes: impl Iterator<Item = (f32, f32)>) -> Vec<i16> {
        let mut want = vec![];
        let Some(i) = &self.info else { return want };
        if !self.set.paper_auto || self.set.arrange.mode != Mode::Normal {
            return want;
        }
        for (w, h) in sizes {
            let (w, h) = match self.region.map(|r| plan::crop(&r, w, h)) {
                Some(Some(c)) => (c[2] - c[0], c[3] - c[1]),
                _ => (w, h),
            };
            if let Some(id) = plan::match_size(i.sizes.iter().copied(), &i.metrics, w, h)
                && !want.contains(&id)
            {
                want.push(id);
            }
        }
        want
    }

    fn papers(&self, want: &[i16]) -> Papers {
        self.info.as_ref().map_or_else(Papers::default, |i| Papers {
            main: i.metrics,
            auto: i
                .extra
                .iter()
                .copied()
                .filter(|x| want.contains(&x.0))
                .collect(),
        })
    }

    /// Bản chụp thiết lập để in tiếp các file khác sau khi hộp thoại đã đóng.
    fn snapshot(&self) -> PrintUi {
        PrintUi {
            set: self.set.clone(),
            info: self.info.clone(),
            can_duplex: self.can_duplex,
            devmode: self.devmode.clone(),
            subset: self.subset,
            shape: self.shape,
            region: self.region,
            reverse: self.reverse,
            copies: self.copies,
            ..Default::default()
        }
    }

    /// Lệnh in cho một tài liệu; mặt sau trả riêng nếu in hai mặt thủ công.
    fn make_job(
        &self,
        ed: &Editor,
        title: &str,
        sheets: Vec<Sheet>,
        papers: Papers,
    ) -> Result<Prepared, String> {
        let device = self
            .device()
            .ok_or_else(|| tr("Chưa chọn máy in", "No printer selected").to_string())?;
        let low = print::permission(ed) == Permission::LowQuality;
        let look = self.set.look();
        let mut job = Job {
            title: title.into(),
            device,
            sheets,
            copies: self.copies,
            collate: self.set.collate,
            content: look.content,
            dim: look.dim,
            watermark: Some(self.set.watermark.clone()).filter(|w| w.shown()),
            dpi: if low {
                self.set.dpi.min(LOW_QUALITY_DPI)
            } else {
                self.set.dpi
            },
            vector: self.set.vector && !low,
            output: None,
        };
        let pdf = Arc::new(print::document_bytes(ed).map_err(|e| format!("{e:#}"))?);
        let mut back = None;
        if self.duplex() == Duplex::Manual {
            let sheets = std::mem::take(&mut job.sheets);
            let (front, rear) = plan::split_manual(sheets, job.copies, job.collate);
            job.copies = 1; // đã nhân bản khi tách
            job.sheets = front;
            // một trang duy nhất: không có gì để in ở mặt sau
            if rear
                .iter()
                .any(|s| !s.items.is_empty() || !s.marks.is_empty())
            {
                back = Some(Back {
                    job: Job {
                        sheets: rear,
                        ..job.clone()
                    },
                    papers,
                    pdf: pdf.clone(),
                });
            }
        }
        Ok((job, pdf, back))
    }

    fn launch(
        &mut self,
        ctx: &egui::Context,
        job: Job,
        pdf: Arc<Vec<u8>>,
        back: Option<Back>,
        is_back: bool,
    ) -> Result<(), String> {
        let title = job.title.clone();
        let to_file = job.output.clone();
        let wake = ctx.clone();
        let run = worker::start(job, pdf, move || wake.request_repaint())
            .map_err(|e| format!("{e:#}"))?;
        self.job = Some(Active {
            run,
            title,
            done: 0,
            total: 0,
            cancelled: false,
            back,
            is_back,
            to_file,
        });
        Ok(())
    }

    /// `title`, `total`: tên file và số trang cho đầu / chân trang.
    fn layout(&self, title: &str, total: usize, notes: Option<Arc<Vec<Note>>>) -> Layout {
        let mut stamp = self.set.stamp.clone();
        let now = chrono::Local::now();
        let (date, time) = (
            now.format("%d/%m/%Y").to_string(),
            now.format("%H:%M").to_string(),
        );
        for cell in stamp.cells.iter_mut().flatten() {
            *cell = plan::fill_tokens(
                cell,
                &[
                    (&["{file}"], title),
                    (&["{ngày}", "{date}"], &date),
                    (&["{giờ}", "{time}"], &time),
                ],
            );
        }
        Layout {
            stamp,
            summary: notes.map(|notes| Summary {
                title: format!("{}: {title}", tr("Tổng hợp chú thích", "Comment summary")),
                notes,
            }),
            total,
            region: self.region,
            arrange: self.set.arrange,
            orient: self.set.orient,
            scaling: self.set.scaling,
            custom_percent: self.set.custom_percent,
            center: self.set.center,
            offset_mm: self.set.offset_mm,
            duplex: self.duplex() != Duplex::Off,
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
        Duplex::Manual => tr("Hai mặt, tự lật giấy", "Two-sided, flip by hand"),
    }
}

/// Như `duplex_label`, cho sách nhỏ (luôn hai mặt).
fn booklet_duplex_label(d: Duplex) -> &'static str {
    match d {
        Duplex::Manual => duplex_label(d),
        _ => tr("Máy tự in hai mặt", "Printer prints both sides"),
    }
}

fn shape_label(s: Shape) -> &'static str {
    match s {
        Shape::All => tr("Trang dọc và ngang", "Any orientation"),
        Shape::Portrait => tr("Chỉ trang dọc", "Portrait pages only"),
        Shape::Landscape => tr("Chỉ trang ngang", "Landscape pages only"),
    }
}

fn order_label(o: Order) -> &'static str {
    match o {
        Order::Across => tr("Trái → phải, rồi xuống", "Left to right, then down"),
        Order::AcrossRight => tr("Phải → trái, rồi xuống", "Right to left, then down"),
        Order::Down => tr("Trên ↓ dưới, rồi sang phải", "Top to bottom, then right"),
        Order::DownRight => tr("Trên ↓ dưới, rồi sang trái", "Top to bottom, then left"),
    }
}

fn mm_drag(ui: &mut egui::Ui, v: &mut f32, max: f32) {
    ui.add(
        egui::DragValue::new(v)
            .range(0.0..=max)
            .speed(0.2)
            .max_decimals(1)
            .suffix(" mm"),
    );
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
        Content::MarkupsOnly => tr("Chỉ chú thích", "Markups only"),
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
            // bố cục không nhớ, để lần sau không in nhầm thành sách nhỏ
            p.set.arrange.mode = Mode::Normal;
            // tương tự với những thứ làm bản in khác hẳn tài liệu; chữ đã nhập thì vẫn nhớ
            p.set.stamp.on = false;
            p.set.watermark.on = false;
            p.set.dim = false;
            if p.set.content == Content::MarkupsOnly {
                p.set.content = Content::All;
            }
            p.set.summary = false;
            p.region = None;
            p.shape = Shape::All;
            p.more.clear();
            p.adding.clear();
            p.add_errors.clear();
            p.to_file = false;
            p.presets = self.settings.print_presets.clone();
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
        p.picking = false;
    }

    /// Người dùng vừa kéo xong khung vùng in.
    pub(super) fn picked_print_region(&mut self, page: usize, region: &pdfedit::geom::Region) {
        let doc_id = self.print.doc_id;
        let same = cur_ref!(self).is_some_and(|(t, _)| t.doc == doc_id);
        let r = self
            .docs
            .iter()
            .find(|d| d.id == doc_id && same)
            .and_then(|d| view::page_to_display(&d.ed, page, &region.bbox()));
        if let Some(r) = r {
            self.print.set_region(page, r);
        }
        self.print.picking = false;
    }

    /// Dải nhắc khi đang chọn vùng in.
    fn picking_hint(&mut self, ctx: &egui::Context) {
        let doc_id = self.print.doc_id;
        if !cur_ref!(self).is_some_and(|(t, _)| t.doc == doc_id) {
            self.print.picking = false; // đã chuyển sang tài liệu khác
            return;
        }
        egui::Area::new(egui::Id::unique("print_pick"))
            .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -48.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(tr(
                            "Kéo khung quanh vùng cần in trên trang.",
                            "Drag a box around the area to print.",
                        ));
                        if ui.button(tr("Huỷ (Esc)", "Cancel (Esc)")).clicked() {
                            self.print.picking = false;
                        }
                    });
                });
            });
    }

    pub(super) fn print_window(&mut self, ctx: &egui::Context) {
        self.drive_print();
        self.back_window(ctx);
        self.next_in_batch(ctx);
        self.report_window(ctx);
        if !self.print.open {
            return;
        }
        if self.print.picking {
            self.picking_hint(ctx);
            return;
        }
        self.read_one_extra(ctx);
        let doc_id = self.print.doc_id;
        let view = self
            .panes
            .get(self.focus)
            .and_then(|p| p.tabs.get(p.active))
            .filter(|t| t.doc == doc_id)
            .map(|t| {
                let doc = self.docs.iter().find(|d| d.id == doc_id);
                let seen = doc.and_then(|d| view::visible_region(t, &d.ed));
                (t.page, t.selected_pages(), seen)
            });
        let Some(doc) = self.docs.iter().find(|d| d.id == doc_id) else {
            self.print.open = false;
            return;
        };
        let n = doc.ed.page_count();
        // chuyển sang tab khác khi hộp thoại đang mở: vẫn in tài liệu ban đầu
        let can_pick = view.is_some();
        let (cur_page, selected, seen) = view.unwrap_or((0, vec![0], None));
        let low = print::permission(&doc.ed) == Permission::LowQuality;
        let title = clean_title(doc);
        let other_tabs: Vec<u64> = self
            .panes
            .iter()
            .flat_map(|p| &p.tabs)
            .map(|t| t.doc)
            .filter(|&d| d != doc_id)
            .collect();
        let p = &mut self.print;

        let pages = match p.scope {
            Scope::All => (0..n).collect(),
            Scope::Current => vec![cur_page],
            Scope::Selected => selected.iter().copied().filter(|&i| i < n).collect(),
            Scope::Range => parse_range(&p.range, n),
        };
        let (sized, bad_page) = p.sized(&doc.ed, &pages);
        let sizes = sized.iter().map(|&(_, w, h)| (w, h));
        let want = p.wanted(sizes.chain(p.more.iter().flat_map(|m| m.sizes.iter().copied())));
        p.poll(ctx, want.clone());
        let papers = p.papers(&want);
        let notes = p.set.summary.then(|| {
            let key = (
                doc_id,
                doc.ed.version(),
                sized.iter().map(|x| x.0).collect::<Vec<_>>(),
            );
            match &p.notes {
                Some((k, n)) if *k == key => n.clone(),
                _ => {
                    let n = Arc::new(read_notes(&doc.ed, &sized));
                    p.notes = Some((key, n.clone()));
                    n
                }
            }
        });
        let no_notes = notes.as_ref().is_some_and(|n| n.is_empty());
        let sheets = plan::plan(&sized, &papers, &p.layout(&title, n, notes));
        p.sheet = p.sheet.min(sheets.len().saturating_sub(1));
        let cut = sheets.iter().filter(|s| s.overflows(&papers)).count();

        let mut open = true;
        let mut close = false;
        let mut start = false;
        let mut props = false;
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
                        // màn hình thấp: cuộn cột thiết lập, nút In luôn thấy được
                        egui::ScrollArea::vertical()
                            .max_height((ctx.content_rect().height() - 170.0).max(200.0))
                            .show(ui, |ui| {
                                ui.add_enabled_ui(!asking_props, |ui| {
                                    p.preset_row(ui);
                                    props = p.controls(
                                        ui,
                                        cur_page,
                                        n,
                                        &selected,
                                        low,
                                        can_pick.then_some(seen),
                                    );
                                    p.extras(ui);
                                    p.more_files(ui, &other_tabs);
                                });
                            });
                    });
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.set_width(300.0);
                        p.preview(ui, doc, &sheets, &papers);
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
                if no_notes {
                    ui.weak(tr(
                        "Các trang được in không có chú thích nào để tổng hợp.",
                        "The printed pages have no comments to summarise.",
                    ));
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
                    let duplex = p.duplex() != Duplex::Off;
                    let count = plan::paper_count(sheets.len(), duplex) * p.copies as usize;
                    ui.label(format!(
                        "{} {} → {count} {}",
                        sized.len(),
                        tr("trang", "page(s)"),
                        tr("tờ giấy", "sheet(s)")
                    ));
                    if !p.more.is_empty() {
                        ui.label(format!(
                            "+ {} {}",
                            p.more.len(),
                            tr("tài liệu khác", "more document(s)")
                        ));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let busy = p.job.is_some()
                            || p.back.is_some()
                            || p.batch.is_some()
                            || !p.adding.is_empty();
                        let can = p.settled() && !sheets.is_empty() && !busy;
                        let b = egui::Button::new(egui::RichText::new(tr("In", "Print")).strong())
                            .min_size(vec2(84.0, 26.0));
                        let r = ui.add_enabled(can, b);
                        if p.back.is_some() {
                            r.on_disabled_hover_text(tr(
                                "Còn mặt sau của lệnh in trước chưa in.",
                                "The back sides of the previous job are still waiting.",
                            ));
                        } else if p.job.is_some() || p.batch.is_some() {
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
                            p.shape = Shape::All;
                            p.region = None;
                            p.to_file = false;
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
        if std::mem::take(&mut p.presets_changed) {
            self.settings.print_presets = p.presets.clone();
            self.settings.save();
        }
        if start {
            self.start_print(ctx, sheets, papers);
        } else if !open || close {
            self.print.open = false;
            self.print.tex.clear();
        }
    }

    fn start_print(&mut self, ctx: &egui::Context, sheets: Vec<Sheet>, papers: Papers) {
        let Some(doc) = self.docs.iter().find(|d| d.id == self.print.doc_id) else {
            return;
        };
        let p = &mut self.print;
        let title = clean_title(doc);
        // in ra file chỉ cho một tài liệu (nút bị mờ khi có tài liệu in kèm)
        let mut output = None;
        if p.to_file && p.more.is_empty() {
            let stem = title.rsplit_once('.').map_or(title.as_str(), |x| x.0);
            let pick = super::util::save_dialog(doc.source_path())
                .add_filter(tr("File lệnh in", "Print file"), &["prn"])
                .set_file_name(format!("{stem}.prn"))
                .save_file();
            match pick {
                Some(f) => output = Some(f),
                None => return,
            }
        }
        let r = p
            .make_job(&doc.ed, &title, sheets, papers)
            .and_then(|(mut job, pdf, mut back)| {
                if let (Some(b), Some(f)) = (&mut back, &output) {
                    b.job.output = Some(back_file(f));
                }
                job.output = output;
                p.launch(ctx, job, pdf, back, false)
            });
        match r {
            Ok(()) => {
                if !p.more.is_empty() {
                    p.batch = Some(Batch {
                        cfg: Box::new(p.snapshot()),
                        total: p.more.len() + 1,
                        queue: std::mem::take(&mut p.more).into(),
                        done: 0,
                        failed: vec![],
                    });
                }
                p.open = false;
                p.tex.clear();
                p.notes = None;
                self.settings.print = p.set.clone();
                self.settings.save();
            }
            Err(e) => p.error = Some(e),
        }
    }

    /// Đọc một tài liệu vừa thêm (mỗi khung hình một file để giao diện không đứng lâu).
    fn read_one_extra(&mut self, ctx: &egui::Context) {
        let Some(src) = self.print.adding.pop_front() else {
            return;
        };
        ctx.request_repaint();
        let main = self.docs.iter().find(|d| d.id == self.print.doc_id);
        let same_file = |p: &PathBuf| main.is_some_and(|d| d.ed.path.as_ref() == Some(p));
        if self.print.more.iter().any(|m| m.src == src)
            || matches!(&src, Source::File(p) if same_file(p))
        {
            return;
        }
        let name = self.source_name(&src);
        let r = self.with_source(&src, |ed| {
            let mut sizes: Vec<(f32, f32)> = vec![];
            for s in print::page_sizes(ed) {
                if !sizes.contains(&s) {
                    sizes.push(s);
                }
            }
            (ed.page_count(), sizes)
        });
        match r {
            Ok((pages, sizes)) => self.print.more.push(Extra {
                src,
                name,
                pages,
                sizes,
                range: String::new(),
            }),
            Err(e) => self.print.add_errors.push(format!("{name}: {e}")),
        }
    }

    fn source_name(&self, src: &Source) -> String {
        match src {
            Source::Doc(id) => self.doc(*id).map(clean_title).unwrap_or_default(),
            Source::File(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }

    /// Mở tài liệu để đọc / in (file thì mở riêng, không thành tab).
    fn with_source<T>(&self, src: &Source, f: impl FnOnce(&Editor) -> T) -> Result<T, String> {
        let check = |ed: &Editor| {
            if print::permission(ed) == Permission::Denied {
                return Err(tr("tài liệu không cho phép in", "printing is not allowed").to_string());
            }
            Ok(())
        };
        match src {
            Source::Doc(id) => {
                let d = self
                    .doc(*id)
                    .ok_or_else(|| tr("tài liệu đã đóng", "the document was closed").to_string())?;
                check(&d.ed)?;
                Ok(f(&d.ed))
            }
            Source::File(path) => {
                let pdfium = self.pdfium.ok_or_else(|| {
                    tr("chưa nạp được PDFium", "PDFium is not loaded").to_string()
                })?;
                let ed = if super::is_pdf(path) {
                    Editor::open(pdfium, path)
                } else {
                    Editor::open_image(pdfium, path)
                }
                .map_err(|e| {
                    if super::protect::password_required(&e).is_some() {
                        tr(
                            "có mật khẩu; hãy mở file trong app rồi dùng \"Thêm tab đang mở\"",
                            "password protected; open it in the app, then use \"Add open tabs\"",
                        )
                        .to_string()
                    } else {
                        format!("{e:#}")
                    }
                })?;
                check(&ed)?;
                Ok(f(&ed))
            }
        }
    }

    /// In tài liệu kế tiếp khi lệnh trước (và mặt sau của nó) đã xong.
    fn next_in_batch(&mut self, ctx: &egui::Context) {
        if self.print.job.is_some() || self.print.back.is_some() {
            return;
        }
        let Some(mut b) = self.print.batch.take() else {
            return;
        };
        let Some(x) = b.queue.pop_front() else {
            self.status = format!(
                "{} {}/{} {}",
                tr("Đã gửi tới máy in", "Sent to printer:"),
                b.done,
                b.total,
                tr("tài liệu", "documents")
            );
            if !b.failed.is_empty() {
                self.print.report = Some(b.failed.join("\n"));
            }
            return;
        };
        if let Source::Doc(id) = x.src {
            let tabs: Vec<u64> = self
                .panes
                .iter()
                .flat_map(|p| &p.tabs)
                .filter(|t| t.doc == id)
                .map(|t| t.id)
                .collect();
            self.flush_edits(|t| tabs.contains(&t));
        }
        let cfg = &b.cfg;
        let r = self.with_source(&x.src, |ed| {
            let n = ed.page_count();
            let pages = if x.range.trim().is_empty() {
                (0..n).collect()
            } else {
                parse_range(&x.range, n)
            };
            let (sized, bad) = cfg.sized(ed, &pages);
            if let Some(i) = bad {
                return Err(format!(
                    "{} {}",
                    tr("không đọc được trang", "cannot read page"),
                    i + 1
                ));
            }
            let papers = cfg.papers(&cfg.wanted(sized.iter().map(|&(_, w, h)| (w, h))));
            let notes = cfg.set.summary.then(|| Arc::new(read_notes(ed, &sized)));
            let sheets = plan::plan(&sized, &papers, &cfg.layout(&x.name, n, notes));
            if sheets.is_empty() {
                return Err(tr("không có trang nào để in", "no pages to print").to_string());
            }
            cfg.make_job(ed, &x.name, sheets, papers)
        });
        let r = r
            .and_then(|r| r)
            .and_then(|(job, pdf, back)| self.print.launch(ctx, job, pdf, back, false));
        if let Err(e) = r {
            b.failed.push(format!("{}: {e}", x.name));
            ctx.request_repaint();
        }
        self.print.batch = Some(b);
    }

    /// Báo những tài liệu không in được trong lượt in nhiều file.
    fn report_window(&mut self, ctx: &egui::Context) {
        let Some(text) = self.print.report.clone() else {
            return;
        };
        let mut close = false;
        egui::Window::new(tr(
            "Một số tài liệu chưa in được",
            "Some documents were not printed",
        ))
        .id(egui::Id::unique("print_report"))
        .collapsible(false)
        .resizable(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.set_max_width(460.0);
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    ui.label(&text);
                });
            ui.add_space(6.0);
            close = ui.button(tr("Đóng", "Close")).clicked();
        });
        if close {
            self.print.report = None;
        }
    }

    /// Nhắc lật giấy rồi in mặt sau (hai mặt thủ công).
    fn back_window(&mut self, ctx: &egui::Context) {
        let p = &mut self.print;
        let Some(b) = &p.back else { return };
        let (mut go, mut drop_it) = (false, false);
        egui::Window::new(tr("In mặt sau", "Print the back sides"))
            .id(egui::Id::unique("print_back"))
            .collapsible(false)
            .resizable(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.set_max_width(430.0);
                ui.label(egui::RichText::new(&b.job.title).strong());
                ui.label(format!(
                    "1. {} {} {}",
                    tr("Đợi máy in nhả hết", "Wait until the printer has delivered"),
                    b.job.sheets.len(),
                    tr("tờ mặt trước.", "front side(s).")
                ));
                ui.label(tr(
                    "2. Đặt nguyên xấp giấy trở lại khay, quay mặt trắng về phía sẽ được in.",
                    "2. Put the whole stack back in the tray, blank side facing the print side.",
                ));
                ui.label(tr("3. Bấm In mặt sau.", "3. Press Print back sides."));
                ui.add_space(4.0);
                ui.checkbox(
                    &mut p.set.back_reversed,
                    tr("Đảo thứ tự mặt sau", "Reverse the back sides"),
                )
                .on_hover_text(tr(
                    "Bật khi tờ được kéo vào đầu tiên là tờ in cuối cùng.",
                    "Turn on when the sheet fed first is the one printed last.",
                ));
                ui.checkbox(
                    &mut p.set.back_turned,
                    tr("Xoay mặt sau 180°", "Rotate the back sides 180°"),
                )
                .on_hover_text(tr(
                    "Bật khi mặt sau in ra bị ngược đầu so với mặt trước.",
                    "Turn on when the back comes out upside down.",
                ));
                ui.weak(tr(
                    "Mỗi máy in nạp giấy một kiểu: nên thử trước với tài liệu 4 trang. App nhớ hai lựa chọn này.",
                    "Printers feed paper differently: try a 4-page document first. These two options are remembered.",
                ));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    go = ui
                        .add_enabled(
                            p.job.is_none(),
                            egui::Button::new(tr("In mặt sau", "Print back sides")),
                        )
                        .clicked();
                    drop_it = ui
                        .button(tr("Bỏ, không in mặt sau", "Skip the back sides"))
                        .clicked();
                });
            });
        if drop_it {
            p.back = None;
        } else if go && let Some(b) = p.back.take() {
            let sheets = plan::arrange_back(
                &b.job.sheets,
                p.set.back_reversed,
                p.set.back_turned,
                &b.papers,
            );
            let job = Job {
                sheets,
                ..b.job.clone()
            };
            let pdf = b.pdf.clone();
            if let Err(e) = p.launch(ctx, job, pdf, Some(b.clone()), true) {
                p.back = Some(b);
                self.status = format!("{}: {e}", tr("In lỗi", "Printing failed"));
            }
            self.settings.print.back_reversed = p.set.back_reversed;
            self.settings.print.back_turned = p.set.back_turned;
            self.settings.save();
        }
    }

    /// Nhận tiến độ của lệnh in đang chạy.
    fn drive_print(&mut self) {
        let Some(j) = self.print.job.as_mut() else {
            return;
        };
        let end: Result<bool, String> = loop {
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
        // mặt trước xong thì tới mặt sau; mặt sau hỏng hoặc bị huỷ thì cho in lại
        if (end == Ok(true)) != j.is_back {
            self.print.back = j.back.take();
        }
        if let Some(b) = &mut self.print.batch {
            match &end {
                Ok(true) if !j.is_back => b.done += 1,
                Ok(true) => {}
                // người dùng dừng: bỏ cả các tài liệu còn lại
                Ok(false) => b.queue.clear(),
                // máy in lỗi thì các file sau cũng sẽ lỗi: dừng và báo
                Err(e) => {
                    b.failed.push(format!("{}: {e}", j.title));
                    b.failed.extend(
                        b.queue
                            .drain(..)
                            .map(|x| format!("{}: {}", x.name, tr("chưa in", "not printed"))),
                    );
                }
            }
        }
        self.status = match end {
            Ok(true) if j.to_file.is_some() => format!(
                "{} {}",
                tr("Đã ghi lệnh in vào", "Print file saved:"),
                j.to_file.take().unwrap_or_default().display()
            ),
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
        let text = match &self.print.batch {
            Some(b) => format!(
                "[{}/{}] {text}",
                (b.total - b.queue.len()).min(b.total),
                b.total
            ),
            None => text,
        };
        ui.add(
            egui::ProgressBar::new(j.done as f32 / j.total.max(1) as f32)
                .desired_width(170.0)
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

/// Tên tài liệu không kèm dấu * của bản chưa lưu.
fn clean_title(d: &super::tab::DocSlot) -> String {
    d.title().trim_end_matches('*').to_string()
}

/// File cho mặt sau khi vừa in ra file vừa in hai mặt thủ công.
fn back_file(f: &std::path::Path) -> PathBuf {
    let stem = f.file_stem().unwrap_or_default().to_string_lossy();
    let ext = f.extension().unwrap_or_default().to_string_lossy();
    f.with_file_name(format!("{stem}-mat-sau.{ext}"))
}

/// Chú thích của các trang sẽ in, cho bảng tổng hợp.
fn read_notes(ed: &Editor, pages: &[Src]) -> Vec<Note> {
    let mut out = vec![];
    for &(page, ..) in pages {
        for a in ed.annots(page).unwrap_or_default() {
            if !a.editable() {
                continue;
            }
            let (kind, text) = match &a.spec {
                Some(s) => (
                    super::annotui::kind_name(s.kind).to_string(),
                    s.text.clone(),
                ),
                None => (a.subtype.clone(), String::new()),
            };
            let text = if text.is_empty() { a.contents } else { text };
            let mut head = format!("{} {} · {kind}", tr("Trang", "Page"), page + 1);
            for part in [a.author, pdfedit::engine::pretty_date(&a.date)] {
                if !part.trim().is_empty() {
                    head = format!("{head} · {part}");
                }
            }
            out.push(Note { head, text });
        }
    }
    out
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
    /// Lưu / dùng lại cấu hình theo tên.
    fn preset_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let now = self.presets.iter().position(|(_, s)| {
                // máy in có thể đã đổi vì máy cũ không còn
                PrintSettings {
                    printer: self.set.printer.clone(),
                    ..s.clone()
                } == self.set
            });
            let name = now.map_or(tr("Cấu hình đã lưu", "Saved presets"), |i| {
                self.presets[i].0.as_str()
            });
            let mut pick = None;
            egui::ComboBox::from_id_salt("print_preset")
                .width(200.0)
                .selected_text(name)
                .show_ui(ui, |ui| {
                    if self.presets.is_empty() {
                        ui.weak(tr("Chưa có cấu hình nào", "No presets yet"));
                    }
                    for (i, (name, _)) in self.presets.iter().enumerate() {
                        if ui.selectable_label(now == Some(i), name).clicked() {
                            pick = Some(i);
                        }
                    }
                });
            if let Some(i) = pick {
                let set = self.presets[i].1.clone();
                let printer = set
                    .printer
                    .clone()
                    .filter(|p| self.printers.contains(p))
                    .or(self.set.printer.clone());
                self.preset_name = self.presets[i].0.clone();
                self.pick_printer(printer.clone());
                self.set = PrintSettings { printer, ..set };
                self.devmode = None;
                self.sheet = 0;
            }
            ui.menu_button(tr("Lưu…", "Save…"), |ui| {
                ui.label(tr("Tên cấu hình", "Preset name"));
                let r = ui.text_edit_singleline(&mut self.preset_name);
                let name = self.preset_name.trim().to_string();
                let old = self.presets.iter().position(|(n, _)| *n == name);
                let label = if old.is_some() {
                    tr("Ghi đè", "Replace")
                } else {
                    tr("Lưu", "Save")
                };
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let click = ui
                    .add_enabled(!name.is_empty(), egui::Button::new(label))
                    .clicked();
                if (click || enter) && !name.is_empty() {
                    match old {
                        Some(i) => self.presets[i].1 = self.set.clone(),
                        None => self.presets.push((name, self.set.clone())),
                    }
                    self.presets_changed = true;
                    ui.close();
                }
            })
            .response
            .on_hover_text(tr(
                "Lưu máy in, giấy, tỉ lệ, bố cục, nội dung. Không gồm số bản, khoảng trang và \
                 thiết lập riêng trong Thuộc tính của máy in.",
                "Saves printer, paper, scale, layout and content. Copies, page range and the \
                 driver's own Properties are not included.",
            ));
            if let Some(i) = now
                && ui
                    .button("🗑")
                    .on_hover_text(tr("Xoá cấu hình này", "Delete this preset"))
                    .clicked()
            {
                self.presets.remove(i);
                self.presets_changed = true;
            }
        });
    }

    /// Danh sách tài liệu in kèm bằng cùng thiết lập.
    fn more_files(&mut self, ui: &mut egui::Ui, tabs: &[u64]) {
        heading(ui, tr("In kèm tài liệu khác", "Also print other documents"));
        let mut remove = None;
        egui::Grid::new("print_more").num_columns(3).show(ui, |ui| {
            for (i, m) in self.more.iter_mut().enumerate() {
                ui.add_sized(
                    [210.0, 20.0],
                    egui::Label::new(format!("{} ({})", m.name, m.pages)).truncate(),
                )
                .on_hover_text(&m.name);
                ui.add_sized(
                    [110.0, 22.0],
                    egui::TextEdit::singleline(&mut m.range)
                        .hint_text(tr("mọi trang", "all pages")),
                );
                if ui.button("✕").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
        if let Some(i) = remove {
            self.more.remove(i);
        }
        ui.horizontal(|ui| {
            if ui.button(tr("Thêm file…", "Add files…")).clicked()
                && let Some(files) = rfd::FileDialog::new()
                    .add_filter(tr("PDF / Ảnh", "PDF / Images"), &super::OPEN_EXT)
                    .pick_files()
            {
                self.add_errors.clear();
                self.adding.extend(files.into_iter().map(Source::File));
            }
            if ui
                .add_enabled(
                    !tabs.is_empty(),
                    egui::Button::new(tr("Thêm tab đang mở", "Add open tabs")),
                )
                .clicked()
            {
                self.add_errors.clear();
                self.adding.extend(tabs.iter().map(|&t| Source::Doc(t)));
            }
            if !self.adding.is_empty() {
                ui.spinner();
            }
        });
        if !self.more.is_empty() {
            ui.weak(tr(
                "Mỗi tài liệu là một lệnh in riêng, cùng thiết lập với tài liệu đang xem.",
                "Each document is a separate job with the same settings as this one.",
            ));
        }
        for e in &self.add_errors {
            ui.colored_label(ui.visuals().warn_fg_color, e);
        }
    }

    /// Cột thiết lập. Trả về true nếu bấm nút Thuộc tính.
    fn controls(
        &mut self,
        ui: &mut egui::Ui,
        cur_page: usize,
        n: usize,
        selected: &[usize],
        low: bool,
        pick: Option<Option<(usize, [f32; 4])>>,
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
        ui.add_enabled(
            self.more.is_empty(),
            egui::Checkbox::new(&mut self.to_file, tr("In ra file (.prn)", "Print to file (.prn)")),
        )
        .on_hover_text(tr(
            "Ghi lệnh in ra file theo ngôn ngữ của máy in đang chọn, để gửi tới đúng loại máy đó sau.",
            "Saves the job in the selected printer's own language, to be sent to that printer model later.",
        ));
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
        let mode = self.set.arrange.mode;
        ui.add_enabled_ui(mode != Mode::Tile, |ui| {
            let (mut d, was) = (self.duplex(), self.duplex());
            let (all, label): (&[Duplex], fn(Duplex) -> &'static str) = match (mode, can_duplex) {
                (Mode::Booklet, true) => {
                    (&[Duplex::ShortEdge, Duplex::Manual], booklet_duplex_label)
                }
                (Mode::Booklet, false) => (&[Duplex::Manual], booklet_duplex_label),
                (_, true) => (
                    &[
                        Duplex::Off,
                        Duplex::LongEdge,
                        Duplex::ShortEdge,
                        Duplex::Manual,
                    ],
                    duplex_label,
                ),
                (_, false) => (&[Duplex::Off, Duplex::Manual], duplex_label),
            };
            combo(ui, "print_duplex", 200.0, &mut d, all, label);
            if d != was {
                self.set.duplex = d;
            }
        });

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
            combo(
                ui,
                "print_shape",
                150.0,
                &mut self.shape,
                &[Shape::All, Shape::Portrait, Shape::Landscape],
                shape_label,
            );
        });
        ui.checkbox(&mut self.reverse, tr("Đảo thứ tự", "Reverse order"));
        ui.horizontal(|ui| {
            ui.label(match &self.region {
                None => tr("Vùng in: cả trang", "Print area: whole page").to_string(),
                Some(r) => format!(
                    "{} {:.0} × {:.0} mm",
                    tr("Vùng in:", "Print area:"),
                    (r[2] - r[0]) / print::MM,
                    (r[3] - r[1]) / print::MM
                ),
            });
            ui.add_enabled_ui(pick.is_some(), |ui| {
                self.picking = ui
                    .button(tr("Kéo khung…", "Draw…"))
                    .on_hover_text(tr(
                        "Chọn một vùng trên trang. Vùng áp dụng cho mọi trang được in.",
                        "Pick an area on the page. It applies to every printed page.",
                    ))
                    .clicked();
            });
            let seen = pick.flatten();
            if ui
                .add_enabled(
                    seen.is_some(),
                    egui::Button::new(tr("Vùng đang xem", "Current view")),
                )
                .clicked()
                && let Some((page, r)) = seen
            {
                self.set_region(page, r);
            }
            if self.region.is_some()
                && ui
                    .button("✕")
                    .on_hover_text(tr("In cả trang", "Print whole pages"))
                    .clicked()
            {
                self.region = None;
            }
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
        ui.horizontal(|ui| {
            // sách nhỏ luôn dùng tờ giấy ngang
            ui.add_enabled_ui(mode != Mode::Booklet, |ui| {
                combo(
                    ui,
                    "print_orient",
                    180.0,
                    &mut self.set.orient,
                    &[Orient::Auto, Orient::Portrait, Orient::Landscape],
                    orient_label,
                );
            });
            if mode == Mode::Normal {
                ui.checkbox(
                    &mut self.set.paper_auto,
                    tr("Khổ giấy theo từng trang", "Paper size per page"),
                )
                .on_hover_text(tr(
                    "File lẫn A4 và A3: mỗi trang in ra đúng khổ của nó nếu máy in có khổ đó. \
                     Trang không khớp khổ nào thì dùng khổ đang chọn. Nên để khay mặc định.",
                    "Mixed A4 and A3: each page prints on its own size when the printer has it. \
                     Other pages use the selected paper. Leave the tray on default.",
                ));
            }
        });

        heading(ui, tr("Bố cục", "Layout"));
        ui.horizontal(|ui| {
            for (m, name) in [
                (Mode::Normal, tr("Thường", "Normal")),
                (Mode::NUp, tr("Nhiều trang/tờ", "Multiple pages")),
                (Mode::Tile, tr("Chia tờ", "Tile")),
                (Mode::Booklet, tr("Sách nhỏ", "Booklet")),
            ] {
                ui.selectable_value(&mut self.set.arrange.mode, m, name);
            }
        });
        match self.set.arrange.mode {
            Mode::Normal => self.scale_controls(ui),
            _ => arrange_controls(ui, &mut self.set.arrange),
        }

        heading(ui, tr("Nội dung và chất lượng", "Content and quality"));
        ui.horizontal(|ui| {
            combo(
                ui,
                "print_content",
                220.0,
                &mut self.set.content,
                &[Content::All, Content::DocOnly, Content::MarkupsOnly],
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
        ui.add_enabled_ui(!low, |ui| {
            ui.checkbox(
                &mut self.set.vector,
                tr("In vector (chữ và nét sắc hơn)", "Print as vector (sharper text and lines)"),
            )
            .on_hover_text(tr(
                "Gửi chữ và nét vẽ cho máy in thay vì ảnh. Trang có tô sáng, hình trong suốt, chữ chìm \
                 hoặc làm mờ vẫn in như ảnh ở DPI đã chọn. Nếu bản in sai chữ hoặc thiếu hình, hãy tắt mục này.",
                "Sends text and lines instead of an image. Pages with highlights, transparency, a watermark \
                 or dimming still print as images at the chosen DPI. Turn this off if text or graphics print wrongly.",
            ));
        });
        props
    }

    /// Đặt vùng in lấy từ một trang; ban đầu chỉ in trang đó.
    fn set_region(&mut self, page: usize, r: [f32; 4]) {
        self.region = Some(r);
        self.scope = Scope::Range;
        self.range = (page + 1).to_string();
        self.subset = Subset::All;
        self.shape = Shape::All;
        self.sheet = 0;
    }

    /// Làm mờ, đầu / chân trang, chữ chìm.
    fn extras(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add_enabled_ui(self.set.content == Content::All, |ui| {
                ui.checkbox(
                    &mut self.set.dim,
                    tr(
                        "Làm mờ nội dung, nổi chú thích",
                        "Dim content, keep markups",
                    ),
                );
                if self.set.dim {
                    ui.add(
                        egui::DragValue::new(&mut self.set.dim_percent)
                            .range(10..=95)
                            .suffix(" %"),
                    );
                }
            });
        });
        ui.checkbox(
            &mut self.set.summary,
            tr("Kèm bảng tổng hợp chú thích", "Add a comment summary"),
        )
        .on_hover_text(tr(
            "In thêm danh sách chú thích của các trang được in, ở những tờ sau cùng.",
            "Prints a list of the comments on the printed pages, after the document.",
        ));
        let st = &mut self.set.stamp;
        ui.checkbox(&mut st.on, tr("Đầu / chân trang", "Header / footer"));
        if st.on {
            ui.indent("print_stamp", |ui| {
                egui::Grid::new("print_stamp_grid")
                    .num_columns(4)
                    .show(ui, |ui| {
                        ui.label("");
                        ui.weak(tr("Trái", "Left"));
                        ui.weak(tr("Giữa", "Centre"));
                        ui.weak(tr("Phải", "Right"));
                        ui.end_row();
                        for (cells, name) in st
                            .cells
                            .iter_mut()
                            .zip([tr("Đầu", "Header"), tr("Chân", "Footer")])
                        {
                            ui.label(name);
                            for c in cells {
                                ui.add_sized([96.0, 22.0], egui::TextEdit::singleline(c));
                            }
                            ui.end_row();
                        }
                    });
                ui.weak(tr(
                    "Mã: {trang} {tổng} {tờ} {số tờ} {file} {ngày} {giờ}",
                    "Codes: {page} {total} {sheet} {sheets} {file} {date} {time}",
                ));
                ui.horizontal(|ui| {
                    ui.label(tr("Cỡ chữ", "Size"));
                    ui.add(egui::DragValue::new(&mut st.size).range(5.0..=36.0).speed(0.2));
                    ui.label(tr("Cách mép", "From edge"));
                    mm_drag(ui, &mut st.inset_mm, 50.0);
                });
                ui.checkbox(
                    &mut st.reserve,
                    tr("Chừa chỗ, không đè nội dung", "Keep clear of the page content"),
                )
                .on_hover_text(tr(
                    "Trang được thu nhỏ một chút. Ở tỉ lệ 100% trang giữ nguyên cỡ nên chữ vẫn có thể đè lên.",
                    "Pages shrink a little. At 100% the page keeps its size, so text may still overlap.",
                ));
            });
        }
        let w = &mut self.set.watermark;
        ui.checkbox(&mut w.on, tr("Chữ chìm", "Watermark"));
        if w.on {
            ui.indent("print_water", |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut w.text).desired_width(200.0));
                    ui.color_edit_button_srgb(&mut w.color);
                });
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut w.percent)
                            .range(10.0..=100.0)
                            .max_decimals(0)
                            .prefix(tr("Cỡ ", "Size "))
                            .suffix(" %"),
                    );
                    ui.add(
                        egui::DragValue::new(&mut w.angle)
                            .range(-90.0..=90.0)
                            .max_decimals(0)
                            .prefix(tr("Nghiêng ", "Angle "))
                            .suffix("°"),
                    );
                    ui.add(
                        egui::DragValue::new(&mut w.opacity)
                            .range(5.0..=100.0)
                            .max_decimals(0)
                            .prefix(tr("Đậm ", "Opacity "))
                            .suffix(" %"),
                    );
                });
            });
        }
    }

    /// Chữ chìm của một trang trong xem trước, cùng cách tính với lúc in.
    fn preview_watermark(
        &self,
        painter: &egui::Painter,
        it: &pdfedit::print::Placed,
        a: &pdfedit::print::Area,
        k: f32,
        origin: Pos2,
    ) {
        let w = &self.set.watermark;
        let v = plan::visible_box(it, a);
        let (mut bw, mut bh) = (v[2] - v[0], v[3] - v[1]);
        if !w.shown() || bw <= 0.0 || bh <= 0.0 {
            return;
        }
        if it.turn % 2 == 1 {
            (bw, bh) = (bh, bw);
        }
        let [r, g, b] = w.color;
        let mut color = Color32::from_rgb(r, g, b);
        if self.set.gray {
            let l = (r as u32 * 30 + g as u32 * 59 + b as u32 * 11) / 100;
            color = Color32::from_gray(l as u8);
        }
        let color = color.gamma_multiply(w.opacity / 100.0);
        // Luôn dựng chữ ở một cỡ rồi phóng hình. Mỗi cỡ chữ mới thêm một bộ chữ lớn vào atlas font
        // của egui: kéo thanh cỡ / góc một lúc là atlas lên 256 MB, đủ làm cạn VRAM của card 2 GB.
        const REF: f32 = 96.0;
        let galley = painter.layout_no_wrap(
            w.text.trim().to_string(),
            egui::FontId::proportional(REF),
            color,
        );
        let size = w.font_size(bw, bh, galley.size().x / REF) * k;
        let zoom = size.max(1.0) / REF;
        let centre = origin + vec2((v[0] + v[2]) / 2.0 * k, (v[1] + v[3]) / 2.0 * k);
        let angle = (90.0 * it.turn as f32 - w.angle).to_radians();
        let half = egui::emath::Rot2::from_angle(angle) * (galley.size() * zoom / 2.0);
        let mut text = egui::epaint::TextShape::new(Pos2::ZERO, galley, color).with_angle(angle);
        text.transform(egui::emath::TSTransform::from_scaling(zoom));
        text.pos = centre - half;
        painter.add(text);
    }

    fn scale_controls(&mut self, ui: &mut egui::Ui) {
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
    }

    fn preview(
        &mut self,
        ui: &mut egui::Ui,
        doc: &super::tab::DocSlot,
        sheets: &[Sheet],
        papers: &Papers,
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
        let a = papers.get(sheet.paper).area(sheet.landscape);
        let k = ((rect.width() - 20.0) / a.w).min((rect.height() - 20.0) / a.h);
        let page = Rect::from_center_size(rect.center(), vec2(a.w * k, a.h * k));
        painter.rect_filled(
            page.translate(vec2(2.0, 2.0)),
            0.0,
            Color32::from_black_alpha(70),
        );
        painter.rect_filled(page, 0.0, Color32::WHITE);
        let inside = painter.with_clip_rect(page.intersect(rect));
        let on_page = |x: f32, y: f32| page.min + vec2(x * k, y * k);
        let begin = std::time::Instant::now();
        let mut used = vec![];
        for it in &sheet.items {
            let r = Rect::from_min_size(on_page(it.x, it.y), vec2(it.w * k, it.h * k));
            let clip = it.clip.map_or(inside.clip_rect(), |[l, t, r, b]| {
                Rect::from_min_max(on_page(l, t), on_page(r, b)).intersect(inside.clip_rect())
            });
            let painter = inside.with_clip_rect(clip);
            // mặt giấy nhiều trang: vẽ dần qua vài khung hình để giao diện không khựng
            let may_render = begin.elapsed().as_millis() < 40;
            match self.texture(ui, doc, it, r.size(), may_render) {
                Ok(Some((key, id))) => {
                    used.push(key);
                    painter.add(textured(id, r, it.turn));
                    self.preview_watermark(&painter, it, a, k, page.min);
                }
                Ok(None) => {
                    painter.rect_filled(r, 0.0, Color32::from_gray(235));
                    ui.ctx().request_repaint();
                }
                Err(e) => {
                    painter.text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        e,
                        egui::FontId::proportional(12.0),
                        Color32::RED,
                    );
                }
            }
        }
        self.tex.retain(|(key, _)| used.contains(key));
        for m in &sheet.marks {
            match m {
                Mark::Line([x0, y0, x1, y1]) => {
                    inside.line_segment(
                        [on_page(*x0, *y0), on_page(*x1, *y1)],
                        egui::Stroke::new(1.0, Color32::BLACK),
                    );
                }
                // đúng cỡ khi in; nhãn tờ đọc ở dòng chú thích dưới ảnh
                Mark::Text(t) => {
                    inside.text(
                        on_page(t.at[0], t.at[1]),
                        match t.align {
                            Align::Left => egui::Align2::LEFT_TOP,
                            Align::Center => egui::Align2::CENTER_TOP,
                            Align::Right => egui::Align2::RIGHT_TOP,
                        },
                        &t.text,
                        egui::FontId::proportional(t.size * k),
                        Color32::BLACK,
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
            let mut list: Vec<String> = sheet
                .items
                .iter()
                .take(4)
                .map(|p| (p.page + 1).to_string())
                .collect();
            if sheet.items.len() > 4 {
                list.push("…".into());
            }
            line = format!(
                "{} {} · {line} · {} {:.1}%",
                tr("Trang", "Page"),
                list.join(", "),
                tr("tỉ lệ", "scale"),
                it.scale * 100.0
            );
        } else {
            let what = if sheet.marks.is_empty() {
                tr("Mặt trắng", "Blank side")
            } else {
                tr("Tổng hợp chú thích", "Comment summary")
            };
            line = format!("{what} · {line}");
        }
        let a = &self.set.arrange;
        if a.mode == Mode::Tile
            && a.labels
            && sheet.items.iter().any(|p| p.clip.is_some())
            && let Some(t) = sheet.marks.iter().find_map(|m| match m {
                Mark::Text(t) if t.size == plan::MARK_FONT => Some(&t.text),
                _ => None,
            })
        {
            line = format!("{line} · {} {t}", tr("nhãn", "label"));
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

    /// Ảnh một trang; None = chưa có và khung hình này đã hết thời gian render.
    fn texture(
        &mut self,
        ui: &egui::Ui,
        doc: &super::tab::DocSlot,
        it: &pdfedit::print::Placed,
        size: Vec2,
        may_render: bool,
    ) -> Result<Option<(TexKey, egui::TextureId)>, String> {
        let ppp = ui.ctx().pixels_per_point();
        let size = if it.turn % 2 == 1 {
            vec2(size.y, size.x)
        } else {
            size
        };
        // tỉ lệ phóng lớn: trang to hơn khung nhiều lần, không cần render quá 1600 px
        let f = (1600.0 / (size.x.max(size.y) * ppp).max(1.0)).min(1.0);
        let px = |v: f32| ((v * ppp * f).round() as u32).max(8);
        let (w, h) = (px(size.x), px(size.y));
        let ver = doc.ed.page_versions.get(it.page).copied().unwrap_or(0);
        let key = (doc.id, it.page, ver, w, h, self.set.look());
        if let Some((_, t)) = self.tex.iter().find(|(k, _)| *k == key) {
            return Ok(Some((key, t.id())));
        }
        // đang kéo chuột (vd. thanh tỉ lệ): phóng tạm ảnh cũ, thả ra mới render đúng cỡ,
        // không đẩy một ảnh mới tới 10 MB lên GPU ở mỗi khung hình
        if ui.input(|i| i.pointer.any_down())
            && let Some((k, t)) = self
                .tex
                .iter()
                .find(|(k, _)| (k.0, k.1, k.2) == (key.0, key.1, key.2) && k.5 == key.5)
        {
            return Ok(Some((*k, t.id())));
        }
        if !may_render {
            return Ok(None);
        }
        let img =
            print::render::preview(&doc.ed, it.page, w, h, &key.5).map_err(|e| format!("{e:#}"))?;
        let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
        let t = ui
            .ctx()
            .load_texture("print_preview", img, egui::TextureOptions::LINEAR);
        let id = t.id();
        self.tex.push((key, t));
        Ok(Some((key, id)))
    }
}

/// Ảnh trang đặt vào `r`, xoay `turn` lần 90° theo chiều kim đồng hồ (như PDFium khi in).
fn textured(id: egui::TextureId, r: Rect, turn: u8) -> egui::Shape {
    let mut uv: [Pos2; 4] = [
        pos2(0.0, 0.0),
        pos2(1.0, 0.0),
        pos2(1.0, 1.0),
        pos2(0.0, 1.0),
    ];
    uv.rotate_right(turn as usize % 4);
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

/// Lựa chọn riêng của nhiều trang / tờ, chia tờ, sách nhỏ.
fn arrange_controls(ui: &mut egui::Ui, a: &mut Arrange) {
    match a.mode {
        Mode::Normal => {}
        Mode::NUp => {
            ui.horizontal(|ui| {
                for n in [2, 4, 6, 9, 16] {
                    ui.selectable_value(&mut a.per_sheet, n, n.to_string());
                }
                ui.selectable_value(&mut a.per_sheet, 0, tr("Tự nhập", "Custom"));
                if a.per_sheet == 0 {
                    ui.add(egui::DragValue::new(&mut a.grid[0]).range(1..=10))
                        .on_hover_text(tr("Số cột", "Columns"));
                    ui.label("×");
                    ui.add(egui::DragValue::new(&mut a.grid[1]).range(1..=10))
                        .on_hover_text(tr("Số hàng", "Rows"));
                }
            });
            combo(
                ui,
                "print_order",
                220.0,
                &mut a.order,
                &[
                    Order::Across,
                    Order::AcrossRight,
                    Order::Down,
                    Order::DownRight,
                ],
                order_label,
            );
            ui.horizontal(|ui| {
                ui.checkbox(&mut a.border, tr("Khung viền", "Page border"));
                ui.label(tr("Khoảng cách", "Gap"));
                mm_drag(ui, &mut a.gap_mm, 50.0);
            });
        }
        Mode::Tile => {
            ui.horizontal(|ui| {
                ui.label(tr("Tỉ lệ", "Scale"));
                ui.add(
                    egui::DragValue::new(&mut a.tile_percent)
                        .range(10.0..=400.0)
                        .speed(0.5)
                        .max_decimals(1)
                        .suffix(" %"),
                );
                ui.label(tr("Chồng mép", "Overlap"));
                mm_drag(ui, &mut a.overlap_mm, 50.0);
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut a.cut_marks, tr("Dấu cắt", "Cut marks"))
                    .on_hover_text(tr(
                        "Vạch ở giữa phần chồng mép: cắt theo vạch rồi ghép hai tờ sát nhau.",
                        "Ticks in the middle of the overlap: cut there and butt the sheets together.",
                    ));
                ui.checkbox(&mut a.labels, tr("Nhãn tờ", "Sheet labels"))
                    .on_hover_text(tr(
                        "Vd. \"3 · B2 / C4\": trang 3, hàng B, cột 2; tờ cuối là C4.",
                        "E.g. \"3 · B2 / C4\": page 3, row B, column 2; the last sheet is C4.",
                    ));
            });
            ui.checkbox(
                &mut a.tile_large_only,
                tr(
                    "Chỉ chia trang lớn hơn tờ giấy",
                    "Only tile pages larger than the paper",
                ),
            );
        }
        Mode::Booklet => {
            ui.checkbox(
                &mut a.right_binding,
                tr("Gáy bên phải", "Bind on the right"),
            )
            .on_hover_text(tr(
                "Cho sách đọc từ phải sang trái.",
                "For right-to-left reading.",
            ));
            ui.weak(tr(
                "Hai trang mỗi mặt, tự thêm trang trắng cho đủ bội số 4. In xong gấp đôi cả xấp.",
                "Two pages per side, padded with blanks to a multiple of 4. Fold the whole stack.",
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kéo thanh cỡ chữ chìm: (tổng MB đẩy lên GPU, atlas font lớn nhất tính bằng MB).
    fn drag_watermark(text: &str) -> (usize, usize) {
        let ctx = egui::Context::default();
        let area = print::Area {
            w: 595.0,
            h: 842.0,
            left: 0.0,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
        };
        let it = print::Placed {
            page: 0,
            x: 0.0,
            y: 0.0,
            w: 595.0,
            h: 842.0,
            turn: 0,
            scale: 1.0,
            clip: None,
        };
        let mut p = PrintUi::default();
        p.set.watermark.on = true;
        p.set.watermark.text = text.into();
        p.set.watermark.angle = 0.0;
        let (mut sent, mut peak) = (0, 0);
        for i in 0..240 {
            p.set.watermark.percent = 40.0 + i as f32 * 0.25;
            let input = egui::RawInput {
                max_texture_side: Some(8192),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                p.preview_watermark(ui.painter(), &it, &area, 0.45, Pos2::ZERO);
            });
            for d in out.textures_delta.set.iter().flat_map(|(_, d)| d) {
                let [w, h] = d.image.resolution();
                sent += w * h * 4;
                if d.pos.is_none() {
                    peak = peak.max(w * h * 4);
                }
            }
            out.textures_delta.clear();
        }
        (sent >> 20, peak >> 20)
    }

    #[test]
    fn watermark_drag_keeps_font_atlas_small() {
        for text in ["MẬT", "BẢN SAO"] {
            let (sent, peak) = drag_watermark(text);
            println!("{text}: {sent} MB, atlas {peak} MB");
            assert!(peak <= 8 && sent <= 8, "{text}: {sent} MB, atlas {peak} MB");
        }
    }

    fn printer_info(can_duplex: bool) -> PrinterInfo {
        PrinterInfo {
            papers: vec![],
            bins: vec![],
            sizes: vec![],
            extra: vec![],
            can_duplex,
            can_color: true,
            paper: 9,
            metrics: Papers::default().main,
            status: 0,
            offline: false,
        }
    }

    /// Số lần hỏi máy in khi người dùng không đổi gì; `reply` = máy in trả lời thế nào.
    fn count_asks(
        p: &mut PrintUi,
        want: &[i16],
        reply: impl Fn(&Device) -> Result<PrinterInfo, String>,
    ) -> usize {
        for n in 0..20 {
            let Some((d, _)) = p.next_info(want.to_vec()) else {
                return n;
            };
            let r = reply(&d).map(|i| Event::Info(Box::new(i)));
            p.answer(Asking::Info(Box::new(d)), r);
        }
        20
    }

    fn duplex_ui() -> PrintUi {
        let mut p = PrintUi::default();
        p.set.printer = Some("máy in".into());
        p.set.duplex = Duplex::LongEdge;
        p
    }

    #[test]
    fn failing_printer_is_not_asked_forever() {
        // máy in chỉ lỗi khi hỏi ở chế độ hai mặt
        let n = count_asks(&mut duplex_ui(), &[], |d| match d.duplex {
            Duplex::Off => Ok(printer_info(true)),
            _ => Err("Máy in không phản hồi".into()),
        });
        assert_eq!(n, 2);
    }

    #[test]
    fn many_paper_sizes_are_not_asked_forever() {
        let want: Vec<i16> = (1..=40).collect();
        let n = count_asks(&mut duplex_ui(), &want, |_| Ok(printer_info(true)));
        assert_eq!(n, 2);
    }
}
