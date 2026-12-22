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
/// tiến trình cũ đã đóng cửa sổ nhưng chưa thoát hẳn
const CLOSING: &str = "PDFEDIT-CLOSING";

static IS_CLOSING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Cửa sổ đã đóng: không nhận mở file nữa và bảo đảm tiến trình thoát hẳn (kể cả khi phần dọn dẹp
/// của thư viện đồ hoạ bị treo).
pub fn mark_closing() {
    if IS_CLOSING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(4));
        std::process::exit(0);
    });
}

/// Kết thúc tiến trình `pid` (PdfEdit cũ bị treo sau khi đóng).
fn kill_process(pid: u32) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_TERMINATE, TerminateProcess,
        };
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() {
            TerminateProcess(h, 0);
            CloseHandle(h);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
    }
}

/// Chờ cổng được giải phóng (tối đa `ms` mili giây).
fn wait_port_free(ms: u64) {
    let t = std::time::Instant::now();
    while t.elapsed().as_millis() < ms as u128 {
        if TcpListener::bind(("127.0.0.1", PORT)).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Thử gửi danh sách file cho cửa sổ đang chạy. `true` = đã gửi xong, tiến trình này nên thoát.
/// Nếu PdfEdit cũ đã đóng cửa sổ mà chưa thoát hẳn (treo trong Task Manager) thì kết thúc nó và
/// trả về `false` để mở cửa sổ mới bình thường.
pub fn send_to_running(files: &[PathBuf]) -> bool {
    let addr: SocketAddr = ([127, 0, 0, 1], PORT).into();
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_millis(2500)));
    let mut msg = format!("{HELLO}\n");
    for f in files {
        let abs = std::fs::canonicalize(f).unwrap_or_else(|_| f.clone());
        msg.push_str(&abs.to_string_lossy());
        msg.push('\n');
    }
    msg.push('\n');
    if s.write_all(msg.as_bytes()).is_err() {
        return false;
    }
    let mut reply = String::new();
    let _ = s.read_to_string(&mut reply);
    // trả lời: "<OK|CLOSING> <pid>" (bản cũ chỉ gửi "PDFEDIT-OK")
    let mut it = reply.split_whitespace();
    let status = it.next().unwrap_or("");
    let pid: Option<u32> = it.next().and_then(|p| p.parse().ok());
    if status == OK {
        return true;
    }
    if let Some(pid) = pid.filter(|&p| p != std::process::id())
        && status == CLOSING
    {
        kill_process(pid);
        wait_port_free(3000);
    }
    false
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
            if IS_CLOSING.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = w.write_all(format!("{CLOSING} {}", std::process::id()).as_bytes());
                continue;
            }
            let _ = w.write_all(format!("{OK} {}", std::process::id()).as_bytes());
            ib.lock().unwrap_or_else(|e| e.into_inner()).extend(files);
            *wk.lock().unwrap_or_else(|e| e.into_inner()) = true;
            ctx.request_repaint();
        }
    });
    Some(Server { inbox, wake })
}
