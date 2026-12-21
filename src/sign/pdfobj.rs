//! Bộ đọc/ghi đối tượng PDF tối thiểu, đủ để nối bản cập nhật tăng dần (xref cổ điển).
//!
//! Chỉ phục vụ ký số: đọc bảng xref, đọc từ điển/mảng của Catalog, Pages, Page, AcroForm.
//! Không hỗ trợ xref stream, object stream, stream trong đối tượng cần ghi lại.

use super::SignError;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Obj {
    Null,
    Bool(bool),
    Int(i64),
    /// số thực giữ nguyên chữ để ghi lại y hệt
    Real(String),
    /// tên, giữ nguyên chữ sau dấu `/` (kể cả `#xx`)
    Name(String),
    /// chuỗi (đã giải mã), khi ghi sẽ ra dạng hex
    Str(Vec<u8>),
    Array(Vec<Obj>),
    Dict(Vec<(String, Obj)>),
    Ref(u32, u16),
}

impl Obj {
    #[cfg(test)]
    pub fn as_dict(&self) -> Option<&Vec<(String, Obj)>> {
        match self {
            Obj::Dict(d) => Some(d),
            _ => None,
        }
    }
}

pub fn dict_get<'a>(d: &'a [(String, Obj)], key: &str) -> Option<&'a Obj> {
    d.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

pub fn dict_set(d: &mut Vec<(String, Obj)>, key: &str, val: Obj) {
    match d.iter_mut().find(|(k, _)| k == key) {
        Some(slot) => slot.1 = val,
        None => d.push((key.to_string(), val)),
    }
}

fn is_ws(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_delim(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

pub struct Lexer<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(data: &'a [u8], pos: usize) -> Self {
        Lexer { data, pos }
    }

    pub fn skip_ws(&mut self) {
        while let Some(&b) = self.data.get(self.pos) {
            if is_ws(b) {
                self.pos += 1;
            } else if b == b'%' {
                while let Some(&c) = self.data.get(self.pos) {
                    if c == b'\n' || c == b'\r' {
                        break;
                    }
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    /// Đọc một từ khoá/số trần (đến khoảng trắng hoặc dấu phân cách).
    pub fn word(&mut self) -> &'a [u8] {
        self.skip_ws();
        let s = self.pos;
        while let Some(b) = self.peek() {
            if is_ws(b) || is_delim(b) {
                break;
            }
            self.pos += 1;
        }
        &self.data[s..self.pos]
    }

    pub fn expect_word(&mut self, w: &[u8]) -> Result<(), SignError> {
        if self.word() == w {
            Ok(())
        } else {
            Err(SignError::Malformed("khong thay tu khoa PDF"))
        }
    }

    pub fn int(&mut self) -> Result<i64, SignError> {
        let w = self.word();
        std::str::from_utf8(w)
            .ok()
            .and_then(|s| s.parse::<i64>().ok())
            .ok_or(SignError::Malformed("khong doc duoc so nguyen"))
    }

    pub fn obj(&mut self, depth: u32) -> Result<Obj, SignError> {
        if depth > 32 {
            return Err(SignError::Malformed("long qua sau"));
        }
        self.skip_ws();
        match self.peek() {
            None => Err(SignError::Malformed("het du lieu")),
            Some(b'/') => {
                self.pos += 1;
                let s = self.pos;
                while let Some(b) = self.peek() {
                    if is_ws(b) || is_delim(b) {
                        break;
                    }
                    self.pos += 1;
                }
                Ok(Obj::Name(
                    String::from_utf8_lossy(&self.data[s..self.pos]).into_owned(),
                ))
            }
            Some(b'[') => {
                self.pos += 1;
                let mut v = Vec::new();
                loop {
                    self.skip_ws();
                    match self.peek() {
                        Some(b']') => {
                            self.pos += 1;
                            return Ok(Obj::Array(v));
                        }
                        None => return Err(SignError::Malformed("mang khong dong")),
                        _ => v.push(self.obj(depth + 1)?),
                    }
                }
            }
            Some(b'<') if self.data.get(self.pos + 1) == Some(&b'<') => {
                self.pos += 2;
                let mut d = Vec::new();
                loop {
                    self.skip_ws();
                    if self.peek() == Some(b'>') && self.data.get(self.pos + 1) == Some(&b'>') {
                        self.pos += 2;
                        return Ok(Obj::Dict(d));
                    }
                    match self.obj(depth + 1)? {
                        Obj::Name(k) => {
                            let v = self.obj(depth + 1)?;
                            d.push((k, v));
                        }
                        _ => return Err(SignError::Malformed("khoa tu dien khong phai ten")),
                    }
                }
            }
            Some(b'<') => {
                self.pos += 1;
                let mut nib: Vec<u8> = Vec::new();
                loop {
                    match self.peek() {
                        Some(b'>') => {
                            self.pos += 1;
                            break;
                        }
                        Some(b) if is_ws(b) => self.pos += 1,
                        Some(b) if b.is_ascii_hexdigit() => {
                            nib.push((b as char).to_digit(16).unwrap_or(0) as u8);
                            self.pos += 1;
                        }
                        _ => return Err(SignError::Malformed("chuoi hex loi")),
                    }
                }
                if nib.len() % 2 == 1 {
                    nib.push(0);
                }
                Ok(Obj::Str(nib.chunks(2).map(|c| c[0] * 16 + c[1]).collect()))
            }
            Some(b'(') => {
                self.pos += 1;
                let mut out = Vec::new();
                let mut depth_p = 1u32;
                while let Some(b) = self.peek() {
                    self.pos += 1;
                    match b {
                        b'\\' => {
                            let Some(e) = self.peek() else { break };
                            self.pos += 1;
                            match e {
                                b'n' => out.push(b'\n'),
                                b'r' => out.push(b'\r'),
                                b't' => out.push(b'\t'),
                                b'b' => out.push(8),
                                b'f' => out.push(12),
                                b'\r' => {
                                    if self.peek() == Some(b'\n') {
                                        self.pos += 1;
                                    }
                                }
                                b'\n' => {}
                                b'0'..=b'7' => {
                                    let mut v = (e - b'0') as u32;
                                    for _ in 0..2 {
                                        match self.peek() {
                                            Some(o @ b'0'..=b'7') => {
                                                v = v * 8 + (o - b'0') as u32;
                                                self.pos += 1;
                                            }
                                            _ => break,
                                        }
                                    }
                                    out.push((v & 0xFF) as u8);
                                }
                                other => out.push(other),
                            }
                        }
                        b'(' => {
                            depth_p += 1;
                            out.push(b);
                        }
                        b')' => {
                            depth_p -= 1;
                            if depth_p == 0 {
                                return Ok(Obj::Str(out));
                            }
                            out.push(b);
                        }
                        _ => out.push(b),
                    }
                }
                Err(SignError::Malformed("chuoi khong dong"))
            }
            Some(b) if b == b'+' || b == b'-' || b == b'.' || b.is_ascii_digit() => {
                let w = self.word();
                let s = std::str::from_utf8(w).map_err(|_| SignError::Malformed("so loi"))?;
                if let Ok(n) = s.parse::<i64>() {
                    if n >= 0 {
                        // có thể là tham chiếu "n g R"
                        let save = self.pos;
                        let g = self.word();
                        if let Some(gen_n) = std::str::from_utf8(g)
                            .ok()
                            .and_then(|x| x.parse::<u32>().ok())
                            && self.word() == b"R"
                        {
                            return Ok(Obj::Ref(n as u32, gen_n.min(65535) as u16));
                        }
                        self.pos = save;
                    }
                    Ok(Obj::Int(n))
                } else if s.parse::<f64>().is_ok() {
                    Ok(Obj::Real(s.to_string()))
                } else {
                    Err(SignError::Malformed("so loi"))
                }
            }
            Some(_) => {
                let w = self.word();
                match w {
                    b"true" => Ok(Obj::Bool(true)),
                    b"false" => Ok(Obj::Bool(false)),
                    b"null" => Ok(Obj::Null),
                    _ => Err(SignError::Malformed("token la")),
                }
            }
        }
    }
}

/// Ghi đối tượng ra dạng văn bản PDF.
pub fn write_obj(o: &Obj, out: &mut Vec<u8>) {
    match o {
        Obj::Null => out.extend_from_slice(b"null"),
        Obj::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Obj::Int(n) => out.extend_from_slice(n.to_string().as_bytes()),
        Obj::Real(s) => out.extend_from_slice(s.as_bytes()),
        Obj::Name(n) => {
            out.push(b'/');
            out.extend_from_slice(n.as_bytes());
        }
        Obj::Str(s) => {
            out.push(b'<');
            for b in s {
                out.extend_from_slice(format!("{b:02X}").as_bytes());
            }
            out.push(b'>');
        }
        Obj::Array(v) => {
            out.push(b'[');
            for (i, x) in v.iter().enumerate() {
                if i > 0 {
                    out.push(b' ');
                }
                write_obj(x, out);
            }
            out.push(b']');
        }
        Obj::Dict(d) => {
            out.extend_from_slice(b"<<");
            for (k, v) in d {
                out.push(b'/');
                out.extend_from_slice(k.as_bytes());
                out.push(b' ');
                write_obj(v, out);
                out.push(b' ');
            }
            out.extend_from_slice(b">>");
        }
        Obj::Ref(n, g) => out.extend_from_slice(format!("{n} {g} R").as_bytes()),
    }
}

// ------------------------------------------------------------------ xref

#[derive(Clone, Copy, Debug)]
pub enum Entry {
    InUse(usize, u16),
    Free,
}

pub struct Xref {
    pub entries: HashMap<u32, Entry>,
    /// trailer mới nhất
    pub trailer: Vec<(String, Obj)>,
    /// vị trí `xref` mới nhất (sẽ là `/Prev`)
    pub last_xref: usize,
    /// `/Size` an toàn: lớn hơn mọi số đối tượng đã biết
    pub size: u32,
}

pub fn find_last(data: &[u8], pat: &[u8]) -> Option<usize> {
    if pat.is_empty() || data.len() < pat.len() {
        return None;
    }
    (0..=data.len() - pat.len())
        .rev()
        .find(|&i| &data[i..i + pat.len()] == pat)
}

pub fn find_first(data: &[u8], pat: &[u8]) -> Option<usize> {
    find_from(data, pat, 0)
}

pub fn find_from(data: &[u8], pat: &[u8], from: usize) -> Option<usize> {
    if pat.is_empty() || data.len() < pat.len() || from > data.len() - pat.len() {
        return None;
    }
    let first = pat[0];
    let mut i = from;
    let end = data.len() - pat.len();
    while i <= end {
        let p = data[i..=end].iter().position(|&b| b == first)?;
        i += p;
        if &data[i..i + pat.len()] == pat {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Đọc chuỗi xref (kể cả `/Prev`). Từ chối xref stream, lai (`/XRefStm`) và PDF mã hoá.
pub fn read_xref(data: &[u8]) -> Result<Xref, SignError> {
    let tail_start = data.len().saturating_sub(2048);
    let sx = find_last(&data[tail_start..], b"startxref")
        .map(|i| i + tail_start)
        .ok_or(SignError::Malformed("khong co startxref"))?;
    let mut lx = Lexer::new(data, sx + 9);
    let mut off = lx.int()?;
    let mut entries: HashMap<u32, Entry> = HashMap::new();
    let mut trailer: Option<Vec<(String, Obj)>> = None;
    let mut last_xref = 0usize;
    let mut size = 0u32;
    let mut seen: Vec<i64> = Vec::new();
    loop {
        if off < 0 || off as usize >= data.len() || seen.contains(&off) || seen.len() > 64 {
            return Err(SignError::Malformed("chuoi xref loi"));
        }
        seen.push(off);
        let mut lx = Lexer::new(data, off as usize);
        lx.skip_ws();
        let kw = lx.word();
        if kw != b"xref" {
            // `N G obj` => xref stream
            return Err(SignError::NeedResave);
        }
        if trailer.is_none() {
            last_xref = off as usize;
        }
        loop {
            lx.skip_ws();
            let save = lx.pos;
            let w = lx.word();
            if w == b"trailer" {
                break;
            }
            lx.pos = save;
            let start = lx.int()?;
            let count = lx.int()?;
            if !(0..=10_000_000).contains(&count) || start < 0 {
                return Err(SignError::Malformed("xref loi"));
            }
            for i in 0..count {
                let o = lx.int()?;
                let g = lx.int()?;
                let t = lx.word();
                let num = (start + i) as u32;
                size = size.max(num + 1);
                let e = match t {
                    b"n" if o >= 0 => Entry::InUse(o as usize, g.clamp(0, 65535) as u16),
                    b"f" => Entry::Free,
                    _ => return Err(SignError::Malformed("muc xref loi")),
                };
                entries.entry(num).or_insert(e);
            }
        }
        let t = match lx.obj(0)? {
            Obj::Dict(d) => d,
            _ => return Err(SignError::Malformed("trailer loi")),
        };
        if dict_get(&t, "XRefStm").is_some() {
            return Err(SignError::NeedResave);
        }
        if let Some(Obj::Int(s)) = dict_get(&t, "Size") {
            size = size.max((*s).clamp(0, u32::MAX as i64) as u32);
        }
        let prev = match dict_get(&t, "Prev") {
            Some(Obj::Int(p)) => Some(*p),
            _ => None,
        };
        if trailer.is_none() {
            if dict_get(&t, "Encrypt").is_some() {
                return Err(SignError::Encrypted);
            }
            trailer = Some(t);
        }
        match prev {
            Some(p) => off = p,
            None => break,
        }
    }
    Ok(Xref {
        entries,
        trailer: trailer.ok_or(SignError::Malformed("khong co trailer"))?,
        last_xref,
        size,
    })
}

impl Xref {
    /// Nạp đối tượng gián tiếp `num`. Trả về (gen, đối tượng). Đối tượng có stream bị từ chối.
    pub fn load(&self, data: &[u8], num: u32) -> Result<(u16, Obj), SignError> {
        let (off, gen_n) = match self.entries.get(&num) {
            Some(Entry::InUse(o, g)) => (*o, *g),
            _ => return Err(SignError::Malformed("doi tuong khong ton tai")),
        };
        if off >= data.len() {
            return Err(SignError::Malformed("vi tri doi tuong loi"));
        }
        let mut lx = Lexer::new(data, off);
        let n = lx.int()?;
        let _g = lx.int()?;
        lx.expect_word(b"obj")?;
        if n != num as i64 {
            return Err(SignError::Malformed("so doi tuong khong khop"));
        }
        let o = lx.obj(0)?;
        lx.skip_ws();
        if lx.word() != b"endobj" {
            return Err(SignError::Unsupported("doi tuong co stream"));
        }
        Ok((gen_n, o))
    }

    /// Nếu `o` là tham chiếu thì nạp, ngược lại trả về chính nó.
    pub fn resolve(&self, data: &[u8], o: &Obj) -> Result<Obj, SignError> {
        match o {
            Obj::Ref(n, _) => Ok(self.load(data, *n)?.1),
            other => Ok(other.clone()),
        }
    }
}
