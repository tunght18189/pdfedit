//! Công cụ Chọn chữ: kéo để bôi đen chữ trên trang (qua được nhiều trang), rồi chép, tô sáng, tìm…
//! Dùng chữ và hộp ký tự của `Editor::page_search_text` nên chọn được cả chữ trong form lồng nhau và
//! lớp chữ OCR ẩn.

use super::i18n::tr;
use super::tab::{Tab, d2s, view_geom};
use super::{App, Tool, annotui};
use eframe::egui::{self, Color32, Painter, Pos2, Rect};
use pdfedit::engine::link::{LinkTarget, web_address};
use pdfedit::engine::{AnnotKind, AnnotSpec, Editor, PageText, RedactMark, rects_for_range};
use pdfedit::geom::{R, Region};

/// (trang, chỉ số ký tự trong `PageText`)
type At = (usize, usize);

/// Vùng chữ đang chọn; hai đầu đều tính là được chọn.
#[derive(Clone, Copy, Debug)]
pub struct TextSel {
    pub anchor: At,
    pub head: At,
    /// phiên bản tài liệu lúc chọn: tài liệu đổi thì bỏ lựa chọn
    ver: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    Word,
    Line,
}

/// Ký tự gần điểm (x, y) nhất. Ưu tiên cùng dòng: lệch dọc tính nặng hơn lệch ngang.
fn nearest(t: &PageText, x: f32, y: f32) -> Option<usize> {
    t.boxes
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            let b = b.as_ref()?;
            let dx = (b.x0 - x).max(x - b.x1).max(0.0);
            let dy = (b.y0 - y).max(y - b.y1).max(0.0);
            Some((i, dx * dx + dy * dy * 400.0))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

fn is_break(c: char) -> bool {
    matches!(c, '\r' | '\n')
}

/// Từ hoặc dòng chứa ký tự `i`.
fn unit_at(t: &PageText, i: usize, unit: Unit) -> (usize, usize) {
    let same = |k: usize| match unit {
        Unit::Word => {
            let word = |c: char| c.is_alphanumeric() || c == '_';
            k == i || word(t.chars[k]) && word(t.chars[i])
        }
        Unit::Line => !is_break(t.chars[k]),
    };
    let from = (0..=i).rev().take_while(|&k| same(k)).last().unwrap_or(i);
    let to = (i..t.chars.len())
        .take_while(|&k| same(k))
        .last()
        .unwrap_or(i);
    (from, to)
}

/// Chữ thuần để đưa vào clipboard.
fn clean(chars: &[char]) -> String {
    chars
        .iter()
        .filter(|c| **c != '\r')
        // \u{2}: gạch nối cuối dòng
        .map(|&c| if c == '\u{2}' { '-' } else { c })
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

impl TextSel {
    /// Bắt đầu chọn từ điểm (x, y) toạ độ trang. None nếu trang không có chữ.
    pub fn start(ed: &Editor, page: usize, x: f32, y: f32) -> Option<TextSel> {
        let i = nearest(&ed.page_search_text(page), x, y)?;
        Some(TextSel {
            anchor: (page, i),
            head: (page, i),
            ver: ed.version(),
        })
    }

    pub fn extend(&mut self, ed: &Editor, page: usize, x: f32, y: f32) {
        if let Some(i) = nearest(&ed.page_search_text(page), x, y) {
            self.head = (page, i);
        }
    }

    /// Chọn từ / dòng nằm ngay dưới điểm (x, y).
    pub fn unit(ed: &Editor, page: usize, x: f32, y: f32, unit: Unit) -> Option<TextSel> {
        if !over_text(ed, page, x, y) {
            return None;
        }
        let t = ed.page_search_text(page);
        let i = nearest(&t, x, y)?;
        let (from, to) = unit_at(&t, i, unit);
        Some(TextSel {
            anchor: (page, from),
            head: (page, to),
            ver: ed.version(),
        })
    }

    pub fn whole_page(ed: &Editor, page: usize) -> Option<TextSel> {
        let t = ed.page_search_text(page);
        let from = t.boxes.iter().position(Option::is_some)?;
        let to = t.boxes.iter().rposition(Option::is_some)?;
        Some(TextSel {
            anchor: (page, from),
            head: (page, to),
            ver: ed.version(),
        })
    }

    pub fn valid(&self, ed: &Editor) -> bool {
        self.ver == ed.version()
    }

    /// Khoảng ký tự được chọn trên trang `page`.
    fn range(&self, page: usize, len: usize) -> Option<(usize, usize)> {
        let (a, b) = (self.anchor.min(self.head), self.anchor.max(self.head));
        if len == 0 || page < a.0 || page > b.0 {
            return None;
        }
        let from = if page == a.0 { a.1 } else { 0 };
        let to = if page == b.0 { b.1 } else { len - 1 };
        (from < len).then_some((from, to.min(len - 1)))
    }

    fn pages(&self) -> std::ops::RangeInclusive<usize> {
        self.anchor.0.min(self.head.0)..=self.anchor.0.max(self.head.0)
    }

    pub fn text(&self, ed: &Editor) -> String {
        let parts: Vec<String> = self
            .pages()
            .filter_map(|p| {
                let t = ed.page_search_text(p);
                let (from, to) = self.range(p, t.chars.len())?;
                Some(clean(&t.chars[from..=to]))
            })
            .collect();
        parts.join("\n")
    }

    /// Các hình chữ nhật (toạ độ trang) phủ chữ được chọn trên một trang, mỗi dòng một hình.
    fn rects(&self, ed: &Editor, page: usize) -> Vec<R> {
        let t = ed.page_search_text(page);
        match self.range(page, t.chars.len()) {
            Some((from, to)) => rects_for_range(&t.chars, &t.boxes, from, to),
            None => vec![],
        }
    }

    /// Trang và khung của dòng đầu tiên được chọn.
    pub fn start_rect(&self, ed: &Editor) -> Option<(usize, R)> {
        self.pages()
            .find_map(|p| Some((p, *self.rects(ed, p).first()?)))
    }

    fn contains(&self, ed: &Editor, page: usize, x: f32, y: f32) -> bool {
        self.rects(ed, page).iter().any(|r| r.contains(x, y))
    }

    pub fn paint(
        &self,
        painter: &Painter,
        ed: &Editor,
        page: usize,
        screen: Rect,
        zoom: f32,
        rot: u8,
    ) {
        if !self.pages().contains(&page) {
            return;
        }
        let Ok(g) = view_geom(ed, page, rot) else {
            return;
        };
        for r in self.rects(ed, page) {
            let d = r.transform(&g.to_disp);
            painter.rect_filled(
                Rect::from_min_max(
                    d2s(screen, zoom, Pos2::new(d.x0, d.y0)),
                    d2s(screen, zoom, Pos2::new(d.x1, d.y1)),
                ),
                0.0,
                Color32::from_rgba_unmultiplied(40, 110, 230, 80),
            );
        }
    }
}

/// Điểm (x, y) có nằm trên / sát chữ không.
pub fn over_text(ed: &Editor, page: usize, x: f32, y: f32) -> bool {
    ed.page_search_text(page)
        .boxes
        .iter()
        .flatten()
        .any(|b| x >= b.x0 - 3.0 && x <= b.x1 + 3.0 && y >= b.y0 - 2.0 && y <= b.y1 + 2.0)
}

/// Hộp thoại gắn liên kết cho chữ đang chọn.
pub struct LinkDialog {
    url: String,
    marks: Vec<(usize, Vec<R>)>,
    tab: u64,
    ver: u64,
}

/// Mở liên kết trong file PDF; chỉ địa chỉ web và thư, không mở file hay lệnh.
pub(super) fn open_link(ctx: &egui::Context, uri: &str) {
    if let Some(u) = web_address(uri) {
        ctx.open_url(egui::OpenUrl::new_tab(u));
    }
}

/// Mã hoá chuỗi cho địa chỉ web.
fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Một dòng, gọn khoảng trắng, tối đa `max` ký tự (dùng làm từ khoá tìm).
pub(super) fn one_line(s: &str, max: usize) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

impl App {
    /// Chữ đang chọn ở tab hiện tại; None nếu không có.
    pub(super) fn selected_text(&self) -> Option<String> {
        let (t, d) = cur_ref!(self)?;
        let s = t.tsel.as_ref().filter(|s| s.valid(&d.ed))?;
        Some(s.text(&d.ed)).filter(|s| !s.trim().is_empty())
    }

    pub(super) fn copy_text_selection(&mut self) {
        let Some(s) = self.selected_text() else {
            return;
        };
        let n = s.chars().count();
        // Windows: nhiều ứng dụng chỉ hiểu \r\n
        let s = if cfg!(windows) {
            s.replace('\n', "\r\n")
        } else {
            s
        };
        self.status = match arboard::Clipboard::new().and_then(|mut c| c.set_text(s)) {
            Ok(()) => format!(
                "{} {n} {}",
                tr("Đã chép", "Copied"),
                tr("ký tự.", "characters.")
            ),
            Err(e) => format!("{}: {e}", tr("Lỗi clipboard", "Clipboard error")),
        };
    }

    /// Chọn mọi chữ của trang đang xem (chuyển sang công cụ Chọn chữ).
    pub(super) fn select_page_text(&mut self) {
        self.set_tool(Tool::SelectText);
        let mut found = false;
        if let Some((t, d)) = cur!(self) {
            t.tsel = TextSel::whole_page(&d.ed, t.page);
            found = t.tsel.is_some();
        }
        if !found {
            self.status = tr(
                "Trang này không có chữ để chọn. Nếu là bản scan, hãy chạy OCR trước.",
                "This page has no text to select. If it is a scan, run OCR first.",
            )
            .into();
        }
    }

    /// Tô sáng / gạch chân / gạch ngang chữ đang chọn.
    pub(super) fn mark_text_selection(&mut self, kind: AnnotKind) {
        let style = annotui::style_for(&self.settings.annot_styles, kind);
        let author = self.settings.author.clone();
        let Some((t, d)) = cur!(self) else { return };
        let Some(s) = t.tsel.take().filter(|s| s.valid(&d.ed)) else {
            return;
        };
        let marks: Vec<(usize, Vec<R>)> = s.pages().map(|p| (p, s.rects(&d.ed, p))).collect();
        let mut err = None;
        for (p, rects) in marks.into_iter().filter(|(_, r)| !r.is_empty()) {
            let mut spec = AnnotSpec::new(kind, style.clone());
            spec.author = author.clone();
            spec.quads = rects
                .iter()
                .map(|r| [r.x0, r.y1, r.x1, r.y1, r.x0, r.y0, r.x1, r.y0])
                .collect();
            if let Err(e) = d.ed.add_annot(p, &spec) {
                err = Some(e);
            }
        }
        t.after_doc_change(&d.ed);
        self.status = match err {
            Some(e) => format!("{}: {e}", tr("Lỗi", "Error")),
            None => format!(
                "{} {}",
                tr("Đã thêm", "Added"),
                annotui::kind_name(kind).to_lowercase()
            ),
        };
    }

    /// Đánh dấu chữ đang chọn để bôi đen.
    fn redact_text_selection(&mut self) {
        let Some((t, d)) = cur!(self) else { return };
        let Some(s) = t.tsel.take().filter(|s| s.valid(&d.ed)) else {
            return;
        };
        let marks = s
            .pages()
            .flat_map(|page| {
                s.rects(&d.ed, page).into_iter().map(move |r| RedactMark {
                    page,
                    region: Region::Rect(r),
                })
            })
            .collect();
        self.add_redact_marks(marks);
    }

    /// Đọc chữ đang chọn (không chọn gì thì đọc trang đang xem). Đang đọc thì dừng.
    pub(super) fn read_aloud(&mut self) {
        if self.speech.take().is_some_and(|s| !s.finished()) {
            self.status = tr("Đã dừng đọc.", "Stopped reading.").into();
            return;
        }
        let text = self.selected_text().or_else(|| {
            let (t, d) = cur_ref!(self)?;
            Some(TextSel::whole_page(&d.ed, t.page)?.text(&d.ed))
        });
        let Some(text) = text else {
            self.status = tr(
                "Trang này không có chữ để đọc. Nếu là bản scan, hãy chạy OCR trước.",
                "This page has no text to read. If it is a scan, run OCR first.",
            )
            .into();
            return;
        };
        self.status = match pdfedit::speech::speak(&text) {
            Ok((s, missing)) => {
                let silent = s.finished();
                self.speech = Some(s);
                if missing.is_empty() {
                    tr(
                        "Đang đọc… (chạy lại lệnh để dừng)",
                        "Reading… (run again to stop)",
                    )
                    .into()
                } else {
                    let names: Vec<&str> = missing
                        .iter()
                        .map(|l| match *l {
                            "vi" => tr("tiếng Việt", "Vietnamese"),
                            "zh" => tr("tiếng Trung", "Chinese"),
                            "ja" => tr("tiếng Nhật", "Japanese"),
                            "ko" => tr("tiếng Hàn", "Korean"),
                            _ => tr("tiếng Anh", "English"),
                        })
                        .collect();
                    format!(
                        "{}{} {}. {}",
                        if silent {
                            ""
                        } else {
                            tr(
                                "Đang đọc, bỏ qua một phần. ",
                                "Reading, some text skipped. ",
                            )
                        },
                        tr("Máy chưa cài giọng đọc", "No voice installed for"),
                        names.join(", "),
                        tr(
                            "Cài trong Windows: Cài đặt → Thời gian & ngôn ngữ → Giọng nói.",
                            "Install it in Windows Settings → Time & language → Speech.",
                        )
                    )
                }
            }
            Err(e) => format!("{}: {e}", tr("Không đọc được", "Cannot read aloud")),
        };
    }

    fn open_link_dialog(&mut self, text: &str) {
        let Some((t, d)) = cur_ref!(self) else { return };
        let Some(s) = t.tsel.filter(|s| s.valid(&d.ed)) else {
            return;
        };
        let marks = s.pages().map(|p| (p, s.rects(&d.ed, p))).collect();
        self.link_dlg = Some(LinkDialog {
            // chữ đang chọn vốn là địa chỉ thì điền sẵn
            url: web_address(text).unwrap_or_default(),
            marks,
            tab: t.id,
            ver: d.ed.version(),
        });
    }

    pub(super) fn link_dialog(&mut self, ctx: &egui::Context) {
        let same = cur_ref!(self)
            .zip(self.link_dlg.as_ref())
            .is_some_and(|((t, d), l)| t.id == l.tab && d.ed.version() == l.ver);
        if !same {
            self.link_dlg = None;
        }
        let Some(l) = &mut self.link_dlg else { return };
        let (mut go, mut cancel) = (false, false);
        egui::Window::new(tr("Tạo liên kết", "Create link"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, egui::Vec2::new(0.0, 80.0))
            .show(ctx, |ui| {
                ui.label(tr("Địa chỉ web hoặc email:", "Web or email address:"));
                let r = ui.add(
                    egui::TextEdit::singleline(&mut l.url)
                        .desired_width(340.0)
                        .hint_text("https://…"),
                );
                if !r.has_focus() && !r.lost_focus() {
                    r.request_focus();
                }
                let ok = web_address(&l.url).is_some();
                ui.horizontal(|ui| {
                    go = ui
                        .add_enabled(ok, egui::Button::new(tr("Tạo", "Create")))
                        .clicked()
                        || ok && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    cancel = ui.button(tr("Huỷ", "Cancel")).clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Escape));
                });
            });
        if cancel {
            self.link_dlg = None;
        } else if go
            && let Some(l) = self.link_dlg.take()
            && let Some((t, d)) = cur!(self)
        {
            let mut res = Ok(());
            for (p, rects) in l.marks.iter().filter(|(_, r)| !r.is_empty()) {
                res = res.and(d.ed.add_web_link(*p, rects, &l.url));
            }
            t.after_doc_change(&d.ed);
            self.status = match res {
                Ok(()) => tr(
                    "Đã tạo liên kết. Dùng công cụ Pan bấm vào để mở.",
                    "Link created. Click it with the Pan tool to open it.",
                )
                .into(),
                Err(e) => format!("{}: {e}", tr("Lỗi", "Error")),
            };
        }
    }

    /// Mục menu cho liên kết nằm dưới chỗ bấm phải (nếu có).
    pub(super) fn link_items(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // chỉ dò một lần cho mỗi chỗ bấm: menu vẽ lại liên tục
        let Some((pg, d)) = self.ctx_point else {
            return;
        };
        let found = {
            let Some((t, doc)) = cur_ref!(self) else {
                return;
            };
            let key = egui::Id::unique("link_ctx").with((
                t.id,
                doc.ed.version(),
                pg,
                d.x.to_bits(),
                d.y.to_bits(),
            ));
            let id = egui::Id::unique("link_ctx_cache");
            type Hit = (egui::Id, Option<LinkTarget>);
            match ctx.data(|m| m.get_temp::<Hit>(id)) {
                Some((k, v)) if k == key => v,
                _ => {
                    let v = view_geom(&doc.ed, pg, t.view_rot).ok().and_then(|g| {
                        let (x, y) = g.to_page.apply(d.x, d.y);
                        doc.ed.link_at(pg, x, y)
                    });
                    ctx.data_mut(|m| m.insert_temp::<Hit>(id, (key, v.clone())));
                    v
                }
            }
        };
        let Some(target) = found else { return };
        match target {
            LinkTarget::Page(p) => {
                if ui
                    .button(format!("{} {}", tr("Đi tới trang", "Go to page"), p + 1))
                    .clicked()
                {
                    self.goto_abs(p);
                    ui.close();
                }
            }
            LinkTarget::Uri(u) => {
                if ui
                    .add_enabled(
                        web_address(&u).is_some(),
                        egui::Button::new(tr("Mở liên kết", "Open link")),
                    )
                    .on_hover_text(&u)
                    .clicked()
                {
                    open_link(ctx, &u);
                    ui.close();
                }
                if ui
                    .button(tr("Chép địa chỉ liên kết", "Copy link address"))
                    .clicked()
                {
                    let _ = arboard::Clipboard::new().and_then(|mut c| c.set_text(u));
                    ui.close();
                }
            }
        }
        ui.separator();
    }

    /// Bấm phải khi dùng công cụ Chọn chữ: ngoài vùng đang chọn thì chọn từ dưới con trỏ.
    pub(super) fn text_secondary_click(tab: &mut Tab, ed: &Editor, page: usize, x: f32, y: f32) {
        tab.sel = None;
        tab.asel = None;
        if !tab
            .tsel
            .is_some_and(|s| s.valid(ed) && s.contains(ed, page, x, y))
        {
            tab.tsel = TextSel::unit(ed, page, x, y, Unit::Word);
        }
    }

    /// Menu chuột phải trên chữ đang chọn. Trả về false nếu không có chữ nào được chọn.
    pub(super) fn text_context_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        let Some(text) = self.selected_text() else {
            return false;
        };
        self.link_items(ui, ctx);
        if self.cmd_item(ui, ctx, "edit.copy") {
            ui.close();
        }
        ui.separator();
        for (k, vi, en) in [
            (AnnotKind::Highlight, "Tô sáng chữ", "Highlight text"),
            (AnnotKind::Underline, "Gạch chân chữ", "Underline text"),
            (AnnotKind::StrikeOut, "Gạch ngang chữ", "Strikeout text"),
        ] {
            if ui.button(tr(vi, en)).clicked() {
                self.mark_text_selection(k);
                ui.close();
            }
        }
        if ui
            .button(tr("Đánh dấu bôi đen", "Mark for redaction"))
            .clicked()
        {
            self.redact_text_selection();
            ui.close();
        }
        if self.cmd_item(ui, ctx, "bookmark.add") {
            ui.close();
        }
        if ui.button(tr("Tạo liên kết…", "Create link…")).clicked() {
            self.open_link_dialog(&text);
            ui.close();
        }
        ui.separator();
        if ui
            .button(tr("Sửa dòng chữ này", "Edit this text"))
            .clicked()
        {
            self.edit_text_at_ctx();
            ui.close();
        }
        ui.separator();
        if ui
            .button(tr("Tìm trong tài liệu", "Find in document"))
            .clicked()
        {
            self.find_open();
            if let Some((t, _)) = cur!(self) {
                t.find.query = one_line(&text, 200);
            }
            ui.close();
        }
        if ui
            .button(tr("Tìm trên Google", "Search with Google"))
            .on_hover_text(tr(
                "Mở trình duyệt và gửi chữ đang chọn tới Google.",
                "Opens your browser and sends the selected text to Google.",
            ))
            .clicked()
        {
            ctx.open_url(egui::OpenUrl::new_tab(format!(
                "https://www.google.com/search?q={}",
                url_encode(&one_line(&text, 300))
            )));
            ui.close();
        }
        if self.cmd_item(ui, ctx, "edit.read_aloud") {
            ui.close();
        }
        ui.separator();
        if self.cmd_item(ui, ctx, "edit.select_page_text") {
            ui.close();
        }
        true
    }

    /// Mở ô sửa chữ tại chỗ vừa bấm phải.
    fn edit_text_at_ctx(&mut self) {
        let point = self.ctx_point;
        self.set_tool(Tool::EditText);
        let fit = self.text_fit;
        let Some((tab, doc)) = cur!(self) else { return };
        let Some((pg, d)) = point else { return };
        let Ok(g) = view_geom(&doc.ed, pg, tab.view_rot) else {
            return;
        };
        let (x, y) = g.to_page.apply(d.x, d.y);
        self.text_edit = Some(super::textool::TextEditState::start(
            &doc.ed, tab.id, pg, x, y, fit, true,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mỗi ký tự rộng 10, dòng cao 10; xuống dòng ở `\n`.
    fn page(s: &str) -> PageText {
        let (mut x, mut y) = (0.0, 100.0);
        let mut boxes = vec![];
        for c in s.chars() {
            if c == '\n' {
                (x, y) = (0.0, y - 20.0);
                boxes.push(None);
                continue;
            }
            boxes.push((c != ' ').then_some(R {
                x0: x,
                y0: y,
                x1: x + 10.0,
                y1: y + 10.0,
            }));
            x += 10.0;
        }
        PageText {
            chars: s.chars().collect(),
            boxes,
        }
    }

    #[test]
    fn chon_tu_va_dong() {
        let t = page("Wǒ jiā yǒu\nsān kǒu");
        let i = nearest(&t, 45.0, 105.0).expect("ký tự");
        assert_eq!(unit_at(&t, i, Unit::Word), (3, 5));
        assert_eq!(unit_at(&t, i, Unit::Line), (0, 9));
        // kéo quá cuối dòng: lấy ký tự cuối của đúng dòng đó
        assert_eq!(nearest(&t, 400.0, 82.0), Some(17));
    }

    #[test]
    fn khoang_chon_qua_nhieu_trang() {
        let s = TextSel {
            anchor: (3, 2),
            head: (1, 5),
            ver: 0,
        };
        assert_eq!(s.range(0, 10), None);
        assert_eq!(s.range(1, 10), Some((5, 9)));
        assert_eq!(s.range(2, 4), Some((0, 3)));
        assert_eq!(s.range(2, 0), None);
        assert_eq!(s.range(3, 10), Some((0, 2)));
    }

    #[test]
    fn chu_sach_va_dia_chi_web() {
        let c: Vec<char> = "a\u{2}\r\nb\u{0}".chars().collect();
        assert_eq!(clean(&c), "a-\nb");
        assert_eq!(url_encode("Wǒ a"), "W%C7%92%20a");
        assert_eq!(one_line(" a \n b  c", 3), "a b");
    }
}
