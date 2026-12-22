//! Rút gọn font TrueType trước khi nhúng vào PDF: chỉ giữ hình chữ (glyph) của các ký tự cần dùng.
//!
//! Glyph được đánh số lại (sửa cả chỉ số trong glyph ghép, bảng hmtx); bảng cmap
//! được tạo lại chỉ với các ký tự cần dùng, bỏ các bảng chỉ dùng cho hinting / dàn chữ nâng cao.
//! Font Arial ~770 KB còn vài KB tuỳ số ký tự.

use std::collections::{BTreeMap, BTreeSet};

fn rd16(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*d.get(o)?, *d.get(o + 1)?]))
}
fn rd32(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes([
        *d.get(o)?,
        *d.get(o + 1)?,
        *d.get(o + 2)?,
        *d.get(o + 3)?,
    ]))
}

/// Bảng được giữ lại (ngoài cmap / glyf / loca / post được tạo lại).
/// (giữ cả bảng hinting: nhỏ, và một số trình hiển thị cần chúng với font của Microsoft)
const KEEP: [&[u8; 4]; 9] = [
    b"head", b"hhea", b"hmtx", b"maxp", b"OS/2", b"cvt ", b"fpgm", b"prep", b"gasp",
];

/// Rút gọn font `data` (TrueType, không phải .ttc) cho các ký tự `chars`.
/// Trả về None nếu font không phải TrueType có bảng glyf (khi đó nên nhúng nguyên font).
pub fn subset(data: &[u8], chars: &BTreeSet<char>) -> Option<Vec<u8>> {
    let ver = rd32(data, 0)?;
    if ver != 0x0001_0000 && ver != 0x7472_7565 {
        return None; // CFF (.otf) hoặc .ttc
    }
    let n = rd16(data, 4)? as usize;
    let mut tables: BTreeMap<[u8; 4], &[u8]> = BTreeMap::new();
    for i in 0..n {
        let rec = 12 + i * 16;
        let tag: [u8; 4] = data.get(rec..rec + 4)?.try_into().ok()?;
        let off = rd32(data, rec + 8)? as usize;
        let len = rd32(data, rec + 12)? as usize;
        tables.insert(tag, data.get(off..off.checked_add(len)?)?);
    }
    let head = *tables.get(b"head")?;
    let maxp = *tables.get(b"maxp")?;
    let loca = *tables.get(b"loca")?;
    let glyf = *tables.get(b"glyf")?;
    let long_loca = rd16(head, 50)? != 0;
    let num_glyphs = rd16(maxp, 4)? as usize;
    let glyph_range = |g: usize| -> Option<(usize, usize)> {
        if g >= num_glyphs {
            return None;
        }
        let (a, b) = if long_loca {
            (rd32(loca, g * 4)? as usize, rd32(loca, g * 4 + 4)? as usize)
        } else {
            (
                rd16(loca, g * 2)? as usize * 2,
                rd16(loca, g * 2 + 2)? as usize * 2,
            )
        };
        (b >= a && b <= glyf.len()).then_some((a, b))
    };

    // ký tự -> glyph
    let face = ttf_parser::Face::parse(data, 0).ok()?;
    let mut map: BTreeMap<u32, u16> = BTreeMap::new();
    let mut keep: BTreeSet<u16> = [0u16].into();
    for &c in chars {
        if let Some(g) = face.glyph_index(c) {
            map.insert(c as u32, g.0);
            keep.insert(g.0);
        }
    }
    // glyph ghép: thêm các glyph thành phần
    let mut stack: Vec<u16> = keep.iter().copied().collect();
    while let Some(g) = stack.pop() {
        let Some((a, b)) = glyph_range(g as usize) else {
            continue;
        };
        if b - a < 10 {
            continue;
        }
        let gd = &glyf[a..b];
        if (rd16(gd, 0)? as i16) >= 0 {
            continue;
        }
        let mut o = 10;
        loop {
            let flags = rd16(gd, o)?;
            let comp = rd16(gd, o + 2)?;
            if keep.insert(comp) {
                stack.push(comp);
            }
            o += 4 + if flags & 1 != 0 { 4 } else { 2 };
            if flags & 8 != 0 {
                o += 2;
            } else if flags & 0x40 != 0 {
                o += 4;
            } else if flags & 0x80 != 0 {
                o += 8;
            }
            if flags & 0x20 == 0 {
                break;
            }
        }
    }

    // đánh số lại glyph: chỉ giữ glyph cần dùng (glyph 0 đứng đầu)
    let kept: Vec<u16> = keep
        .iter()
        .copied()
        .filter(|g| (*g as usize) < num_glyphs)
        .collect();
    let remap: BTreeMap<u16, u16> = kept
        .iter()
        .enumerate()
        .map(|(i, g)| (*g, i as u16))
        .collect();
    let mut nglyf: Vec<u8> = Vec::new();
    let mut nloca: Vec<u8> = Vec::with_capacity((kept.len() + 1) * 4);
    for &g in &kept {
        nloca.extend_from_slice(&(nglyf.len() as u32).to_be_bytes());
        let Some((a, b)) = glyph_range(g as usize) else {
            continue;
        };
        let start = nglyf.len();
        nglyf.extend_from_slice(&glyf[a..b]);
        // glyph ghép: sửa chỉ số glyph thành phần
        if b - a >= 10 && (rd16(&glyf[a..b], 0)? as i16) < 0 {
            let mut o = 10;
            loop {
                let flags = rd16(&nglyf[start..], o)?;
                let comp = rd16(&nglyf[start..], o + 2)?;
                let nc = *remap.get(&comp)?;
                nglyf[start + o + 2..start + o + 4].copy_from_slice(&nc.to_be_bytes());
                o += 4 + if flags & 1 != 0 { 4 } else { 2 };
                if flags & 8 != 0 {
                    o += 2;
                } else if flags & 0x40 != 0 {
                    o += 4;
                } else if flags & 0x80 != 0 {
                    o += 8;
                }
                if flags & 0x20 == 0 {
                    break;
                }
            }
        }
        while !nglyf.len().is_multiple_of(4) {
            nglyf.push(0);
        }
    }
    nloca.extend_from_slice(&(nglyf.len() as u32).to_be_bytes());
    for g in map.values_mut() {
        *g = *remap.get(g)?;
    }

    // hmtx / hhea / maxp theo số glyph mới
    let hhea = *tables.get(b"hhea")?;
    let hmtx = *tables.get(b"hmtx")?;
    let nhm = (rd16(hhea, 34)? as usize).max(1);
    let mut nhmtx = Vec::with_capacity(kept.len() * 4);
    for &g in &kept {
        let g = g as usize;
        let adv = if g < nhm {
            rd16(hmtx, g * 4)?
        } else {
            rd16(hmtx, (nhm - 1) * 4)?
        };
        let lsb = if g < nhm {
            rd16(hmtx, g * 4 + 2)?
        } else {
            rd16(hmtx, nhm * 4 + (g - nhm) * 2).unwrap_or(0)
        };
        nhmtx.extend_from_slice(&adv.to_be_bytes());
        nhmtx.extend_from_slice(&lsb.to_be_bytes());
    }
    let mut nhhea = hhea.to_vec();
    nhhea[34..36].copy_from_slice(&(kept.len() as u16).to_be_bytes());
    let mut nmaxp = maxp.to_vec();
    nmaxp[4..6].copy_from_slice(&(kept.len() as u16).to_be_bytes());

    // head: loca dạng dài, checkSumAdjustment tính lại sau
    let mut nhead = head.to_vec();
    if nhead.len() < 54 {
        return None;
    }
    nhead[50..52].copy_from_slice(&1u16.to_be_bytes());
    nhead[8..12].copy_from_slice(&[0; 4]);

    // post: phiên bản 3 (không tên glyph)
    let mut npost = tables
        .get(b"post")
        .map(|p| p.get(..32).unwrap_or(p).to_vec())
        .unwrap_or_else(|| vec![0; 32]);
    npost.resize(32, 0);
    npost[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());

    let mut out: BTreeMap<[u8; 4], Vec<u8>> = BTreeMap::new();
    for t in KEEP {
        if let Some(d) = tables.get(t) {
            out.insert(*t, d.to_vec());
        }
    }
    out.insert(*b"head", nhead);
    out.insert(*b"hhea", nhhea);
    out.insert(*b"hmtx", nhmtx);
    out.insert(*b"maxp", nmaxp);
    out.insert(*b"glyf", nglyf);
    out.insert(*b"loca", nloca);
    out.insert(*b"post", npost);
    out.insert(*b"cmap", build_cmap(&map));
    // tên PostScript riêng cho mỗi bản rút gọn ("ABCDEF+Arial"): PDFium phân biệt font theo tên,
    // hai bản rút gọn cùng tên sẽ bị dùng lẫn của nhau
    out.insert(*b"name", build_name(&face, &tag_for(chars)));
    Some(write_font(&out))
}

/// Nhãn 6 chữ in hoa theo bộ ký tự (như quy ước font rút gọn của PDF).
fn tag_for(chars: &BTreeSet<char>) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    chars.hash(&mut h);
    let mut v = h.finish();
    (0..6)
        .map(|_| {
            let c = (b'A' + (v % 26) as u8) as char;
            v /= 26;
            c
        })
        .collect()
}

/// Bảng name tối thiểu: họ, kiểu, tên đầy đủ, tên PostScript (có nhãn rút gọn).
fn build_name(face: &ttf_parser::Face, tag: &str) -> Vec<u8> {
    let get = |id: u16| -> Option<String> {
        face.names()
            .into_iter()
            .filter(|n| n.name_id == id)
            .find_map(|n| n.to_string())
    };
    let family = get(1).unwrap_or_else(|| "Font".into());
    let sub = get(2).unwrap_or_else(|| "Regular".into());
    let full = get(4).unwrap_or_else(|| format!("{family} {sub}"));
    let ps: String = get(6)
        .unwrap_or_else(|| family.replace(' ', ""))
        .chars()
        .filter(|c| c.is_ascii_graphic())
        .collect();
    let ps = format!("{tag}+{ps}");
    let recs: Vec<(u16, u16, u16, u16, Vec<u8>)> = [(1, &family), (2, &sub), (4, &full), (6, &ps)]
        .iter()
        .flat_map(|(id, s)| {
            let mac: Vec<u8> = s
                .chars()
                .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
                .collect();
            let win: Vec<u8> = s.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
            [(1u16, 0u16, 0u16, *id, mac), (3, 1, 0x409, *id, win)]
        })
        .collect();
    let mut recs = recs;
    recs.sort_by_key(|r| (r.0, r.1, r.2, r.3));
    let mut out = Vec::new();
    let mut strings = Vec::new();
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&(recs.len() as u16).to_be_bytes());
    out.extend_from_slice(&((6 + recs.len() * 12) as u16).to_be_bytes());
    for (p, e, l, id, s) in &recs {
        for v in [*p, *e, *l, *id, s.len() as u16, strings.len() as u16] {
            out.extend_from_slice(&v.to_be_bytes());
        }
        strings.extend_from_slice(s);
    }
    out.extend_from_slice(&strings);
    out
}

/// cmap: định dạng 4 (BMP) cho (3,1), thêm định dạng 12 cho (3,10) nếu có ký tự ngoài BMP.
fn build_cmap(map: &BTreeMap<u32, u16>) -> Vec<u8> {
    let bmp: Vec<(u16, u16)> = map
        .iter()
        .filter(|(c, _)| **c < 0xFFFF)
        .map(|(c, g)| (*c as u16, *g))
        .collect();
    let mut f4 = Vec::new();
    let seg = bmp.len() + 1;
    let mut sr = 1usize;
    let mut es = 0u16;
    while sr * 2 <= seg {
        sr *= 2;
        es += 1;
    }
    let len = 16 + seg * 8;
    for v in [
        4u16,
        len as u16,
        0,
        (seg * 2) as u16,
        (sr * 2) as u16,
        es,
        ((seg - sr) * 2) as u16,
    ] {
        f4.extend_from_slice(&v.to_be_bytes());
    }
    for (c, _) in &bmp {
        f4.extend_from_slice(&c.to_be_bytes()); // endCode
    }
    f4.extend_from_slice(&0xFFFFu16.to_be_bytes());
    f4.extend_from_slice(&0u16.to_be_bytes()); // reservedPad
    for (c, _) in &bmp {
        f4.extend_from_slice(&c.to_be_bytes()); // startCode
    }
    f4.extend_from_slice(&0xFFFFu16.to_be_bytes());
    for (c, g) in &bmp {
        f4.extend_from_slice(&g.wrapping_sub(*c).to_be_bytes()); // idDelta
    }
    f4.extend_from_slice(&1u16.to_be_bytes());
    for _ in 0..seg {
        f4.extend_from_slice(&0u16.to_be_bytes()); // idRangeOffset
    }

    let wide: Vec<(u32, u16)> = map
        .iter()
        .filter(|(c, _)| **c > 0xFFFF)
        .map(|(c, g)| (*c, *g))
        .collect();
    let mut f12 = Vec::new();
    if !wide.is_empty() {
        let all: Vec<(u32, u16)> = map.iter().map(|(c, g)| (*c, *g)).collect();
        f12.extend_from_slice(&12u16.to_be_bytes());
        f12.extend_from_slice(&0u16.to_be_bytes());
        f12.extend_from_slice(&((16 + all.len() * 12) as u32).to_be_bytes());
        f12.extend_from_slice(&0u32.to_be_bytes());
        f12.extend_from_slice(&(all.len() as u32).to_be_bytes());
        for (c, g) in all {
            f12.extend_from_slice(&c.to_be_bytes());
            f12.extend_from_slice(&c.to_be_bytes());
            f12.extend_from_slice(&(g as u32).to_be_bytes());
        }
    }
    let nsub: u16 = if f12.is_empty() { 1 } else { 2 };
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&nsub.to_be_bytes());
    let base = 4 + nsub as u32 * 8;
    out.extend_from_slice(&[0, 3, 0, 1]);
    out.extend_from_slice(&base.to_be_bytes());
    if !f12.is_empty() {
        out.extend_from_slice(&[0, 3, 0, 10]);
        out.extend_from_slice(&(base + f4.len() as u32).to_be_bytes());
    }
    out.extend_from_slice(&f4);
    out.extend_from_slice(&f12);
    out
}

fn checksum(d: &[u8]) -> u32 {
    let mut s = 0u32;
    for ch in d.chunks(4) {
        let mut b = [0u8; 4];
        b[..ch.len()].copy_from_slice(ch);
        s = s.wrapping_add(u32::from_be_bytes(b));
    }
    s
}

fn write_font(tables: &BTreeMap<[u8; 4], Vec<u8>>) -> Vec<u8> {
    let n = tables.len();
    let mut sr = 1usize;
    let mut es = 0u16;
    while sr * 2 <= n {
        sr *= 2;
        es += 1;
    }
    let mut out = Vec::new();
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    for v in [n as u16, (sr * 16) as u16, es, ((n - sr) * 16) as u16] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    let mut off = 12 + n * 16;
    let mut body = Vec::new();
    let mut head_pos = None;
    for (tag, d) in tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum(d).to_be_bytes());
        out.extend_from_slice(&(off as u32).to_be_bytes());
        out.extend_from_slice(&(d.len() as u32).to_be_bytes());
        if tag == b"head" {
            head_pos = Some(off);
        }
        body.extend_from_slice(d);
        while body.len() % 4 != 0 {
            body.push(0);
        }
        off = 12 + n * 16 + body.len();
    }
    out.extend_from_slice(&body);
    if let Some(h) = head_pos {
        let adj = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        out[h + 8..h + 12].copy_from_slice(&adj.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn subset_roundtrip() {
        let candidates = [
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "C:\\Windows\\Fonts\\arial.ttf",
        ];
        let Some(data) = candidates.iter().find_map(|p| std::fs::read(p).ok()) else {
            return;
        };
        let chars = "Xin chào Việt Nam ẩ".chars().collect();
        let sub = super::subset(&data, &chars).expect("subset");
        assert!(
            sub.len() < data.len() / 5,
            "{} vs {}",
            sub.len(),
            data.len()
        );
        let face = ttf_parser::Face::parse(&sub, 0).expect("parse");
        for c in "Xin chào Việt Nam ẩ".chars() {
            let g = face.glyph_index(c).expect("cmap");
            if !c.is_whitespace() {
                assert!(face.outline_glyph(g, &mut Nop).is_some(), "outline {c}");
            }
        }
        assert!(face.glyph_index('Q').is_none());
        assert!(face.number_of_glyphs() < 40);
        let orig = ttf_parser::Face::parse(&data, 0).unwrap();
        let (go, gn) = (
            orig.glyph_index('V').unwrap(),
            face.glyph_index('V').unwrap(),
        );
        assert_eq!(orig.glyph_hor_advance(go), face.glyph_hor_advance(gn));
        let chars2 = "thể tích, ở 20 độ ±ăơố".chars().collect();
        let sub2 = super::subset(&data, &chars2).expect("subset");
        let face2 = ttf_parser::Face::parse(&sub2, 0).expect("parse");
        for c in "thể tích, ở 20 độ ±ăơố"
            .chars()
            .filter(|c| !c.is_whitespace())
        {
            let g = face2.glyph_index(c).expect("cmap2");
            assert!(face2.outline_glyph(g, &mut Nop).is_some(), "outline2 {c}");
        }
    }
    struct Nop;
    impl ttf_parser::OutlineBuilder for Nop {
        fn move_to(&mut self, _: f32, _: f32) {}
        fn line_to(&mut self, _: f32, _: f32) {}
        fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
        fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
        fn close(&mut self) {}
    }
}
