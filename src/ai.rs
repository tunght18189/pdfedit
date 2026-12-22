//! Trợ lý AI: gọi mô hình ngôn ngữ qua chuẩn OpenAI `/v1/chat/completions`.
//!
//! Ba nguồn dùng chung một cách gọi:
//!   - Ngoại tuyến: `llama-server` (llama.cpp) chạy trên máy với mô hình Qwen3.5-2B (xem `ai::local`)
//!   - Gemini: API của Google, chế độ tương thích OpenAI
//!   - Máy chủ khác: Ollama, LM Studio, OpenAI... bất kỳ máy chủ nào theo chuẩn OpenAI

pub mod local;
pub mod tasks;

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::time::Duration;

pub const GEMINI_BASE: &str = "https://generativelanguage.googleapis.com/v1beta/openai";
pub const GEMINI_DEFAULT_MODEL: &str = "gemini-3.8-flash";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Provider {
    /// chưa chọn: AI tắt
    #[default]
    Off,
    Local,
    Gemini,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    pub provider: Provider,
    pub gemini_key: String,
    pub gemini_model: String,
    pub custom_url: String,
    pub custom_key: String,
    pub custom_model: String,
    /// mô hình của máy chủ khác đọc được ảnh
    pub custom_vision: bool,
    /// file .gguf người dùng chọn; trống = mô hình tải về mặc định
    pub local_model: String,
    pub use_gpu: bool,
    /// phút nhàn rỗi trước khi máy chủ cục bộ giải phóng mô hình khỏi RAM; 0 = không bao giờ
    pub idle_min: u32,
    /// độ dài ngữ cảnh (token) của máy chủ cục bộ
    pub ctx: u32,
}

impl Default for AiConfig {
    fn default() -> Self {
        AiConfig {
            provider: Provider::Off,
            gemini_key: String::new(),
            gemini_model: GEMINI_DEFAULT_MODEL.into(),
            custom_url: "http://localhost:11434/v1".into(),
            custom_key: String::new(),
            custom_model: String::new(),
            custom_vision: false,
            local_model: String::new(),
            use_gpu: false,
            idle_min: 3,
            ctx: 8192,
        }
    }
}

impl AiConfig {
    pub fn enabled(&self) -> bool {
        match self.provider {
            Provider::Off => false,
            Provider::Local => local::model_path(self).is_some(),
            Provider::Gemini => !self.gemini_key.trim().is_empty(),
            Provider::Custom => !self.custom_url.trim().is_empty(),
        }
    }
    /// Số ký tự văn bản tối đa nên gửi một lần (ước tính 1 token ≈ 3 ký tự tiếng Việt).
    pub fn max_input_chars(&self) -> usize {
        match self.provider {
            Provider::Local => ((self.ctx.max(2048) as usize).saturating_sub(1500)) * 2,
            Provider::Gemini => 400_000,
            _ => 24_000,
        }
    }
    /// Có gửi được ảnh không (Gemini luôn được; ngoại tuyến cần file mmproj).
    pub fn vision(&self) -> bool {
        match self.provider {
            Provider::Off => false,
            Provider::Local => local::mmproj_path(self).is_some(),
            Provider::Gemini => true,
            Provider::Custom => self.custom_vision,
        }
    }
    pub fn describe(&self) -> String {
        match self.provider {
            Provider::Off => "AI: tắt".into(),
            Provider::Local => format!(
                "AI ngoại tuyến: {}",
                local::model_path(self)
                    .and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_string()))
                    .unwrap_or_else(|| "chưa có mô hình".into())
            ),
            Provider::Gemini => format!("Gemini: {}", self.gemini_model),
            Provider::Custom => format!(
                "{} ({})",
                self.custom_url,
                if self.custom_model.is_empty() {
                    "mặc định"
                } else {
                    &self.custom_model
                }
            ),
        }
    }

    /// Địa chỉ gọi. Với nguồn ngoại tuyến, hàm này khởi động `llama-server` nếu chưa chạy
    /// (có thể mất vài chục giây) nên chỉ gọi từ luồng nền.
    pub fn endpoint(&self, want_vision: bool) -> Result<Endpoint> {
        match self.provider {
            Provider::Off => bail!("Chưa bật AI. Vào AI → Cài đặt AI để chọn nguồn."),
            Provider::Local => {
                let (port, vision) = local::ensure_running(self, want_vision)?;
                Ok(Endpoint {
                    base: format!("http://127.0.0.1:{port}/v1"),
                    key: String::new(),
                    model: "local".into(),
                    kind: Provider::Local,
                    vision,
                })
            }
            Provider::Gemini => {
                if self.gemini_key.trim().is_empty() {
                    bail!("Chưa nhập API key của Gemini (AI → Cài đặt AI).");
                }
                let model = if self.gemini_model.trim().is_empty() {
                    GEMINI_DEFAULT_MODEL
                } else {
                    self.gemini_model.trim()
                };
                Ok(Endpoint {
                    base: GEMINI_BASE.into(),
                    key: self.gemini_key.trim().into(),
                    model: model.into(),
                    kind: Provider::Gemini,
                    vision: true,
                })
            }
            Provider::Custom => Ok(Endpoint {
                base: self
                    .custom_url
                    .trim()
                    .trim_end_matches('/')
                    .trim_end_matches("/chat/completions")
                    .into(),
                key: self.custom_key.trim().into(),
                model: self.custom_model.trim().into(),
                kind: Provider::Custom,
                vision: self.custom_vision,
            }),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Endpoint {
    /// ví dụ http://127.0.0.1:8080/v1
    pub base: String,
    pub key: String,
    pub model: String,
    pub kind: Provider,
    pub vision: bool,
}

#[derive(Clone, Debug)]
pub enum Part {
    Text(String),
    /// ảnh PNG hoặc JPEG (đã mã hoá)
    Image {
        mime: &'static str,
        data: Vec<u8>,
    },
}

#[derive(Clone, Debug)]
pub struct Msg {
    pub role: &'static str,
    pub parts: Vec<Part>,
}

impl Msg {
    pub fn system(t: impl Into<String>) -> Msg {
        Msg {
            role: "system",
            parts: vec![Part::Text(t.into())],
        }
    }
    pub fn user(t: impl Into<String>) -> Msg {
        Msg {
            role: "user",
            parts: vec![Part::Text(t.into())],
        }
    }
    pub fn assistant(t: impl Into<String>) -> Msg {
        Msg {
            role: "assistant",
            parts: vec![Part::Text(t.into())],
        }
    }
    fn to_json(&self, vision: bool) -> Value {
        let has_img = self.parts.iter().any(|p| matches!(p, Part::Image { .. }));
        if !has_img || !vision {
            let text: Vec<&str> = self
                .parts
                .iter()
                .filter_map(|p| {
                    if let Part::Text(t) = p {
                        Some(t.as_str())
                    } else {
                        None
                    }
                })
                .collect();
            return json!({ "role": self.role, "content": text.join("\n\n") });
        }
        let content: Vec<Value> = self
            .parts
            .iter()
            .map(|p| match p {
                Part::Text(t) => json!({ "type": "text", "text": t }),
                Part::Image { mime, data } => json!({ "type": "image_url", "image_url": { "url": format!("data:{mime};base64,{}", base64(data)) } }),
            })
            .collect();
        json!({ "role": self.role, "content": content })
    }
}

#[derive(Clone, Debug)]
pub struct ChatOpts {
    pub temperature: f32,
    pub max_tokens: Option<u32>,
}

impl Default for ChatOpts {
    fn default() -> Self {
        ChatOpts {
            temperature: 0.3,
            max_tokens: None,
        }
    }
}

/// Cấu hình HTTP chung: dùng kho chứng chỉ của hệ điều hành (chạy được sau tường lửa / proxy
/// kiểm tra HTTPS của công ty), không coi mã lỗi HTTP là lỗi kết nối.
pub(crate) fn http_config() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .http_status_as_error(false)
}

fn agent(timeout: Duration) -> ureq::Agent {
    http_config()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(Some(timeout))
        .user_agent(concat!("PdfEdit/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// Lỗi trả về từ máy chủ: lấy `error.message` nếu có.
fn server_error(status: u16, body: &str) -> anyhow::Error {
    let msg = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            let e = if v.is_array() {
                v.get(0)?.get("error")?.clone()
            } else {
                v.get("error")?.clone()
            };
            Some(
                e.get("message")
                    .and_then(|m| m.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| e.to_string()),
            )
        })
        .unwrap_or_else(|| body.chars().take(300).collect());
    let hint = match status {
        400 if msg.to_lowercase().contains("api key") => " (API key không đúng)",
        401 | 403 => " (API key không đúng hoặc chưa được cấp quyền)",
        404 => " (không có mô hình này – thử chọn mô hình khác)",
        429 => " (vượt giới hạn số lần gọi – đợi một lúc rồi thử lại)",
        _ => "",
    };
    anyhow!("Máy chủ AI báo lỗi {status}: {msg}{hint}")
}

/// Thời gian chờ (ms) trước mỗi lần thử lại khi máy chủ AI quá tải tạm thời.
#[cfg(not(test))]
const RETRY_DELAYS: [u64; 3] = [2_000, 5_000, 12_000];
#[cfg(test)]
const RETRY_DELAYS: [u64; 3] = [10, 10, 10];

/// Gửi hội thoại, nhận câu trả lời từng đoạn (`on_delta` trả false để dừng).
/// Trả về toàn bộ câu trả lời (đã bỏ phần suy nghĩ `<think>…</think>` nếu có).
pub fn chat(
    ep: &Endpoint,
    msgs: &[Msg],
    opt: &ChatOpts,
    on_delta: &mut dyn FnMut(&str) -> bool,
) -> Result<String> {
    let _use = if ep.kind == Provider::Local {
        Some(local::in_use())
    } else {
        None
    };
    let mut body = json!({
        "messages": msgs.iter().map(|m| m.to_json(ep.vision)).collect::<Vec<_>>(),
        "temperature": opt.temperature,
        "stream": true,
    });
    if !ep.model.is_empty() {
        body["model"] = json!(ep.model);
    }
    if let Some(n) = opt.max_tokens {
        body["max_tokens"] = json!(n);
    }
    match ep.kind {
        // tắt chế độ "suy nghĩ" của Qwen cho nhanh
        Provider::Local => body["chat_template_kwargs"] = json!({ "enable_thinking": false }),
        Provider::Gemini => body["reasoning_effort"] = json!("low"),
        _ => {}
    }
    let url = format!("{}/chat/completions", ep.base);
    let payload = body.to_string();
    // máy chủ quá tải / giới hạn tần suất tạm thời (Gemini hay trả 503 "high demand"): thử lại
    // sau vài giây, trước khi nhận chữ nên không lặp nội dung
    let mut attempt = 0;
    let resp = loop {
        let mut req = agent(Duration::from_secs(600))
            .post(&url)
            .header("Content-Type", "application/json");
        if !ep.key.is_empty() {
            req = req.header("Authorization", &format!("Bearer {}", ep.key));
        }
        let resp = req
            .send(&payload)
            .map_err(|e| anyhow!("Không kết nối được máy chủ AI ({url}): {e}"))?;
        let s = resp.status().as_u16();
        match RETRY_DELAYS.get(attempt) {
            Some(&d) if [429, 500, 502, 503, 504].contains(&s) => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(d));
            }
            _ => break resp,
        }
    };
    let status = resp.status().as_u16();
    let mut body = resp.into_body();
    if status >= 400 {
        let text = body.read_to_string().unwrap_or_default();
        // một số mô hình Gemini không nhận reasoning_effort: gửi lại không có nó
        if ep.kind == Provider::Gemini && status == 400 && text.contains("reasoning") {
            let mut ep2 = ep.clone();
            ep2.kind = Provider::Custom;
            return chat(&ep2, msgs, opt, on_delta);
        }
        return Err(server_error(status, &text));
    }
    let reader = BufReader::new(body.into_reader());
    let mut full = String::new();
    let mut filter = ThinkFilter::default();
    for line in reader.lines() {
        let line = line.map_err(|e| anyhow!("Mất kết nối máy chủ AI: {e}"))?;
        let line = line.trim();
        let Some(data) = line.strip_prefix("data:") else {
            // trả về JSON thường (không stream)
            if line.starts_with('{')
                && let Ok(v) = serde_json::from_str::<Value>(line)
            {
                if let Some(t) = v
                    .pointer("/choices/0/message/content")
                    .and_then(|c| c.as_str())
                {
                    let t = filter.push(t);
                    full.push_str(&t);
                    on_delta(&t);
                } else if v.get("error").is_some() {
                    return Err(server_error(500, line));
                }
            }
            continue;
        };
        let data = data.trim();
        if data == "[DONE]" {
            break;
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        if v.get("error").is_some() {
            return Err(server_error(500, data));
        }
        if let Some(t) = v
            .pointer("/choices/0/delta/content")
            .and_then(|c| c.as_str())
        {
            let t = filter.push(t);
            if !t.is_empty() {
                full.push_str(&t);
                if !on_delta(&t) {
                    break;
                }
            }
        }
    }
    Ok(full.trim().to_string())
}

/// Gọi một lần, không cần từng đoạn.
pub fn ask(ep: &Endpoint, msgs: &[Msg], opt: &ChatOpts) -> Result<String> {
    chat(ep, msgs, opt, &mut |_| true)
}

/// Danh sách mô hình của máy chủ (GET /models).
pub fn list_models(ep: &Endpoint) -> Result<Vec<String>> {
    let url = format!("{}/models", ep.base);
    let mut req = agent(Duration::from_secs(30)).get(&url);
    if !ep.key.is_empty() {
        req = req.header("Authorization", &format!("Bearer {}", ep.key));
    }
    let resp = req
        .call()
        .map_err(|e| anyhow!("Không kết nối được {url}: {e}"))?;
    let status = resp.status().as_u16();
    let text = resp.into_body().read_to_string()?;
    if status >= 400 {
        return Err(server_error(status, &text));
    }
    let v: Value = serde_json::from_str(&text)?;
    let mut out: Vec<String> = v
        .get("data")
        .and_then(|d| d.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|m| m.get("id").and_then(|i| i.as_str()))
                .map(|s| s.trim_start_matches("models/").to_string())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    Ok(out)
}

/// Bỏ phần `<think>…</think>` khi mô hình vẫn trả về suy nghĩ trong nội dung.
#[derive(Default)]
struct ThinkFilter {
    buf: String,
    inside: bool,
    started: bool,
}

impl ThinkFilter {
    fn push(&mut self, t: &str) -> String {
        self.buf.push_str(t);
        let mut out = String::new();
        loop {
            if self.inside {
                match self.buf.find("</think>") {
                    Some(i) => {
                        self.buf.drain(..i + 8);
                        self.inside = false;
                    }
                    None => return out,
                }
            } else {
                // chỉ coi là suy nghĩ khi <think> ở đầu câu trả lời
                if !self.started {
                    let s = self.buf.trim_start();
                    if s.is_empty() {
                        return out;
                    }
                    if "<think>".starts_with(s) && s.len() < 7 {
                        return out; // chờ thêm ký tự
                    }
                    self.started = true;
                    if let Some(rest) = s.strip_prefix("<think>") {
                        self.buf = rest.to_string();
                        self.inside = true;
                        continue;
                    }
                }
                out.push_str(&self.buf);
                self.buf.clear();
                return out;
            }
        }
    }
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        s.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    s
}

/// Mã hoá ảnh trang để gửi cho AI: thu nhỏ cạnh dài tối đa `max_side`, JPEG chất lượng 85.
pub fn encode_image(img: &image::RgbaImage, max_side: u32) -> Result<Part> {
    let (w, h) = img.dimensions();
    let s = (max_side as f32 / w.max(h) as f32).min(1.0);
    let rgb = image::DynamicImage::ImageRgba8(img.clone()).to_rgb8();
    let rgb = if s < 1.0 {
        image::imageops::resize(
            &rgb,
            ((w as f32 * s) as u32).max(1),
            ((h as f32 * s) as u32).max(1),
            image::imageops::FilterType::Triangle,
        )
    } else {
        rgb
    };
    let mut out = std::io::Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&rgb)?;
    Ok(Part::Image {
        mime: "image/jpeg",
        data: out.into_inner(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn b64() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
    #[test]
    fn think() {
        let mut f = ThinkFilter::default();
        let mut s = String::new();
        for p in ["<th", "ink>abc", " def</th", "ink>\n\nXin", " chào"] {
            s += &f.push(p);
        }
        assert_eq!(s.trim(), "Xin chào");
        let mut f = ThinkFilter::default();
        assert_eq!(f.push("a <think> b"), "a <think> b");
    }
}
