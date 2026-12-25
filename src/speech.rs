//! Đọc chữ thành tiếng bằng giọng đọc cài sẵn trong Windows (không gửi chữ ra ngoài máy).

#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Lượt đọc đang chạy; bỏ đi (drop) là dừng.
pub struct Speech {
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
}

impl Speech {
    pub fn finished(&self) -> bool {
        self.done.load(Ordering::Relaxed)
    }
}

impl Drop for Speech {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}')
}
fn is_kana(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}')
}
fn is_hangul(c: char) -> bool {
    matches!(c, '\u{ac00}'..='\u{d7af}' | '\u{1100}'..='\u{11ff}')
}

/// Chia chữ thành các đoạn ngắn kèm ngôn ngữ ("vi", "en", "zh", "ja", "ko") để chọn giọng.
fn chunks(text: &str) -> Vec<(&'static str, String)> {
    let latin = if text
        .to_lowercase()
        .chars()
        .any(|c| matches!(c, 'ă' | 'đ' | 'ơ' | 'ư' | '\u{1ea0}'..='\u{1ef9}'))
    {
        "vi"
    } else {
        "en"
    };
    let han = if text.chars().any(is_kana) {
        "ja"
    } else {
        "zh"
    };
    let mut out: Vec<(&'static str, String)> = vec![];
    let mut full = false;
    for c in text.chars() {
        let c = if c.is_whitespace() { ' ' } else { c };
        let lang = if is_han(c) || is_kana(c) {
            Some(han)
        } else if is_hangul(c) {
            Some("ko")
        } else if c.is_alphabetic() {
            Some(latin)
        } else {
            // số và dấu câu đi theo đoạn đang đọc
            None
        };
        match out.last_mut() {
            Some((l, s)) if !full && lang.is_none_or(|n| n == *l) => s.push(c),
            last => {
                let same = last.map_or(latin, |(l, _)| *l);
                out.push((lang.unwrap_or(same), c.to_string()));
            }
        }
        // ngắt ở cuối câu khi đã đủ dài, để không phải chờ tổng hợp cả trang
        let n = out.last().map_or(0, |(_, s)| s.chars().count());
        full = n > 80 && matches!(c, '.' | '!' | '?' | ';' | '。' | '！' | '？' | '；')
            || n > 300 && matches!(c, ' ' | ',' | '，' | '、')
            || n > 600;
    }
    out.retain(|(_, s)| s.chars().any(char::is_alphanumeric));
    out
}

/// Bắt đầu đọc. Trả về lượt đọc và các ngôn ngữ máy chưa cài giọng (phần chữ đó bị bỏ qua).
#[cfg(windows)]
pub fn speak(text: &str) -> anyhow::Result<(Speech, Vec<&'static str>)> {
    let mut parts = chunks(text);
    let have = win::languages()?;
    let mut missing: Vec<&'static str> = vec![];
    parts.retain(|(l, _)| {
        let ok = have.iter().any(|h| h == l);
        if !ok && !missing.contains(l) {
            missing.push(l);
        }
        ok
    });
    let stop = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(parts.is_empty()));
    if !parts.is_empty() {
        let (stop, done) = (stop.clone(), done.clone());
        std::thread::spawn(move || {
            for (lang, s) in parts {
                if stop.load(Ordering::Relaxed) || win::say(lang, &s, &stop).is_err() {
                    break;
                }
            }
            done.store(true, Ordering::Relaxed);
        });
    }
    Ok((Speech { stop, done }, missing))
}

#[cfg(not(windows))]
pub fn speak(_: &str) -> anyhow::Result<(Speech, Vec<&'static str>)> {
    Err(anyhow::anyhow!("Đọc thành tiếng chỉ có trên Windows"))
}

/// Thời lượng (ms) của một file WAV.
#[cfg(any(windows, test))]
fn wav_ms(b: &[u8]) -> Option<u64> {
    let u32_at = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    if b.get(..4)? != b"RIFF" {
        return None;
    }
    let (mut i, mut rate) = (12usize, 0u64);
    loop {
        let len = u32_at(i + 4)? as usize;
        match b.get(i..i + 4)? {
            b"fmt " => rate = u32_at(i + 16)? as u64,
            b"data" => {
                let len = len.min(b.len() - i - 8) as u64;
                return (rate > 0).then(|| len * 1000 / rate);
            }
            _ => {}
        }
        i = i.checked_add(8 + len + len % 2)?;
    }
}

#[cfg(windows)]
mod win {
    use anyhow::{Result, anyhow};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    use windows::Media::SpeechSynthesis::{SpeechSynthesizer, VoiceInformation};
    use windows::Storage::Streams::DataReader;
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    use windows::core::{HSTRING, PCWSTR};

    fn init() {
        unsafe {
            let _ = windows::Win32::System::WinRT::RoInitialize(
                windows::Win32::System::WinRT::RO_INIT_MULTITHREADED,
            );
        }
    }

    fn lang_of(v: &VoiceInformation) -> String {
        let tag = v
            .Language()
            .map(|l| l.display().to_string())
            .unwrap_or_default();
        tag.split('-').next().unwrap_or("").to_lowercase()
    }

    /// Mã ngôn ngữ ngắn của các giọng đã cài. Chạy ở luồng riêng: luồng giao diện dùng kiểu COM khác.
    pub fn languages() -> Result<Vec<String>> {
        std::thread::spawn(|| -> Result<Vec<String>> {
            init();
            Ok(SpeechSynthesizer::AllVoices()?
                .into_iter()
                .map(|v| lang_of(&v))
                .collect())
        })
        .join()
        .map_err(|_| anyhow!("Không đọc được danh sách giọng"))?
    }

    pub fn wav(lang: &str, text: &str) -> Result<Vec<u8>> {
        init();
        let syn = SpeechSynthesizer::new()?;
        // ưu tiên giọng mặc định của người dùng nếu đúng ngôn ngữ
        let default = SpeechSynthesizer::DefaultVoice().ok();
        let voice = default.filter(|v| lang_of(v) == lang).or_else(|| {
            SpeechSynthesizer::AllVoices()
                .ok()?
                .into_iter()
                .find(|v| lang_of(v) == lang)
        });
        syn.SetVoice(&voice.ok_or_else(|| anyhow!("Chưa cài giọng {lang}"))?)?;
        let stream = syn
            .SynthesizeTextToStreamAsync(&HSTRING::from(text))?
            .join()?;
        let n = stream.Size()? as u32;
        let rd = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        rd.LoadAsync(n)?.join()?;
        let mut buf = vec![0u8; n as usize];
        rd.ReadBytes(&mut buf)?;
        Ok(buf)
    }

    pub fn say(lang: &str, text: &str, stop: &AtomicBool) -> Result<()> {
        let wav = wav(lang, text)?;
        let ms = super::wav_ms(&wav).ok_or_else(|| anyhow!("Âm thanh hỏng"))?;
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        // `wav` phải sống tới khi phát xong hoặc đã dừng
        let ok = unsafe {
            PlaySoundW(
                PCWSTR(wav.as_ptr().cast()),
                None,
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            )
        };
        let end = Instant::now() + Duration::from_millis(ms + 60);
        while ok.as_bool() && Instant::now() < end && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(30));
        }
        unsafe {
            let _ = PlaySoundW(PCWSTR::null(), None, SND_ASYNC);
        }
        if !ok.as_bool() {
            return Err(anyhow!("Không phát được âm thanh"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chia_theo_ngon_ngu() {
        let c = chunks("Look at 3 chữ: 我家有4口人。 ok");
        let l: Vec<&str> = c.iter().map(|(l, _)| *l).collect();
        assert_eq!(l, ["vi", "zh", "vi"]);
        assert_eq!(c[1].1, "我家有4口人。 ");
        assert_eq!(chunks("Hello")[0].0, "en");
        assert_eq!(chunks("日本の")[0].0, "ja");
        assert!(chunks(" … ").is_empty());
        // câu dài được cắt nhỏ và không mất chữ
        let long = "Một câu vừa phải. ".repeat(60);
        let c = chunks(&long);
        assert!(c.len() > 5 && c.iter().all(|(_, s)| s.chars().count() < 200));
        assert_eq!(
            c.into_iter().map(|(_, s)| s).collect::<String>(),
            long.trim_end()
        );
    }

    /// Tổng hợp thật (không phát ra loa) bằng mọi giọng có trên máy.
    #[cfg(windows)]
    #[test]
    fn tong_hop_ra_wav() {
        for l in win::languages().unwrap_or_default() {
            let s = if l == "zh" {
                "我家有四口人"
            } else {
                "one two three"
            };
            let w = win::wav(&l, s).expect("wav");
            let ms = wav_ms(&w).expect("thời lượng");
            println!("{l}: {ms} ms");
            assert!((300..20000).contains(&ms), "{l} {ms}");
        }
    }
}
