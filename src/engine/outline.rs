//! Mục lục (bookmark) của tài liệu.
//!
//! PDFium chỉ đọc được mục lục. Hơn nữa hoàn tác, sắp lại trang… thay trang bằng bản sao nên đích của
//! mục lục trong file bị gãy. Vì vậy `Editor` giữ mục lục riêng (đích là số trang, tự dời theo thao tác
//! trang) và ghi lại bằng `lopdf` lúc lưu, chỉ khi bản trong tài liệu đã lệch (`outline_stale`).

use super::*;
use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat};
use pdfium_render::raw::*;
use std::collections::HashSet;

const MAX_DEPTH: usize = 40;
const MAX_ITEMS: usize = 100_000;

/// Kiểu hiển thị của đích: mã PDFium (1 XYZ, 2 Fit, 3 FitH, 4 FitV, 5 FitR, 6 FitB, 7 FitBH, 8 FitBV).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct DestView {
    pub kind: u8,
    pub p: [Option<f32>; 4],
}

impl DestView {
    pub fn at(x: f32, top: f32) -> DestView {
        DestView {
            kind: 1,
            p: [Some(x), Some(top), None, None],
        }
    }

    /// Mép trên (toạ độ trang) cần cuộn tới, nếu đích có chỉ rõ.
    pub fn top(&self) -> Option<f32> {
        match self.kind {
            1 => self.p[1],
            3 | 7 => self.p[0],
            5 => self.p[3],
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum BookmarkTarget {
    #[default]
    None,
    Page {
        page: usize,
        view: DestView,
    },
    Uri(String),
    /// loại khác (mở file, đích hỏng…): giữ nguyên bản gốc khi lưu nếu được
    Other,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Bookmark {
    pub title: String,
    pub target: BookmarkTarget,
    /// đang mở các mục con
    pub open: bool,
    pub children: Vec<Bookmark>,
    /// thứ tự trong mục lục gốc của file, để giữ lại màu / kiểu chữ
    src: Option<usize>,
}

impl Bookmark {
    pub fn new(title: &str, page: usize, view: DestView) -> Bookmark {
        Bookmark {
            title: title.to_string(),
            target: BookmarkTarget::Page { page, view },
            open: true,
            ..Default::default()
        }
    }

    pub fn page(&self) -> Option<usize> {
        match self.target {
            BookmarkTarget::Page { page, .. } => Some(page),
            _ => None,
        }
    }
}

/// Vị trí của một mục: chỉ số ở từng cấp.
pub type BookmarkPath = Vec<usize>;

/// Danh sách chứa mục `path` và chỉ số của nó trong đó.
fn siblings<'a>(
    items: &'a mut Vec<Bookmark>,
    path: &[usize],
) -> Option<(&'a mut Vec<Bookmark>, usize)> {
    let (last, up) = path.split_last()?;
    let mut list = items;
    for &i in up {
        list = &mut list.get_mut(i)?.children;
    }
    (*last < list.len()).then_some((list, *last))
}

pub fn bookmark_mut<'a>(items: &'a mut Vec<Bookmark>, path: &[usize]) -> Option<&'a mut Bookmark> {
    let (list, i) = siblings(items, path)?;
    list.get_mut(i)
}

pub fn remove_bookmark(items: &mut Vec<Bookmark>, path: &[usize]) -> Option<Bookmark> {
    let (list, i) = siblings(items, path)?;
    Some(list.remove(i))
}

/// Chèn ngay sau mục `after`; không có thì xếp ở cấp ngoài cùng theo số trang.
pub fn insert_bookmark(
    items: &mut Vec<Bookmark>,
    after: Option<&[usize]>,
    b: Bookmark,
) -> BookmarkPath {
    if let Some(path) = after
        && let Some((list, i)) = siblings(items, path)
    {
        list.insert(i + 1, b);
        let mut p = path.to_vec();
        if let Some(l) = p.last_mut() {
            *l += 1;
        }
        return p;
    }
    let page = b.page().unwrap_or(usize::MAX);
    let at = items
        .iter()
        .rposition(|x| x.page().is_some_and(|p| p <= page))
        .map_or(0, |i| i + 1);
    items.insert(at, b);
    vec![at]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BookmarkMove {
    Up,
    Down,
    /// thành mục con của mục ngay trên
    In,
    /// ra ngoài một cấp
    Out,
}

/// Dời một mục (kèm mục con). Trả về vị trí mới; None nếu không dời được.
pub fn move_bookmark(
    items: &mut Vec<Bookmark>,
    path: &[usize],
    how: BookmarkMove,
) -> Option<BookmarkPath> {
    let mut to = path.to_vec();
    let (list, i) = siblings(items, path)?;
    match how {
        BookmarkMove::Up => {
            let j = i.checked_sub(1)?;
            list.swap(i, j);
            *to.last_mut()? = j;
        }
        BookmarkMove::Down => {
            if i + 1 >= list.len() {
                return None;
            }
            list.swap(i, i + 1);
            *to.last_mut()? = i + 1;
        }
        BookmarkMove::In => {
            let j = i.checked_sub(1)?;
            if path.len() >= MAX_DEPTH {
                return None;
            }
            let b = list.remove(i);
            let up = list.get_mut(j)?;
            up.open = true;
            up.children.push(b);
            *to.last_mut()? = j;
            to.push(up.children.len() - 1);
        }
        BookmarkMove::Out => {
            if path.len() < 2 {
                return None;
            }
            let b = list.remove(i);
            to.pop();
            let (list, k) = siblings(items, &to)?;
            list.insert(k + 1, b);
            *to.last_mut()? = k + 1;
        }
    }
    Some(to)
}

fn remap(items: &mut [Bookmark], f: &dyn Fn(usize) -> Option<usize>) {
    for b in items {
        if let BookmarkTarget::Page { page, .. } = &mut b.target {
            match f(*page) {
                Some(p) => *page = p,
                None => b.target = BookmarkTarget::None,
            }
        }
        remap(&mut b.children, f);
    }
}

// ------------------------------------------------------------------ đọc bằng PDFium

struct Reader<'a> {
    b: &'a dyn PdfiumLibraryBindings,
    doc: FPDF_DOCUMENT,
    seen: HashSet<usize>,
}

impl Reader<'_> {
    fn list(&mut self, parent: FPDF_BOOKMARK, depth: usize) -> Vec<Bookmark> {
        let mut v = vec![];
        let mut cur = unsafe { self.b.FPDFBookmark_GetFirstChild(self.doc, parent) };
        while !cur.is_null() && self.seen.len() < MAX_ITEMS && self.seen.insert(cur as usize) {
            let src = Some(self.seen.len() - 1);
            let children = if depth < MAX_DEPTH {
                self.list(cur, depth + 1)
            } else {
                vec![]
            };
            v.push(Bookmark {
                title: self.title(cur),
                target: self.target(cur),
                open: unsafe { self.b.FPDFBookmark_GetCount(cur) } > 0,
                children,
                src,
            });
            cur = unsafe { self.b.FPDFBookmark_GetNextSibling(self.doc, cur) };
        }
        v
    }

    fn title(&self, m: FPDF_BOOKMARK) -> String {
        unsafe {
            let n = self.b.FPDFBookmark_GetTitle(m, std::ptr::null_mut(), 0);
            let mut buf = vec![0u16; n as usize / 2 + 1];
            self.b.FPDFBookmark_GetTitle(m, buf.as_mut_ptr().cast(), n);
            let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..len])
        }
    }

    // c_ulong là u64 trên Linux
    #[allow(clippy::unnecessary_cast)]
    fn target(&self, m: FPDF_BOOKMARK) -> BookmarkTarget {
        unsafe {
            let mut dest = self.b.FPDFBookmark_GetDest(self.doc, m);
            let action = self.b.FPDFBookmark_GetAction(m);
            if dest.is_null() && !action.is_null() {
                match self.b.FPDFAction_GetType(action) as u32 {
                    PDFACTION_GOTO => dest = self.b.FPDFAction_GetDest(self.doc, action),
                    PDFACTION_URI => {
                        return link::uri_of(self.b, self.doc, action)
                            .map_or(BookmarkTarget::Other, BookmarkTarget::Uri);
                    }
                    _ => return BookmarkTarget::Other,
                }
            }
            if dest.is_null() {
                return if action.is_null() {
                    BookmarkTarget::None
                } else {
                    BookmarkTarget::Other
                };
            }
            match usize::try_from(self.b.FPDFDest_GetDestPageIndex(self.doc, dest)) {
                Ok(page) => BookmarkTarget::Page {
                    page,
                    view: self.view(dest),
                },
                Err(_) => BookmarkTarget::Other,
            }
        }
    }

    fn view(&self, dest: FPDF_DEST) -> DestView {
        let mut n = 0;
        let mut p = [0f32; 4];
        let kind = unsafe { self.b.FPDFDest_GetView(dest, &mut n, p.as_mut_ptr()) };
        if kind == 1 {
            let (mut hx, mut hy, mut hz) = (0, 0, 0);
            let (mut x, mut y, mut z) = (0f32, 0f32, 0f32);
            let ok = unsafe {
                self.b.FPDFDest_GetLocationInPage(
                    dest, &mut hx, &mut hy, &mut hz, &mut x, &mut y, &mut z,
                )
            } != 0;
            let has = |h: FPDF_BOOL, v: f32| (ok && h != 0).then_some(v);
            return DestView {
                kind: 1,
                p: [has(hx, x), has(hy, y), has(hz, z), None],
            };
        }
        let mut out = [None; 4];
        for (o, v) in out.iter_mut().zip(p).take(n as usize) {
            *o = Some(v);
        }
        DestView {
            kind: kind as u8,
            p: out,
        }
    }
}

/// Mục lục trong tài liệu và tổng số mục.
pub(super) fn read(doc: &Doc) -> (Vec<Bookmark>, usize) {
    let mut r = Reader {
        b: doc.raw_bindings(),
        doc: doc.raw_handle(),
        seen: HashSet::new(),
    };
    let v = r.list(std::ptr::null_mut(), 0);
    let n = r.seen.len();
    (v, n)
}

// ------------------------------------------------------------------ ghi bằng lopdf

fn text_object(s: &str) -> Object {
    if s.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return Object::string_literal(s);
    }
    let mut v = vec![0xfe, 0xff];
    v.extend(s.encode_utf16().flat_map(u16::to_be_bytes));
    Object::String(v, StringFormat::Hexadecimal)
}

fn dest_object(page: ObjectId, v: &DestView) -> Object {
    let num = |i: usize| v.p[i].map_or(Object::Null, |x| Object::Real(x.into()));
    let (name, args): (&str, Vec<Object>) = match v.kind {
        2 => ("Fit", vec![]),
        3 => ("FitH", vec![num(0)]),
        4 => ("FitV", vec![num(0)]),
        5 if v.p.iter().all(Option::is_some) => ("FitR", (0..4).map(num).collect()),
        6 => ("FitB", vec![]),
        7 => ("FitBH", vec![num(0)]),
        8 => ("FitBV", vec![num(0)]),
        1 => ("XYZ", (0..3).map(num).collect()),
        _ => ("XYZ", vec![Object::Null; 3]),
    };
    let mut a = vec![Object::Reference(page), Object::Name(name.into())];
    a.extend(args);
    Object::Array(a)
}

/// Các mục của mục lục đang có trong file, cùng thứ tự với `Reader`.
fn old_items(
    doc: &Document,
    parent: &Dictionary,
    depth: usize,
    seen: &mut HashSet<ObjectId>,
    out: &mut Vec<ObjectId>,
) {
    let mut next = parent.get(b"First").and_then(Object::as_reference).ok();
    while let Some(id) = next {
        if out.len() >= MAX_ITEMS || !seen.insert(id) {
            return;
        }
        let Ok(d) = doc.get_dictionary(id) else {
            return;
        };
        out.push(id);
        if depth < MAX_DEPTH {
            old_items(doc, d, depth + 1, seen, out);
        }
        next = d.get(b"Next").and_then(Object::as_reference).ok();
    }
}

struct Out<'a> {
    doc: &'a mut Document,
    pages: Vec<ObjectId>,
    old: Vec<Dictionary>,
}

impl Out<'_> {
    /// Ghi một danh sách anh em. Trả về (mục đầu, mục cuối, số mục nhìn thấy khi danh sách mở).
    fn list(&mut self, items: &[Bookmark], parent: ObjectId) -> Option<(ObjectId, ObjectId, i64)> {
        let ids: Vec<ObjectId> = items.iter().map(|_| self.doc.new_object_id()).collect();
        let mut visible = 0;
        for (k, b) in items.iter().enumerate() {
            let old = b.src.and_then(|i| self.old.get(i)).cloned();
            let mut d = old.unwrap_or_default();
            for key in [&b"Prev"[..], b"Next", b"First", b"Last", b"Count"] {
                d.remove(key);
            }
            if b.target != BookmarkTarget::Other {
                d.remove(b"Dest");
                d.remove(b"A");
                d.remove(b"SE");
            }
            d.set("Title", text_object(&b.title));
            d.set("Parent", parent);
            match &b.target {
                BookmarkTarget::Page { page, view } => {
                    if let Some(id) = self.pages.get(*page) {
                        d.set("Dest", dest_object(*id, view));
                    }
                }
                BookmarkTarget::Uri(u) => {
                    let mut a = Dictionary::new();
                    a.set("S", Object::Name(b"URI".to_vec()));
                    a.set("URI", Object::string_literal(u.as_str()));
                    d.set("A", a);
                }
                BookmarkTarget::None | BookmarkTarget::Other => {}
            }
            if k > 0 {
                d.set("Prev", ids[k - 1]);
            }
            if let Some(n) = ids.get(k + 1) {
                d.set("Next", *n);
            }
            visible += 1;
            if let Some((first, last, n)) = self.list(&b.children, ids[k]) {
                d.set("First", first);
                d.set("Last", last);
                d.set("Count", if b.open { n } else { -n });
                if b.open {
                    visible += n;
                }
            }
            self.doc.objects.insert(ids[k], Object::Dictionary(d));
        }
        Some((*ids.first()?, *ids.last()?, visible))
    }
}

/// Thay mục lục trong file bằng `items`. `read` = số mục lúc đọc file gốc.
fn write(bytes: &[u8], items: &[Bookmark], read: usize, pages: usize) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(bytes)?;
    let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if page_ids.len() != pages {
        return Err(anyhow!("Không đọc đủ trang"));
    }
    let mut ids = vec![];
    let root = doc.catalog()?.get(b"Outlines").ok().cloned();
    if let Some((_, Object::Dictionary(d))) = root.as_ref().and_then(|o| doc.dereference(o).ok()) {
        old_items(&doc, d, 0, &mut HashSet::new(), &mut ids);
    }
    // chỉ mượn lại màu / kiểu khi chắc chắn vẫn là mục lục đã đọc
    let old = if ids.len() == read {
        ids.iter()
            .filter_map(|id| doc.get_dictionary(*id).ok().cloned())
            .collect()
    } else {
        vec![]
    };
    for id in &ids {
        doc.objects.remove(id);
    }
    if let Some(Object::Reference(id)) = root {
        doc.objects.remove(&id);
    }
    if items.is_empty() {
        let c = doc.catalog_mut()?;
        c.remove(b"Outlines");
        if c.get(b"PageMode").and_then(Object::as_name).ok() == Some(b"UseOutlines") {
            c.remove(b"PageMode");
        }
    } else {
        let top = doc.new_object_id();
        let mut out = Out {
            doc: &mut doc,
            pages: page_ids,
            old,
        };
        let mut d = Dictionary::new();
        d.set("Type", Object::Name(b"Outlines".to_vec()));
        if let Some((first, last, n)) = out.list(items, top) {
            d.set("First", first);
            d.set("Last", last);
            d.set("Count", n);
        }
        doc.objects.insert(top, Object::Dictionary(d));
        doc.catalog_mut()?.set("Outlines", top);
    }
    let mut out = Vec::with_capacity(bytes.len() + 4096);
    doc.save_to(&mut out)?;
    Ok(out)
}

impl Editor {
    pub fn outline(&self) -> &[Bookmark] {
        &self.outline
    }

    /// Thay mục lục (một bước hoàn tác).
    pub fn set_outline(&mut self, items: Vec<Bookmark>) {
        let old = std::mem::replace(&mut self.outline, items);
        self.push_undo(Undo::Outline(old));
        self.outline_stale = true;
        self.dirty = true;
    }

    /// Mở / đóng một mục trong khung mục lục: chỉ là cách xem, không tính là sửa tài liệu.
    pub fn set_bookmark_open(&mut self, path: &[usize], open: bool) {
        if let Some(b) = bookmark_mut(&mut self.outline, path) {
            b.open = open;
        }
    }

    pub fn open_all_bookmarks(&mut self, open: bool) {
        fn walk(v: &mut [Bookmark], open: bool) {
            for b in v {
                b.open = open;
                walk(&mut b.children, open);
            }
        }
        walk(&mut self.outline, open);
    }

    /// Đích mục lục trong tài liệu PDFium không còn đáng tin: lúc lưu phải ghi lại.
    pub(super) fn touch_outline(&mut self) {
        self.outline_stale |= !self.outline.is_empty();
    }

    /// Dời đích (và các vùng chờ bôi đen) theo thao tác trang; None = trang đã bị xoá.
    pub(super) fn remap_outline(&mut self, f: impl Fn(usize) -> Option<usize>) {
        self.remap_marks(&f);
        remap(&mut self.outline, &f);
        self.touch_outline();
    }

    pub(super) fn outline_after_insert(&mut self, at: usize, n: usize) {
        if n > 0 {
            self.remap_outline(|p| Some(if p >= at { p + n } else { p }));
        }
    }

    /// Ghi mục lục hiện tại vào `bytes` (PDF có cùng số trang). File mã hoá thì không ghi được.
    pub(crate) fn with_outline(&self, bytes: &[u8]) -> Result<Vec<u8>> {
        if crate::protect::looks_encrypted(bytes) {
            return Err(anyhow!("Tài liệu có mật khẩu"));
        }
        write(bytes, &self.outline, self.outline_read, self.page_count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(v: &[Bookmark]) -> String {
        v.iter()
            .map(|b| {
                let p = b.page().map_or("-".into(), |p| p.to_string());
                let kids = titles(&b.children);
                if kids.is_empty() {
                    format!("{}@{p}", b.title)
                } else {
                    format!("{}@{p}({kids})", b.title)
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn mark(t: &str, page: usize) -> Bookmark {
        Bookmark::new(t, page, DestView::at(0.0, 700.0))
    }

    fn sample() -> Option<Editor> {
        let mut ed = Editor::new_empty(init_pdfium().ok()?).ok()?;
        for i in 0..4 {
            ed.insert_blank(i).ok()?;
        }
        let mut a = mark("Chương 1: Mở đầu", 0);
        a.children = vec![mark("1.1", 1), mark("第一课", 2)];
        ed.set_outline(vec![a, mark("B", 3)]);
        Some(ed)
    }

    fn reopen(ed: &Editor) -> Editor {
        let bytes = ed.to_bytes().expect("ghi").0;
        let doc = ed.pdfium.load_pdf_from_byte_vec(bytes, None).expect("mở");
        Editor::from_doc(ed.pdfium, doc, None)
    }

    const FULL: &str = "Chương 1: Mở đầu@0(1.1@1 第一课@2) B@3";

    #[test]
    fn dich_chuyen_trong_cay() {
        let mut v = vec![mark("a", 0), mark("b", 1), mark("c", 2)];
        assert_eq!(
            move_bookmark(&mut v, &[1], BookmarkMove::In),
            Some(vec![0, 0])
        );
        assert_eq!(titles(&v), "a@0(b@1) c@2");
        assert_eq!(
            move_bookmark(&mut v, &[1], BookmarkMove::In),
            Some(vec![0, 1])
        );
        assert_eq!(
            move_bookmark(&mut v, &[0, 1], BookmarkMove::Up),
            Some(vec![0, 0])
        );
        assert_eq!(titles(&v), "a@0(c@2 b@1)");
        assert_eq!(
            move_bookmark(&mut v, &[0, 0], BookmarkMove::Out),
            Some(vec![1])
        );
        assert_eq!(titles(&v), "a@0(b@1) c@2");
        assert_eq!(move_bookmark(&mut v, &[1], BookmarkMove::Down), None);
        assert_eq!(move_bookmark(&mut v, &[0], BookmarkMove::Out), None);
        assert_eq!(insert_bookmark(&mut v, None, mark("d", 1)), vec![1]);
        assert_eq!(
            insert_bookmark(&mut v, Some(&[0, 0]), mark("e", 1)),
            vec![0, 1]
        );
        assert_eq!(titles(&v), "a@0(b@1 e@1) d@1 c@2");
        assert!(remove_bookmark(&mut v, &[5]).is_none());
        assert_eq!(
            remove_bookmark(&mut v, &[0, 0]).map(|b| b.title),
            Some("b".into())
        );
    }

    #[test]
    fn luu_roi_mo_lai() {
        let Some(mut ed) = sample() else { return };
        let mut v = ed.outline().to_vec();
        v[1].open = false;
        v[1].children.push(Bookmark {
            title: "web".into(),
            target: BookmarkTarget::Uri("https://a.vn/(x)".into()),
            ..Default::default()
        });
        ed.set_outline(v);
        let e2 = reopen(&ed);
        assert_eq!(titles(e2.outline()), format!("{FULL}(web@-)"));
        let o = e2.outline();
        assert!(o[0].open && !o[1].open);
        assert_eq!(o[0].target, ed.outline()[0].target);
        assert_eq!(
            o[1].children[0].target,
            BookmarkTarget::Uri("https://a.vn/(x)".into())
        );
        // ghi lần hai không đẻ thêm mục
        let mut e2 = e2;
        e2.set_outline(e2.outline().to_vec());
        assert_eq!(reopen(&e2).outline().len(), 2);
        e2.set_outline(vec![]);
        assert!(reopen(&e2).outline().is_empty());
        e2.undo().expect("hoàn tác");
        assert_eq!(reopen(&e2).outline().len(), 2);
    }

    #[test]
    fn dich_theo_thao_tac_trang() {
        let Some(ed) = sample() else { return };
        // bắt đầu từ file đã có mục lục, như người dùng mở file
        let mut ed = reopen(&ed);
        assert!(!ed.outline_stale);
        let check = |ed: &Editor, want: &str| {
            assert_eq!(titles(ed.outline()), want);
            assert_eq!(titles(reopen(ed).outline()), want);
        };
        check(&ed, FULL);
        ed.move_pages(&[3], 0).expect("dời");
        check(&ed, "Chương 1: Mở đầu@1(1.1@2 第一课@3) B@0");
        ed.undo().expect("hoàn tác");
        check(&ed, FULL);
        ed.redo().expect("làm lại");
        ed.undo().expect("hoàn tác");
        ed.delete_pages(&[1]).expect("xoá");
        check(&ed, "Chương 1: Mở đầu@0(1.1@- 第一课@1) B@2");
        ed.undo().expect("hoàn tác");
        ed.insert_blank(1).expect("chèn");
        check(&ed, "Chương 1: Mở đầu@0(1.1@2 第一课@3) B@4");
        ed.undo().expect("hoàn tác");
        ed.duplicate_pages(&[0, 1]).expect("nhân đôi");
        check(&ed, "Chương 1: Mở đầu@0(1.1@1 第一课@4) B@5");
        ed.undo().expect("hoàn tác");
        ed.rotate_pages(&[0], true).expect("xoay");
        ed.undo().expect("hoàn tác");
        check(&ed, FULL);
        // hoàn tác một trang thay trang bằng bản sao: đích trong file gốc sẽ gãy
        ed.erase(
            0,
            &Region::Rect(R {
                x0: 0.0,
                y0: 0.0,
                x1: 9.0,
                y1: 9.0,
            }),
            [0, 0, 0],
        )
        .expect("tô");
        ed.undo().expect("hoàn tác");
        check(&ed, FULL);
    }

    #[test]
    fn dat_va_go_mat_khau_giu_muc_luc() {
        use crate::protect::{EncryptOptions, save_protected_copy, save_unprotected_copy};
        let Some(ed) = sample() else { return };
        let dir = std::env::temp_dir();
        let (enc, plain) = (
            dir.join(format!("pe_outline_{}_a.pdf", std::process::id())),
            dir.join(format!("pe_outline_{}_b.pdf", std::process::id())),
        );
        let o = EncryptOptions {
            user: "mo",
            owner: "",
            perms: Default::default(),
            accept_signature_loss: false,
        };
        save_protected_copy(&ed, &enc, &o).expect("đặt mật khẩu");
        let e2 = Editor::open_with_password(ed.pdfium, &enc, Some("mo")).expect("mở");
        assert_eq!(titles(e2.outline()), FULL);
        save_unprotected_copy(&e2, &plain).expect("gỡ mật khẩu");
        let e3 = Editor::open(ed.pdfium, &plain).expect("mở bản không mật khẩu");
        assert_eq!(titles(e3.outline()), FULL);
        for f in [enc, plain] {
            let _ = std::fs::remove_file(f);
        }
    }

    #[test]
    fn giu_mau_va_kieu_chu() {
        let Some(ed) = sample() else { return };
        let bytes = ed.to_bytes().expect("ghi").0;
        let mut d = Document::load_mem(&bytes).expect("đọc");
        for o in d.objects.values_mut() {
            if let Ok(x) = o.as_dict_mut()
                && x.get(b"Title").and_then(Object::as_str).ok() == Some(b"B")
            {
                x.set("F", 2);
            }
        }
        let mut bytes = vec![];
        d.save_to(&mut bytes).expect("ghi");
        let doc = ed.pdfium.load_pdf_from_byte_vec(bytes, None).expect("mở");
        let mut ed = Editor::from_doc(ed.pdfium, doc, None);
        let mut v = ed.outline().to_vec();
        v.swap(0, 1);
        v[0].title = "Phụ lục".into();
        ed.set_outline(v);
        let d = Document::load_mem(&ed.to_bytes().expect("ghi").0).expect("đọc");
        let bold: Vec<Object> = d
            .objects
            .values()
            .filter_map(|o| o.as_dict().ok())
            .filter(|x| x.has(b"F") && x.has(b"Title"))
            .filter_map(|x| x.get(b"Title").ok().cloned())
            .collect();
        assert_eq!(bold, [text_object("Phụ lục")]);
    }
}
