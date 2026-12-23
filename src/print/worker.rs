//! Tiến trình con cho mọi việc đụng tới máy in, và phía gọi trong app.
//!
//! Giao thức: app ghi một dòng JSON `Request` vào stdin, kèm bytes PDF nếu là lệnh in; tiến trình con
//! ghi từng dòng JSON `Event` ra stdout. Huỷ in: app ghi `CANCEL` vào stdin. App đóng giữa chừng thì
//! lệnh in vẫn chạy tiếp cho xong.

use super::{Device, Job, PrinterInfo, Props};
use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

pub const FLAG: &str = "--print-worker";
const CANCEL: u8 = b'c';
/// Máy in mạng mất kết nối có thể không bao giờ trả lời.
const QUERY_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Serialize, Deserialize)]
pub enum Request {
    List,
    /// kèm các mã khổ giấy cần số đo thêm
    Info(Device, Vec<i16>),
    Props {
        device: Device,
        landscape: bool,
        copies: u32,
        owner: isize,
    },
    Print {
        job: Box<Job>,
        /// số byte PDF theo sau dòng này
        len: usize,
    },
}

#[derive(Serialize, Deserialize, Debug)]
pub enum Event {
    List(Option<String>, Vec<String>),
    Info(Box<PrinterInfo>),
    /// None = người dùng bấm Huỷ
    Props(Option<Props>),
    /// (đã xong, tổng số mặt giấy)
    Progress(usize, usize),
    /// true = in xong, false = đã huỷ
    Done(bool),
    Error(String),
}

fn emit(e: &Event) {
    // app có thể đã đóng: bỏ qua lỗi ghi
    if let Ok(mut s) = serde_json::to_string(e) {
        s.push('\n');
        let mut o = std::io::stdout().lock();
        let _ = o.write_all(s.as_bytes());
        let _ = o.flush();
    }
}

/// Điểm vào của tiến trình con (`PdfEdit.exe --print-worker`). Không mở cửa sổ.
pub fn main() {
    let r = std::panic::catch_unwind(run)
        .unwrap_or_else(|_| Err(anyhow!("Tiến trình in gặp lỗi bất ngờ")));
    if let Err(e) = r {
        emit(&Event::Error(format!("{e:#}")));
    }
}

#[cfg(not(windows))]
fn run() -> Result<()> {
    bail!("Chức năng in hiện chỉ có trên Windows")
}

#[cfg(windows)]
fn run() -> Result<()> {
    use super::gdi;
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut input = BufReader::new(std::io::stdin());
    let mut line = String::new();
    input.read_line(&mut line)?;
    match serde_json::from_str(&line)? {
        Request::List => {
            let (def, names) = gdi::list()?;
            emit(&Event::List(def, names));
        }
        Request::Info(d, more) => emit(&Event::Info(Box::new(gdi::info(&d, &more)?))),
        Request::Props {
            device,
            landscape,
            copies,
            owner,
        } => emit(&Event::Props(gdi::properties(
            &device, landscape, copies, owner,
        )?)),
        Request::Print { job, len } => {
            let mut bytes = vec![];
            input.by_ref().take(len as u64).read_to_end(&mut bytes)?;
            if bytes.len() != len {
                bail!("Dữ liệu in bị cắt giữa chừng");
            }
            let pdfium = crate::engine::init_pdfium()?;
            let doc = pdfium.load_pdf_from_byte_vec(bytes, None)?;
            let cancel = Arc::new(AtomicBool::new(false));
            let c = cancel.clone();
            std::thread::spawn(move || {
                let mut b = [0u8; 1];
                if matches!(input.read(&mut b), Ok(1)) && b[0] == CANCEL {
                    c.store(true, Ordering::Relaxed);
                }
            });
            let mut last = usize::MAX;
            let done = gdi::print(&doc, &job, |i, n| {
                if i != last {
                    last = i;
                    emit(&Event::Progress(i, n));
                }
                !cancel.load(Ordering::Relaxed)
            })?;
            emit(&Event::Done(done));
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ phía app

fn spawn() -> Result<Child> {
    let mut c = Command::new(std::env::current_exe()?);
    c.arg(FLAG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(c.spawn()?)
}

/// Đọc sự kiện trên luồng riêng; kênh đóng khi tiến trình con thoát.
fn events(child: &mut Child, wake: impl Fn() + Send + 'static) -> Result<Receiver<Event>> {
    let out = child.stdout.take().ok_or_else(|| anyhow!("stdout"))?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines() {
            let Ok(l) = l else { break };
            if let Ok(e) = serde_json::from_str(&l)
                && tx.send(e).is_err()
            {
                break;
            }
            wake();
        }
        drop(tx);
        wake();
    });
    Ok(rx)
}

fn header(req: &Request) -> Result<Vec<u8>> {
    let mut v = serde_json::to_vec(req)?;
    v.push(b'\n');
    Ok(v)
}

/// Hỏi tiến trình con một câu (List / Info / Props). Chặn luồng gọi: chạy trên luồng nền.
pub fn query(req: &Request) -> Result<Event> {
    let mut child = spawn()?;
    let mut stdin = child.stdin.take().ok_or_else(|| anyhow!("stdin"))?;
    let rx = events(&mut child, || {})?;
    let sent = stdin.write_all(&header(req)?);
    let r = if matches!(req, Request::Props { .. }) {
        // hộp thoại của driver: chờ người dùng bao lâu cũng được
        rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
    } else {
        rx.recv_timeout(QUERY_TIMEOUT)
    };
    let _ = child.kill();
    let _ = child.wait();
    match r {
        Ok(Event::Error(e)) => Err(anyhow!(e)),
        Ok(e) => Ok(e),
        Err(RecvTimeoutError::Timeout) => Err(anyhow!("Máy in không phản hồi")),
        Err(RecvTimeoutError::Disconnected) => {
            sent?;
            Err(anyhow!("Driver máy in bị lỗi (tiến trình in đã dừng)"))
        }
    }
}

/// Lệnh in đang chạy.
pub struct Running {
    pub rx: Receiver<Event>,
    cancel: std::sync::mpsc::Sender<()>,
}

impl Running {
    pub fn cancel(&self) {
        let _ = self.cancel.send(());
    }
}

/// Bắt đầu in; `wake` được gọi mỗi khi có sự kiện mới.
pub fn start(job: Job, pdf: Arc<Vec<u8>>, wake: impl Fn() + Send + 'static) -> Result<Running> {
    let mut child = spawn()?;
    let mut stdin: ChildStdin = child.stdin.take().ok_or_else(|| anyhow!("stdin"))?;
    let rx = events(&mut child, wake)?;
    let head = header(&Request::Print {
        job: Box::new(job),
        len: pdf.len(),
    })?;
    let (cancel, crx) = channel::<()>();
    std::thread::spawn(move || {
        let sent = stdin.write_all(&head).and_then(|_| stdin.write_all(&pdf));
        drop(pdf);
        if sent.is_ok() {
            // giữ stdin mở; chờ yêu cầu huỷ hoặc tới khi tiến trình con xong
            loop {
                match crx.recv_timeout(Duration::from_millis(300)) {
                    Ok(()) => {
                        let _ = stdin.write_all(&[CANCEL]);
                        let _ = stdin.flush();
                        // driver kẹt không chịu dừng: kết thúc hẳn
                        for _ in 0..50 {
                            if !matches!(child.try_wait(), Ok(None)) {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(200));
                        }
                        let _ = child.kill();
                        break;
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if !matches!(child.try_wait(), Ok(None)) {
                            return;
                        }
                    }
                    // app bỏ lệnh in (đóng cửa sổ): để tiến trình con in nốt
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        }
        let _ = child.wait();
    });
    Ok(Running { rx, cancel })
}
