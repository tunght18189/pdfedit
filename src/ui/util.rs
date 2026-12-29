//! Hàm tiện ích cho giao diện.

use eframe::egui;

use egui::{ColorImage, Pos2};
use image::RgbaImage;
use std::path::{Path, PathBuf};

/// Hộp thoại lưu file mới / chọn thư mục xuất, mở sẵn ở thư mục của file gốc `src`.
/// Tài liệu chưa có file (`None`) hoặc thư mục không còn: để hệ điều hành tự chọn.
pub fn save_dialog(src: Option<&Path>) -> rfd::FileDialog {
    let dlg = rfd::FileDialog::new();
    match src.and_then(source_dir) {
        Some(d) => dlg.set_directory(d),
        None => dlg,
    }
}

/// Thư mục chứa `src`, ở dạng hộp thoại Windows đọc được.
fn source_dir(src: &Path) -> Option<PathBuf> {
    let abs = std::path::absolute(src).ok()?;
    let dir = abs.parent()?;
    // `canonicalize` trả về `\\?\UNC\máy\chia sẻ`; rfd chỉ gỡ `\\?\` nên thư mục mạng bị hỏng
    if let Some(rest) = dir.to_str().and_then(|s| s.strip_prefix(r"\\?\UNC\")) {
        return Some(PathBuf::from(format!(r"\\{rest}")));
    }
    Some(dir.to_path_buf())
}

pub fn to_color_image(img: &RgbaImage) -> ColorImage {
    ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw())
}

/// Chế độ đọc ban đêm: đảo màu (giữ alpha).
pub fn to_color_image_night(img: &RgbaImage, night: bool) -> ColorImage {
    if !night {
        return to_color_image(img);
    }
    let mut v = img.as_raw().clone();
    for px in v.as_chunks_mut::<4>().0 {
        // chỉ đảo độ sáng, giữ màu (dấu đỏ vẫn đỏ, chữ ký xanh vẫn xanh), nền dịu mắt
        let l = (px[0] as f32 * 0.299 + px[1] as f32 * 0.587 + px[2] as f32 * 0.114).round();
        let shift = 255.0 - 2.0 * l;
        for c in &mut px[..3] {
            let x = (*c as f32 + shift).clamp(0.0, 255.0);
            *c = (x * 215.0 / 255.0 + 22.0) as u8;
        }
    }
    ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], &v)
}

pub fn downscale(img: &RgbaImage, max: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w <= max && h <= max {
        return img.clone();
    }
    let k = max as f32 / w.max(h) as f32;
    image::imageops::resize(
        img,
        ((w as f32 * k) as u32).max(1),
        ((h as f32 * k) as u32).max(1),
        image::imageops::FilterType::Triangle,
    )
}

pub fn set_system_clipboard(img: &RgbaImage) {
    if let Ok(mut cb) = arboard::Clipboard::new() {
        let _ = cb.set_image(arboard::ImageData {
            width: img.width() as usize,
            height: img.height() as usize,
            bytes: std::borrow::Cow::Borrowed(img.as_raw()),
        });
    }
}

pub fn get_system_clipboard() -> Option<RgbaImage> {
    let mut cb = arboard::Clipboard::new().ok()?;
    let d = cb.get_image().ok()?;
    RgbaImage::from_raw(d.width as u32, d.height as u32, d.bytes.into_owned())
}

/// Phông giao diện không có chữ Hán / Nhật / Hàn (phông đủ chữ nặng ~20 MB): nạp thêm phông của hệ
/// điều hành khi lần đầu gặp chữ như vậy. Có tác dụng từ khung hình sau.
pub fn ensure_cjk(ctx: &eframe::egui::Context, text: &str) {
    use eframe::egui::{FontData, FontFamily, Id, epaint::text};
    let hangul = |c: char| matches!(c, '\u{1100}'..='\u{11ff}' | '\u{ac00}'..='\u{d7af}');
    let han = |c: char| matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}');
    for (name, need, files) in [
        (
            "cjk-han",
            text.chars().any(han),
            [
                "C:\\Windows\\Fonts\\msyh.ttc",
                "C:\\Windows\\Fonts\\simsun.ttc",
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            ],
        ),
        (
            "cjk-hangul",
            text.chars().any(hangul),
            [
                "C:\\Windows\\Fonts\\malgun.ttf",
                "C:\\Windows\\Fonts\\gulim.ttc",
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            ],
        ),
    ] {
        let id = Id::unique(name);
        if !need || ctx.data(|d| d.get_temp::<bool>(id)).is_some() {
            continue;
        }
        ctx.data_mut(|d| d.insert_temp(id, true));
        if let Some(b) = files.iter().find_map(|f| std::fs::read(f).ok()) {
            let families = [FontFamily::Proportional, FontFamily::Monospace]
                .map(|family| text::InsertFontFamily {
                    family,
                    priority: text::FontPriority::Lowest,
                })
                .to_vec();
            ctx.add_font(text::FontInsert::new(
                name,
                FontData::from_owned(b),
                families,
            ));
            ctx.request_repaint();
        }
    }
}

pub fn is_supported_file(p: &Path) -> bool {
    matches!(
        p.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_lowercase())
            .as_deref(),
        Some("pdf" | "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp" | "gif")
    )
}

pub fn is_pdf(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("pdf"))
        .unwrap_or(false)
}

/// Vị trí con trỏ chuột (toạ độ egui của cửa sổ) – dùng được cả khi đang kéo file từ
/// Explorer vào, lúc này hệ thống không gửi sự kiện di chuột cho cửa sổ.
pub fn os_pointer_pos(ctx: &egui::Context) -> Option<Pos2> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut p = POINT { x: 0, y: 0 };
        let ok = unsafe { GetCursorPos(&mut p) } != 0;
        let inner = ctx.input(|i| i.viewport().inner_rect);
        if ok && let Some(inner) = inner {
            let ppp = ctx.pixels_per_point();
            return Some(Pos2::new(
                p.x as f32 / ppp - inner.min.x,
                p.y as f32 / ppp - inner.min.y,
            ));
        }
        ctx.input(|i| i.pointer.hover_pos())
    }
    #[cfg(not(windows))]
    {
        ctx.input(|i| i.pointer.hover_pos().or(i.pointer.latest_pos()))
    }
}

/// Điểm (toạ độ điểm của egui) có nằm trên một màn hình đang cắm không (để không mở cửa sổ ra ngoài
/// màn hình khi lần trước ở màn hình phụ nay đã rút).
pub fn point_on_some_monitor(x: f32, y: f32) -> bool {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint};
        use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
        let scale = GetDpiForSystem().max(96) as f32 / 96.0;
        // toạ độ điểm có thể ứng với điểm ảnh theo tỉ lệ 1 hoặc tỉ lệ hệ thống
        [1.0, scale].iter().any(|k| {
            let p = POINT {
                x: (x * k) as i32,
                y: (y * k) as i32,
            };
            !MonitorFromPoint(p, MONITOR_DEFAULTTONULL).is_null()
        })
    }
    #[cfg(not(windows))]
    {
        x > -10000.0 && y > -10000.0 && x < 20000.0 && y < 20000.0
    }
}

/// PdfEdit tắt phím tắt clipboard có sẵn của egui để Ctrl+C / X / V dùng cho đối tượng và trang.
/// Khi đang gõ trong một ô chữ, đổi các phím đó lại thành Chép / Cắt / Dán chữ để ô chữ dùng được
/// clipboard như bình thường (dán API key, câu hỏi, chữ đang sửa...).
pub fn text_clipboard(ctx: &eframe::egui::Context) {
    use eframe::egui::{Event, Key};
    if !ctx.egui_wants_keyboard_input() {
        return;
    }
    ctx.input_mut(|i| {
        if !i
            .events
            .iter()
            .any(|e| matches!(e, Event::Key { pressed: true, .. }))
        {
            return;
        }
        let mut out = Vec::with_capacity(i.events.len());
        for e in std::mem::take(&mut i.events) {
            if let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = &e
            {
                let cmd = modifiers.command_only();
                let ins = cfg!(windows) && *key == Key::Insert;
                if (cmd && *key == Key::V)
                    || (ins && modifiers.shift && !modifiers.ctrl)
                    || *key == Key::Paste
                {
                    if let Some(t) = arboard::Clipboard::new()
                        .ok()
                        .and_then(|mut c| c.get_text().ok())
                    {
                        let t = t.replace("\r\n", "\n");
                        if !t.is_empty() {
                            out.push(Event::Paste(t));
                        }
                    }
                    continue;
                }
                if (cmd && *key == Key::C)
                    || (ins && modifiers.ctrl && !modifiers.shift)
                    || *key == Key::Copy
                {
                    out.push(Event::Copy);
                    continue;
                }
                if (cmd && *key == Key::X) || *key == Key::Cut {
                    out.push(Event::Cut);
                    continue;
                }
            }
            out.push(e);
        }
        i.events = out;
    });
}

#[cfg(all(test, windows))]
mod tests {
    use super::source_dir;
    use std::path::{Path, PathBuf};

    #[test]
    fn save_dialog_opens_beside_source() {
        let dir = |s: &str| source_dir(Path::new(s));
        assert_eq!(dir(r"C:\a b\x.pdf"), Some(PathBuf::from(r"C:\a b")));
        assert_eq!(
            dir(r"\\?\UNC\may\chung\hồ sơ\x.pdf"),
            Some(PathBuf::from(r"\\may\chung\hồ sơ"))
        );
        // đường dẫn tương đối: theo thư mục đang chạy
        assert_eq!(dir("x.pdf"), std::env::current_dir().ok());
    }
}
