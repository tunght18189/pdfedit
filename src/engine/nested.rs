//! Chữ nằm trong nhóm lồng nhau (Form XObject), hay gặp ở PDF do Chrome / Canva / Google Docs xuất.
//!
//! PDFium đọc được đối tượng bên trong form nhưng không ghi lại được nội dung form. Vì vậy:
//! - Đọc: duyệt mọi lớp form, chữ bên trong mang chỉ số ảo từ [`NESTED`] trở lên.
//! - Sửa: `lift` gỡ đúng các lệnh vẽ chữ đó khỏi dòng lệnh của form (mọi byte khác giữ nguyên),
//!   vẽ lại chúng ở cấp trang, đúng chỗ cũ. Sau đó chúng là đối tượng chữ bình thường.

use super::*;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::HashMap;

/// Chỉ số ảo của chữ nằm trong form: `NESTED + thứ tự` khi duyệt trang.
pub(crate) const NESTED: usize = 1 << 30;
const MAX_DEPTH: usize = 12;
/// File lớn hơn cỡ này thì chỉ ghi lại một trang thay vì cả tài liệu (nhanh hơn, nhưng mục lục và
/// liên kết trỏ tới trang đó có thể mất đích).
const WHOLE_DOC_MAX: usize = 80 << 20;

/// Đường đi tới một form: thứ tự của form ở từng lớp (chỉ đếm form, không đếm loại khác).
pub(crate) type FormPath = Vec<usize>;

/// Một đối tượng gặp khi duyệt trang.
pub(crate) struct Leaf<'a, 'b> {
    pub obj: &'a PdfPageObject<'b>,
    /// toạ độ của đối tượng -> toạ độ trang
    pub outer: Affine,
    /// chỉ số trên trang; với chữ trong form là chỉ số ảo; None với loại khác trong form
    pub index: Option<usize>,
    /// các form chứa nó; rỗng = nằm thẳng trên trang
    pub(super) path: &'a [usize],
}

impl Leaf<'_, '_> {
    pub fn bounds(&self) -> Option<R> {
        let r = quad_to_r(&self.obj.bounds().ok()?);
        Some(if self.path.is_empty() {
            r
        } else {
            r.transform(&self.outer)
        })
    }
}

/// Số lệnh vẽ chữ và số form trong mỗi lớp, để đối chiếu với dòng lệnh trước khi sửa.
#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub(crate) struct Count {
    texts: usize,
    forms: usize,
}

struct Walk<'f> {
    texts: usize,
    counts: HashMap<FormPath, Count>,
    f: &'f mut dyn FnMut(&Leaf),
}

impl Walk<'_> {
    fn visit(&mut self, i: usize, o: &PdfPageObject, outer: &Affine, path: &mut FormPath) {
        let c = self.counts.entry(path.clone()).or_default();
        if let Some(form) = o.as_x_object_form_object() {
            let nth = c.forms;
            c.forms += 1;
            let m = form
                .matrix()
                .map(|m| to_affine(&m))
                .unwrap_or(Affine::IDENTITY);
            if path.len() < MAX_DEPTH {
                path.push(nth);
                let inner = m.then(outer);
                self.counts.entry(path.clone()).or_default();
                for (k, c) in form.iter().enumerate() {
                    self.visit(k, &c, &inner, path);
                }
                path.pop();
            }
            return;
        }
        let text = o.as_text_object().is_some();
        if text {
            c.texts += 1;
        }
        let index = match (path.is_empty(), text) {
            (true, _) => Some(i),
            (false, true) => {
                self.texts += 1;
                Some(NESTED + self.texts - 1)
            }
            (false, false) => None,
        };
        (self.f)(&Leaf {
            obj: o,
            outer: *outer,
            index,
            path,
        });
    }
}

/// Thông tin (từ PDFium) để vẽ lại một đoạn chữ ở cấp trang.
struct Take {
    path: FormPath,
    /// thứ tự trong các lệnh vẽ chữ của form
    nth: usize,
    /// ma trận chữ, toạ độ trang (đã gồm co giãn ngang và nâng dòng)
    matrix: Affine,
    fill: [u8; 4],
    stroke: [u8; 4],
    stroke_w: f32,
    /// bước tới đoạn chữ kế tiếp trong cùng form (đơn vị 1/1000 cỡ chữ)
    advance: f32,
}

/// Duyệt mọi đối tượng của trang `p`, kể cả bên trong form lồng nhau. Muốn so đối tượng với chữ của
/// `p.text()` thì phải dùng đúng `p` đó (mỗi lần mở trang PDFium tạo bộ đối tượng khác).
pub(crate) fn walk_objects(p: &PdfPage, f: &mut dyn FnMut(&Leaf)) -> HashMap<FormPath, Count> {
    let mut w = Walk {
        texts: 0,
        counts: HashMap::new(),
        f,
    };
    let mut path = vec![];
    for (i, o) in p.objects().iter().enumerate() {
        w.visit(i, &o, &Affine::IDENTITY, &mut path);
    }
    w.counts
}

impl Editor {
    pub(crate) fn walk_page(&self, page: usize, f: &mut dyn FnMut(&Leaf)) -> Result<()> {
        walk_objects(&self.doc.pages().get(page as i32)?, f);
        Ok(())
    }

    /// Đưa các đoạn chữ có chỉ số ảo trong `indices` ra cấp trang. Trả về chỉ số mới theo đúng thứ tự
    /// (chỉ số thường giữ nguyên). Người gọi phải sao lưu trang trước (`begin_page_edit`).
    pub(super) fn lift(&mut self, page: usize, indices: &[usize]) -> Result<Vec<usize>> {
        let mut want: Vec<usize> = indices.iter().copied().filter(|&i| i >= NESTED).collect();
        if want.is_empty() {
            return Ok(indices.to_vec());
        }
        want.sort_unstable();
        want.dedup();

        struct Seen {
            index: usize,
            path: FormPath,
            nth: usize,
            local: Affine,
            size: f32,
            take: Option<Take>,
        }
        let rgba = |c: Result<PdfColor, PdfiumError>| {
            c.map(|c| [c.red(), c.green(), c.blue(), c.alpha()])
                .unwrap_or([0, 0, 0, 255])
        };
        let mut seen: Vec<Seen> = vec![];
        let mut nth: HashMap<FormPath, usize> = HashMap::new();
        let counts = walk_objects(&self.doc.pages().get(page as i32)?, &mut |l| {
            let (Some(t), Some(index), false) =
                (l.obj.as_text_object(), l.index, l.path.is_empty())
            else {
                return;
            };
            let n = nth.entry(l.path.to_vec()).or_default();
            let k = *n;
            *n += 1;
            let local = t
                .matrix()
                .map(|m| to_affine(&m))
                .unwrap_or(Affine::IDENTITY);
            seen.push(Seen {
                index,
                path: l.path.to_vec(),
                nth: k,
                local,
                size: t.unscaled_font_size().value,
                take: want.contains(&index).then(|| Take {
                    path: l.path.to_vec(),
                    nth: k,
                    matrix: local.then(&l.outer),
                    fill: rgba(l.obj.fill_color()),
                    stroke: rgba(l.obj.stroke_color()),
                    stroke_w: l.obj.stroke_width().map(|w| w.value).unwrap_or(1.0),
                    advance: 0.0,
                }),
            });
        });
        // chữ đứng sau trong cùng khối BT…ET có thể nối tiếp vị trí chữ bị gỡ: chừa đúng khoảng đó
        let next: HashMap<(FormPath, usize), Affine> = seen
            .iter()
            .map(|s| ((s.path.clone(), s.nth), s.local))
            .collect();
        let mut takes = vec![];
        for s in &mut seen {
            let Some(mut t) = s.take.take() else { continue };
            if let Some(n) = next.get(&(s.path.clone(), s.nth + 1))
                && s.size.abs() > 1e-4
            {
                let (x, _) = s.local.invert().apply(n.e, n.f);
                t.advance = -x * 1000.0 / s.size;
            }
            debug_assert!(want.contains(&s.index));
            takes.push(t);
        }
        if takes.len() != want.len() {
            return Err(anyhow!("Chữ trong nhóm đã thay đổi, hãy bấm chọn lại"));
        }

        let before = self.doc.pages().get(page as i32)?.objects().len();
        let whole = if self.encrypted {
            None
        } else {
            Some(self.doc.save_to_bytes()?).filter(|b| b.len() <= WHOLE_DOC_MAX)
        };
        match whole {
            Some(bytes) => {
                let out = lift_in_bytes(&bytes, page, &takes, &counts)?;
                let doc = self.pdfium.load_pdf_from_byte_vec(out, None)?;
                if doc.pages().len() as usize != self.page_count() {
                    return Err(anyhow!("Ghi lại tài liệu không đủ trang"));
                }
                self.doc = doc;
                self.font_cache.clear();
            }
            None => {
                let bytes = self.backup_page(page)?.save_to_bytes()?;
                let out = lift_in_bytes(&bytes, 0, &takes, &counts)?;
                let one = self.pdfium.load_pdf_from_byte_vec(out, None)?;
                let at = page as i32;
                self.doc
                    .pages_mut()
                    .copy_page_from_document(&one, 0, at + 1)?;
                self.doc.pages().get(at)?.delete()?;
                self.touch_outline();
            }
        }
        self.bump(page);

        let after = self.doc.pages().get(page as i32)?.objects().len();
        if after != before + want.len() {
            return Err(anyhow!("Không tách được chữ khỏi nhóm"));
        }
        Ok(indices
            .iter()
            .map(|i| match want.binary_search(i) {
                Ok(k) => before + k,
                Err(_) => *i,
            })
            .collect())
    }
}

// ============================================================================ dòng lệnh nội dung

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Kind {
    Name,
    /// chuỗi; `true` nếu có nội dung
    Str(bool),
    /// mảng; `true` nếu có chuỗi không rỗng bên trong
    Array(bool),
    Dict,
    Number,
    Word,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Token {
    pub(super) kind: Kind,
    pub(super) from: usize,
    pub(super) to: usize,
}

fn is_space(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}
fn is_delim(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

/// Tách từ trong dòng lệnh nội dung PDF, chỉ ghi nhận vị trí byte.
pub(super) struct Scanner<'a> {
    pub(super) d: &'a [u8],
    pub(super) pos: usize,
}

impl Scanner<'_> {
    fn at(&self, i: usize) -> u8 {
        self.d.get(i).copied().unwrap_or(0)
    }

    pub(super) fn next(&mut self) -> Option<Token> {
        loop {
            while self.pos < self.d.len() && is_space(self.d[self.pos]) {
                self.pos += 1;
            }
            if self.at(self.pos) != b'%' {
                break;
            }
            while self.pos < self.d.len() && !matches!(self.d[self.pos], b'\r' | b'\n') {
                self.pos += 1;
            }
        }
        let from = self.pos;
        let kind = match *self.d.get(from)? {
            b'/' => {
                self.pos += 1;
                self.word();
                Kind::Name
            }
            b'(' => Kind::Str(self.literal()),
            b'<' if self.at(from + 1) == b'<' => {
                self.pos += 2;
                while let Some(t) = self.next() {
                    if &self.d[t.from..t.to] == b">>" {
                        break;
                    }
                }
                Kind::Dict
            }
            b'<' => {
                let mut any = false;
                self.pos += 1;
                while self.pos < self.d.len() && self.d[self.pos] != b'>' {
                    any |= self.d[self.pos].is_ascii_hexdigit();
                    self.pos += 1;
                }
                self.pos += 1;
                Kind::Str(any)
            }
            b'>' if self.at(from + 1) == b'>' => {
                self.pos += 2;
                Kind::Word
            }
            b'[' => {
                let mut any = false;
                self.pos += 1;
                while let Some(t) = self.next() {
                    match t.kind {
                        Kind::Str(s) | Kind::Array(s) => any |= s,
                        Kind::Word if self.d[t.from] == b']' => break,
                        _ => {}
                    }
                }
                Kind::Array(any)
            }
            c if is_delim(c) => {
                self.pos += 1;
                Kind::Word
            }
            c => {
                self.word();
                if c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.') {
                    Kind::Number
                } else {
                    Kind::Word
                }
            }
        };
        self.pos = self.pos.min(self.d.len());
        Some(Token {
            kind,
            from,
            to: self.pos,
        })
    }

    fn word(&mut self) {
        while self.pos < self.d.len() && !is_space(self.d[self.pos]) && !is_delim(self.d[self.pos])
        {
            self.pos += 1;
        }
    }

    /// Chuỗi trong ngoặc tròn; trả về có nội dung hay không.
    fn literal(&mut self) -> bool {
        let start = self.pos;
        let mut depth = 0;
        while self.pos < self.d.len() {
            match self.d[self.pos] {
                b'\\' => self.pos += 1,
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        self.pos += 1;
                        break;
                    }
                }
                _ => {}
            }
            self.pos += 1;
        }
        self.pos - start > 2
    }

    /// Đang ở ngay sau `BI`: nhảy qua dữ liệu ảnh tới sau `EI`.
    pub(super) fn skip_inline_image(&mut self) {
        while let Some(t) = self.next() {
            if &self.d[t.from..t.to] == b"ID" {
                break;
            }
        }
        self.pos += 1;
        while self.pos + 1 < self.d.len() {
            let i = self.pos;
            let end = i + 2 >= self.d.len() || is_space(self.d[i + 2]);
            if &self.d[i..i + 2] == b"EI" && is_space(self.d[i - 1]) && end {
                // dữ liệu nhị phân có thể chứa " EI ": đoạn ngay sau phải là chữ đọc được
                let tail = &self.d[(i + 2).min(self.d.len())..(i + 12).min(self.d.len())];
                if tail
                    .iter()
                    .all(|&b| is_space(b) || (0x20..0x7f).contains(&b))
                {
                    self.pos = i + 2;
                    return;
                }
            }
            self.pos += 1;
        }
        self.pos = self.d.len();
    }
}

/// Phần trạng thái chữ mà PDFium không cho biết.
#[derive(Clone)]
struct TextState {
    font: Object,
    size: f32,
    char_sp: f32,
    word_sp: f32,
    mode: i64,
}

/// Đoạn chữ đã gỡ: trạng thái và lệnh vẽ (`(..) Tj` / `[..] TJ`).
type Lifted = (TextState, Vec<u8>);

struct Surgery<'a> {
    doc: &'a mut Document,
    takes: &'a [Take],
    counts: &'a HashMap<FormPath, Count>,
    out: Vec<Option<Lifted>>,
}

pub(super) fn resolve<'a>(doc: &'a Document, o: &'a Object) -> &'a Object {
    doc.dereference(o).map(|(_, o)| o).unwrap_or(o)
}

/// Từ điển con `key` của `d` (đi theo tham chiếu), rỗng nếu không có.
pub(super) fn sub_dict(doc: &Document, d: &Dictionary, key: &[u8]) -> Dictionary {
    d.get(key)
        .ok()
        .and_then(|o| resolve(doc, o).as_dict().ok())
        .cloned()
        .unwrap_or_default()
}

pub(super) fn stream_data(s: &Stream) -> Result<Vec<u8>> {
    if s.dict.has(b"Filter") {
        Ok(s.decompressed_content()?)
    } else {
        Ok(s.content.clone())
    }
}

/// Tên trong dòng lệnh (bỏ `/`, giải mã `#xx`).
pub(super) fn name_of(raw: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    let mut i = 1;
    while i < raw.len() {
        let hex = raw
            .get(i + 1..i + 3)
            .filter(|_| raw[i] == b'#')
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(raw[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    out
}

impl Surgery<'_> {
    /// Viết lại một dòng lệnh (trang hoặc form ở `path`). Trả về dòng lệnh mới, tài nguyên mới và
    /// (số `Q` thừa, số `q` chưa đóng).
    fn rewrite(
        &mut self,
        data: &[u8],
        mut res: Dictionary,
        mut st: TextState,
        path: &mut FormPath,
    ) -> Result<(Vec<u8>, Dictionary, (usize, usize))> {
        let fonts = sub_dict(self.doc, &res, b"Font");
        let mut xobjects = sub_dict(self.doc, &res, b"XObject");
        let mut out = Vec::with_capacity(data.len() + 64);
        let mut copied = 0;
        let mut stack: Vec<TextState> = vec![];
        let mut extra_q = 0;
        let mut found = Count::default();
        let mut args: Vec<Token> = vec![];
        let mut sc = Scanner { d: data, pos: 0 };
        while let Some(t) = sc.next() {
            if t.kind != Kind::Word || matches!(&data[t.from..t.to], b"true" | b"false" | b"null") {
                args.push(t);
                continue;
            }
            let raw = |t: &Token| &data[t.from..t.to];
            // tham số thứ k tính từ cuối
            let arg = |k: usize| args.len().checked_sub(k).and_then(|i| args.get(i));
            let num = |k: usize| -> f32 {
                arg(k)
                    .and_then(|t| std::str::from_utf8(raw(t)).ok())
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0.0)
            };
            let op = &data[t.from..t.to];
            match op {
                b"q" => stack.push(st.clone()),
                b"Q" => match stack.pop() {
                    Some(s) => st = s,
                    None => extra_q += 1,
                },
                b"BI" => sc.skip_inline_image(),
                b"Tc" => st.char_sp = num(1),
                b"Tw" => st.word_sp = num(1),
                b"Tr" => st.mode = num(1) as i64,
                b"Tf" => {
                    st.size = num(1);
                    if let Some(n) = arg(2) {
                        st.font = fonts.get(&name_of(raw(n))).cloned().unwrap_or(Object::Null);
                    }
                }
                b"Do" => {
                    let Some(n) = arg(1).copied() else {
                        args.clear();
                        continue;
                    };
                    let form = xobjects
                        .get(&name_of(raw(&n)))
                        .ok()
                        .and_then(|o| resolve(self.doc, o).as_stream().ok())
                        .filter(|s| {
                            s.dict
                                .get(b"Subtype")
                                .and_then(|o| resolve(self.doc, o).as_name())
                                .is_ok_and(|n| n == b"Form")
                        })
                        .cloned();
                    if let Some(form) = form {
                        path.push(found.forms);
                        found.forms += 1;
                        if self.takes.iter().any(|t| t.path.starts_with(path)) {
                            // bản sao riêng của form: chỗ khác dùng chung form này không bị ảnh hưởng
                            let id = self.rewrite_form(form, &res, st.clone(), path)?;
                            let name = format!("PeX{}", id.0);
                            xobjects.set(name.as_bytes(), Object::Reference(id));
                            out.extend_from_slice(&data[copied..n.from]);
                            out.extend_from_slice(format!("/{name}").as_bytes());
                            copied = n.to;
                        }
                        path.pop();
                    }
                }
                b"Tj" | b"TJ" | b"'" | b"\"" => {
                    if op == b"\"" {
                        (st.word_sp, st.char_sp) = (num(3), num(2));
                    }
                    let some = matches!(
                        arg(1).map(|a| a.kind),
                        Some(Kind::Str(true) | Kind::Array(true))
                    );
                    if some && let Some(a) = arg(1) {
                        let nth = found.texts;
                        found.texts += 1;
                        if let Some(k) = self
                            .takes
                            .iter()
                            .position(|t| t.nth == nth && t.path == *path)
                        {
                            let mut show = raw(a).to_vec();
                            show.extend_from_slice(if op == b"TJ" { b" TJ" } else { b" Tj" });
                            self.out[k] = Some((st.clone(), show));
                            let from = args.first().map_or(t.from, |f| f.from);
                            out.extend_from_slice(&data[copied..from]);
                            let line = match op {
                                b"'" => "T* ".to_string(),
                                b"\"" => format!("{} Tw {} Tc T* ", st.word_sp, st.char_sp),
                                _ => String::new(),
                            };
                            let adv = self.takes[k].advance;
                            out.extend_from_slice(format!("{line}[{adv}] TJ").as_bytes());
                            copied = t.to;
                        }
                    }
                }
                _ => {}
            }
            args.clear();
        }
        out.extend_from_slice(&data[copied..]);
        // thứ tự đếm phải khớp với PDFium, nếu không có thể gỡ nhầm chữ
        let expect = self.counts.get(path).copied().unwrap_or_default();
        if found != expect {
            return Err(anyhow!(
                "Không tách được chữ khỏi nhóm (cấu trúc trang không khớp)"
            ));
        }
        res.set("XObject", xobjects);
        Ok((out, res, (extra_q, stack.len())))
    }

    fn rewrite_form(
        &mut self,
        mut form: Stream,
        parent: &Dictionary,
        st: TextState,
        path: &mut FormPath,
    ) -> Result<ObjectId> {
        let res = if form.dict.has(b"Resources") {
            sub_dict(self.doc, &form.dict, b"Resources")
        } else {
            parent.clone()
        };
        let data = stream_data(&form)?;
        let (data, res, _) = self.rewrite(&data, res, st, path)?;
        form.dict.remove(b"Filter");
        form.dict.remove(b"DecodeParms");
        form.dict.set("Resources", res);
        Ok(self.add_stream(form.dict, data))
    }

    fn add_stream(&mut self, dict: Dictionary, data: Vec<u8>) -> ObjectId {
        let mut s = Stream::new(dict, data);
        let _ = s.compress();
        self.doc.add_object(s)
    }
}

// ============================================================================ ảnh trong form

fn meet(a: &R, b: &R) -> R {
    R {
        x0: a.x0.max(b.x0),
        y0: a.y0.max(b.y0),
        x1: a.x1.min(b.x1),
        y1: a.y1.min(b.y1),
    }
}

/// Dò khung nhìn thấy được của ảnh trong form. PDFium chỉ cho khung của cả tấm ảnh, trong khi Canva
/// hay dùng một tấm lớn chứa nhiều hình rồi cắt lấy một góc.
struct Images<'a> {
    doc: &'a Document,
    out: Vec<R>,
    /// số dòng lệnh form còn được đọc (chặn form gọi nhau quá nhiều)
    left: usize,
}

impl Images<'_> {
    fn scan(&mut self, data: &[u8], res: &Dictionary, base: Affine, clip: R, depth: usize) {
        let xobjects = sub_dict(self.doc, res, b"XObject");
        let mut st = (base, clip);
        let mut stack = vec![];
        let mut path: Vec<(f32, f32)> = vec![];
        let mut clipping = false;
        let mut args: Vec<Token> = vec![];
        let mut sc = Scanner { d: data, pos: 0 };
        while let Some(t) = sc.next() {
            if t.kind != Kind::Word || matches!(&data[t.from..t.to], b"true" | b"false" | b"null") {
                args.push(t);
                continue;
            }
            // `n` tham số cuối
            let nums = |n: usize| -> Option<Vec<f32>> {
                args[args.len().checked_sub(n)?..]
                    .iter()
                    .map(|t| std::str::from_utf8(&data[t.from..t.to]).ok()?.parse().ok())
                    .collect()
            };
            match &data[t.from..t.to] {
                b"q" => stack.push(st),
                b"Q" => st = stack.pop().unwrap_or(st),
                b"BI" => sc.skip_inline_image(),
                b"cm" => {
                    if let Some(v) = nums(6) {
                        st.0 = Affine::new(v[0], v[1], v[2], v[3], v[4], v[5]).then(&st.0);
                    }
                }
                b"re" => {
                    if let Some(v) = nums(4) {
                        let (x, y, w, h) = (v[0], v[1], v[2], v[3]);
                        for (x, y) in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)] {
                            path.push(st.0.apply(x, y));
                        }
                    }
                }
                op @ (b"m" | b"l" | b"c" | b"v" | b"y") => {
                    let n = match op {
                        b"c" => 6,
                        b"v" | b"y" => 4,
                        _ => 2,
                    };
                    for &[x, y] in nums(n).unwrap_or_default().as_chunks::<2>().0 {
                        path.push(st.0.apply(x, y));
                    }
                }
                b"W" | b"W*" => clipping = true,
                b"n" | b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" => {
                    if std::mem::take(&mut clipping) && !path.is_empty() {
                        st.1 = meet(&st.1, &R::from_points(&path));
                    }
                    path.clear();
                }
                b"Do" => {
                    let doc = self.doc;
                    if let Some(x) = args
                        .last()
                        .and_then(|n| xobjects.get(&name_of(&data[n.from..n.to])).ok())
                        .and_then(|o| resolve(doc, o).as_stream().ok())
                    {
                        self.draw(x, res, st, depth);
                    }
                }
                _ => {}
            }
            args.clear();
        }
    }

    fn draw(&mut self, x: &Stream, res: &Dictionary, (at, clip): (Affine, R), depth: usize) {
        let kind = x.dict.get(b"Subtype").map(|o| resolve(self.doc, o));
        let is = |n: &[u8]| {
            kind.as_ref()
                .is_ok_and(|k| k.as_name().is_ok_and(|k| k == n))
        };
        if is(b"Image") {
            if depth > 0 {
                let unit = R {
                    x0: 0.0,
                    y0: 0.0,
                    x1: 1.0,
                    y1: 1.0,
                };
                let r = meet(&unit.transform(&at), &clip);
                if r.w() > 0.0 && r.h() > 0.0 {
                    self.out.push(r);
                }
            }
            return;
        }
        if !is(b"Form") || depth >= MAX_DEPTH || self.left == 0 {
            return;
        }
        self.left -= 1;
        let list = |key: &[u8]| -> Vec<f32> {
            x.dict
                .get(key)
                .ok()
                .and_then(|o| resolve(self.doc, o).as_array().ok())
                .map(|a| {
                    a.iter()
                        .filter_map(|v| resolve(self.doc, v).as_float().ok())
                        .collect()
                })
                .unwrap_or_default()
        };
        let at = match list(b"Matrix")[..] {
            [a, b, c, d, e, f] => Affine::new(a, b, c, d, e, f).then(&at),
            _ => at,
        };
        let clip = match list(b"BBox")[..] {
            [a, b, c, d] => {
                let r = R::from_points(&[(a, b), (c, d)]);
                meet(&clip, &r.transform(&at))
            }
            _ => clip,
        };
        let own = x
            .dict
            .has(b"Resources")
            .then(|| sub_dict(self.doc, &x.dict, b"Resources"));
        if let Ok(data) = stream_data(x) {
            self.scan(&data, own.as_ref().unwrap_or(res), at, clip, depth + 1);
        }
    }
}

impl Editor {
    /// Khung nhìn thấy được (toạ độ trang) của các ảnh nằm trong form lồng nhau.
    pub(crate) fn nested_images(&self, page: usize) -> Result<Vec<R>> {
        let mut any = false;
        self.walk_page(page, &mut |l| {
            any |= !l.path.is_empty() && l.obj.as_image_object().is_some();
        })?;
        if !any {
            return Ok(vec![]);
        }
        let doc = Document::load_mem(&self.backup_page(page)?.save_to_bytes()?)?;
        let id = *doc
            .get_pages()
            .get(&1)
            .ok_or_else(|| anyhow!("Không thấy trang"))?;
        let mut s = Images {
            doc: &doc,
            out: vec![],
            left: 5000,
        };
        let all = R {
            x0: -1e6,
            y0: -1e6,
            x1: 1e6,
            y1: 1e6,
        };
        s.scan(
            &page_data(&doc, id)?,
            &page_resources(&doc, id)?,
            Affine::IDENTITY,
            all,
            0,
        );
        Ok(s.out)
    }
}

/// Tài nguyên của trang (có thể thừa kế từ nút cha).
pub(super) fn page_resources(doc: &Document, page: ObjectId) -> Result<Dictionary> {
    let mut d = doc.get_dictionary(page)?;
    for _ in 0..64 {
        if d.has(b"Resources") {
            return Ok(sub_dict(doc, d, b"Resources"));
        }
        let Ok(parent) = d.get(b"Parent").and_then(|p| p.as_reference()) else {
            break;
        };
        d = doc.get_dictionary(parent)?;
    }
    Ok(Dictionary::new())
}

pub(super) fn page_data(doc: &Document, page: ObjectId) -> Result<Vec<u8>> {
    let Ok(c) = doc.get_dictionary(page)?.get(b"Contents") else {
        return Ok(vec![]);
    };
    let c = resolve(doc, c);
    let parts: Vec<&Object> = match c {
        Object::Array(a) => a.iter().map(|o| resolve(doc, o)).collect(),
        o => vec![o],
    };
    let mut out = vec![];
    for s in parts.iter().filter_map(|o| o.as_stream().ok()) {
        out.extend(stream_data(s)?);
        out.push(b'\n');
    }
    Ok(out)
}

fn lift_in_bytes(
    bytes: &[u8],
    page: usize,
    takes: &[Take],
    counts: &HashMap<FormPath, Count>,
) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(bytes)?;
    let id = *doc
        .get_pages()
        .get(&(page as u32 + 1))
        .ok_or_else(|| anyhow!("Không thấy trang"))?;
    let res = page_resources(&doc, id)?;
    let data = page_data(&doc, id)?;
    let mut s = Surgery {
        doc: &mut doc,
        takes,
        counts,
        out: takes.iter().map(|_| None).collect(),
    };
    let start = TextState {
        font: Object::Null,
        size: 0.0,
        char_sp: 0.0,
        word_sp: 0.0,
        mode: 0,
    };
    let (body, mut res, (extra, open)) = s.rewrite(&data, res, start, &mut vec![])?;

    // chữ gỡ ra: vẽ lại trên cùng, trong dòng lệnh riêng để PDFium không phải ghi lại phần còn lại
    let mut fonts = sub_dict(s.doc, &res, b"Font");
    let mut states = sub_dict(s.doc, &res, b"ExtGState");
    let mut text: Vec<u8> = vec![];
    let mut used: Vec<(Object, String)> = vec![];
    for (t, lifted) in takes.iter().zip(std::mem::take(&mut s.out)) {
        let (st, show) = lifted
            .filter(|(st, _)| !matches!(st.font, Object::Null))
            .ok_or_else(|| anyhow!("Không tách được chữ khỏi nhóm"))?;
        let font = match used.iter().find(|(o, _)| *o == st.font) {
            Some((_, n)) => n.clone(),
            None => {
                let mut k = used.len();
                while fonts.has(format!("PeF{k}").as_bytes()) {
                    k += 1;
                }
                let n = format!("PeF{k}");
                fonts.set(n.as_bytes(), st.font.clone());
                used.push((st.font.clone(), n.clone()));
                n
            }
        };
        let c = |v: u8| v as f32 / 255.0;
        let (f, k, m) = (t.fill, t.stroke, t.matrix);
        let mut head = String::from("q\n");
        if f[3] < 255 || k[3] < 255 {
            let n = format!("PeG{}_{}", f[3], k[3]);
            let mut g = Dictionary::new();
            g.set("ca", c(f[3]));
            g.set("CA", c(k[3]));
            states.set(n.as_bytes(), g);
            head += &format!("/{n} gs ");
        }
        head += &format!("{} {} {} rg ", c(f[0]), c(f[1]), c(f[2]));
        if matches!(st.mode, 1 | 2 | 5 | 6) {
            head += &format!(
                "{} {} {} RG {} w ",
                c(k[0]),
                c(k[1]),
                c(k[2]),
                t.stroke_w.max(0.0)
            );
        }
        head += &format!(
            "BT /{font} {} Tf {} Tc {} Tw {} Tr {} {} {} {} {} {} Tm ",
            st.size, st.char_sp, st.word_sp, st.mode, m.a, m.b, m.c, m.d, m.e, m.f
        );
        text.extend_from_slice(head.as_bytes());
        text.extend_from_slice(&show);
        text.extend_from_slice(b" ET\nQ\n");
    }
    res.set("Font", fonts);
    if !states.is_empty() {
        res.set("ExtGState", states);
    }
    // khép kín trạng thái đồ hoạ của phần cũ để chữ mới vẽ theo toạ độ gốc của trang
    let mut base = b"q\n".repeat(extra + 1);
    base.extend_from_slice(&body);
    base.extend_from_slice(b"\n");
    base.extend_from_slice(&b"Q\n".repeat(open + 1));
    let a = s.add_stream(Dictionary::new(), base);
    let b = s.add_stream(Dictionary::new(), text);
    let pd = doc.get_dictionary_mut(id)?;
    pd.set(
        "Contents",
        Object::Array(vec![Object::Reference(a), Object::Reference(b)]),
    );
    pd.set("Resources", res);
    doc.prune_objects();
    let mut out = vec![];
    doc.save_to(&mut out)?;
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use lopdf::dictionary;

    /// Một trang: form ngoài (trục y lật như Chrome xuất) chứa chữ và gọi hai lần cùng một form trong.
    pub(crate) fn sample() -> Option<Editor> {
        let pdfium = init_pdfium().ok()?;
        let mut d = Document::with_version("1.5");
        let pages = d.new_object_id();
        let font = d.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding",
        });
        let form = |res: Dictionary| {
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 1000.into(), 1000.into()],
                "Resources" => res,
            }
        };
        let fonts = dictionary! { "Font" => dictionary! { "F1" => font } };
        let inner = d.add_object(Stream::new(
            form(fonts.clone()),
            b"0.2 0.4 0.6 rg BT /F1 20 Tf 1 0 0 -1 0 20 Tm (Shared) Tj ET".to_vec(),
        ));
        let mut res = fonts;
        res.set("XObject", dictionary! { "In" => inner });
        // chú thích và ảnh nhúng có chữ giống lệnh để thử bộ tách từ
        let outer = d.add_object(Stream::new(
            form(res),
            b"% (gia) Tj\nBI /W 1 /H 1 /BPC 8 /CS /G ID Q EI\n\
              q 1 0 0 1 100 100 cm /In Do Q\nq 1 0 0 1 100 200 cm /In Do Q\n\
              BT /F1 20 Tf 1 0 0 -1 100 320 Tm (Keep) Tj () Tj (\\(One\\)) Tj [(Tw) -20 (o)] TJ ET\n\
              0 0 1 RG 100 400 200 50 re S"
                .to_vec(),
        ));
        let content = d.add_object(Stream::new(
            dictionary! {},
            b"q .5 0 0 -.5 0 500 cm /Out Do".to_vec(),
        ));
        let page = d.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages, "Contents" => content,
        });
        d.objects.insert(
            pages,
            Object::Dictionary(dictionary! {
                "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1,
                "MediaBox" => vec![0.into(), 0.into(), 500.into(), 500.into()],
                // tài nguyên thừa kế từ nút cha
                "Resources" => dictionary! { "XObject" => dictionary! { "Out" => outer } },
            }),
        );
        let root = d.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        d.trailer.set("Root", root);
        let mut bytes = vec![];
        d.save_to(&mut bytes).expect("ghi PDF mẫu");
        let doc = pdfium
            .load_pdf_from_byte_vec(bytes, None)
            .expect("mở PDF mẫu");
        Some(Editor::from_doc(pdfium, doc, None))
    }

    fn texts(ed: &Editor) -> Vec<(String, i32, i32)> {
        let mut v: Vec<_> = ed
            .text_runs(0)
            .expect("đọc chữ")
            .into_iter()
            .map(|r| {
                (
                    r.text.trim().to_string(),
                    r.matrix.e.round() as i32,
                    r.matrix.f.round() as i32,
                )
            })
            .collect();
        v.sort();
        v
    }

    fn image(ed: &Editor) -> RgbaImage {
        ed.render_px(0, 1000, 1000, false).expect("vẽ trang")
    }

    #[test]
    fn doc_chu_trong_form() {
        let Some(ed) = sample() else { return };
        let t = texts(&ed);
        assert!(t.contains(&("Shared".into(), 50, 440)), "{t:?}");
        assert!(t.contains(&("Shared".into(), 50, 390)), "{t:?}");
        assert!(t.contains(&("Keep".into(), 50, 340)), "{t:?}");
        assert!(ed.text_group_at(0, 55.0, 443.0).is_some());
    }

    #[test]
    fn tach_chu_khong_doi_hinh() {
        let Some(mut ed) = sample() else { return };
        let (before, img) = (texts(&ed), image(&ed));
        // từng đoạn một, rồi mọi đoạn cùng lúc
        let n = ed.text_runs(0).expect("đọc chữ").len();
        for pick in (0..n).map(|k| vec![k]).chain([(0..n).collect()]) {
            let ids: Vec<usize> = pick.iter().map(|k| NESTED + k).collect();
            ed.begin_page_edit(0).expect("sao lưu");
            let new = ed.lift(0, &ids).expect("tách");
            assert!(new.iter().all(|&i| i < NESTED));
            assert_eq!(texts(&ed), before, "tách {pick:?}");
            let far = image(&ed)
                .pixels()
                .zip(img.pixels())
                .filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 60))
                .count();
            assert!(far < 20, "tách {pick:?}: lệch {far} điểm ảnh");
            ed.undo().expect("hoàn tác");
            assert_eq!(image(&ed), img);
        }
    }

    #[test]
    fn sua_mot_cho_khong_dung_cham_form_dung_chung() {
        let Some(mut ed) = sample() else { return };
        let g = ed.text_group_at(0, 55.0, 443.0).expect("nhóm chữ");
        assert_eq!(g.text, "Shared");
        ed.replace_text(&g, "Shed", TextOptions::default())
            .expect("sửa");
        let t = texts(&ed);
        assert!(t.contains(&("Shed".into(), 50, 440)), "{t:?}");
        assert!(t.contains(&("Shared".into(), 50, 390)), "{t:?}");
        assert_eq!(t.iter().filter(|x| x.0 == "Shared").count(), 1);
        assert!(ed.page_text(0).contains("Shed"));
    }

    #[test]
    fn anh_trong_form_theo_vung_cat() {
        let mut d = Document::with_version("1.5");
        let im = d.add_object(Stream::new(
            dictionary! { "Subtype" => "Image", "Width" => 1, "Height" => 1 },
            vec![0],
        ));
        let form = d.add_object(Stream::new(
            dictionary! {
                "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
                "Resources" => dictionary! { "XObject" => dictionary! { "Im" => im } },
            },
            // ảnh 200x200: bị cắt còn 10,20..40,60; sau Q chỉ còn BBox của form; cuối cùng ở ngoài
            b"q 10 20 30 40 re W n q 200 0 0 200 0 0 cm /Im Do Q Q \
              q 200 0 0 200 50 0 cm /Im Do Q q 5 0 0 5 300 0 cm /Im Do Q"
                .to_vec(),
        ));
        let res = dictionary! { "XObject" => dictionary! { "Fm" => form, "Im" => im } };
        let mut s = Images {
            doc: &d,
            out: vec![],
            left: 10,
        };
        let all = R {
            x0: -1e6,
            y0: -1e6,
            x1: 1e6,
            y1: 1e6,
        };
        // ảnh nằm thẳng trên trang không tính
        s.scan(
            b"/Im Do q 2 0 0 2 0 100 cm /Fm Do Q",
            &res,
            Affine::IDENTITY,
            all,
            0,
        );
        let got: Vec<[f32; 4]> = s.out.iter().map(|r| [r.x0, r.y0, r.x1, r.y1]).collect();
        assert_eq!(
            got,
            [[20.0, 140.0, 80.0, 220.0], [100.0, 100.0, 200.0, 300.0]]
        );
    }
}
