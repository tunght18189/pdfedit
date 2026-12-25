#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! PdfEdit – trình sửa PDF scan / ảnh, thao tác trực tiếp lên nội dung PDF.

mod ui;

use eframe::egui;
use std::path::PathBuf;

/// Cắt `crash.log` khi vượt ngưỡng này (giữ phần đuôi mới nhất).
const CRASH_LOG_MAX: u64 = 200 * 1024;

/// Ghi một mục panic vào crash.log. Mọi lỗi I/O bị nuốt; không lưu tài liệu, không ghi API key.
fn write_crash_log(thread_name: &str, loc: &str, msg: &str) {
    use std::io::Write;
    let path = pdfedit::paths::crash_log_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(&path)
        .map(|m| m.len() > CRASH_LOG_MAX)
        .unwrap_or(false)
    {
        let keep = std::fs::read(&path)
            .map(|b| b[b.len().saturating_sub((CRASH_LOG_MAX / 2) as usize)..].to_vec())
            .unwrap_or_default();
        let _ = std::fs::write(&path, keep);
    }
    let bt = std::backtrace::Backtrace::force_capture();
    let entry = format!(
        "==== {} | PdfEdit {} | luồng: {} ====\n{}\n{}\n{}\n\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
        env!("CARGO_PKG_VERSION"),
        thread_name,
        loc,
        msg,
        bt
    );
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = f.write_all(entry.as_bytes());
    }
}

/// Cài panic hook: luôn ghi crash.log; panic ở luồng chính thì báo bằng hộp thoại rồi thoát.
/// Hook KHÔNG được gọi mã lưu tài liệu/phiên (không an toàn khi đang panic).
fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // rút PanicHookInfo thành chuỗi trước, để catch_unwind chỉ bắt dữ liệu sở hữu (UnwindSafe)
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("(không tên)").to_string();
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "(không rõ thông điệp)".to_string()
        };
        let loc = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "?".into());
        // hook không được tự panic: mọi thứ bọc trong catch_unwind
        let _ = std::panic::catch_unwind(|| write_crash_log(&thread_name, &loc, &msg));
        // panic trong một khung hình đã có catch_unwind ở App::ui: chỉ ghi log, không đóng app
        if thread.name() == Some("main") && !ui::IN_FRAME.load(std::sync::atomic::Ordering::SeqCst)
        {
            let _ = std::panic::catch_unwind(|| {
                let en = ui::settings::Settings::load().english;
                let path = pdfedit::paths::crash_log_path();
                let text = if en {
                    format!(
                        "PdfEdit hit an error and must close.\nDetails were saved to:\n{}",
                        path.display()
                    )
                } else {
                    format!(
                        "PdfEdit gặp lỗi và phải đóng.\nChi tiết đã được ghi vào:\n{}",
                        path.display()
                    )
                };
                rfd::MessageDialog::new()
                    .set_title("PdfEdit")
                    .set_level(rfd::MessageLevel::Error)
                    .set_description(text)
                    .show();
            });
            std::process::exit(1);
        }
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| default(info)));
    }));
}

fn main() -> eframe::Result {
    // tiến trình con phục vụ in ấn: trước mọi thứ khác (không cửa sổ, không hộp thoại báo panic)
    if std::env::args().nth(1).as_deref() == Some(pdfedit::print::worker::FLAG) {
        pdfedit::print::worker::main();
        return Ok(());
    }
    install_panic_hook();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // liên kết file PDF (bộ cài gọi khi chọn "Đặt làm trình mở PDF")
    if args.iter().any(|a| a == "--register") {
        ui::assoc::register();
        return Ok(());
    }
    if args.iter().any(|a| a == "--unregister") {
        ui::assoc::unregister();
        return Ok(());
    }
    if args.iter().any(|a| a == "--uninstall") {
        run_uninstall();
        return Ok(());
    }
    let files: Vec<PathBuf> = args
        .iter()
        .filter(|a| !a.starts_with("--"))
        .map(PathBuf::from)
        .collect();

    // PdfEdit đang chạy: gửi file sang để mở thành tab mới rồi thoát
    let settings = ui::settings::Settings::load();
    ui::i18n::set_english(settings.english);
    if settings.single_instance
        && !args.iter().any(|a| a == "--new-window")
        && ui::instance::send_to_running(&files)
    {
        return Ok(());
    }

    // bản portable đã chuyển chỗ: cập nhật đường dẫn trong liên kết file PDF (chạy nền)
    std::thread::spawn(ui::assoc::refresh_if_moved);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("PdfEdit")
        .with_inner_size([1400.0, 900.0])
        .with_drag_and_drop(true);
    // mở lại đúng màn hình, vị trí, cỡ, phóng to / toàn màn hình như lần đóng trước
    if let Some(w) = settings.window {
        if w.w >= 300.0 && w.h >= 200.0 {
            viewport = viewport.with_inner_size([w.w, w.h]);
        }
        if ui::util::point_on_some_monitor(w.x + 60.0, w.y + 20.0) {
            viewport = viewport.with_position([w.x, w.y]);
        }
        if w.fullscreen {
            viewport = viewport.with_fullscreen(true);
        } else if w.maximized {
            viewport = viewport.with_maximized(true);
        }
    }
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(icon);
    }
    let opts = eframe::NativeOptions {
        viewport,
        wgpu_options: gpu_options(),
        // tự xử lý Ctrl+C / Ctrl+X / Ctrl+V để copy-dán ảnh; trong ô chữ xem ui::util::text_clipboard
        clipboard_shortcuts: false,
        ..Default::default()
    };
    let r = eframe::run_native(
        "PdfEdit",
        opts,
        Box::new(move |cc| {
            setup_fonts(&cc.egui_ctx);
            Ok(Box::new(ui::App::new(&cc.egui_ctx, files)))
        }),
    );
    // cửa sổ đã đóng: thoát ngay, không chờ các luồng nền (cổng nhận file, OCR…) hay phần dọn dẹp
    std::process::exit(if r.is_ok() { 0 } else { 1 });
}

/// Mặc định wgpu giữ chỗ VRAM theo khối 128–256 MB; card 2 GB dùng chung với nhiều app khác dễ cạn.
/// Giao diện này không cần nhiều: xin theo khối nhỏ (từ 8 MB).
fn gpu_options() -> eframe::WgpuConfiguration {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup};
    let mut c = WgpuConfiguration::default();
    if let WgpuSetup::CreateNew(new) = &mut c.wgpu_setup {
        let base = new.device_descriptor.clone();
        new.device_descriptor =
            std::sync::Arc::new(move |adapter| eframe::wgpu::DeviceDescriptor {
                memory_hints: eframe::wgpu::MemoryHints::MemoryUsage,
                ..base(adapter)
            });
    }
    c
}

fn run_uninstall() {
    use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
    let en = ui::settings::Settings::load().english;
    let t = |vi: &'static str, e: &'static str| if en { e } else { vi };
    let ok = MessageDialog::new()
        .set_title(t("Gỡ cài đặt PdfEdit", "Uninstall PdfEdit"))
        .set_description(t(
            "Gỡ PdfEdit khỏi máy? (Thư viện chữ ký trong %APPDATA%\\PdfEdit được giữ lại)",
            "Remove PdfEdit from this PC? (The signature library in %APPDATA%\\PdfEdit is kept)",
        ))
        .set_buttons(MessageButtons::YesNo)
        .show();
    if ok != MessageDialogResult::Yes {
        return;
    }
    ui::assoc::unregister();
    let (level, msg) = match pdfedit::install::uninstall() {
        Ok(()) => (
            MessageLevel::Info,
            t("Đã gỡ PdfEdit.", "PdfEdit has been removed.").to_string(),
        ),
        Err(e) => (MessageLevel::Error, e),
    };
    MessageDialog::new()
        .set_title("PdfEdit")
        .set_level(level)
        .set_description(msg)
        .show();
}

/// Dùng font hệ thống có đủ dấu tiếng Việt (Segoe UI trên Windows).
fn setup_fonts(ctx: &egui::Context) {
    let candidates = [
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "C:\\Windows\\Fonts\\arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
    ];
    for c in candidates {
        if let Ok(bytes) = std::fs::read(c) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "sys".into(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts
                    .families
                    .entry(fam)
                    .or_default()
                    .insert(0, "sys".into());
            }
            ctx.set_fonts(fonts);
            return;
        }
    }
}
