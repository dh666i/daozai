//! Opt-in, loopback-only bridge to the Daozai browser download extension.
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    fs,
    io::Read,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tiny_http::{Header, Method, Request, Response, Server};

const PORT: u16 = 47839;
const ALIVE: Duration = Duration::from_secs(90);
#[derive(Clone, Debug, Deserialize)]
struct Item {
    id: i32,
    name: String,
    #[serde(default)]
    path: String,
    state: String,
    received: u64,
    total: i64,
    #[serde(default)]
    speed: u64,
    #[serde(default)]
    eta: i64,
    #[serde(default)]
    paused: bool,
    #[serde(default)]
    resumable: bool,
}
#[derive(Deserialize)]
struct Sync {
    client: String,
    browser: String,
    items: Vec<Item>,
    #[serde(default)]
    error: String,
    #[serde(default)]
    ack: Vec<u64>,
}
#[derive(Clone, Serialize)]
struct Action {
    seq: u64,
    id: i32,
    action: String,
}
struct Client {
    browser: String,
    at: Instant,
    items: Vec<Item>,
    pending: VecDeque<Action>,
    error: String,
}
#[derive(Default)]
struct Hub {
    clients: HashMap<String, Client>,
    seq: u64,
    completed: VecDeque<String>,
}
impl Hub {
    fn sync(&mut self, msg: Sync, now: Instant) -> Result<Vec<Action>, ()> {
        if msg.client.len() > 64
            || msg.client.len() < 8
            || !msg
                .client
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || msg.items.len() > 30
            || msg.browser.len() > 64
            || msg.error.len() > 512
            || msg.ack.len() > 64
            || msg.items.iter().any(|d| {
                d.id < 0
                    || d.name.len() > 1024
                    || d.path.len() > 8192
                    || !matches!(d.state.as_str(), "in_progress" | "complete" | "interrupted")
            })
        {
            return Err(());
        }
        self.clients
            .retain(|_, c| now.saturating_duration_since(c.at) < Duration::from_secs(1800));
        if !self.clients.contains_key(&msg.client) && self.clients.len() >= 8 {
            return Err(());
        }
        let c = self.clients.entry(msg.client).or_insert_with(|| Client {
            browser: String::new(),
            at: now,
            items: vec![],
            pending: VecDeque::new(),
            error: String::new(),
        });
        if now.saturating_duration_since(c.at) < ALIVE {
            for item in &msg.items {
                if item.state == "complete"
                    && c.items
                        .iter()
                        .any(|old| old.id == item.id && old.state == "in_progress")
                {
                    if self.completed.len() == 16 {
                        self.completed.pop_front();
                    }
                    self.completed.push_back(item.name.clone());
                }
            }
        }
        c.at = now;
        c.browser = msg.browser;
        c.items = msg.items;
        c.error = msg.error;
        c.pending
            .retain(|a| !msg.ack.contains(&a.seq) && c.items.iter().any(|it| it.id == a.id));
        Ok(c.pending.iter().cloned().collect())
    }
    fn command(&mut self, client: &str, id: i32, action: &str) {
        let Some(c) = self.clients.get_mut(client) else {
            return;
        };
        if c.at.elapsed() > ALIVE || c.pending.iter().any(|p| p.id == id) || c.pending.len() >= 32 {
            return;
        }
        let Some(item) = c.items.iter().find(|it| it.id == id) else {
            return;
        };
        let allowed = match action {
            "pause" => item.state == "in_progress" && !item.paused,
            "resume" => item.paused || item.state == "interrupted" && item.resumable,
            "cancel" => item.state == "in_progress",
            _ => false,
        };
        if allowed {
            self.seq += 1;
            c.pending.push_back(Action {
                seq: self.seq,
                id,
                action: action.into(),
            });
        }
    }
    fn progress(&self) -> Option<Option<f32>> {
        self.clients
            .values()
            .filter(|c| c.at.elapsed() < ALIVE)
            .flat_map(|c| &c.items)
            .filter(|d| d.state == "in_progress" && !d.paused)
            .max_by_key(|d| d.id)
            .map(|d| {
                (d.total > 0).then(|| (d.received as f64 / d.total as f64).clamp(0.0, 1.0) as f32)
            })
    }
}

fn handle(mut req: Request, token: &str, hub: &Mutex<Hub>) {
    let field = |key: &str| {
        req.headers()
            .iter()
            .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(key))
            .map(|h| h.value.as_str().to_owned())
    };
    let origin = field("Origin");
    let is_extension = origin.as_deref().is_some_and(|s| {
        s.strip_prefix("chrome-extension://")
            .is_some_and(|id| id.len() == 32 && id.bytes().all(|c| (b'a'..=b'p').contains(&c)))
    });
    if field("Host").as_deref() != Some(&format!("127.0.0.1:{PORT}"))
        || req.url() != "/v1/sync"
        || origin.is_some() && !is_extension
    {
        let _ = req.respond(Response::empty(403));
        return;
    }
    let hdr = |k: &str, v: &str| Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap();
    if *req.method() == Method::Options && is_extension {
        let _ = req.respond(
            Response::empty(204)
                .with_header(hdr(
                    "Access-Control-Allow-Origin",
                    origin.as_deref().unwrap_or(""),
                ))
                .with_header(hdr("Access-Control-Allow-Methods", "POST"))
                .with_header(hdr(
                    "Access-Control-Allow-Headers",
                    "Authorization, Content-Type",
                )),
        );
        return;
    }
    if *req.method() != Method::Post
        || field("Authorization").as_deref() != Some(&format!("Bearer {token}"))
    {
        let _ = req.respond(Response::empty(403));
        return;
    }
    if req.body_length().is_none_or(|n| n > 160 * 1024) {
        let _ = req.respond(Response::empty(413));
        return;
    }
    let parsed = serde_json::from_reader::<_, Sync>(req.as_reader().take(160 * 1024 + 1));
    let result = parsed
        .ok()
        .and_then(|m| hub.lock().ok()?.sync(m, Instant::now()).ok());
    if let Some(actions) = result {
        let mut response =
            Response::from_string(serde_json::json!({"actions":actions}).to_string())
                .with_header(hdr("Content-Type", "application/json"))
                .with_header(hdr("Cache-Control", "no-store"));
        if let Some(o) = origin {
            response.add_header(hdr("Access-Control-Allow-Origin", &o));
        }
        let _ = req.respond(response);
    } else {
        let _ = req.respond(Response::empty(400));
    }
}

struct Bridge {
    stop: Arc<AtomicBool>,
    token: String,
    hub: Arc<Mutex<Hub>>,
}
impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
impl Bridge {
    fn start(dir: &std::path::Path) -> Result<Self, String> {
        let key = dir.join("download-pairing.txt");
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let token = match fs::read_to_string(&key) {
            Ok(t)
                if t.len() == 32
                    && t.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') =>
            {
                t
            }
            _ => {
                let t = crate::transfer::random_code().map_err(|e| e.to_string())?;
                crate::model::atomic_write(&key, t.as_bytes()).map_err(|e| e.to_string())?;
                t
            }
        };
        let listener = std::net::TcpListener::bind(("127.0.0.1", PORT))
            .map_err(|e| format!("浏览器连接端口不可用：{e}"))?;
        let srv = Server::from_listener(listener, None).map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let hub = Arc::new(Mutex::new(Hub::default()));
        let (s, h, key) = (stop.clone(), hub.clone(), token.clone());
        thread::Builder::new()
            .name("daozai-downloads".into())
            .spawn(move || {
                while !s.load(Ordering::Acquire) {
                    match srv.recv_timeout(Duration::from_millis(150)) {
                        Ok(Some(req)) => handle(req, &key, &h),
                        Ok(None) => (),
                        Err(_) => break,
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { stop, hub, token })
    }
}
const ADDON: &[(&str, &str)] = &[
    (
        "manifest.json",
        include_str!("../browser-extension/manifest.json"),
    ),
    ("worker.js", include_str!("../browser-extension/worker.js")),
    ("pair.html", include_str!("../browser-extension/pair.html")),
    ("pair.js", include_str!("../browser-extension/pair.js")),
];
fn extension_folder() -> Result<PathBuf, String> {
    let path = crate::model::config_dir().join("browser-extension");
    fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    for &(name, body) in ADDON {
        crate::model::atomic_write(&path.join(name), body.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(path)
}
fn bytes(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.1} GB", n as f64 / (1u64 << 30) as f64)
    } else if n >= 1 << 20 {
        format!("{:.1} MB", n as f64 / (1u64 << 20) as f64)
    } else {
        format!("{:.0} KB", n as f64 / 1024.)
    }
}
#[derive(Default)]
pub(crate) struct Downloads {
    bridge: Option<Bridge>,
    attempted: bool,
    message: String,
}
impl Downloads {
    pub(crate) fn tick(&mut self, on: bool) {
        if !on {
            self.bridge = None;
            self.attempted = false;
            return;
        }
        if !self.attempted {
            self.attempted = true;
            match Bridge::start(&crate::model::config_dir()) {
                Ok(b) => {
                    self.bridge = Some(b);
                    self.message.clear()
                }
                Err(e) => self.message = e,
            }
        }
    }
    pub(crate) fn progress(&self) -> Option<Option<f32>> {
        self.bridge.as_ref()?.hub.lock().ok()?.progress()
    }
    pub(crate) fn take_completed(&self) -> Vec<String> {
        self.bridge
            .as_ref()
            .and_then(|b| b.hub.lock().ok())
            .map(|mut h| h.completed.drain(..).collect())
            .unwrap_or_default()
    }
    pub(crate) fn ui(
        &mut self,
        ui: &mut egui::Ui,
        enabled: &mut bool,
        cmds: &mut Vec<crate::app::Cmd>,
    ) -> bool {
        let initial = *enabled;
        ui.checkbox(enabled, "浏览器下载上岛");
        if *enabled && self.bridge.is_none() && self.attempted && ui.button("重试连接").clicked()
        {
            self.attempted = false;
        }
        if let Some(b) = &self.bridge {
            let disconnected = b.hub.lock().map(|h| h.clients.is_empty()).unwrap_or(true);
            egui::CollapsingHeader::new("配对 Chrome / Edge").default_open(disconnected).show(ui,|ui|{
                ui.label("在浏览器扩展管理页启用开发者模式，选择「加载已解压的扩展」，然后在岛仔扩展中粘贴配对码。");
                ui.horizontal_wrapped(|ui|{
                    if ui.button("打开扩展目录").clicked(){match extension_folder(){Ok(p)=>cmds.push(crate::app::Cmd::Open(p)),Err(e)=>self.message=e}}
                    if ui.button("复制配对码").clicked(){ui.ctx().copy_text(b.token.clone());self.message="配对码已复制".into();}
                });
            });
            ui.separator();
            let mut actions = vec![];
            if let Ok(mut hub) = b.hub.lock() {
                if hub.clients.values().all(|c| c.items.is_empty()) {
                    ui.weak("暂无下载任务");
                }
                for (id, c) in &hub.clients {
                    let online = c.at.elapsed() < ALIVE;
                    for item in &c.items {
                        ui.label(egui::RichText::new(&item.name).strong());
                        let state = if !online {
                            "浏览器已离线"
                        } else if item.state == "complete" {
                            "已完成"
                        } else if item.paused {
                            "已暂停"
                        } else if item.state == "interrupted" {
                            "已中断"
                        } else {
                            "下载中"
                        };
                        ui.small(format!(
                            "{} · {} · {}{}{}",
                            c.browser,
                            state,
                            bytes(item.received),
                            if item.speed > 0 && !item.paused && item.state == "in_progress" {
                                format!(" · {}/s", bytes(item.speed))
                            } else {
                                String::new()
                            },
                            if item.eta > 0 && !item.paused && item.state == "in_progress" {
                                format!(" · 剩余 {} 秒", item.eta)
                            } else {
                                String::new()
                            }
                        ));
                        if item.total > 0 {
                            ui.add(
                                egui::ProgressBar::new(
                                    (item.received as f32 / item.total as f32).clamp(0., 1.),
                                )
                                .show_percentage(),
                            );
                        }
                        ui.horizontal(|ui| {
                            if item.state == "in_progress" || item.resumable {
                                let (action, label) = if item.paused || item.state == "interrupted"
                                {
                                    ("resume", "继续")
                                } else {
                                    ("pause", "暂停")
                                };
                                let ready = online && !c.pending.iter().any(|p| p.id == item.id);
                                if ui.add_enabled(ready, egui::Button::new(label)).clicked() {
                                    actions.push((id.clone(), item.id, action));
                                }
                                if item.state == "in_progress"
                                    && ui
                                        .add_enabled(ready, egui::Button::new("取消下载"))
                                        .clicked()
                                {
                                    actions.push((id.clone(), item.id, "cancel"));
                                }
                            }
                            if item.state == "complete" {
                                let p = PathBuf::from(&item.path);
                                if p.is_absolute() && !item.path.starts_with(r"\\") {
                                    if ui.button("在文件夹中显示").clicked() {
                                        cmds.push(crate::app::Cmd::Reveal(p.clone()));
                                    }
                                    if ui.button("打开文件").clicked() {
                                        cmds.push(crate::app::Cmd::Open(p));
                                    }
                                }
                            }
                        });
                        ui.separator();
                    }
                    if !c.error.is_empty() {
                        ui.label(&c.error);
                    }
                }
                for (c, id, a) in actions {
                    hub.command(&c, id, a);
                }
            }
        }
        if !self.message.is_empty() {
            ui.small(&self.message);
        }
        ui.ctx().request_repaint_after(Duration::from_millis(700));
        initial != *enabled
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample(paused: bool) -> Sync {
        serde_json::from_value(serde_json::json!({"client":"sample-1","browser":"Edge","items":[{"id":2,"name":"a","state":"in_progress","received":25,"total":100,"paused":paused}]})).unwrap()
    }
    #[test]
    fn route_commands_by_profile_deduplicate_and_ack() {
        let mut h = Hub::default();
        h.sync(sample(false), Instant::now()).unwrap();
        assert_eq!(h.progress(), Some(Some(0.25)));
        h.command("other", 2, "pause");
        h.command("sample-1", 2, "pause");
        h.command("sample-1", 2, "pause");
        let a = h.sync(sample(false), Instant::now()).unwrap();
        assert_eq!(a.len(), 1);
        let mut msg = sample(true);
        msg.ack = vec![a[0].seq];
        assert!(h.sync(msg, Instant::now()).unwrap().is_empty());
        assert_eq!(h.progress(), None);
    }
    #[test]
    #[ignore = "uses an isolated Chromium profile and local test downloads; requires Python Playwright"]
    fn real_browser_download_lifecycle() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let dir = tempfile::tempdir().unwrap();
        let bridge = Bridge::start(dir.path()).unwrap();
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/extension_download_e2e.py");
        let mut child = Command::new("python")
            .arg(script)
            .arg(dir.path())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "{}", bridge.token).unwrap();
        let mut stage = 0;
        let start = Instant::now();
        loop {
            if start.elapsed() > Duration::from_secs(90) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("browser timed out at stage {stage}");
            }
            {
                let mut h = bridge.hub.lock().unwrap();
                let next = h.clients.iter().find_map(|(key, client)| {
                    client.items.iter().find_map(|d| {
                        let action = match (stage, d.name.as_str(), d.state.as_str(), d.paused) {
                            (0, "daozai-roundtrip.txt", "in_progress", false) if d.received > 0 => {
                                Some("pause")
                            }
                            (1, "daozai-roundtrip.txt", "in_progress", true) => Some("resume"),
                            (2, "daozai-roundtrip.txt", "complete", false) => Some("complete"),
                            (3, "daozai-cancel.txt", "in_progress", false) => Some("cancel"),
                            (4, "daozai-cancel.txt", "interrupted", _) => Some("done"),
                            _ => None,
                        }?;
                        Some((key.clone(), d.id, action))
                    })
                });
                if let Some((client, id, action)) = next {
                    if action == "complete" {
                        assert_eq!(
                            h.completed.pop_front().as_deref(),
                            Some("daozai-roundtrip.txt")
                        );
                    } else if action != "done" {
                        h.command(&client, id, action);
                    }
                    stage += 1;
                }
            }
            if let Some(exit) = child.try_wait().unwrap() {
                assert!(exit.success(), "browser exited at stage {stage}");
                assert_eq!(stage, 5);
                break;
            }
            thread::sleep(Duration::from_millis(40));
        }
    }
}
