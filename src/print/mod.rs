//! In ấn (WO-9): dàn trang (`plan`), render theo dải (`render`), đẩy ra máy in Windows (`gdi`),
//! và tiến trình con `--print-worker` (`worker`) để driver máy in không làm treo / sập giao diện.
//!
//! In không sửa tài liệu đang mở: tiến trình con nhận một bản sao bytes PDF qua stdin.

#[cfg(windows)]
pub mod gdi;
pub mod plan;
pub mod render;
#[cfg(test)]
mod tests;
pub mod worker;

pub use plan::{
    Area, Arrange, Mode, Orient, Paper, Papers, Placed, Scaling, Sheet, Stamp, Subset, Watermark,
};

use serde::{Deserialize, Serialize};

/// 1 mm = bao nhiêu point.
pub const MM: f32 = 72.0 / 25.4;

/// Bit quyền in trong `/P` (bit 3) và in chất lượng cao (bit 12).
const PERM_PRINT: u32 = 1 << 2;
const PERM_PRINT_HQ: u32 = 1 << 11;
/// DPI tối đa khi PDF chỉ cho in chất lượng thấp.
pub const LOW_QUALITY_DPI: u32 = 150;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Duplex {
    #[default]
    Off,
    LongEdge,
    ShortEdge,
    /// máy in một mặt: in các mặt trước, người dùng lật giấy, rồi in các mặt sau
    Manual,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Content {
    /// tài liệu và chú thích
    #[default]
    All,
    /// chỉ tài liệu: bỏ chú thích, giữ trường biểu mẫu và chữ ký
    DocOnly,
    /// chỉ chú thích, trên nền trắng
    MarkupsOnly,
}

/// Lựa chọn in được nhớ trong `settings.json`. Số bản và khoảng trang cố ý không nhớ
/// (tránh lần sau in nhầm hàng chục bản).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct PrintSettings {
    pub printer: Option<String>,
    pub collate: bool,
    pub duplex: Duplex,
    pub gray: bool,
    /// mã khổ giấy của Windows; None = khổ mặc định của máy in
    pub paper: Option<i16>,
    pub bin: Option<i16>,
    pub orient: Orient,
    pub scaling: Scaling,
    pub custom_percent: f32,
    pub center: bool,
    pub offset_mm: [f32; 2],
    pub content: Content,
    pub dpi: u32,
    /// gửi chữ và nét vẽ cho máy in thay vì ảnh; trang không hợp thì vẫn in như ảnh ở `dpi`
    ///
    /// Khoá lưu đổi tên: v0.11.0 mặc định tắt và đã ghi `vector: false` vào cấu hình, đọc lại khoá cũ
    /// thì mặc định mới không bao giờ có tác dụng.
    #[serde(rename = "vector_on")]
    pub vector: bool,
    /// tự chọn khổ giấy theo kích thước từng trang
    pub paper_auto: bool,
    pub arrange: Arrange,
    /// hai mặt thủ công: xấp giấy nạp lại bị ngược thứ tự / ngược đầu
    pub back_reversed: bool,
    pub back_turned: bool,
    /// làm mờ nội dung trang để nổi chú thích
    pub dim: bool,
    pub dim_percent: u8,
    pub stamp: Stamp,
    pub watermark: Watermark,
    /// in thêm bảng tổng hợp chú thích
    pub summary: bool,
}

impl Default for PrintSettings {
    fn default() -> Self {
        PrintSettings {
            printer: None,
            collate: true,
            duplex: Duplex::Off,
            gray: false,
            paper: None,
            bin: None,
            orient: Orient::Auto,
            scaling: Scaling::ReducePaper,
            custom_percent: 100.0,
            center: true,
            offset_mm: [0.0, 0.0],
            content: Content::All,
            dpi: 300,
            vector: true,
            paper_auto: false,
            arrange: Arrange::default(),
            back_reversed: false,
            back_turned: false,
            dim: false,
            dim_percent: 60,
            stamp: Stamp::default(),
            watermark: Watermark::default(),
            summary: false,
        }
    }
}

impl PrintSettings {
    pub fn look(&self) -> Look {
        Look {
            content: self.content,
            dim: if self.dim && self.content == Content::All {
                self.dim_percent.min(95)
            } else {
                0
            },
            gray: self.gray,
        }
    }
}

/// Trang được vẽ thế nào, dùng chung cho xem trước và in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Look {
    pub content: Content,
    /// % làm mờ nội dung trang (chú thích giữ nguyên); 0 = không
    pub dim: u8,
    pub gray: bool,
}

/// Thiết lập máy in cho một lệnh in / một lần hỏi thông tin.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Device {
    pub printer: String,
    /// DEVMODE đầy đủ lấy từ hộp thoại Thuộc tính của driver (chỉ giữ trong phiên, không lưu)
    pub devmode: Option<Vec<u8>>,
    pub paper: Option<i16>,
    pub bin: Option<i16>,
    pub duplex: Duplex,
    pub gray: bool,
}

impl Device {
    /// Cùng thiết lập nhưng đổi khổ giấy; None = giữ nguyên.
    pub fn with_paper(&self, paper: Option<i16>) -> Device {
        Device {
            paper: paper.or(self.paper),
            ..self.clone()
        }
    }
}

/// Khả năng của máy in và số đo giấy ứng với `Device` đã hỏi.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct PrinterInfo {
    /// (mã, tên)
    pub papers: Vec<(i16, String)>,
    pub bins: Vec<(i16, String)>,
    /// (mã, rộng, cao) theo point, chỉ các khổ dọc
    pub sizes: Vec<(i16, f32, f32)>,
    /// số đo của các khổ được hỏi thêm
    pub extra: Vec<(i16, Paper)>,
    pub can_duplex: bool,
    pub can_color: bool,
    /// khổ giấy đang có hiệu lực
    pub paper: i16,
    pub metrics: Paper,
    /// các cờ PRINTER_STATUS_* (0 = sẵn sàng)
    pub status: u32,
    pub offline: bool,
}

/// Phần công khai của DEVMODE sau khi người dùng chỉnh trong hộp thoại của driver.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Props {
    pub devmode: Vec<u8>,
    pub paper: i16,
    pub bin: i16,
    pub landscape: bool,
    pub copies: u32,
    pub duplex: Duplex,
    pub gray: bool,
}

/// Một lệnh in hoàn chỉnh. Các tờ đã được dàn sẵn nên bản in khớp với xem trước.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Job {
    pub title: String,
    pub device: Device,
    pub sheets: Vec<Sheet>,
    pub copies: u32,
    pub collate: bool,
    pub content: Content,
    pub dim: u8,
    pub watermark: Option<Watermark>,
    pub dpi: u32,
    pub vector: bool,
    /// ghi ra file thay vì cổng máy in
    pub output: Option<std::path::PathBuf>,
}

/// Quyền in của tài liệu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Full,
    LowQuality,
    Denied,
}

pub fn permission_from_bits(p: u32) -> Permission {
    if p & PERM_PRINT == 0 {
        Permission::Denied
    } else if p & PERM_PRINT_HQ == 0 {
        Permission::LowQuality
    } else {
        Permission::Full
    }
}

/// Quyền in của tài liệu đang mở (mở bằng mật khẩu chủ thì PDFium trả về đủ quyền).
pub fn permission(ed: &crate::engine::Editor) -> Permission {
    if !ed.encrypted {
        return Permission::Full;
    }
    let bits = unsafe {
        ed.doc
            .raw_bindings()
            .FPDF_GetDocPermissions(ed.doc.raw_handle())
    };
    permission_from_bits(bits)
}

/// Bản sao bytes của tài liệu (gồm sửa đổi chưa lưu) để gửi cho tiến trình con.
///
/// PDFium giữ mã hoá khi lưu, nên tài liệu có mật khẩu được chép trang sang PDF mới: tiến trình con
/// không cần biết mật khẩu, và bytes chỉ đi qua pipe chứ không ghi ra đĩa.
pub fn document_bytes(ed: &crate::engine::Editor) -> anyhow::Result<Vec<u8>> {
    if ed.encrypted {
        ed.pages_to_bytes(&(0..ed.page_count()).collect::<Vec<_>>())
    } else {
        Ok(ed.doc.save_to_bytes()?)
    }
}

/// Kích thước hiển thị của mọi trang, không phải mở từng trang.
pub fn page_sizes(ed: &crate::engine::Editor) -> Vec<(f32, f32)> {
    let b = ed.doc.raw_bindings();
    (0..ed.page_count())
        .filter_map(|i| {
            let mut s = pdfium_render::raw::FS_SIZEF {
                width: 0.0,
                height: 0.0,
            };
            let ok =
                unsafe { b.FPDF_GetPageSizeByIndexF(ed.doc.raw_handle(), i as i32, &mut s) != 0 };
            ok.then_some((s.width, s.height))
        })
        .collect()
}
