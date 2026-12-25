//! Cài đặt và phiên làm việc (các file đang mở), lưu ở <thư mục dữ liệu>/settings.json.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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

/// Tính các tab cần khôi phục: bỏ file không còn (`exists` = false), khung vượt quá số khung thì dồn về
/// khung cuối. Trả về danh sách còn lại và chỉ số tab đang mở của từng khung, đã tính lại theo danh sách
/// đó (file đang mở bị thiếu thì chọn tab kế tiếp, không có thì tab cuối).
pub fn plan_restore(
    docs: &[SessionDoc],
    actives: [usize; 2],
    panes: usize,
    exists: impl Fn(&Path) -> bool,
) -> (Vec<SessionDoc>, [usize; 2]) {
    let mut kept: Vec<SessionDoc> = vec![];
    let mut seen = [0usize; 2];
    let mut new_active = [0usize; 2];
    for d in docs {
        let pi = (d.pane as usize).min(1);
        let idx = seen[pi];
        seen[pi] += 1;
        if !exists(&d.path) {
            continue;
        }
        if idx < actives[pi] {
            new_active[pi] += 1;
        }
        let pane = d.pane.min(panes.saturating_sub(1).min(1) as u8);
        kept.push(SessionDoc { pane, ..d.clone() });
    }
    for (pi, a) in new_active.iter_mut().enumerate() {
        let n = kept.iter().filter(|d| d.pane as usize == pi).count();
        *a = (*a).min(n.saturating_sub(1));
    }
    (kept, new_active)
}

/// Số file tối đa nhớ trang / zoom sau khi đã đóng tab.
pub const MAX_FILE_VIEWS: usize = 200;

/// Ghi nhớ trạng thái xem của một file: file mới nhất đứng đầu, mỗi đường dẫn một mục, giữ tối đa `cap` mục.
pub fn remember_view(list: &mut Vec<SessionDoc>, v: SessionDoc, cap: usize) {
    list.retain(|x| x.path != v.path);
    list.insert(0, v);
    list.truncate(cap);
}

pub fn find_view<'a>(list: &'a [SessionDoc], path: &Path) -> Option<&'a SessionDoc> {
    list.iter().find(|x| x.path == path)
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
    /// thanh tab nhiều dòng (tắt: một dòng, thu ngắn tên các tab phụ)
    #[serde(default = "yes")]
    pub tabs_multiline: bool,
    #[serde(default = "yes")]
    pub single_instance: bool,
    #[serde(default)]
    pub session: Vec<SessionDoc>,
    /// trang / zoom của các file đã đóng tab (mới nhất trước), để mở lại đúng chỗ
    #[serde(default)]
    pub file_views: Vec<SessionDoc>,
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
    pub annot_styles:
        std::collections::BTreeMap<pdfedit::engine::AnnotKind, pdfedit::engine::AnnotStyle>,
    /// tên tác giả ghi vào chú thích
    #[serde(default = "default_author")]
    pub author: String,
    /// bảng bên trái hiện danh sách ghi chú thay cho trang
    #[serde(default)]
    pub side_comments: bool,
    /// bảng bên trái hiện mục lục (ưu tiên hơn `side_comments`)
    #[serde(default)]
    pub side_outline: bool,
    #[serde(default = "yes")]
    pub show_annot_bar: bool,
    /// giao diện: true = Ribbon, false = menu cổ điển
    #[serde(default = "yes")]
    pub ribbon: bool,
    /// Ribbon luôn mở (ghim); tắt thì chỉ mở khi bấm tên tab
    #[serde(default = "yes")]
    pub ribbon_pinned: bool,
    /// chỉ số tab Ribbon đang chọn
    #[serde(default)]
    pub ribbon_tab: usize,
    /// nguồn AI và tuỳ chọn
    #[serde(default)]
    pub ai: pdfedit::ai::AiConfig,
    /// lựa chọn in lần trước (WO-9)
    #[serde(default)]
    pub print: pdfedit::print::PrintSettings,
    /// cấu hình in đã lưu: (tên, lựa chọn)
    #[serde(default)]
    pub print_presets: Vec<(String, pdfedit::print::PrintSettings)>,
}

fn default_author() -> String {
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default()
}

impl Default for Settings {
    fn default() -> Self {
        serde_json::from_str("{}").unwrap()
    }
}

fn file() -> PathBuf {
    pdfedit::paths::paths().data_dir.join("settings.json")
}

/// Nội dung của bảng bên trái.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Pages,
    Comments,
    Outline,
}

impl Settings {
    pub fn side(&self) -> Side {
        match (self.side_outline, self.side_comments) {
            (true, _) => Side::Outline,
            (_, true) => Side::Comments,
            _ => Side::Pages,
        }
    }

    pub fn show_side(&mut self, s: Side) {
        self.side_outline = s == Side::Outline;
        self.side_comments = s == Side::Comments;
        self.show_thumbs = true;
    }

    /// Bảng bên đang mở và hiện đúng nội dung `s`.
    pub fn side_shown(&self, s: Side) -> bool {
        self.show_thumbs && self.side() == s
    }

    /// Bật `s`; đang hiện rồi thì quay về danh sách trang.
    pub fn toggle_side(&mut self, s: Side) {
        self.show_side(if self.side_shown(s) { Side::Pages } else { s });
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    fn sd(path: &str, page: usize, pane: u8) -> SessionDoc {
        SessionDoc {
            path: path.into(),
            page,
            zoom: 1.5,
            fit: Fit::None,
            pane,
        }
    }

    fn names(docs: &[SessionDoc]) -> Vec<String> {
        docs.iter().map(|d| d.path.display().to_string()).collect()
    }

    #[test]
    fn restore_keeps_everything_when_files_exist() {
        let docs = [sd("a", 1, 0), sd("b", 2, 0), sd("c", 3, 1), sd("d", 4, 1)];
        let (kept, act) = plan_restore(&docs, [1, 1], 2, |_| true);
        assert_eq!(names(&kept), ["a", "b", "c", "d"]);
        assert_eq!(act, [1, 1]);
        assert_eq!(
            (kept[1].page, kept[1].zoom, kept[1].fit),
            (2, 1.5, Fit::None)
        );
    }

    #[test]
    fn restore_missing_file_shifts_active() {
        // đang mở "c"; "a" bị xoá -> vẫn phải là "c"
        let docs = [
            sd("a", 0, 0),
            sd("b", 0, 0),
            sd("c", 0, 0),
            sd("x", 0, 1),
            sd("y", 0, 1),
        ];
        let (kept, act) = plan_restore(&docs, [2, 1], 2, |p| {
            p != Path::new("a") && p != Path::new("x")
        });
        assert_eq!(names(&kept), ["b", "c", "y"]);
        assert_eq!(act, [1, 0]);
    }

    #[test]
    fn restore_missing_active_file() {
        let docs = [sd("a", 0, 0), sd("b", 0, 0), sd("c", 0, 0)];
        // file đang mở bị thiếu: sang tab kế tiếp
        let (kept, act) = plan_restore(&docs, [1, 0], 1, |p| p != Path::new("b"));
        assert_eq!(kept[act[0]].path, Path::new("c"));
        // là tab cuối: về tab cuối còn lại
        let (kept, act) = plan_restore(&docs, [2, 0], 1, |p| p != Path::new("c"));
        assert_eq!(kept[act[0]].path, Path::new("b"));
    }

    #[test]
    fn restore_nothing_left_or_bad_index() {
        let docs = [sd("a", 0, 0)];
        let (kept, act) = plan_restore(&docs, [0, 0], 1, |_| false);
        assert!(kept.is_empty());
        assert_eq!(act, [0, 0]);
        assert_eq!(plan_restore(&docs, [99, 99], 1, |_| true).1, [0, 0]);
        assert_eq!(plan_restore(&[], [3, 3], 1, |_| true).1, [0, 0]);
    }

    #[test]
    fn restore_clamps_pane() {
        let docs = [sd("a", 0, 0), sd("b", 0, 1)];
        let (kept, act) = plan_restore(&docs, [0, 0], 1, |_| true);
        assert!(kept.iter().all(|d| d.pane == 0));
        assert_eq!(act, [0, 0]);
    }

    #[test]
    fn session_roundtrip() {
        let s = Settings {
            session: vec![sd("a.pdf", 7, 0), sd("b.pdf", 2, 1)],
            active_right: 0,
            ..Default::default()
        };
        let json = serde_json::to_string(&s).expect("ghi json");
        let back: Settings = serde_json::from_str(&json).expect("đọc json");
        assert_eq!(names(&back.session), ["a.pdf", "b.pdf"]);
        assert_eq!(
            (
                back.session[0].page,
                back.session[0].zoom,
                back.session[1].pane
            ),
            (7, 1.5, 1)
        );
    }

    #[test]
    fn tabs_multiline_defaults_on() {
        assert!(Settings::default().tabs_multiline);
        let s: Settings = serde_json::from_str(r#"{"tabs_multiline":false}"#).expect("đọc json");
        assert!(!s.tabs_multiline);
    }

    #[test]
    fn remember_view_dedupes_and_caps() {
        let mut l = vec![];
        remember_view(&mut l, sd("a", 1, 0), 3);
        remember_view(&mut l, sd("b", 2, 0), 3);
        remember_view(&mut l, sd("a", 9, 0), 3);
        assert_eq!(names(&l), ["a", "b"]);
        assert_eq!(find_view(&l, Path::new("a")).map(|v| v.page), Some(9));
        remember_view(&mut l, sd("c", 0, 0), 3);
        remember_view(&mut l, sd("d", 0, 0), 3);
        assert_eq!(names(&l), ["d", "c", "a"]);
        assert!(find_view(&l, Path::new("b")).is_none());
    }

    #[test]
    fn file_views_missing_in_old_json() {
        let s: Settings = serde_json::from_str("{}").expect("đọc json");
        assert!(s.file_views.is_empty());
    }

    #[test]
    fn old_settings_json_still_loads() {
        // bản cũ: SessionDoc chưa có "pane", thiếu nhiều mục, có mục lạ
        let json = r#"{"english":true,"session":[{"path":"cu.pdf","page":4,"zoom":2.0,"fit":"Width"}],"active":0,"muc_la":1}"#;
        let s: Settings = serde_json::from_str(json).expect("settings.json cũ phải đọc được");
        assert!(s.english && s.restore_session);
        assert_eq!(
            (s.session[0].page, s.session[0].pane, s.active_right),
            (4, 0, 0)
        );
    }
}
