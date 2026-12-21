//! Phát hiện bảng (lát 8c): bảng có kẻ theo nét vẽ vector, bảng không kẻ theo căn cột.
//! Lát 8b chỉ giữ chỗ: chưa nhận bảng nào.

use super::extract::{Fill, FontInfo, Seg};
use super::ir::Table;
use super::layout::{LineSeg, Word};

/// Bảng có đường kẻ. Từ nằm trong bảng được lấy ra khỏi `words`.
pub fn ruled(
    _segs: &[Seg],
    _fills: &[Fill],
    _words: &mut Vec<Word>,
    _fonts: &[FontInfo],
) -> Vec<Table> {
    vec![]
}

/// Bảng không kẻ (các cột thẳng hàng qua nhiều dòng). Dòng thuộc bảng được lấy ra khỏi `lines`.
pub fn borderless(_lines: &mut Vec<LineSeg>, _fonts: &[FontInfo]) -> Vec<Table> {
    vec![]
}
