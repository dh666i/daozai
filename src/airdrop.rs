//! AirDrop state displayed inside the island. The worker runs only after an explicit start.
use eframe::egui;
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::PathBuf, sync::mpsc};

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::host_entry;

#[derive(Default)]
pub(crate) struct AirDrop {
    #[cfg(windows)]
    worker: Option<win::Controller>,
    status: String,
    ready: bool,
    targets: BTreeMap<String, String>,
    incoming: BTreeMap<u64, (String, bool)>,
    job: Option<u64>,
    next_job: u64,
    activity: String,
    stopping: bool,
}

impl AirDrop {
    pub(crate) fn running(&self) -> bool {
        #[cfg(windows)]
        {
            self.worker.is_some()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
    fn event(&mut self, e: &Value) -> bool {
        let id = e["id"].as_u64().unwrap_or_default();
        match e["t"].as_str().unwrap_or("") {
            "status" => {
                self.ready = e["phase"] == "ready";
                self.status = match e["phase"].as_str() {
                    Some("ready") => "已就绪".into(),
                    Some("starting") => "正在启动无线连接…".into(),
                    Some("no_adapter") => "未检测到兼容网卡".into(),
                    Some("failed") => format!(
                        "连接失败 · {}",
                        e["detail"].as_str().unwrap_or("请重新启用")
                    ),
                    _ => "正在连接…".into(),
                };
            }
            "found" => {
                if let (Some(id), Some(name)) =
                    (e["target"]["id"].as_str(), e["target"]["name"].as_str())
                {
                    self.targets.insert(id.into(), name.into());
                }
            }
            "lost" => {
                if let Some(id) = e["id"].as_str() {
                    self.targets.remove(id);
                }
            }
            "lost_all" => self.targets.clear(),
            "incoming" => {
                let req = &e["req"];
                if let Some(id) = req["id"].as_u64() {
                    let sender = req["sender"].as_str().unwrap_or("Apple 设备");
                    let files = req["files"].as_array();
                    let count = files.map_or(0, Vec::len);
                    let first = files
                        .and_then(|fs| fs.first())
                        .and_then(|f| f["name"].as_str())
                        .unwrap_or("共享项目");
                    if count == 0
                        || files.is_some_and(|fs| fs.iter().any(|f| f["kind"] == "public.url"))
                    {
                        self.command(json!({"t":"answer","id":id,"accept":false}));
                        self.activity = "目前仅接收文件".into();
                        return false;
                    }
                    let text = format!(
                        "{sender} · {first}{}",
                        if count > 1 {
                            format!(" 等 {count} 项")
                        } else {
                            String::new()
                        }
                    );
                    let new = !self.incoming.contains_key(&id);
                    self.incoming.entry(id).or_insert((text, false));
                    return new;
                }
            }
            "withdrawn" | "receive_failed" | "received" | "urls" => {
                self.incoming.remove(&id);
                self.activity = match e["t"].as_str() {
                    Some("received") => format!(
                        "已保存 {} 个项目",
                        e["paths"].as_array().map_or(0, Vec::len)
                    ),
                    Some("receive_failed") => {
                        format!("接收失败 · {}", e["reason"].as_str().unwrap_or("传输中断"))
                    }
                    Some("withdrawn") => "对方已撤回".into(),
                    _ => "已结束接收".into(),
                };
            }
            "receive_progress" => {
                self.activity = format!(
                    "正在接收 · {}",
                    size(e["done"].as_u64().unwrap_or_default())
                )
            }
            "send_update" if self.job.is_some() && self.job == e["job"].as_u64() => {
                let state = &e["state"];
                let (label, finished) = match state["s"].as_str() {
                    Some("delivered") => ("文件已送达".into(), true),
                    Some("declined") => ("对方已拒绝".into(), true),
                    Some("cancelled") => ("已取消发送".into(), true),
                    Some("failed") => (
                        format!(
                            "发送失败 · {}",
                            state["reason"].as_str().unwrap_or("连接中断")
                        ),
                        true,
                    ),
                    Some("progress") => (
                        format!(
                            "正在发送 · {} / {}",
                            size(state["sent"].as_u64().unwrap_or(0)),
                            size(state["total"].as_u64().unwrap_or(0))
                        ),
                        false,
                    ),
                    Some("asking") => ("等待对方接受…".into(), false),
                    Some("packing") => ("正在准备文件…".into(), false),
                    _ => ("正在发送…".into(), false),
                };
                self.activity = label;
                if finished {
                    self.job = None;
                }
            }
            "error" => self.activity = e["message"].as_str().unwrap_or("隔空投送连接失败").into(),
            _ => {}
        }
        false
    }
    fn command(&mut self, msg: Value) -> bool {
        #[cfg(windows)]
        if let Some(w) = &self.worker {
            if w.tx.try_send(msg).is_ok() {
                return true;
            }
        }
        #[cfg(not(windows))]
        let _ = msg;
        self.activity = "后台暂时无法接收操作".into();
        false
    }
    pub fn tick(&mut self) -> bool {
        let mut incoming = false;
        #[cfg(windows)]
        while let Some(w) = &self.worker {
            match w.events.try_recv() {
                Ok(e) => incoming |= self.event(&e),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.ready = false;
                    self.targets.clear();
                    self.incoming.clear();
                    self.job = None;
                    self.status.clear();
                    self.stopping = false;
                }
            }
        }
        incoming
    }
    pub(crate) fn ui(&mut self, ui: &mut egui::Ui, radio: Option<&str>, files: &[PathBuf]) {
        let running = self.running();
        if let Some(name) = radio {
            ui.strong(name);
        } else {
            ui.strong("未检测到兼容的 USB 网卡");
        }
        if !running {
            if radio.is_none() {
                ui.small("支持 ipTIME BE6500UA 和 TP-Link Archer T3U Nano");
            } else {
                ui.small("Windows 11 · 开启蓝牙。启用后此 USB 网卡专用于隔空投送。");
            }
            #[cfg(windows)]
            if ui
                .add_enabled(radio.is_some(), egui::Button::new("启用隔空投送"))
                .clicked()
            {
                self.activity.clear();
                self.status = "正在等待系统授权…".into();
                self.worker = Some(win::Controller::start());
            }
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.strong(&self.status);
                if self.ready && ui.small_button("搜索附近设备").clicked() {
                    self.command(json!({"t":"discover","secs":45}));
                }
                if ui
                    .add_enabled(!self.stopping, egui::Button::new("停止"))
                    .clicked()
                {
                    self.stopping = self.command(json!({"t":"shutdown"}));
                    if self.stopping {
                        self.status = "正在停止…".into();
                    }
                }
            });
            let mut answer = None;
            for (&id, (details, accepted)) in &self.incoming {
                ui.label(details);
                ui.horizontal(|ui| {
                    if *accepted {
                        if ui.small_button("取消接收").clicked() {
                            answer = Some((id, "cancel_receive", false));
                        }
                    } else {
                        if ui.button("接收").clicked() {
                            answer = Some((id, "answer", true));
                        }
                        if ui.button("拒绝").clicked() {
                            answer = Some((id, "answer", false));
                        }
                    }
                });
            }
            if let Some((id, action, accept)) = answer {
                if self.command(json!({"t":action,"id":id,"accept":accept})) {
                    if accept {
                        if let Some(r) = self.incoming.get_mut(&id) {
                            r.1 = true;
                        }
                    } else {
                        self.incoming.remove(&id);
                    }
                }
            }
            if self.ready {
                if self.targets.is_empty() {
                    ui.weak("尚未发现附近的 Apple 设备");
                }
                let mut target = None;
                for (id, name) in &self.targets {
                    if ui
                        .add_enabled(
                            self.job.is_none() && !files.is_empty(),
                            egui::Button::new(format!("发送给 {name}")),
                        )
                        .clicked()
                    {
                        target = Some(json!({"id":id,"name":name}));
                    }
                }
                if let Some(target) = target {
                    self.next_job = self.next_job.wrapping_add(1);
                    if self.command(
                        json!({"t":"send","target":target,"files":files,"job":self.next_job}),
                    ) {
                        self.job = Some(self.next_job);
                        self.activity = "正在准备文件…".into();
                    }
                }
                if let Some(job) = self.job {
                    if ui.small_button("取消发送").clicked() {
                        self.command(json!({"t":"cancel","job":job}));
                    }
                }
            }
        }
        if !self.activity.is_empty() {
            ui.label(&self.activity);
        }
    }
}
fn size(n: u64) -> String {
    if n < 1_048_576 {
        format!("{:.0} KB", n as f64 / 1024.)
    } else {
        format!("{:.1} MB", n as f64 / 1_048_576.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shows_discovery_requests_withdrawals_and_progress_inside_the_island() {
        let mut a = AirDrop::default();
        a.event(&json!({"t":"status","phase":"ready"}));
        a.event(&json!({"t":"found","target":{"id":"m","name":"我的 iPhone"}}));
        assert!(a.ready);
        assert_eq!(a.targets.get("m").unwrap(), "我的 iPhone");
        let req = json!({"t":"incoming","req":{"id":8,"sender":"iPhone","files":[{"name":"照片.jpg","kind":"public.jpeg"}]}});
        assert!(a.event(&req));
        assert!(!a.event(&req));
        assert!(!a.incoming[&8].1);
        a.event(&json!({"t":"withdrawn","id":8}));
        assert!(a.incoming.is_empty());
        a.job = Some(18);
        a.event(
            &json!({"t":"send_update","job":18,"state":{"s":"progress","sent":1024,"total":4096}}),
        );
        assert!(a.activity.contains("1 KB / 4 KB"));
        a.event(&json!({"t":"send_update","job":18,"state":{"s":"delivered"}}));
        assert!(a.job.is_none());
        a.event(&json!({"t":"lost_all"}));
        assert!(a.targets.is_empty());
    }
}
