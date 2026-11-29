//! Short-lived, user-started LAN transfers with an optional native AirDrop companion.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use eframe::egui;
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    fs::File,
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddrV4},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

const SESSION_TIME: Duration = Duration::from_secs(15 * 60);
const MAX_UPLOAD: u64 = 2 * 1024 * 1024 * 1024;
const WIRDROP_RELEASE: &str = "https://github.com/JungyoKim/WirDrop/releases/tag/v0.2.14";
const WIRDROP_SETUP: &str =
    "https://github.com/JungyoKim/WirDrop/releases/download/v0.2.14/WirDrop-Setup-0.2.14.exe";
const WIRDROP_HASH: &str = "2dd6f24877e9071fbc8811d7ea2a808873ece1e95bcc0a40ebe3f64a6fa8e380";

pub(crate) fn random_code() -> io::Result<String> {
    let mut bytes = [0; 24];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| io::Error::other("无法生成连接码"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn header(key: &str, value: &str) -> Header {
    Header::from_bytes(key.as_bytes(), value.as_bytes()).expect("valid HTTP header")
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
fn encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}
fn known_downloads() -> PathBuf {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::{
            System::Com::CoTaskMemFree,
            UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath, KF_FLAG_DEFAULT},
        };
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None) {
            let name = p.to_string();
            CoTaskMemFree(Some(p.0.cast()));
            if let Ok(dir) = name {
                return PathBuf::from(dir).join("岛仔互传");
            }
        }
    }
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(crate::model::config_dir)
        .join("Downloads")
        .join("岛仔互传")
}

fn valid_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && name.encode_utf16().count() <= 190
        && !name.ends_with([' ', '.'])
        && !name
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !(["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p).is_some_and(|s| {
                s.len() == 1 && s.as_bytes()[0].is_ascii_digit() || ["¹", "²", "³"].contains(&s)
            })
        }))
        && !name.starts_with('.')
}
fn interfaces() -> Vec<(String, Ipv4Addr)> {
    let mut entries = Vec::new();
    for i in if_addrs::get_if_addrs().unwrap_or_default() {
        if let std::net::IpAddr::V4(ip) = i.ip() {
            if !ip.is_loopback() && !ip.is_unspecified() && !entries.iter().any(|(_, v)| *v == ip) {
                entries.push((i.name, ip));
            }
        }
    }
    let primary = std::net::UdpSocket::bind("0.0.0.0:0")
        .ok()
        .and_then(|s| {
            s.connect("192.0.2.1:9").ok()?;
            s.local_addr().ok()
        })
        .map(|a| a.ip());
    entries.sort_by_key(|(_, ip)| {
        (
            Some(std::net::IpAddr::V4(*ip)) != primary,
            !ip.is_private(),
            *ip,
        )
    });
    entries
}

struct Session {
    url: String,
    expires: Instant,
    stop: Arc<AtomicBool>,
    events: mpsc::Receiver<String>,
    qr: egui::ColorImage,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[derive(Clone)]
struct Share {
    prefix: String,
    host: String,
    paths: Arc<Vec<PathBuf>>,
    dest: PathBuf,
    expires: Instant,
    stop: Arc<AtomicBool>,
    events: mpsc::SyncSender<String>,
}
impl Share {
    fn active(&self) -> bool {
        !self.stop.load(Ordering::Acquire) && Instant::now() < self.expires
    }
    fn route(&self, mut req: Request) {
        let host = req
            .headers()
            .iter()
            .find(|h| h.field.equiv("Host"))
            .map(|h| h.value.as_str());
        let origin = req
            .headers()
            .iter()
            .find(|h| h.field.equiv("Origin"))
            .map(|h| h.value.as_str());
        let path = req.url().to_owned();
        if !self.active()
            || host != Some(&self.host)
            || origin.is_some_and(|o| o != format!("http://{}", self.host))
        {
            let _ = req.respond(Response::empty(403));
            return;
        }
        let Some(tail) = path.strip_prefix(&self.prefix) else {
            let _ = req.respond(Response::empty(404));
            return;
        };
        if *req.method() == Method::Get && tail.is_empty() {
            let list = self
                .paths
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let name = p.file_name().unwrap_or_default().to_string_lossy();
                    let label = escape(&name);
                    format!(
                        "<li><a href=\"file/{i}/{}\" download=\"{label}\">{label}</a></li>",
                        encode(&name)
                    )
                })
                .collect::<String>();
            let html = include_str!("transfer_phone.html").replace("<!--FILES-->", &list);
            let _ = req.respond(
                Response::from_string(html)
                    .with_header(header("Content-Type", "text/html; charset=utf-8"))
                    .with_header(header("Cache-Control", "no-store"))
                    .with_header(header("Referrer-Policy", "no-referrer"))
                    .with_header(header("X-Content-Type-Options", "nosniff")),
            );
            return;
        }
        if *req.method() == Method::Get {
            if let Some(p) = tail
                .strip_prefix("file/")
                .and_then(|x| x.split('/').next())
                .and_then(|x| x.parse::<usize>().ok())
                .and_then(|id| self.paths.get(id))
            {
                if let Ok(f) = File::open(p) {
                    let name = p.file_name().unwrap_or_default().to_string_lossy();
                    let size = f
                        .metadata()
                        .ok()
                        .and_then(|m| usize::try_from(m.len()).ok());
                    let body = ActiveReader {
                        inner: f,
                        share: self,
                    };
                    let response = Response::new(
                        StatusCode(200),
                        vec![
                            header("Content-Type", "application/octet-stream"),
                            header(
                                "Content-Disposition",
                                &format!("attachment; filename*=UTF-8''{}", encode(&name)),
                            ),
                            header("Cache-Control", "no-store"),
                        ],
                        body,
                        size,
                        None,
                    );
                    let _ = req.respond(response);
                    return;
                }
            }
        }
        if *req.method() == Method::Post && tail.starts_with("upload?") {
            let name = url::form_urlencoded::parse(tail[7..].as_bytes())
                .find(|(k, _)| k == "name")
                .map(|(_, v)| v.into_owned());
            let Some(name) = name.filter(|s| valid_name(s)) else {
                let _ = req.respond(Response::from_string("文件名无效").with_status_code(400));
                return;
            };
            let Some(n) = req.body_length().filter(|n| (*n as u64) <= MAX_UPLOAD) else {
                let _ = req.respond(
                    Response::from_string("单个文件不能超过 2 GB，且需提供大小")
                        .with_status_code(413),
                );
                return;
            };
            let result = (|| -> io::Result<PathBuf> {
                std::fs::create_dir_all(&self.dest)?;
                let mut tmp = tempfile::NamedTempFile::new_in(&self.dest)?;
                let mut input = ActiveReader {
                    inner: req.as_reader().take(n as u64),
                    share: self,
                };
                if io::copy(&mut input, &mut tmp)? != n as u64 || !self.active() {
                    return Err(io::Error::other("传输已中断"));
                }
                tmp.flush()?;
                let stem = Path::new(&name)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy();
                let ext = Path::new(&name)
                    .extension()
                    .map(|x| format!(".{}", x.to_string_lossy()))
                    .unwrap_or_default();
                for i in 0..10000 {
                    let p = self.dest.join(if i == 0 {
                        name.clone()
                    } else {
                        format!("{stem} ({i}){ext}")
                    });
                    match tmp.persist_noclobber(&p) {
                        Ok(_) => return Ok(p),
                        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => tmp = e.file,
                        Err(e) => return Err(e.error),
                    }
                }
                Err(io::Error::other("同名文件过多"))
            })();
            match result {
                Ok(p) => {
                    let _ = self.events.try_send(format!(
                        "已接收 {}",
                        p.file_name().unwrap_or_default().to_string_lossy()
                    ));
                    let _ = req.respond(Response::from_string("已保存"));
                }
                Err(_) => {
                    let _ = req.respond(
                        Response::from_string("保存失败或连接已结束").with_status_code(409),
                    );
                }
            }
            return;
        }
        let _ = req.respond(Response::empty(404));
    }
}
struct ActiveReader<'a, R> {
    inner: R,
    share: &'a Share,
}
impl<R: Read> Read for ActiveReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !self.share.active() {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "会话已结束",
            ));
        }
        self.inner.read(buf)
    }
}

fn start(ip: Ipv4Addr, paths: Vec<PathBuf>, dest: PathBuf) -> Result<Session, String> {
    let listener = std::net::TcpListener::bind(SocketAddrV4::new(ip, 0))
        .map_err(|e| format!("无法启动互传：{e}"))?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let server = Server::from_listener(listener, None).map_err(|e| e.to_string())?;
    let prefix = format!("/s/{}/", random_code().map_err(|e| e.to_string())?);
    let url = format!("http://{address}{prefix}");
    let qr = qrcode::QrCode::new(url.as_bytes()).map_err(|e| e.to_string())?;
    let side = qr.width() + 8;
    let mut img = egui::ColorImage::new([side, side], egui::Color32::WHITE);
    for y in 0..qr.width() {
        for x in 0..qr.width() {
            if qr[(x, y)] == qrcode::Color::Dark {
                img[(x + 4, y + 4)] = egui::Color32::BLACK;
            }
        }
    }
    let (tx, events) = mpsc::sync_channel(32);
    let stop = Arc::new(AtomicBool::new(false));
    let expires = Instant::now() + SESSION_TIME;
    let service = Share {
        prefix,
        host: address.to_string(),
        paths: Arc::new(paths),
        dest,
        expires,
        stop: stop.clone(),
        events: tx,
    };
    thread::Builder::new()
        .name("daozai-phone-share".into())
        .spawn(move || {
            let busy = Arc::new(AtomicUsize::new(0));
            while service.active() {
                match server.recv_timeout(Duration::from_millis(200)) {
                    Ok(Some(req)) => {
                        if busy.load(Ordering::Acquire) >= 4 {
                            let _ = req.respond(Response::empty(503));
                            continue;
                        }
                        let worker = service.clone();
                        let count = busy.clone();
                        count.fetch_add(1, Ordering::AcqRel);
                        thread::spawn(move || {
                            worker.route(req);
                            count.fetch_sub(1, Ordering::AcqRel);
                        });
                    }
                    Ok(None) => (),
                    Err(_) => break,
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(Session {
        url,
        expires,
        stop,
        events,
        qr: img,
    })
}

#[cfg(windows)]
fn wirdrop_path() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::{core::w, Win32::System::Registry::*};
    let key = w!(
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{CB92A120-402F-4DA5-886C-E97B51B04397}_is1"
    );
    let mut paths = Vec::new();
    unsafe {
        for hive in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
            for flags in [RRF_SUBKEY_WOW6464KEY, RRF_SUBKEY_WOW6432KEY] {
                let mut v = [0u16; 1024];
                let mut n = (v.len() * 2) as u32;
                if RegGetValueW(
                    hive,
                    key,
                    w!("InstallLocation"),
                    RRF_RT_REG_SZ | flags,
                    None,
                    Some(v.as_mut_ptr().cast()),
                    Some(&mut n),
                )
                .is_ok()
                {
                    let len = v.iter().position(|c| *c == 0).unwrap_or(v.len());
                    paths.push(
                        PathBuf::from(std::ffi::OsString::from_wide(&v[..len])).join("WirDrop.exe"),
                    );
                }
            }
        }
    }
    if let Some(p) = std::env::var_os("ProgramFiles") {
        paths.push(PathBuf::from(p).join("WirDrop/WirDrop.exe"));
    }
    paths.into_iter().find(|p| p.is_absolute() && p.is_file())
}
#[cfg(not(windows))]
fn wirdrop_path() -> Option<PathBuf> {
    None
}

#[derive(Default)]
struct Native {
    program: Option<PathBuf>,
    adapter: Option<&'static str>,
    checked: Option<Instant>,
}

fn radio_name(instance: &str) -> Option<&'static str> {
    let id = instance.split('\\').nth(1)?;
    if id.eq_ignore_ascii_case("VID_2357&PID_012E") {
        Some("TP-Link Archer T3U Nano")
    } else if id.eq_ignore_ascii_case("VID_0BDA&PID_8912") {
        Some("ipTIME BE6500UA / RTL8912AU")
    } else {
        None
    }
}

#[cfg(windows)]
fn attached_radio() -> Option<&'static str> {
    use windows::{
        core::w,
        Win32::{Devices::DeviceAndDriverInstallation::*, Foundation::HWND},
    };
    unsafe {
        let set = SetupDiGetClassDevsW(
            None,
            w!("USB"),
            HWND::default(),
            DIGCF_PRESENT | DIGCF_ALLCLASSES,
        )
        .ok()?;
        let mut radio = None;
        for index in 0.. {
            let mut data = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if SetupDiEnumDeviceInfo(set, index, &mut data).is_err() {
                break;
            }
            if let Some(model) = crate::bt::instance_id(set, &data).and_then(|id| radio_name(&id)) {
                radio = Some(model);
                break;
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
        radio
    }
}
#[cfg(not(windows))]
fn attached_radio() -> Option<&'static str> {
    None
}

impl Native {
    fn refresh(&mut self) {
        self.program = wirdrop_path();
        self.adapter = attached_radio();
        self.checked = Some(Instant::now());
    }
}

#[cfg(windows)]
fn run_setup(file: tempfile::NamedTempFile) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        core::{w, PCWSTR},
        Win32::{
            Foundation::CloseHandle,
            System::Threading::{WaitForSingleObject, INFINITE},
            UI::{
                Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW},
                WindowsAndMessaging::SW_SHOWNORMAL,
            },
        },
    };
    let path = file.into_temp_path();
    let wide = path
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("open"),
        lpFile: PCWSTR(wide.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| format!("安装程序未启动：{e}"))?;
    let handle = info.hProcess.0 as usize;
    thread::spawn(move || {
        unsafe {
            let process = windows::Win32::Foundation::HANDLE(handle as *mut _);
            if !process.is_invalid() {
                let _ = WaitForSingleObject(process, INFINITE);
                let _ = CloseHandle(process);
            }
        }
        drop(path);
    });
    Ok(())
}
#[cfg(not(windows))]
fn run_setup(_: tempfile::NamedTempFile) -> Result<(), String> {
    Err("需要 Windows".into())
}

fn get_wirdrop() -> Result<tempfile::NamedTempFile, String> {
    let reply = crate::updates::github_agent(Duration::from_secs(90))?
        .get(WIRDROP_SETUP)
        .call()
        .map_err(|e| format!("组件下载失败：{e}"))?;
    if !reply.get_url().starts_with("https://") {
        return Err("下载连接无效".into());
    }
    let mut file = tempfile::Builder::new()
        .prefix("Daozai-WirDrop-")
        .suffix(".exe")
        .tempfile()
        .map_err(|e| e.to_string())?;
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    let mut total = 0u64;
    let mut source = reply.into_reader();
    let mut buffer = [0u8; 32768];
    loop {
        let n = source.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > 8 * 1024 * 1024 {
            return Err("组件大小异常".into());
        }
        hash.update(&buffer[..n]);
        file.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
    }
    if hash
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        != WIRDROP_HASH
    {
        return Err("组件校验失败".into());
    }
    file.flush().map_err(|e| e.to_string())?;
    Ok(file)
}

#[derive(Default)]
pub(crate) struct Transfer {
    pub open: bool,
    session: Option<Session>,
    files: Vec<PathBuf>,
    networks: Vec<(String, Ipv4Addr)>,
    selected: usize,
    texture: Option<egui::TextureHandle>,
    message: String,
    native: bool,
    download: Option<mpsc::Receiver<Result<tempfile::NamedTempFile, String>>>,
    setup: Option<tempfile::NamedTempFile>,
    radio: Native,
    destination: PathBuf,
}
impl Transfer {
    pub fn show(&mut self, path: Option<PathBuf>) {
        if !self.open {
            self.networks = interfaces();
            self.selected = 0;
            self.destination = known_downloads();
            self.radio.checked = None;
        }
        self.open = true;
        if let Some(p) = path {
            self.add(p);
        }
    }
    fn add(&mut self, p: PathBuf) {
        if self.session.is_some() {
            self.message = "结束当前分享后可更换文件".into();
            return;
        }
        if !p.is_file() {
            self.message = "请选择文件，文件夹可先压缩".into();
            return;
        }
        if !self.files.contains(&p) {
            self.files.push(p);
        }
    }
    fn native_action(&mut self, args: &[&str], paths: &[PathBuf]) {
        let Some(exe) = &self.radio.program else {
            self.message = "未找到 WirDrop".into();
            return;
        };
        let mut cmd = std::process::Command::new(exe);
        cmd.args(args).args(paths);
        match cmd.spawn() {
            Ok(_) => self.message = "已交给 WirDrop".into(),
            Err(e) => self.message = e.to_string(),
        }
    }
    pub fn ui(&mut self, ctx: &egui::Context) {
        if self
            .session
            .as_ref()
            .is_some_and(|s| Instant::now() >= s.expires)
        {
            self.session = None;
            self.texture = None;
            self.message = "连接已过期".into();
        }
        if !self.open {
            return;
        }
        let mut close = false;
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("daozai-file-transfer"),egui::ViewportBuilder::default().with_icon(crate::theme::app_icon()).with_title("文件互传 · 岛仔").with_inner_size([525.,480.]).with_min_inner_size([410.,360.]),|ctx,_|{
            close=ctx.input(|i|i.viewport().close_requested());
            for path in ctx.input(|i|i.raw.dropped_files.iter().filter_map(|f|f.path.clone()).collect::<Vec<_>>()){self.add(path);}
            egui::CentralPanel::default().frame(egui::Frame::central_panel(&ctx.style()).inner_margin(16)).show(ctx,|ui|{
                crate::extras::settings_apply_style(ui);
                egui::ScrollArea::vertical().show(ui,|ui|{
                ui.horizontal(|ui|{ui.selectable_value(&mut self.native,false,"扫码互传");ui.selectable_value(&mut self.native,true,"隔空投送");});
                ui.separator();
                if self.session.is_none(){
                    #[cfg(windows)]
                    if ui.button("选择文件…").clicked(){
                        match crate::system::pick_files_for("选择要发送的文件",true){Ok(files)=>for p in files{self.add(p)},Err(e)=>self.message=e.to_string()}
                    }
                    let mut remove=None;
                    for (i,f) in self.files.iter().enumerate(){ui.horizontal(|ui|{ui.label(f.file_name().unwrap_or_default().to_string_lossy().as_ref());
                        if ui.small_button("移除").clicked(){remove=Some(i);}
                    });}
                    if let Some(i)=remove{self.files.remove(i);}
                }
                if self.native{
                    if self.radio.checked.is_none_or(|t|t.elapsed()>=Duration::from_secs(5)){self.radio.refresh();}
                    ui.horizontal_wrapped(|ui|{
                        ui.strong(self.radio.adapter.unwrap_or("未检测到兼容的 USB 无线网卡"));
                        if ui.small_button("重新检测").clicked(){self.radio.refresh();}
                    });
                    ui.small("Windows 11 · 需开启蓝牙 · ipTIME BE6500UA 或 TP-Link Archer T3U Nano");
                    if self.radio.program.is_some(){
                        if ui.add_enabled(self.radio.adapter.is_some() && !self.files.is_empty(),egui::Button::new("发送到附近的 Apple 设备…")).clicked(){self.native_action(&["--pick"],&self.files.clone());}
                        if ui.button("接收和设备设置…").clicked(){self.native_action(&["--settings"],&[]);}
                    }else{
                        if ui.add_enabled(self.download.is_none() && self.setup.is_none(),egui::Button::new("获取 WirDrop 组件")).clicked(){
                            let (tx,rx)=mpsc::channel();self.download=Some(rx);self.message="正在下载官方组件…".into();
                            thread::spawn(move||{let _=tx.send(get_wirdrop());});
                        }
                        if let Some(rx)=&self.download { if let Ok(value)=rx.try_recv(){self.download=None;match value{Ok(file)=>{self.setup=Some(file);self.message="组件校验通过".into()},Err(e)=>self.message=e}} }
                        if self.download.is_some(){ctx.request_repaint_after(Duration::from_millis(150));}
                        if self.setup.is_some() && ui.button("运行 WirDrop 安装程序…").clicked(){
                            if let Some(f)=self.setup.take(){self.message=match run_setup(f){
                                Ok(())=>"安装程序已打开".into(),Err(e)=>e};self.radio.checked=None;}
                        }
                        ui.hyperlink_to("兼容硬件与组件说明",WIRDROP_RELEASE);
                    }
                }else if let Some(s)=&self.session{
                    if self.texture.is_none(){self.texture=Some(ctx.load_texture("transfer-session-code",s.qr.clone(),egui::TextureOptions::NEAREST));}
                    let tex=self.texture.as_ref().unwrap();
                    ui.image((tex.id(),egui::Vec2::splat((s.qr.size[0]*4) as f32)));
                    ui.label(format!("同一局域网 · 剩余 {} 分钟",s.expires.saturating_duration_since(Instant::now()).as_secs().div_ceil(60)));
                    ui.horizontal(|ui|{
                        if ui.button("复制连接").clicked(){ctx.copy_text(s.url.clone());}
                        if ui.button("结束分享").clicked(){s.stop.store(true,Ordering::Release);}
                    });
                    while let Ok(event)=s.events.try_recv(){self.message=event;}
                    if s.stop.load(Ordering::Acquire){self.session=None;self.texture=None;}
                    ctx.request_repaint_after(Duration::from_secs(1));
                }else{
                    ui.label("局域网地址");
                    egui::ComboBox::from_id_salt("transfer-iface").selected_text(self.networks.get(self.selected).map(|(_,ip)|ip.to_string()).unwrap_or_else(||"无可用网络".into())).show_ui(ui,|ui|{
                        for (i,(name,ip)) in self.networks.iter().enumerate(){ui.selectable_value(&mut self.selected,i,format!("{name} · {ip}"));}
                    });
                    ui.horizontal(|ui|{
                        if ui.add_enabled(!self.networks.is_empty(),egui::Button::new("开始扫码互传")).clicked(){
                            match start(self.networks[self.selected].1,self.files.clone(),self.destination.clone()){
                                Ok(s)=>{self.session=Some(s);self.message.clear();},Err(e)=>self.message=e
                            }
                        }
                        if ui.button("刷新网络").clicked(){self.networks=interfaces();self.selected=0;}
                    });
                }
                if let Some(s)=self.session.as_ref().filter(|_|self.native){
                    if ui.button("结束正在进行的扫码分享").clicked(){s.stop.store(true,Ordering::Release);self.session=None;self.texture=None;}
                }
                if !self.message.is_empty(){ui.label(&self.message);}
                if self.destination.is_dir() && ui.button("打开接收目录").clicked(){
                    #[cfg(windows)] {let _=crate::child_process::spawn(std::process::Command::new("explorer.exe").arg(&self.destination));}
                }
            });});
        });
        if close {
            *self = Self::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_names_cannot_escape_or_select_devices() {
        for s in [
            "",
            "../a",
            "..",
            "a:b",
            "s\\a",
            "目录/abc",
            "con.txt",
            "LPT2.txt",
            "x.",
            "file\n.jpg",
        ] {
            assert!(!valid_name(s), "{s:?}");
        }
        assert!(valid_name("旅行 照片.jpg"));
    }
    #[test]
    fn radio_support_matches_the_pinned_backend() {
        assert!(radio_name(r"USB\VID_2357&PID_012E\SAMPLE").is_some());
        assert!(radio_name(r"USB\VID_0BDA&PID_8912\SAMPLE").is_some());
        assert!(radio_name(r"USB\VID_2357&PID_012E&MI_01\SAMPLE").is_none());
        assert!(radio_name(r"PCI\VEN_17CB&DEV_1107\SAMPLE").is_none());
    }
    #[test]
    #[ignore = "checks the official companion installer without running it"]
    fn actual_wirdrop_download() {
        let f = get_wirdrop().unwrap();
        assert_eq!(f.as_file().metadata().unwrap().len(), 7_098_822);
        println!(
            "Official installer checksum verified. Compatible USB adapter: {:?}",
            attached_radio()
        );
    }
    #[test]
    #[ignore = "requires Python Playwright with WebKit; exercises the mobile transfer page"]
    fn mobile_webkit_transfers_files_both_ways() {
        use std::process::{Command, Stdio};
        let staging = tempfile::tempdir().unwrap();
        let file = staging.path().join("岛仔 示例.txt");
        std::fs::write(&file, b"desktop to phone").unwrap();
        let inbox = staging.path().join("inbox");
        let session = start(Ipv4Addr::LOCALHOST, vec![file], inbox.clone()).unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/mobile_transfer_e2e.py");
        let mut browser = Command::new("python")
            .arg(script)
            .arg(staging.path())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(browser.stdin.take().unwrap(), "{}", session.url).unwrap();
        assert!(browser.wait().unwrap().success());
        assert_eq!(
            std::fs::read(inbox.join("手机 示例.png")).unwrap(),
            include_bytes!("../assets/daozai-logo.png").as_slice()
        );
    }
    #[test]
    fn two_way_transfer_preserves_files_and_requires_session() {
        let tmp = tempfile::tempdir().unwrap();
        let seed = tmp.path().join("示例.txt");
        std::fs::write(&seed, b"from-pc").unwrap();
        let s = start(Ipv4Addr::LOCALHOST, vec![seed], tmp.path().into()).unwrap();
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(3))
            .build();
        assert_eq!(
            agent
                .get(&format!("{}file/0", s.url))
                .call()
                .unwrap()
                .into_string()
                .unwrap(),
            "from-pc"
        );
        let put = format!("{}upload?name={}", s.url, encode("照片.png"));
        agent.post(&put).send_bytes(b"phone").unwrap();
        agent.post(&put).send_bytes(b"second").unwrap();
        assert_eq!(
            std::fs::read(tmp.path().join("照片.png")).unwrap(),
            b"phone"
        );
        assert_eq!(
            std::fs::read(tmp.path().join("照片 (1).png")).unwrap(),
            b"second"
        );
        assert!(agent
            .post(&put)
            .set("Origin", "http://example.invalid")
            .send_bytes(b"bad")
            .is_err());
        assert!(agent
            .get(&(s.url.replace("/s/", "/wrong/") + "file/0"))
            .call()
            .is_err());
        let img = image::GrayImage::from_fn(
            (s.qr.size[0] * 4) as u32,
            (s.qr.size[1] * 4) as u32,
            |x, y| image::Luma([s.qr[(x as usize / 4, y as usize / 4)].r()]),
        );
        let mut prepared = rqrr::PreparedImage::prepare(img);
        let grids = prepared.detect_grids();
        assert_eq!(grids[0].decode().unwrap().1, s.url);
        let old = s.url.clone();
        drop(s);
        assert!(agent.get(&(old + "file/0")).call().is_err());
    }
}
