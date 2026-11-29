use eframe::egui;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

type Listing = io::Result<Vec<(PathBuf, bool)>>;

pub(super) struct Browser {
    dir: Option<PathBuf>,
    pending: Option<mpsc::Receiver<Listing>>,
    entries: Vec<(PathBuf, bool)>,
    shown: usize,
    error: String,
}
impl Browser {
    pub(super) fn new(dir: PathBuf) -> Self {
        let mut b = Self {
            dir: None,
            pending: None,
            entries: vec![],
            shown: 40,
            error: String::new(),
        };
        b.enter(Some(dir));
        b
    }
    fn enter(&mut self, dir: Option<PathBuf>) {
        self.dir = dir.clone();
        self.shown = 40;
        self.entries.clear();
        self.error.clear();
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(list(dir.as_deref()));
        });
    }
    pub(super) fn ui(&mut self, ui: &mut egui::Ui, selected: &mut Vec<PathBuf>) -> bool {
        let mut done = false;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.dir.is_some(), egui::Button::new("上一级"))
                .clicked()
            {
                self.enter(
                    self.dir
                        .as_deref()
                        .and_then(Path::parent)
                        .map(Path::to_owned),
                );
            }
            if ui.small_button("磁盘").clicked() {
                self.enter(None);
            }
            if ui.button(format!("完成 · {}", selected.len())).clicked() {
                done = true;
            }
        });
        if let Some(dir) = &self.dir {
            ui.add(egui::Label::new(dir.display().to_string()).truncate());
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(Ok(entries)) => {
                    self.entries = entries;
                    self.pending = None;
                }
                Ok(Err(e)) => {
                    self.error = e.to_string();
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = "读取目录失败".into();
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ui.spinner();
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                }
            }
        }
        if !self.error.is_empty() {
            ui.weak(&self.error);
        }
        let mut next = None;
        for (path, dir) in self.entries.iter().take(self.shown) {
            let label = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            if *dir {
                if ui.selectable_label(false, format!("›  {label}")).clicked() {
                    next = Some(path.clone());
                }
            } else {
                let mut checked = selected.contains(path);
                if ui.checkbox(&mut checked, label).changed() {
                    if checked {
                        selected.push(path.clone());
                    } else {
                        selected.retain(|p| p != path);
                    }
                }
            }
        }
        if self.shown < self.entries.len() && ui.small_button("查看更多").clicked() {
            self.shown += 40;
        }
        if let Some(dir) = next {
            self.enter(Some(dir));
        }
        done
    }
}
fn list(dir: Option<&Path>) -> Listing {
    if let Some(dir) = dir {
        let mut entries: Vec<_> = fs::read_dir(dir)?
            .filter_map(Result::ok)
            .filter_map(|e| {
                let kind = e.file_type().ok()?;
                (kind.is_dir() || kind.is_file()).then(|| (e.path(), kind.is_dir()))
            })
            .collect();
        entries.sort_by(|(a, ad), (b, bd)| bd.cmp(ad).then_with(|| a.cmp(b)));
        Ok(entries)
    } else {
        #[cfg(windows)]
        {
            let drives = unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
            Ok((0..26)
                .filter(|n| drives & (1 << n) != 0)
                .map(|n| (PathBuf::from(format!("{}:\\", (b'A' + n) as char)), true))
                .collect())
        }
        #[cfg(not(windows))]
        {
            Ok(vec![(PathBuf::from("/"), true)])
        }
    }
}
