#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! PdfEdit – trình sửa PDF scan / ảnh, thao tác trực tiếp lên nội dung PDF.

mod ui;

use eframe::egui;
use std::path::PathBuf;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--uninstall") {
        run_uninstall();
        return Ok(());
    }
    let files: Vec<PathBuf> = args.iter().filter(|a| !a.starts_with("--")).map(PathBuf::from).collect();

    // PdfEdit đang chạy: gửi file sang để mở thành tab mới rồi thoát
    let settings = ui::settings::Settings::load();
    ui::i18n::set_english(settings.english);
    if settings.single_instance && !args.iter().any(|a| a == "--new-window") && ui::instance::send_to_running(&files) {
        return Ok(());
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("PdfEdit")
        .with_inner_size([1400.0, 900.0])
        .with_drag_and_drop(true);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(icon);
    }
    let opts = eframe::NativeOptions {
        viewport,
        // tự xử lý Ctrl+C / Ctrl+X / Ctrl+V để copy-dán ảnh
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
    let (level, msg) = match pdfedit::install::uninstall() {
        Ok(()) => (MessageLevel::Info, t("Đã gỡ PdfEdit.", "PdfEdit has been removed.").to_string()),
        Err(e) => (MessageLevel::Error, e),
    };
    MessageDialog::new().set_title("PdfEdit").set_level(level).set_description(msg).show();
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
            fonts.font_data.insert("sys".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts.families.entry(fam).or_default().insert(0, "sys".into());
            }
            ctx.set_fonts(fonts);
            return;
        }
    }
}
