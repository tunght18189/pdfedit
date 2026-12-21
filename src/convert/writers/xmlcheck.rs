//! Kiểm tra XML đúng cú pháp (chỉ dùng trong test): thẻ đóng mở khớp, thuộc tính có ngoặc kép,
//! thực thể hợp lệ, không có `<` / `&` trần trong chữ.

pub fn well_formed(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    let mut stack: Vec<String> = vec![];
    let mut roots = 0;
    let entity_ok = |rest: &str| {
        ["amp;", "lt;", "gt;", "quot;", "apos;"]
            .iter()
            .any(|e| rest.starts_with(e))
            || (rest.starts_with('#') && rest.find(';').is_some_and(|k| k > 1 && k < 10))
    };
    while i < b.len() {
        match b[i] {
            b'<' => {
                if s[i..].starts_with("<?") {
                    let Some(e) = s[i..].find("?>") else {
                        return false;
                    };
                    i += e + 2;
                    continue;
                }
                let Some(e) = s[i..].find('>') else {
                    return false;
                };
                let tag = &s[i + 1..i + e];
                i += e + 1;
                if let Some(name) = tag.strip_prefix('/') {
                    if stack.pop().as_deref() != Some(name.trim()) {
                        return false;
                    }
                    continue;
                }
                let self_close = tag.ends_with('/');
                let tag = tag.trim_end_matches('/');
                let name = tag.split_whitespace().next().unwrap_or("");
                if name.is_empty() || name.contains(['<', '&', '"']) {
                    return false;
                }
                // thuộc tính: tên="giá trị"
                let mut attrs = tag[name.len()..].trim();
                while !attrs.is_empty() {
                    let Some(eq) = attrs.find("=\"") else {
                        return false;
                    };
                    let Some(end) = attrs[eq + 2..].find('"') else {
                        return false;
                    };
                    let val = &attrs[eq + 2..eq + 2 + end];
                    if val.contains('<')
                        || val
                            .match_indices('&')
                            .any(|(k, _)| !entity_ok(&val[k + 1..]))
                    {
                        return false;
                    }
                    attrs = attrs[eq + 2 + end + 1..].trim_start();
                }
                if stack.is_empty() {
                    roots += 1;
                }
                if !self_close {
                    stack.push(name.to_string());
                }
            }
            b'&' => {
                if !entity_ok(&s[i + 1..]) {
                    return false;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    stack.is_empty() && roots == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checker_accepts_good_and_rejects_bad() {
        assert!(well_formed(
            r#"<?xml version="1.0"?><a x="1"><b/>t &amp; u</a>"#
        ));
        assert!(!well_formed("<a><b></a></b>"));
        assert!(!well_formed("<a>x & y</a>"));
        assert!(!well_formed("<a x=1/>"));
        assert!(!well_formed("<a/><b/>"));
    }
}
