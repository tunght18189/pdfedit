//! Bộ ghi kết quả. Mỗi bộ ghi chỉ đọc IR (`convert::ir`), không gọi PDFium.
//! 8b/8c sẽ thêm `docx.rs`, `xlsx.rs` (tự ghi XML trong zip, không thêm thư viện).

pub mod image;
pub mod md;
pub mod txt;
