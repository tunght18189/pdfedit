//! Bộ ghi kết quả. Mỗi bộ ghi chỉ đọc IR (`convert::ir`), không gọi PDFium.
//! DOCX / XLSX tự ghi XML trong zip (không thêm thư viện).

pub mod docx;
pub mod image;
pub mod md;
pub mod ooxml;
pub mod txt;
pub mod xlsx;
#[cfg(test)]
pub mod xmlcheck;
