// Nhúng biểu tượng và thông tin phiên bản vào PdfEdit.exe (chỉ khi build cho Windows).
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=vendor/pdfium-win-x64/pdfium.dll");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico")
            .set("ProductName", "PdfEdit")
            .set("FileDescription", "PdfEdit - sửa PDF scan / ảnh")
            .set("LegalCopyright", "PdfEdit");
        if let Err(e) = res.compile() {
            println!("cargo:warning=Không nhúng được biểu tượng (thiếu rc.exe?): {e}");
        }
    }
}
