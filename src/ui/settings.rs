//! Cài đặt và phiên làm việc (các file đang mở), lưu ở <thư mục dữ liệu>/settings.json.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Layout {
    Single,
    #[default]
    Continuous,
    Facing,
    FacingContinuous,
}

impl Layout {
    pub fn is_continuous(self) -> bool {
        matches!(self, Layout::Continuous | Layout::FacingContinuous)
    }
    pub fn is_facing(self) -> bool {
        matches!(self, Layout::Facing | Layout::FacingContinuous)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Fit {
    None,
    #[default]
    Width,
    Page,
}

/// Hướng chia màn hình (Split View).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SplitDir {
    /// hai khung trái – phải
    Vertical,
    /// hai khung trên – dưới
    Horizontal,
}

/// Đồng bộ hai khung của Split View.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SyncMode {
    #[default]
    Off,
    /// cùng số trang
    Page,
    /// cùng trang, zoom và vị trí cuộn
    Document,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionDoc {
    pub path: PathBuf,
    pub page: usize,
    pub zoom: f32,
    pub fit: Fit,
    /// khung chứa tab (0 = trái/trên, 1 = phải/dưới)
    #[serde(default)]
    pub pane: u8,
}

fn half() -> f32 {
    0.5
}

fn yes() -> bool {
    true
}
fn thumbs_w() -> f32 {
    190.0
}
fn thumb_size() -> f32 {
    130.0
}

/// Trạng thái cửa sổ: vị trí, cỡ (khi ở trạng thái thường, đơn vị điểm), phóng to, toàn màn hình.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct WinState {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(default)]
    pub maximized: bool,
    #[serde(default)]
    pub fullscreen: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub english: bool,
    #[serde(default)]
    pub layout: Layout,
    #[serde(default)]
    pub night: bool,
    /// làm nét chữ kiểu ClearType khi render
    #[serde(default = "yes")]
    pub sharp_text: bool,
    #[serde(default = "yes")]
    pub show_thumbs: bool,
    #[serde(default = "yes")]
    pub show_toolbar: bool,
    #[serde(default = "thumbs_w")]
    pub thumbs_width: f32,
    /// cỡ thumbnail (px); bảng rộng thì xếp nhiều cột
    #[serde(default = "thumb_size")]
    pub thumb_size: f32,
    #[serde(default = "yes")]
    pub restore_session: bool,
    #[serde(default = "yes")]
    pub single_instance: bool,
    #[serde(default)]
    pub session: Vec<SessionDoc>,
    #[serde(default)]
    pub active: usize,
    /// tab đang mở ở khung thứ hai
    #[serde(default)]
    pub active_right: usize,
    #[serde(default)]
    pub split: Option<SplitDir>,
    #[serde(default = "half")]
    pub split_ratio: f32,
    #[serde(default)]
    pub sync: SyncMode,
    /// hai trang: trang đầu đứng riêng (trang bìa)
    #[serde(default)]
    pub cover_page: bool,
    #[serde(default)]
    pub rulers: bool,
    #[serde(default)]
    pub grid: bool,
    #[serde(default)]
    pub crosshair: bool,
    #[serde(default)]
    pub recent: Vec<PathBuf>,
    /// vị trí / cỡ cửa sổ lần trước
    #[serde(default)]
    pub window: Option<WinState>,
    /// kiểu mặc định của từng công cụ chú thích
    #[serde(default)]
    pub annot_styles: std::collections::BTreeMap<pdfedit::engine::AnnotKind, pdfedit::engine::AnnotStyle>,
    /// tên tác giả ghi vào chú thích
    #[serde(default = "default_author")]
    pub author: String,
    /// bảng bên trái hiện danh sách ghi chú thay cho trang
    #[serde(default)]
    pub side_comments: bool,
    #[serde(default = "yes")]
    pub show_annot_bar: bool,
    /// nguồn AI và tuỳ chọn
    #[serde(default)]
    pub ai: pdfedit::ai::AiConfig,
}

fn default_author() -> String {
    std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default()
}

impl Default for Settings {
    fn default() -> Self {
        serde_json::from_str("{}").unwrap()
    }
}

fn file() -> PathBuf {
    pdfedit::paths::paths().data_dir.join("settings.json")
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read_to_string(file())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let f = file();
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let tmp = f.with_extension("json.tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, &f);
            }
        }
    }

    pub fn add_recent(&mut self, p: &std::path::Path) {
        let p = p.to_path_buf();
        self.recent.retain(|x| x != &p);
        self.recent.insert(0, p);
        self.recent.truncate(15);
    }
}
