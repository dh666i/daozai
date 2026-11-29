mod view;
use eframe::egui;
use std::{sync::mpsc, time::Duration};

#[derive(Clone)]
struct Endpoint {
    id: String,
    name: String,
    default: bool,
}
#[derive(Clone)]
struct Session {
    endpoint: String,
    id: String,
    group: String,
    name: String,
    volume: u32,
    muted: bool,
}
#[derive(Clone)]
struct AppVolume {
    group: String,
    name: String,
    members: Vec<Session>,
    volume: u32,
    muted: bool,
}
#[derive(Default)]
struct Snapshot {
    outputs: Vec<Endpoint>,
    apps: Vec<AppVolume>,
}
enum Action {
    Output(String),
    Volume(AppVolume, u32),
    Mute(AppVolume, bool),
    Refresh,
}

fn group_apps(sessions: Vec<Session>) -> Vec<AppVolume> {
    let mut groups = std::collections::BTreeMap::<String, AppVolume>::new();
    for s in sessions {
        let app = groups.entry(s.group.clone()).or_insert_with(|| AppVolume {
            group: s.group.clone(),
            name: s.name.clone(),
            members: Vec::new(),
            volume: 0,
            muted: true,
        });
        app.volume = app.volume.max(s.volume);
        app.muted &= s.muted;
        app.members.push(s);
    }
    let mut apps = groups.into_values().collect::<Vec<_>>();
    apps.sort_by_key(|s| s.name.to_lowercase());
    apps
}

#[cfg(windows)]
mod win {
    use super::*;
    use windows::{
        core::{IUnknown, IUnknown_Vtbl, Interface, Result, GUID, HRESULT, HSTRING, PCWSTR, PWSTR},
        Win32::{
            Media::Audio::*,
            System::Com::{
                CoCreateInstance, CoTaskMemFree, StructuredStorage::PropVariantToStringAlloc,
                CLSCTX_ALL, STGM_READ,
            },
            UI::Shell::PropertiesSystem::PROPERTYKEY,
        },
    };
    const F_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    // Windows desktop PolicyConfig client; SetDefaultEndpoint follows the ten format/property methods.
    #[repr(transparent)]
    #[derive(Clone)]
    struct Policy(IUnknown);
    #[repr(C)]
    struct PolicyVtbl {
        base: IUnknown_Vtbl,
        format_and_property_methods: [usize; 10],
        set_default: unsafe extern "system" fn(*mut std::ffi::c_void, PCWSTR, ERole) -> HRESULT,
        visibility: usize,
    }
    unsafe impl Interface for Policy {
        const IID: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
        type Vtable = PolicyVtbl;
    }
    unsafe fn string(p: PWSTR) -> String {
        let result = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.as_ptr().cast()));
        result
    }
    unsafe fn enumerator() -> Result<IMMDeviceEnumerator> {
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
    }
    unsafe fn sessions(
        d: &IMMDevice,
    ) -> Result<Vec<(String, IAudioSessionControl2, ISimpleAudioVolume)>> {
        let manager: IAudioSessionManager2 = d.Activate(CLSCTX_ALL, None)?;
        let list = manager.GetSessionEnumerator()?;
        let mut arr = Vec::new();
        for i in 0..list.GetCount()? {
            let Ok(s) = list.GetSession(i) else { continue };
            if s.GetState().ok() == Some(AudioSessionStateExpired) {
                continue;
            }
            let (Ok(c), Ok(v)) = (
                s.cast::<IAudioSessionControl2>(),
                s.cast::<ISimpleAudioVolume>(),
            ) else {
                continue;
            };
            if let Ok(id) = c.GetSessionInstanceIdentifier() {
                arr.push((string(id), c, v));
            }
        }
        Ok(arr)
    }
    pub fn snapshot() -> Result<Snapshot> {
        unsafe {
            let e = enumerator()?;
            let devs = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            let default = e
                .GetDefaultAudioEndpoint(eRender, eMultimedia)
                .and_then(|d| d.GetId())
                .map(|s| string(s))
                .unwrap_or_default();
            let mut out = Snapshot::default();
            let mut found_sessions = Vec::new();
            for i in 0..devs.GetCount()? {
                let Ok(d) = devs.Item(i) else { continue };
                let Ok(id) = d.GetId() else { continue };
                let id = string(id);
                let name = d
                    .OpenPropertyStore(STGM_READ)
                    .and_then(|p| p.GetValue(&F_NAME))
                    .and_then(|v| PropVariantToStringAlloc(&v))
                    .map(|s| string(s))
                    .unwrap_or_else(|_| "播放设备".into());
                for (sid, c, v) in sessions(&d).unwrap_or_default() {
                    let pid = c.GetProcessId().unwrap_or(0);
                    let label = c.GetDisplayName().map(|s| string(s)).unwrap_or_default();
                    let path = crate::system::process_image_path(pid);
                    let group = if pid == 0 {
                        "system".into()
                    } else {
                        path.as_ref()
                            .map(|p| p.to_lowercase())
                            .unwrap_or_else(|| format!("pid-{pid}"))
                    };
                    let label = if !label.trim().is_empty() && !label.starts_with('@') {
                        label
                    } else if pid == 0 {
                        "系统声音".into()
                    } else {
                        path.and_then(|p| {
                            std::path::Path::new(&p)
                                .file_stem()
                                .map(|n| n.to_string_lossy().into_owned())
                        })
                        .unwrap_or_else(|| format!("应用 {pid}"))
                    };
                    let (Ok(volume), Ok(muted)) = (v.GetMasterVolume(), v.GetMute()) else {
                        continue;
                    };
                    found_sessions.push(Session {
                        endpoint: id.clone(),
                        id: sid,
                        group,
                        name: label,
                        volume: (volume * 100.).round() as u32,
                        muted: muted.as_bool(),
                    });
                }
                out.outputs.push(Endpoint {
                    id: id.clone(),
                    name,
                    default: id == default,
                });
            }
            out.outputs
                .sort_by_key(|o| (!o.default, o.name.to_lowercase()));
            out.apps = group_apps(found_sessions);
            Ok(out)
        }
    }
    pub fn apply(a: &Action) -> Result<()> {
        unsafe {
            if matches!(a, Action::Refresh) {
                return Ok(());
            }
            let e = enumerator()?;
            if let Action::Output(id) = a {
                let name = HSTRING::from(id);
                let dev = e.GetDevice(&name)?;
                if dev.GetState()? != DEVICE_STATE_ACTIVE
                    || dev.cast::<IMMEndpoint>()?.GetDataFlow()? != eRender
                {
                    return Err(windows::core::Error::from_hresult(
                        windows::Win32::Foundation::E_INVALIDARG,
                    ));
                }
                let client: Policy = CoCreateInstance(
                    &GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9),
                    None,
                    CLSCTX_ALL,
                )?;
                let set = |name: &HSTRING, role| {
                    (client.vtable().set_default)(client.as_raw(), PCWSTR(name.as_ptr()), role).ok()
                };
                let mut previous = Vec::new();
                for role in [eConsole, eMultimedia, eCommunications] {
                    let old = e
                        .GetDefaultAudioEndpoint(eRender, role)
                        .and_then(|d| d.GetId())
                        .map(|s| string(s))
                        .ok();
                    if let Err(err) = set(&name, role) {
                        for (r, s) in previous.into_iter().rev() {
                            let _ = set(&s, r);
                        }
                        return Err(err);
                    }
                    if let Some(old) = old {
                        previous.push((role, HSTRING::from(old)));
                    }
                }
                return Ok(());
            }
            let group = match a {
                Action::Mute(s, _) | Action::Volume(s, _) => s,
                _ => return Ok(()),
            };
            let mut endpoints = std::collections::BTreeMap::<&str, Vec<&str>>::new();
            for session in &group.members {
                endpoints
                    .entry(&session.endpoint)
                    .or_default()
                    .push(&session.id);
            }
            let mut controls = Vec::new();
            for (endpoint, wanted) in endpoints {
                let Ok(device) = e.GetDevice(&HSTRING::from(endpoint)) else {
                    continue;
                };
                for (id, _, v) in sessions(&device)? {
                    if wanted.contains(&id.as_str()) {
                        controls.push((v.clone(), v.GetMasterVolume()?, v.GetMute()?));
                    }
                }
            }
            if controls.is_empty() {
                return Err(windows::core::Error::from_hresult(
                    windows::Win32::Foundation::ERROR_NOT_FOUND.to_hresult(),
                ));
            }
            for (i, (v, _, _)) in controls.iter().enumerate() {
                let changed = match a {
                    Action::Volume(_, n) => {
                        v.SetMasterVolume((*n).min(100) as f32 / 100., std::ptr::null())
                    }
                    Action::Mute(_, mute) => v.SetMute(*mute, std::ptr::null()),
                    _ => Ok(()),
                };
                if let Err(error) = changed {
                    for (old, level, muted) in &controls[..i] {
                        match a {
                            Action::Volume(..) => {
                                let _ = old.SetMasterVolume(*level, std::ptr::null());
                            }
                            Action::Mute(..) => {
                                let _ = old.SetMute(*muted, std::ptr::null());
                            }
                            _ => (),
                        }
                    }
                    return Err(error);
                }
            }
            Ok(())
        }
    }
    #[cfg(test)]
    mod tests {
        #[test]
        #[ignore = "reads real output devices without changing them"]
        fn local_outputs() {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(
                    None,
                    windows::Win32::System::Com::COINIT_MULTITHREADED,
                );
            }
            let s = super::snapshot().unwrap();
            assert!(!s.outputs.is_empty());
            assert_eq!(s.outputs.iter().filter(|e| e.default).count(), 1);
            println!(
                "{} playback endpoints, {} apps",
                s.outputs.len(),
                s.apps.len()
            );
        }
        #[test]
        #[ignore = "creates two silent audio sessions to verify per-app volume and mute"]
        fn silent_app_volume_and_mute() {
            use super::*;
            use windows::Win32::System::Com::{CoCreateGuid, CoInitializeEx, COINIT_MULTITHREADED};
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let e = enumerator().unwrap();
                let device = e.GetDefaultAudioEndpoint(eRender, eConsole).unwrap();
                let new_session = || {
                    let client: IAudioClient = device.Activate(CLSCTX_ALL, None).unwrap();
                    let format = client.GetMixFormat().unwrap();
                    let guid = CoCreateGuid().unwrap();
                    let result = client.Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        0,
                        1_000_000,
                        0,
                        format,
                        Some(&guid),
                    );
                    CoTaskMemFree(Some(format.cast()));
                    result.unwrap();
                    let volume: ISimpleAudioVolume = client.GetService().unwrap();
                    (client, volume)
                };
                let (_one, a) = new_session();
                let (_two, b) = new_session();
                let master = crate::system::Snapshot::read().volume;
                let own = std::env::current_exe()
                    .unwrap()
                    .to_string_lossy()
                    .to_lowercase();
                let group = snapshot()
                    .unwrap()
                    .apps
                    .into_iter()
                    .find(|g| g.group == own)
                    .unwrap();
                assert!(group.members.len() >= 2);
                apply(&Action::Volume(group.clone(), 34)).unwrap();
                for v in [&a, &b] {
                    assert!((v.GetMasterVolume().unwrap() - 0.34).abs() < 0.001);
                }
                apply(&Action::Mute(group, true)).unwrap();
                assert!(a.GetMute().unwrap().as_bool() && b.GetMute().unwrap().as_bool());
                assert_eq!(crate::system::Snapshot::read().volume, master);
            }
        }
    }
}

struct Worker {
    actions: mpsc::Sender<Action>,
    snapshots: mpsc::Receiver<(Option<Snapshot>, String)>,
}
impl Worker {
    fn start() -> Self {
        let (tx, rx) = mpsc::channel::<Action>();
        let (results, snapshots) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            #[cfg(windows)]
            {
                use windows::Win32::System::Com::*;
                if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
                    let _ = results.send((None, "无法访问 Windows 音频".into()));
                    return;
                }
                let mut message = String::new();
                loop {
                    match win::snapshot() {
                        Ok(s) => {
                            if results
                                .send((Some(s), std::mem::take(&mut message)))
                                .is_err()
                            {
                                break;
                            }
                        }
                        Err(e) => {
                            if results
                                .send((None, format!("读取播放设备失败：{e}")))
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                    match rx.recv_timeout(Duration::from_secs(2)) {
                        Ok(first) => {
                            let mut batch: Vec<Action> = Vec::new();
                            for action in std::iter::once(first).chain(rx.try_iter()) {
                                if let (
                                    Some(Action::Volume(prev, level)),
                                    Action::Volume(app, next),
                                ) = (batch.last_mut(), &action)
                                {
                                    if prev.group == app.group {
                                        *level = *next;
                                        continue;
                                    }
                                }
                                batch.push(action);
                            }
                            for action in batch {
                                if let Err(e) = win::apply(&action) {
                                    message = format!("音频操作失败：{e}");
                                }
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => (),
                        Err(_) => break,
                    }
                }
                unsafe {
                    CoUninitialize();
                }
            }
            #[cfg(not(windows))]
            {
                let _ = rx;
                let _ = results.send((None, "需要 Windows 音频服务".into()));
            }
        });
        Self {
            actions: tx,
            snapshots,
        }
    }
}
#[derive(Default)]
pub(crate) struct Mixer {
    view: view::MixerView,
    worker: Option<Worker>,
    data: Snapshot,
    loaded: bool,
    error: String,
}
impl Mixer {
    pub fn sleep(&mut self) {
        self.worker = None;
    }
    pub fn back(&mut self) -> bool {
        self.view.back()
    }
    pub fn ui(&mut self, ui: &mut egui::Ui) -> (egui::Id, f32) {
        let worker = self.worker.get_or_insert_with(Worker::start);
        while let Ok((snapshot, message)) = worker.snapshots.try_recv() {
            self.loaded = true;
            if let Some(snapshot) = snapshot {
                self.data = snapshot;
            }
            self.error = message;
        }
        let (scroll, action) = self.view.show(ui, &self.data, self.loaded, &self.error);
        if let Some(action) = action {
            if worker.actions.send(action).is_err() {
                self.error = "音频服务已断开".into();
                self.worker = None;
            }
        }
        scroll
    }
}

#[cfg(test)]
impl Mixer {
    pub(crate) fn fixture(&mut self, devices: bool, live: bool) {
        let outputs = [
            "扬声器 (Realtek USB Audio)",
            "SPDIF 接口 (Realtek USB Audio)",
            "入梦扬声器 (VB-Audio Cable A)",
            "头戴式耳机 (HyperX Virtual Surround Sound)",
        ];
        let apps = [
            "cloudmusic",
            "系统声音",
            "Microsoft Edge",
            "Discord",
            "一个用于检查超长名称的音频应用",
            "OBS Studio",
        ];
        self.data.outputs = outputs
            .iter()
            .enumerate()
            .map(|(i, name)| Endpoint {
                id: i.to_string(),
                name: name.to_string(),
                default: i == 0,
            })
            .collect();
        self.data.apps = group_apps(
            apps.iter()
                .enumerate()
                .map(|(i, name)| Session {
                    endpoint: "0".into(),
                    id: i.to_string(),
                    group: if i == 1 {
                        "system".into()
                    } else {
                        name.to_string()
                    },
                    name: name.to_string(),
                    volume: [68, 35, 86, 77, 23, 52][i],
                    muted: i == 3,
                })
                .collect(),
        );
        #[cfg(windows)]
        if live {
            use windows::Win32::System::Com::*;
            unsafe {
                let init = CoInitializeEx(None, COINIT_MULTITHREADED);
                if let Ok(snapshot) = win::snapshot() {
                    if !snapshot.outputs.is_empty() {
                        self.data = snapshot;
                    }
                }
                if init.is_ok() {
                    CoUninitialize();
                }
            }
        }
        #[cfg(not(windows))]
        let _ = live;
        self.view.choosing = devices;
        self.loaded = true;
        let (tx, _) = mpsc::channel();
        let (_, rx) = mpsc::sync_channel(1);
        self.worker = Some(Worker {
            actions: tx,
            snapshots: rx,
        });
    }
}
