//! Chỉ chạy một cửa sổ: mở file khi PdfEdit đang chạy sẽ được gửi sang cửa sổ đó và mở ở tab mới.
//! Dùng cổng TCP nội bộ (127.0.0.1), có bắt tay để không nhầm với chương trình khác.

use eframe::egui;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PORT: u16 = 47913;
const HELLO: &str = "PDFEDIT-OPEN-1";
const OK: &str = "PDFEDIT-OK";

/// Thử gửi danh sách file cho cửa sổ đang chạy. `true` = đã gửi xong, tiến trình này nên thoát.
pub fn send_to_running(files: &[PathBuf]) -> bool {
    let addr: SocketAddr = ([127, 0, 0, 1], PORT).into();
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_millis(1500)));
    let mut msg = format!("{HELLO}\n");
    for f in files {
        let abs = std::fs::canonicalize(f).unwrap_or_else(|_| f.clone());
        msg.push_str(&abs.to_string_lossy());
        msg.push('\n');
    }
    msg.push_str("\n");
    if s.write_all(msg.as_bytes()).is_err() {
        return false;
    }
    let mut reply = String::new();
    let _ = s.read_to_string(&mut reply);
    reply.trim() == OK
}

pub struct Server {
    pub inbox: Arc<Mutex<Vec<PathBuf>>>,
    /// có yêu cầu mới (kể cả không kèm file) -> đưa cửa sổ lên trước
    pub wake: Arc<Mutex<bool>>,
}

/// Mở cổng lắng nghe. `None` nếu cổng đã bị dùng.
pub fn start(ctx: egui::Context) -> Option<Server> {
    let listener = TcpListener::bind(("127.0.0.1", PORT)).ok()?;
    let inbox = Arc::new(Mutex::new(Vec::new()));
    let wake = Arc::new(Mutex::new(false));
    let (ib, wk) = (inbox.clone(), wake.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(1000)));
            let mut w = match stream.try_clone() {
                Ok(w) => w,
                Err(_) => continue,
            };
            let mut lines = BufReader::new(stream).lines();
            if lines.next().and_then(|l| l.ok()).as_deref() != Some(HELLO) {
                continue;
            }
            let mut files = vec![];
            for l in lines {
                match l {
                    Ok(l) if l.is_empty() => break,
                    Ok(l) => files.push(PathBuf::from(l)),
                    Err(_) => break,
                }
            }
            let _ = w.write_all(OK.as_bytes());
            ib.lock().unwrap().extend(files);
            *wk.lock().unwrap() = true;
            ctx.request_repaint();
        }
    });
    Some(Server { inbox, wake })
}
