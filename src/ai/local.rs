//! AI ngoại tuyến: tải và chạy `llama-server` (llama.cpp) với mô hình Qwen3.5-2B (GGUF) ngay trên máy.
//!
//! Mọi thứ nằm trong `<thư mục dữ liệu>/ai` (bản portable: `PdfEdit-data/ai`):
//!   - `llama/`  : llama-server và các thư viện đi kèm (bản Vulkan dùng được card đồ hoạ, hoặc bản CPU)
//!   - `models/` : file mô hình `.gguf` (+ `mmproj-*.gguf` để đọc ảnh)
//!
//! Máy chủ chỉ nghe ở 127.0.0.1, tự giải phóng mô hình khỏi RAM sau vài phút không dùng,
//! và bị tắt theo khi PdfEdit thoát.

use super::AiConfig;
use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MODEL_REPO: &str = "unsloth/Qwen3.5-2B-GGUF";
pub const MODEL_FILE: &str = "Qwen3.5-2B-Q4_K_M.gguf";
pub const MMPROJ_FILE: &str = "mmproj-F16.gguf";
const LLAMA_REPO: &str = "ggml-org/llama.cpp";

/// Máy chủ Hugging Face (đổi được bằng biến môi trường HF_ENDPOINT, ví dụ máy chủ gương).
fn hf_endpoint() -> String {
    std::env::var("HF_ENDPOINT")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://huggingface.co".into())
        .trim_end_matches('/')
        .to_string()
}

/// Địa chỉ danh sách bản phát hành llama.cpp (đổi được bằng PDFEDIT_LLAMA_RELEASES).
fn llama_releases_url() -> String {
    std::env::var("PDFEDIT_LLAMA_RELEASES")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            format!("https://api.github.com/repos/{LLAMA_REPO}/releases?per_page=20")
        })
}

pub fn ai_dir() -> PathBuf {
    crate::paths::paths().data_dir.join("ai")
}
fn models_dir() -> PathBuf {
    ai_dir().join("models")
}
fn llama_dir() -> PathBuf {
    ai_dir().join("llama")
}

fn server_name() -> &'static str {
    if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    }
}

fn find_file(dir: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut sub = vec![];
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            sub.push(p);
        } else if p.file_name().map(|f| f == name).unwrap_or(false) {
            return Some(p);
        }
    }
    if depth == 0 {
        return None;
    }
    sub.into_iter().find_map(|d| find_file(&d, name, depth - 1))
}

/// llama-server: trong thư mục AI, cạnh PdfEdit (thư mục "llama"), hoặc trong PATH.
pub fn server_exe() -> Option<PathBuf> {
    if let Some(p) = find_file(&llama_dir(), server_name(), 3) {
        return Some(p);
    }
    let me = &crate::paths::paths().exe_dir;
    if let Some(p) = find_file(&me.join("llama"), server_name(), 2) {
        return Some(p);
    }
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|p| p.join(server_name()))
            .find(|p| p.is_file())
    })
}

/// File mô hình đang dùng: file người dùng chọn, hoặc mô hình mặc định đã tải.
pub fn model_path(cfg: &AiConfig) -> Option<PathBuf> {
    if !cfg.local_model.trim().is_empty() {
        let p = PathBuf::from(cfg.local_model.trim());
        return p.is_file().then_some(p);
    }
    let p = models_dir().join(MODEL_FILE);
    p.is_file().then_some(p)
}

/// File mmproj (phần đọc ảnh): cạnh file mô hình hoặc trong thư mục models.
pub fn mmproj_path(cfg: &AiConfig) -> Option<PathBuf> {
    let mut dirs = vec![models_dir()];
    if let Some(d) = model_path(cfg).and_then(|m| m.parent().map(|p| p.to_path_buf())) {
        dirs.insert(0, d);
    }
    for d in dirs {
        if let Ok(rd) = std::fs::read_dir(&d) {
            let mut v: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .map(|f| f.to_string_lossy().to_lowercase())
                        .map(|f| f.starts_with("mmproj") && f.ends_with(".gguf"))
                        .unwrap_or(false)
                })
                .collect();
            v.sort();
            if let Some(p) = v.into_iter().next() {
                return Some(p);
            }
        }
    }
    None
}

pub fn file_size(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

// ───────────────────────────── Tải gói AI ─────────────────────────────

#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub stage: Mutex<String>,
    pub cancel: AtomicBool,
    pub finished: AtomicBool,
    pub error: Mutex<Option<String>>,
}

impl Progress {
    fn set_stage(&self, s: impl Into<String>) {
        *self.stage.lock().unwrap_or_else(|e| e.into_inner()) = s.into();
        self.done.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
    }
    pub fn stage(&self) -> String {
        self.stage.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn fraction(&self) -> Option<f32> {
        let t = self.total.load(Ordering::Relaxed);
        (t > 0).then(|| self.done.load(Ordering::Relaxed) as f32 / t as f32)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PackRequest {
    pub server: bool,
    pub model: bool,
    pub vision: bool,
    pub gpu: bool,
}

fn agent() -> ureq::Agent {
    super::http_config()
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .user_agent(concat!("PdfEdit/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// Tải gói AI (chạy trong luồng nền). Ghi lỗi và trạng thái vào `p`.
pub fn download_pack(p: Arc<Progress>, req: PackRequest) {
    // panic trong lúc tải phải thành lỗi hiển thị + finished = true, không để thanh tiến trình treo
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
        std::fs::create_dir_all(models_dir())?;
        if req.server {
            install_server(&p, req.gpu)?;
        }
        if req.model {
            p.set_stage(format!("Đang tải mô hình {MODEL_FILE}"));
            download(
                &format!("{}/{MODEL_REPO}/resolve/main/{MODEL_FILE}", hf_endpoint()),
                &models_dir().join(MODEL_FILE),
                &p,
            )?;
        }
        if req.vision {
            p.set_stage(format!("Đang tải phần đọc ảnh {MMPROJ_FILE}"));
            download(
                &format!("{}/{MODEL_REPO}/resolve/main/{MMPROJ_FILE}", hf_endpoint()),
                &models_dir().join(MMPROJ_FILE),
                &p,
            )?;
        }
        Ok(())
    }))
    .unwrap_or_else(|_| Err(anyhow!("Lỗi nội bộ khi tải gói AI (xem crash.log).")));
    if let Err(e) = r {
        *p.error.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(if p.cancel.load(Ordering::Relaxed) {
                "Đã huỷ tải.".into()
            } else {
                format!("{e:#}")
            });
    }
    p.finished.store(true, Ordering::Relaxed);
}

/// Tên đuôi file bản llama.cpp hợp với máy này.
fn asset_suffix(gpu: bool) -> Result<&'static str> {
    Ok(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => {
            if gpu {
                "-bin-win-vulkan-x64.zip"
            } else {
                "-bin-win-cpu-x64.zip"
            }
        }
        ("windows", "aarch64") => "-bin-win-cpu-arm64.zip",
        ("linux", "x86_64") => {
            if gpu {
                "-bin-ubuntu-vulkan-x64.tar.gz"
            } else {
                "-bin-ubuntu-x64.tar.gz"
            }
        }
        ("linux", "aarch64") => "-bin-ubuntu-arm64.tar.gz",
        ("macos", "aarch64") => "-bin-macos-arm64.tar.gz",
        ("macos", "x86_64") => "-bin-macos-x64.tar.gz",
        (os, arch) => bail!("Chưa có bản llama-server dựng sẵn cho {os}/{arch}"),
    })
}

/// Tìm bản phát hành llama.cpp mới nhất có file cho máy này: (tên, địa chỉ tải).
fn find_llama_asset(gpu: bool) -> Result<(String, String)> {
    let suffix = asset_suffix(gpu)?;
    let url = llama_releases_url();
    let resp = agent()
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| anyhow!("Không kết nối được GitHub: {e}"))?;
    let status = resp.status().as_u16();
    let text = resp
        .into_body()
        .with_config()
        .limit(20 << 20)
        .read_to_string()?;
    if status >= 400 {
        bail!("GitHub báo lỗi {status} khi tìm bản llama.cpp");
    }
    let v: Value = serde_json::from_str(&text)?;
    for rel in v.as_array().into_iter().flatten() {
        if rel.get("draft").and_then(|d| d.as_bool()).unwrap_or(false) {
            continue;
        }
        for a in rel
            .get("assets")
            .and_then(|a| a.as_array())
            .into_iter()
            .flatten()
        {
            let name = a.get("name").and_then(|n| n.as_str()).unwrap_or("");
            if name.starts_with("llama-")
                && name.ends_with(suffix)
                && let Some(u) = a.get("browser_download_url").and_then(|u| u.as_str())
            {
                return Ok((name.to_string(), u.to_string()));
            }
        }
    }
    bail!("Không tìm thấy file *{suffix} trong các bản phát hành llama.cpp")
}

fn install_server(p: &Progress, gpu: bool) -> Result<()> {
    p.set_stage("Đang tìm bản llama-server mới nhất");
    let (name, url) = find_llama_asset(gpu)?;
    p.set_stage(format!("Đang tải {name}"));
    let tmp = ai_dir().join(&name);
    download(&url, &tmp, p)?;
    p.set_stage(format!("Đang giải nén {name}"));
    let new_dir = ai_dir().join("llama.new");
    let _ = std::fs::remove_dir_all(&new_dir);
    std::fs::create_dir_all(&new_dir)?;
    if name.ends_with(".zip") {
        let f = std::fs::File::open(&tmp)?;
        let mut z = zip::ZipArchive::new(f).context("File zip hỏng")?;
        z.extract(&new_dir).context("Giải nén lỗi")?;
    } else {
        let st = Command::new("tar")
            .arg("-xzf")
            .arg(&tmp)
            .arg("-C")
            .arg(&new_dir)
            .status()
            .context("Không chạy được tar")?;
        if !st.success() {
            bail!("Giải nén {name} lỗi");
        }
    }
    let exe = find_file(&new_dir, server_name(), 3)
        .ok_or_else(|| anyhow!("Trong {name} không có {}", server_name()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755));
    }
    let _ = exe;
    shutdown();
    let old = llama_dir();
    let _ = std::fs::remove_dir_all(&old);
    std::fs::rename(&new_dir, &old)
        .context("Không thay được thư mục llama (llama-server cũ còn chạy?)")?;
    std::fs::write(old.join("VERSION.txt"), &name)?;
    let _ = std::fs::remove_file(&tmp);
    Ok(())
}

/// Tải file về `dest` (qua file `.part`, tải tiếp được nếu bị ngắt giữa chừng).
fn download(url: &str, dest: &Path, p: &Progress) -> Result<()> {
    if dest.is_file() && file_size(dest) > 0 {
        return Ok(());
    }
    let part = dest.with_extension(format!(
        "{}.part",
        dest.extension()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_default()
    ));
    let mut attempt = 0;
    loop {
        attempt += 1;
        let have = file_size(&part);
        let mut req = agent().get(url);
        if have > 0 {
            req = req.header("Range", &format!("bytes={have}-"));
        }
        let resp = match req.call() {
            Ok(r) => r,
            Err(e) if attempt < 4 && !p.cancel.load(Ordering::Relaxed) => {
                std::thread::sleep(Duration::from_secs(2));
                let _ = e;
                continue;
            }
            Err(e) => bail!("Không tải được {url}: {e}"),
        };
        let status = resp.status().as_u16();
        if status == 416 {
            // đã đủ
            std::fs::rename(&part, dest)?;
            return Ok(());
        }
        if status >= 400 {
            bail!("Máy chủ báo lỗi {status} khi tải {url}");
        }
        let resume = status == 206;
        let len: u64 = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let start = if resume { have } else { 0 };
        p.total.store(start + len, Ordering::Relaxed);
        p.done.store(start, Ordering::Relaxed);
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resume)
            .truncate(!resume)
            .open(&part)?;
        let mut r = resp.into_body().into_reader();
        let mut buf = vec![0u8; 1 << 16];
        let mut got = start;
        let res: Result<()> = loop {
            if p.cancel.load(Ordering::Relaxed) {
                break Err(anyhow!("Đã huỷ"));
            }
            match r.read(&mut buf) {
                Ok(0) => break Ok(()),
                Ok(n) => {
                    f.write_all(&buf[..n])?;
                    got += n as u64;
                    p.done.store(got, Ordering::Relaxed);
                }
                Err(e) => break Err(anyhow!("Mất kết nối khi tải: {e}")),
            }
        };
        drop(f);
        match res {
            Ok(()) => {
                if len > 0 && got < start + len {
                    if attempt < 6 {
                        continue;
                    }
                    bail!("Tải chưa hết file {url}");
                }
                std::fs::rename(&part, dest)?;
                return Ok(());
            }
            Err(e) if p.cancel.load(Ordering::Relaxed) => return Err(e),
            Err(_) if attempt < 6 => {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Xoá gói AI đã tải (máy chủ + mô hình mặc định).
pub fn remove_pack() -> Result<()> {
    shutdown();
    let d = ai_dir();
    if d.exists() {
        std::fs::remove_dir_all(&d)?;
    }
    Ok(())
}

// ───────────────────────────── Chạy máy chủ ─────────────────────────────

struct Running {
    child: Child,
    port: u16,
    model: PathBuf,
    gpu: bool,
    vision: bool,
    ctx: u32,
    idle_min: u32,
}

static SERVER: Mutex<Option<Running>> = Mutex::new(None);
/// chỉ một luồng khởi động máy chủ tại một thời điểm (nạp trước + yêu cầu thật)
static START: Mutex<()> = Mutex::new(());
static STARTING: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicUsize = AtomicUsize::new(0);
/// lần khởi động bằng GPU bị lỗi: lần sau dùng CPU
static GPU_FAILED: AtomicBool = AtomicBool::new(false);

/// Đang có yêu cầu gửi tới máy chủ cục bộ.
pub struct InUse;
pub fn in_use() -> InUse {
    BUSY.fetch_add(1, Ordering::Relaxed);
    InUse
}
impl Drop for InUse {
    fn drop(&mut self) {
        BUSY.fetch_sub(1, Ordering::Relaxed);
    }
}

pub fn is_running() -> bool {
    let mut g = SERVER.lock().unwrap_or_else(|e| e.into_inner());
    match g.as_mut() {
        Some(r) => matches!(r.child.try_wait(), Ok(None)),
        None => false,
    }
}

/// Tắt máy chủ cục bộ (gọi khi thoát PdfEdit hoặc đổi cài đặt).
pub fn shutdown() {
    if let Some(mut r) = SERVER.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = r.child.kill();
        let _ = r.child.wait();
    }
}

fn free_port() -> Result<u16> {
    let l = std::net::TcpListener::bind("127.0.0.1:0")?;
    Ok(l.local_addr()?.port())
}

fn log_path() -> PathBuf {
    ai_dir().join("llama-server.log")
}

fn log_tail() -> String {
    let s = std::fs::read_to_string(log_path()).unwrap_or_default();
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(6)..].join("\n")
}

/// Bảo đảm máy chủ cục bộ đang chạy với cài đặt hiện tại; trả về (cổng, có đọc ảnh).
pub fn ensure_running(cfg: &AiConfig, want_vision: bool) -> Result<(u16, bool)> {
    let _g = START.lock().unwrap_or_else(|e| e.into_inner());
    let _ = want_vision;
    let model = model_path(cfg).ok_or_else(|| {
        anyhow!("Chưa có mô hình AI. Vào AI → Cài đặt AI → Tải gói AI ngoại tuyến.")
    })?;
    let exe = server_exe().ok_or_else(|| {
        anyhow!("Chưa có llama-server. Vào AI → Cài đặt AI → Tải gói AI ngoại tuyến.")
    })?;
    let mmproj = mmproj_path(cfg);
    // có phần đọc ảnh thì luôn nạp kèm, để không phải khởi động lại khi cần đọc ảnh trang scan
    let vision = mmproj.is_some();
    let gpu = cfg.use_gpu && !GPU_FAILED.load(Ordering::Relaxed);
    {
        let mut g = SERVER.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = g.as_mut() {
            let alive = matches!(r.child.try_wait(), Ok(None));
            // đang chạy đúng cấu hình (máy chủ có phần đọc ảnh vẫn dùng được cho chữ)
            if alive
                && r.model == model
                && r.gpu == gpu
                && r.ctx == cfg.ctx
                && r.idle_min == cfg.idle_min
                && (r.vision || !vision)
            {
                return Ok((r.port, r.vision));
            }
            let _ = r.child.kill();
            let _ = r.child.wait();
            *g = None;
        }
    }
    STARTING.store(true, Ordering::Relaxed);
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            STARTING.store(false, Ordering::Relaxed);
        }
    }
    let _reset = Reset;
    match start(
        &exe,
        &model,
        if vision { mmproj.as_deref() } else { None },
        gpu,
        cfg,
    ) {
        Ok(port) => Ok((port, vision)),
        Err(e) if gpu => {
            // card đồ hoạ / driver Vulkan không chạy được: chuyển sang CPU
            GPU_FAILED.store(true, Ordering::Relaxed);
            start(
                &exe,
                &model,
                if vision { mmproj.as_deref() } else { None },
                false,
                cfg,
            )
            .map(|p| (p, vision))
            .map_err(|e2| anyhow!("{e2:#}\n(lần chạy bằng GPU cũng lỗi: {e:#})"))
        }
        Err(e) => Err(e),
    }
}

fn start(
    exe: &Path,
    model: &Path,
    mmproj: Option<&Path>,
    gpu: bool,
    cfg: &AiConfig,
) -> Result<u16> {
    match start_with(exe, model, mmproj, gpu, cfg, true) {
        // mô hình không hợp với KV-cache nén (kích thước đầu attention lẻ): chạy không nén
        Err(e) if format!("{e:#}").contains("cache type") => {
            start_with(exe, model, mmproj, gpu, cfg, false)
        }
        r => r,
    }
}

fn start_with(
    exe: &Path,
    model: &Path,
    mmproj: Option<&Path>,
    gpu: bool,
    cfg: &AiConfig,
    quant_kv: bool,
) -> Result<u16> {
    std::fs::create_dir_all(ai_dir())?;
    let port = free_port()?;
    let log = std::fs::File::create(log_path())?;
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 8);
    let mut cmd = Command::new(exe);
    cmd.arg("-m").arg(model);
    if let Some(mm) = mmproj {
        cmd.arg("--mmproj").arg(mm);
    }
    cmd.args(["--host", "127.0.0.1", "--port", &port.to_string()])
        .args(["-c", &cfg.ctx.clamp(2048, 131072).to_string()])
        .args(["-np", "1", "-t", &threads.to_string()])
        .args(["--reasoning", "off", "--no-webui"]);
    if cfg.idle_min > 0 {
        // nhả mô hình khỏi RAM sau N phút không dùng (0 = giữ luôn)
        cmd.args([
            "--sleep-idle-seconds",
            &(cfg.idle_min.min(600) * 60).to_string(),
        ]);
    }
    if quant_kv {
        // nén KV-cache Q8_0: bớt RAM cho ngữ cảnh gần một nửa
        cmd.args(["-ctk", "q8_0"]);
    }
    if !gpu {
        cmd.args(["-dev", "none"]);
    } else if cfg.ctx > 8192 {
        // GPU dùng chung với giao diện (egui-wgpu): ngữ cảnh lớn mà để KV-cache trong VRAM sẽ
        // chiếm hết bộ nhớ đồ hoạ, wgpu không cấp được buffer và app panic. Giữ KV-cache ở RAM.
        cmd.arg("-nkvo");
    }
    if let Some(d) = exe.parent() {
        cmd.current_dir(d);
    }
    cmd.stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Không chạy được {}", exe.display()))?;
    #[cfg(windows)]
    win_job::attach(&child);
    // chờ nạp mô hình xong (GET /health trả 200)
    let t0 = Instant::now();
    let a: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(3)))
        .build()
        .into();
    loop {
        if let Ok(Some(st)) = child.try_wait() {
            bail!("llama-server dừng khi khởi động ({st}).\n{}", log_tail());
        }
        if let Ok(r) = a.get(&format!("http://127.0.0.1:{port}/health")).call()
            && r.status().as_u16() == 200
        {
            break;
        }
        if t0.elapsed() > Duration::from_secs(240) {
            let _ = child.kill();
            bail!("llama-server khởi động quá lâu.\n{}", log_tail());
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    *SERVER.lock().unwrap_or_else(|e| e.into_inner()) = Some(Running {
        child,
        port,
        model: model.to_path_buf(),
        gpu,
        vision: mmproj.is_some(),
        ctx: cfg.ctx,
        idle_min: cfg.idle_min,
    });
    Ok(port)
}

/// Thông tin máy chủ đang chạy (để hiện trong Cài đặt AI).
pub fn status_line() -> Option<String> {
    let mut g = SERVER.lock().unwrap_or_else(|e| e.into_inner());
    let r = g.as_mut()?;
    if !matches!(r.child.try_wait(), Ok(None)) {
        return None;
    }
    Some(format!(
        "llama-server đang chạy (cổng {}, {}{}{})",
        r.port,
        if r.gpu { "GPU" } else { "CPU" },
        if r.vision {
            ", đọc được ảnh"
        } else {
            ""
        },
        if BUSY.load(Ordering::Relaxed) > 0 {
            ", đang xử lý"
        } else {
            ""
        }
    ))
}

/// Đang khởi động / nạp mô hình.
pub fn is_starting() -> bool {
    STARTING.load(Ordering::Relaxed)
}

/// Nạp trước mô hình ở luồng nền (khi người dùng mở Trợ lý AI hoặc OCR có AI), để lúc hỏi thật
/// không phải chờ. Không làm gì nếu không dùng AI ngoại tuyến, chưa có gói, hoặc đang chạy.
pub fn preload(cfg: &AiConfig) {
    if cfg.provider != super::Provider::Local || is_starting() || is_running() {
        return;
    }
    if model_path(cfg).is_none() || server_exe().is_none() {
        return;
    }
    let cfg = cfg.clone();
    STARTING.store(true, Ordering::Relaxed);
    std::thread::spawn(move || {
        // panic ở đây không được để STARTING kẹt true (UI sẽ báo "đang khởi động" mãi)
        let _ =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ensure_running(&cfg, false)));
        STARTING.store(false, Ordering::Relaxed);
    });
}

pub fn gpu_failed() -> bool {
    GPU_FAILED.load(Ordering::Relaxed)
}
pub fn reset_gpu_failed() {
    GPU_FAILED.store(false, Ordering::Relaxed);
}

/// Trên Windows: gắn llama-server vào một Job Object "tắt khi đóng", để nó luôn thoát theo PdfEdit
/// kể cả khi PdfEdit bị tắt đột ngột.
#[cfg(windows)]
mod win_job {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::JobObjects::*;

    struct Job(isize);
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}
    static JOB: OnceLock<Job> = OnceLock::new();

    pub fn attach(child: &std::process::Child) {
        let job = JOB.get_or_init(|| unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if !h.is_null() {
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    h,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
            }
            Job(h as isize)
        });
        if job.0 != 0 {
            unsafe {
                AssignProcessToJobObject(job.0 as _, child.as_raw_handle() as _);
            }
        }
    }
}
