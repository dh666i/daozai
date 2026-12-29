//! Short-lived, user-started LAN transfers with an optional native AirDrop companion.
mod browser;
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
pub(crate) fn known_downloads() -> PathBuf {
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

pub(crate) fn valid_name(name: &str) -> bool {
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
pub(crate) fn single_radio() -> Option<(String, bool)> {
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
            if let Some(id) =
                instance_id(set, &data).filter(|id| radio_name(id).is_some())
            {
                if radio.is_some() {
                    radio = None;
                    break;
                }
                let mut buf = [0u16; 128];
                let raw =
                    std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), buf.len() * 2);
                let bound = SetupDiGetDeviceRegistryPropertyW(
                    set,
                    &data,
                    SPDRP_SERVICE,
                    None,
                    Some(raw),
                    None,
                )
                .is_ok()
                    && String::from_utf16_lossy(
                        &buf[..buf.iter().position(|&b| b == 0).unwrap_or(buf.len())],
                    )
                    .eq_ignore_ascii_case("WinUSB");
                radio = Some((id, bound));
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
        radio
    }
}
#[cfg(windows)]
pub(crate) fn attached_radio() -> Option<&'static str> {
    single_radio().and_then(|(id, _)| radio_name(&id))
}
#[cfg(not(windows))]
fn attached_radio() -> Option<&'static str> {
    None
}

#[derive(Default)]
pub(crate) struct Transfer {
    session: Option<Session>,
    files: Vec<PathBuf>,
    networks: Vec<(String, Ipv4Addr)>,
    selected: usize,
    texture: Option<egui::TextureHandle>,
    message: String,
    native: bool,
    shelf_picker: bool,
    browser: Option<browser::Browser>,
    network_picker: bool,
    radio: Option<&'static str>,
    checked: Option<Instant>,
    destination: PathBuf,
    air: crate::airdrop::AirDrop,
}
impl Transfer {
    pub(crate) fn height(&self) -> f32 {
        if self.native && self.radio.is_none() && !self.air.running() {
            return 174.0;
        }
        if self.native
            || self.browser.is_some()
            || self.shelf_picker
            || self.network_picker
            || self.session.is_some()
            || !self.files.is_empty()
        {
            254.0
        } else {
            174.0
        }
    }

    pub(crate) fn prepare(&mut self) {
        if self.networks.is_empty() {
            self.networks = interfaces();
        }
        if self.destination.as_os_str().is_empty() {
            self.destination = known_downloads();
        }
        self.checked = None;
    }
    pub(crate) fn show_native(&mut self) {
        self.native = true;
    }
    pub(crate) fn add(&mut self, path: PathBuf) {
        if self.session.is_some() && !self.native {
            self.message = "结束分享后可更换文件".into();
            return;
        }
        if !path.is_file() {
            self.message = "请选择文件，文件夹可先压缩".into();
            return;
        }
        if !self.files.contains(&path) {
            self.files.push(path);
        }
    }
    pub(crate) fn tick(&mut self) -> bool {
        if let Some(s) = &self.session {
            while let Ok(event) = s.events.try_recv() {
                self.message = event;
            }
            if s.stop.load(Ordering::Acquire) || Instant::now() >= s.expires {
                self.session = None;
                self.texture = None;
            }
        }
        self.air.tick()
    }
    fn file_list(&mut self, ui: &mut egui::Ui, shelf: &[PathBuf]) {
        if let Some(browser) = &mut self.browser {
            if browser.ui(ui, &mut self.files) {
                self.browser = None;
            }
            return;
        }
        ui.horizontal(|ui| {
            ui.strong(format!("待发送 · {}", self.files.len()));
            if ui
                .selectable_label(self.shelf_picker, "从置物架选")
                .clicked()
            {
                self.shelf_picker = !self.shelf_picker;
            }
            if ui.small_button("浏览文件").clicked() {
                let dir = self
                    .destination
                    .parent()
                    .filter(|p| p.is_dir())
                    .map(Path::to_owned)
                    .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
                    .unwrap_or_default();
                self.browser = Some(browser::Browser::new(dir));
            }
        });
        if self.shelf_picker {
            if shelf.is_empty() {
                ui.weak("置物架为空，可以拖入文件");
            }
            for path in shelf.iter().filter(|p| p.is_file()) {
                let mut selected = self.files.contains(path);
                if ui
                    .checkbox(
                        &mut selected,
                        path.file_name().unwrap_or_default().to_string_lossy(),
                    )
                    .changed()
                {
                    if selected {
                        self.add(path.clone());
                    } else {
                        self.files.retain(|p| p != path);
                    }
                }
            }
        } else {
            if self.files.is_empty() {
                ui.weak("拖入文件");
            }
            self.files.retain(|p| {
                ui.horizontal(|ui| {
                    let remove = ui.small_button("×").on_hover_text("移除文件").clicked();
                    ui.add(
                        egui::Label::new(p.file_name().unwrap_or_default().to_string_lossy())
                            .truncate(),
                    );
                    !remove
                })
                .inner
            });
        }
    }
    pub(crate) fn ui(
        &mut self,
        ui: &mut egui::Ui,
        shelf: &[PathBuf],
        cmds: &mut Vec<crate::app::Cmd>,
    ) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.native, false, "扫码互传");
            ui.selectable_value(&mut self.native, true, "隔空投送");
            if self.destination.is_dir() && ui.small_button("收件目录").clicked() {
                cmds.push(crate::app::Cmd::Open(self.destination.clone()));
            }
        });
        ui.separator();
        if self.native {
            if self
                .checked
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(4))
            {
                self.radio = attached_radio();
                self.checked = Some(Instant::now());
            }
            self.air.ui(ui, self.radio, &self.files);
            if self.radio.is_some() {
                self.file_list(ui, shelf);
            }
        } else if let Some(s) = &self.session {
            let tex = self.texture.get_or_insert_with(|| {
                ui.ctx().load_texture(
                    "transfer-session-code",
                    s.qr.clone(),
                    egui::TextureOptions::NEAREST,
                )
            });
            ui.horizontal(|ui| {
                let size = s.qr.size[0] as f32 * (132.0 / s.qr.size[0] as f32).floor().max(1.0);
                ui.image((tex.id(), egui::Vec2::splat(size)));
                ui.vertical(|ui| {
                    ui.strong("分享中");
                    ui.label(format!(
                        "剩余 {} 分钟",
                        s.expires
                            .saturating_duration_since(Instant::now())
                            .as_secs()
                            .div_ceil(60)
                    ));
                    if ui.button("复制链接").clicked() {
                        ui.ctx().copy_text(s.url.clone());
                    }
                    if ui.button("结束分享").clicked() {
                        s.stop.store(true, Ordering::Release);
                    }
                });
            });
        } else {
            let selected = self
                .networks
                .get(self.selected)
                .map(|(_, addr)| addr.to_string())
                .unwrap_or_else(|| "无可用网络".into());
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(!self.networks.is_empty(), egui::Button::new("开始扫码互传"))
                    .clicked()
                {
                    match start(
                        self.networks[self.selected].1,
                        self.files.clone(),
                        self.destination.clone(),
                    ) {
                        Ok(session) => {
                            self.session = Some(session);
                            self.message.clear();
                        }
                        Err(e) => self.message = e,
                    }
                }
                if ui
                    .selectable_label(self.network_picker, selected)
                    .on_hover_text("选择局域网地址")
                    .clicked()
                {
                    self.network_picker = !self.network_picker;
                }
            });
            if self.network_picker {
                for (i, (name, addr)) in self.networks.iter().enumerate() {
                    if ui
                        .selectable_value(&mut self.selected, i, format!("{name} · {addr}"))
                        .clicked()
                    {
                        self.network_picker = false;
                    }
                }
                if ui.small_button("刷新网络").clicked() {
                    self.networks = interfaces();
                    self.selected = 0;
                }
            }
            self.file_list(ui, shelf);
        }
        if !self.message.is_empty() {
            ui.small(&self.message);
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

#[cfg(windows)]
pub(crate) unsafe fn instance_id(
    set: windows::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
    data: &windows::Win32::Devices::DeviceAndDriverInstallation::SP_DEVINFO_DATA,
) -> Option<String> {
    use windows::Win32::Devices::DeviceAndDriverInstallation::SetupDiGetDeviceInstanceIdW;
    let mut buf = [0u16; 512];
    let mut need = 0u32;
    SetupDiGetDeviceInstanceIdW(set, data, Some(&mut buf), Some(&mut need)).ok()?;
    Some(String::from_utf16_lossy(
        &buf[..(need as usize).saturating_sub(1)],
    ))
}
