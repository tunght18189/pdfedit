//! Song ngữ Việt / Anh. Mọi chuỗi giao diện đi qua `tr("tiếng Việt", "English")`.

use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set_english(en: bool) {
    ENGLISH.store(en, Ordering::Relaxed);
}

pub fn is_english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// Chọn chuỗi theo ngôn ngữ hiện tại.
pub fn tr(vi: &'static str, en: &'static str) -> &'static str {
    if is_english() { en } else { vi }
}
