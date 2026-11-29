use super::*;
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::AsRawHandle,
        process::CommandExt,
    },
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions},
    sync::mpsc as channel,
    time::timeout,
};
use windows::{
    core::{w, PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        Security::{ImpersonateLoggedOnUser, RevertToSelf, TOKEN_DUPLICATE, TOKEN_QUERY},
        System::{
            Com::CoTaskMemFree,
            Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId},
            RemoteDesktop::ProcessIdToSessionId,
            Threading::*,
        },
        UI::{
            Shell::{
                FOLDERID_ProgramFiles, SHGetKnownFolderPath, ShellExecuteExW, KF_FLAG_DEFAULT,
                SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
            },
            WindowsAndMessaging::SW_HIDE,
        },
    },
};

const TIMEOUT: Duration = Duration::from_secs(20);
const PAYLOAD: &[(&str, &[u8], &str)] = &[
    (
        "WirDrop.exe",
        include_bytes!("../../assets/airdrop/WirDrop.exe.gz"),
        "004436a52f89e1cb151f683fad356c4bca398be1f10c7686de7e0676091a3989",
    ),
    (
        "usbfwd.exe",
        include_bytes!("../../assets/airdrop/usbfwd.exe.gz"),
        "db237bfadb3ef82ff404d0f8597cc94cfb3283529d59060cac6ad49313a827c2",
    ),
    (
        "wintun.dll",
        include_bytes!("../../assets/airdrop/wintun.dll.gz"),
        "e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce",
    ),
];
fn unpack(dir: &Path) -> io::Result<()> {
    for &(name, compressed, expected) in PAYLOAD {
        let mut bytes = Vec::new();
        flate2::read::GzDecoder::new(compressed).read_to_end(&mut bytes)?;
        let digest = ring::digest::digest(&ring::digest::SHA256, &bytes);
        let actual: String = digest.as_ref().iter().map(|x| format!("{x:02x}")).collect();
        if actual != expected {
            return Err(io::Error::other("内置隔空投送组件校验失败"));
        }
        File::create_new(dir.join(name))?.write_all(&bytes)?;
    }
    Ok(())
}
struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
fn checked<T>(v: windows::core::Result<T>) -> io::Result<T> {
    v.map_err(io::Error::from)
}
fn denied(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, s)
}
fn runtime() -> io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}
fn name(token: &str) -> io::Result<String> {
    if token.len() != 32
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(denied("会话无效"));
    }
    Ok(format!(r"\\.\pipe\Daozai.AirDrop.{token}"))
}
fn inner_name() -> io::Result<String> {
    let mut id = 0;
    checked(unsafe { ProcessIdToSessionId(std::process::id(), &mut id) })?;
    Ok(format!(r"\\.\pipe\WirDrop.{id}"))
}
fn server(name: &str) -> io::Result<NamedPipeServer> {
    ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .max_instances(1)
        .create(name)
}
async fn connect_child(pipe: &NamedPipeServer, pid: u32) -> io::Result<()> {
    timeout(TIMEOUT, async {
        loop {
            pipe.connect().await?;
            let mut actual = 0;
            checked(unsafe {
                GetNamedPipeClientProcessId(HANDLE(pipe.as_raw_handle()), &mut actual)
            })?;
            if actual == pid {
                return Ok(());
            }
            pipe.disconnect()?;
        }
    })
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "连接隔空投送后台超时"))?
}
async fn send(w: &mut (impl AsyncWrite + Unpin), v: &Value) -> io::Result<()> {
    let mut data = serde_json::to_vec(v)?;
    data.push(b'\n');
    w.write_all(&data).await
}
fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}
fn launch_host(token: &str) -> io::Result<Owned> {
    let exe = wide(std::env::current_exe()?.as_os_str());
    let args = wide(format!("--airdrop-host {token} {}", std::process::id()).as_ref());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    checked(unsafe { ShellExecuteExW(&mut info) })?;
    if info.hProcess.is_invalid() {
        return Err(io::Error::other("Windows 未启动隔空投送后台"));
    }
    Ok(Owned(info.hProcess))
}

pub(super) struct Controller {
    pub tx: channel::Sender<Value>,
    pub events: mpsc::Receiver<Value>,
}
impl Controller {
    pub fn start() -> Self {
        let (tx, mut commands) = channel::channel::<Value>(16);
        let (out, events) = mpsc::channel();
        std::thread::spawn(move || {
            let result = runtime().and_then(|runtime| {
                runtime.block_on(async {
                    let token = crate::transfer::random_code()?;
                    let pipe = server(&name(&token)?)?;
                    let host = launch_host(&token)?;
                    connect_child(&pipe, unsafe { GetProcessId(host.0) }).await?;
                    let (r, mut w) = tokio::io::split(pipe);
                    let mut lines = BufReader::new(r).lines();
                    send(
                        &mut w,
                        &json!({"t":"start","destination":crate::transfer::known_downloads()}),
                    )
                    .await?;
                    loop {
                        tokio::select! {
                            line=lines.next_line()=>match line?{
                                Some(s)=>{if out.send(serde_json::from_str(&s)?).is_err(){break;}},
                                None=>break,
                            },
                            action=commands.recv()=>match action{
                                Some(v)=>send(&mut w,&v).await?,
                                None=>{let _=send(&mut w,&json!({"t":"shutdown"})).await;break;}
                            }
                        }
                    }
                    Ok(())
                })
            });
            if let Err(error) = result {
                let message = if error.raw_os_error() == Some(1223) {
                    "已取消系统授权".into()
                } else {
                    error.to_string()
                };
                let _ = out.send(json!({"t":"error","message":message}));
            }
        });
        Self { tx, events }
    }
}

// All user file access (including following a selected shortcut or junction) uses the
// original island process's token. Only the temporary radio files need elevated access.
struct User(Owned);
impl User {
    fn from_peer(pid: u32) -> io::Result<Self> {
        let p = Owned(checked(unsafe {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
        })?);
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        checked(unsafe {
            QueryFullProcessImageNameW(p.0, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len)
        })?;
        let other = PathBuf::from(OsString::from_wide(&path[..len as usize]));
        if fs::canonicalize(other)? != fs::canonicalize(std::env::current_exe()?)? {
            return Err(denied("岛仔进程身份不匹配"));
        }
        let mut token = HANDLE::default();
        checked(unsafe { OpenProcessToken(p.0, TOKEN_QUERY | TOKEN_DUPLICATE, &mut token) })?;
        Ok(Self(Owned(token)))
    }
    fn protect(&self, dir: &Path) -> io::Result<()> {
        use windows::Win32::{
            Foundation::{LocalFree, HLOCAL},
            Security::{
                Authorization::{
                    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                    SDDL_REVISION_1,
                },
                GetTokenInformation, SetFileSecurityW, TokenUser, DACL_SECURITY_INFORMATION,
                OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
                PSECURITY_DESCRIPTOR, TOKEN_USER,
            },
        };
        let mut size = 0;
        let _ = unsafe { GetTokenInformation(self.0 .0, TokenUser, None, 0, &mut size) };
        let mut words = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
        checked(unsafe {
            GetTokenInformation(
                self.0 .0,
                TokenUser,
                Some(words.as_mut_ptr().cast()),
                size,
                &mut size,
            )
        })?;
        let sid = unsafe { (*words.as_ptr().cast::<TOKEN_USER>()).User.Sid };
        let mut sid_str = PWSTR::null();
        checked(unsafe { ConvertSidToStringSidW(sid, &mut sid_str) })?;
        let user_sid = unsafe { sid_str.to_string() };
        unsafe {
            let _ = LocalFree(HLOCAL(sid_str.0.cast()));
        }
        let sddl = format!(
            "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FRFX;;;{})",
            user_sid.map_err(io::Error::other)?
        );
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let data = wide(sddl.as_ref());
        checked(unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(data.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        })?;
        let folder = wide(dir.as_os_str());
        let result = unsafe {
            SetFileSecurityW(
                PCWSTR(folder.as_ptr()),
                OWNER_SECURITY_INFORMATION
                    | DACL_SECURITY_INFORMATION
                    | PROTECTED_DACL_SECURITY_INFORMATION,
                sd,
            )
            .ok()
        };
        unsafe {
            let _ = LocalFree(HLOCAL(sd.0));
        }
        checked(result)
    }
    fn access<T>(&self, f: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        checked(unsafe { ImpersonateLoggedOnUser(self.0 .0) })?;
        struct Revert;
        impl Drop for Revert {
            fn drop(&mut self) {
                if unsafe { RevertToSelf() }.is_err() {
                    std::process::abort();
                }
            }
        }
        let _scope = Revert;
        f()
    }
}
fn protected_root() -> io::Result<PathBuf> {
    let path =
        checked(unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None) })?;
    let result = PathBuf::from(OsString::from_wide(unsafe { path.as_wide() }));
    unsafe { CoTaskMemFree(Some(path.0.cast())) };
    Ok(result)
}
fn local_file(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
        && path.is_absolute()
}
fn stage_files(v: &Value, user: &User, work: &Path) -> io::Result<Vec<PathBuf>> {
    let list: Vec<PathBuf> = serde_json::from_value(v.clone())?;
    if list.is_empty() || list.len() > 512 {
        return Err(io::Error::other("请选择 1 至 512 个文件"));
    }
    fs::create_dir(work)?;
    let mut staged = Vec::new();
    for (i, src) in list.iter().enumerate() {
        let name = src
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| crate::transfer::valid_name(s))
            .ok_or_else(|| denied("文件名无效"))?;
        if !local_file(src) {
            return Err(denied("请选择本地磁盘上的文件"));
        }
        let mut input = user.access(|| File::open(src))?;
        if !input.metadata()?.is_file() {
            return Err(denied("请选择文件"));
        }
        let folder = work.join(i.to_string());
        fs::create_dir(&folder)?;
        let dest = folder.join(name);
        io::copy(&mut input, &mut File::create_new(&dest)?)?;
        staged.push(dest);
    }
    Ok(staged)
}
fn original_name(name: &str, n: usize) -> String {
    if n == 0 {
        return name.to_owned();
    }
    let p = Path::new(name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    match p.extension().and_then(|s| s.to_str()) {
        Some(ext) => format!("{stem} ({n}).{ext}"),
        None => format!("{name} ({n})"),
    }
}
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    let m = fs::symlink_metadata(from)?;
    if m.file_attributes() & 0x400 != 0 {
        return Err(denied("无法保存重解析点"));
    }
    if m.is_dir() {
        fs::create_dir(to)?;
        for item in fs::read_dir(from)? {
            let e = item?;
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        }
    } else if m.is_file() {
        io::copy(&mut File::open(from)?, &mut File::create_new(to)?)?;
    } else {
        return Err(denied("不支持的文件类型"));
    }
    Ok(())
}
fn publish(paths: &[PathBuf], inbox: &Path, dest: &Path) -> io::Result<Vec<PathBuf>> {
    fs::create_dir_all(dest)?;
    let real = fs::canonicalize(inbox)?;
    let mut result = Vec::new();
    for src in paths {
        let source = fs::canonicalize(src)?;
        if !source.starts_with(&real) || source == real {
            return Err(denied("来件路径无效"));
        }
        let name = src
            .file_name()
            .and_then(|v| v.to_str())
            .filter(|v| crate::transfer::valid_name(v))
            .ok_or_else(|| denied("来件名称无效"))?;
        let tmp = tempfile::tempdir_in(dest)?;
        let tmpfile = tmp.path().join("item");
        copy_tree(&source, &tmpfile)?;
        let wide_tmp = wide(tmpfile.as_os_str());
        for i in 0.. {
            let output = dest.join(original_name(name, i));
            let wide_out = wide(output.as_os_str());
            // MoveFileW deliberately has no replace-existing flag.
            match unsafe {
                windows::Win32::Storage::FileSystem::MoveFileW(
                    PCWSTR(wide_tmp.as_ptr()),
                    PCWSTR(wide_out.as_ptr()),
                )
            } {
                Ok(()) => {
                    result.push(output);
                    break;
                }
                Err(e) if [80, 183].contains(&(e.code().0 & 0xffff)) => continue,
                Err(e) => return Err(io::Error::from(e)),
            }
        }
    }
    Ok(result)
}
fn exe(dir: &Path) -> Command {
    let mut cmd = Command::new(dir.join("WirDrop.exe"));
    cmd.current_dir(dir)
        .env("LOCALAPPDATA", dir)
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}
struct Engine(Child);
impl Drop for Engine {
    fn drop(&mut self) {
        for _ in 0..35 {
            if self.0.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn setup(dir: &Path, on: bool) -> io::Result<()> {
    if exe(dir)
        .args(["--setup", "--driver", if on { "on" } else { "off" }])
        .status()?
        .success()
    {
        Ok(())
    } else {
        Err(io::Error::other("Windows 无法切换 USB 网卡驱动"))
    }
}
struct Binding {
    dir: PathBuf,
    unit: String,
    restore: bool,
}
impl Drop for Binding {
    fn drop(&mut self) {
        if self.restore && crate::transfer::single_radio().is_some_and(|(id, _)| id == self.unit) {
            let _ = setup(&self.dir, false);
        }
    }
}

async fn run_session(
    socket: &mut tokio::net::windows::named_pipe::NamedPipeClient,
    user: &User,
) -> io::Result<()> {
    let (ui_r, mut ui_w) = tokio::io::split(socket);
    let mut ui = BufReader::new(ui_r).lines();
    let first = timeout(TIMEOUT, ui.next_line())
        .await
        .map_err(io::Error::other)??
        .ok_or_else(|| denied("会话已关闭"))?;
    let config: Value = serde_json::from_str(&first)?;
    let dest = PathBuf::from(config["destination"].as_str().unwrap_or_default());
    if config["t"] != "start" || !dest.is_absolute() {
        return Err(denied("无效的收件目录"));
    }
    let (unit, bound) = crate::transfer::single_radio()
        .ok_or_else(|| io::Error::other("请连接一块兼容的专用 USB 网卡"))?;
    let inner = server(&inner_name()?)
        .map_err(|_| io::Error::other("隔空投送通道已占用，请先退出正在运行的 WirDrop"))?;
    let runtime = tempfile::Builder::new()
        .prefix("Daozai-AirDrop-")
        .tempdir_in(protected_root()?)?;
    let dir = runtime.path();
    user.protect(dir)?;
    unpack(dir)?;
    let inbox = dir.join("Incoming");
    fs::create_dir(&inbox)?;
    let _binding = Binding {
        dir: dir.into(),
        unit,
        restore: !bound,
    };
    // The upstream binding also repairs the WinUSB interface GUID when needed.
    setup(dir, true)?;
    let engine = Engine(exe(dir).arg("--engine").spawn()?);
    connect_child(&inner, engine.0.id()).await?;
    let (engine_r, mut engine_w) = tokio::io::split(inner);
    let mut engine_lines = BufReader::new(engine_r).lines();
    let hello = timeout(TIMEOUT, engine_lines.next_line())
        .await
        .map_err(io::Error::other)??
        .ok_or_else(|| denied("引擎未能启动"))?;
    let hello: Value = serde_json::from_str(&hello)?;
    if hello["t"] != "hello" || hello["role"] != "engine" || hello["pid"] != engine.0.id() {
        return Err(denied("引擎身份不匹配"));
    }
    let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "岛仔".into());
    let mut geo = [0u16; 16];
    let count = unsafe { windows::Win32::Globalization::GetUserDefaultGeoName(&mut geo) };
    let country = (count == 3)
        .then(|| String::from_utf16_lossy(&geo[..2]))
        .filter(|s| s.bytes().all(|b| b.is_ascii_alphabetic()));
    let cfg = json!({"t":"config","cfg":{"name":name,"receive":true,"everyone":true,"save_dir":inbox,"country":country}});
    send(&mut engine_w, &cfg).await?;
    let mut staged_jobs = BTreeMap::new();
    let mut accepted = std::collections::BTreeSet::new();
    loop {
        tokio::select! {
            line=ui.next_line()=>{
                let Some(line)=line? else{break};
                let mut msg:Value=serde_json::from_str(&line)?;
                match msg["t"].as_str().unwrap_or("") {
                    "shutdown"=>break,
                    "discover"|"cancel"|"cancel_receive"=>{},
                    "answer"=>{if msg["accept"]==true {if let Some(id)=msg["id"].as_u64(){accepted.insert(id);}}}
                    "send"=>{
                        let Some(job)=msg["job"].as_u64() else{continue};
                        if !staged_jobs.is_empty(){continue;}
                        let tmp=tempfile::tempdir_in(dir)?;
                        match stage_files(&msg["files"],user,&tmp.path().join("files")) {
                            Ok(files)=>{msg["files"]=json!(files);staged_jobs.insert(job,tmp);}
                            Err(e)=>{send(&mut ui_w,&json!({"t":"send_update","job":job,"state":{"s":"failed","reason":e.to_string()}})).await?;continue;}
                        }
                    }
                    _=>continue
                }
                send(&mut engine_w,&msg).await?;
            }
            line=engine_lines.next_line()=>{
                let Some(line)=line? else{break};
                let mut msg:Value=serde_json::from_str(&line)?;
                match msg["t"].as_str().unwrap_or(""){
                    "status" if msg["phase"]=="ready"=>send(&mut engine_w,&json!({"t":"discover","secs":45})).await?,
                    "send_update" if matches!(msg["state"]["s"].as_str(),Some("failed"|"cancelled"|"delivered"|"declined"))=>{
                        if let Some(id)=msg["job"].as_u64(){staged_jobs.remove(&id);}
                    }
                    "withdrawn"|"receive_failed"|"urls"=>{if let Some(id)=msg["id"].as_u64(){accepted.remove(&id);}}
                    "received"=>{
                        let Some(id)=msg["id"].as_u64() else{continue};
                        if !accepted.remove(&id){continue;}
                        let paths:Vec<PathBuf>=serde_json::from_value(msg["paths"].clone())?;
                        msg=match user.access(||publish(&paths,&inbox,&dest)){
                            Ok(files)=>json!({"t":"received","id":id,"paths":files}),
                            Err(e)=>json!({"t":"receive_failed","id":id,"reason":e.to_string()})
                        };
                    }
                    _=>{}
                }
                send(&mut ui_w,&msg).await?;
            }
        }
    }
    let _ = send(&mut engine_w, &json!({"t":"shutdown"})).await;
    Ok(())
}
pub fn host_entry(args: &[String]) -> io::Result<()> {
    if args.len() != 2 {
        return Err(denied("无效的岛仔会话"));
    }
    let endpoint = name(&args[0])?;
    let expected = args[1].parse::<u32>().map_err(io::Error::other)?;
    runtime()?.block_on(async {
        let mut socket = ClientOptions::new().open(endpoint)?;
        let mut pid = 0;
        checked(unsafe { GetNamedPipeServerProcessId(HANDLE(socket.as_raw_handle()), &mut pid) })?;
        if expected != pid {
            return Err(denied("会话进程不匹配"));
        }
        let user = User::from_peer(pid)?;
        let result = run_session(&mut socket, &user).await;
        if let Err(e) = &result {
            let _ = send(&mut socket, &json!({"t":"error","message":e.to_string()})).await;
        }
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publish_files_and_folders_without_overwriting() {
        let sandbox = tempfile::tempdir().unwrap();
        let inbox = sandbox.path().join("staging");
        let dest = sandbox.path().join("received");
        fs::create_dir_all(inbox.join("图集")).unwrap();
        fs::create_dir_all(&dest).unwrap();
        let photo = inbox.join("春天.jpg");
        fs::write(&photo, b"new").unwrap();
        fs::write(dest.join("春天.jpg"), b"old").unwrap();
        fs::write(inbox.join("图集").join("相机.jpg"), b"camera").unwrap();
        let output = publish(&[photo, inbox.join("图集")], &inbox, &dest).unwrap();
        assert_eq!(fs::read(dest.join("春天.jpg")).unwrap(), b"old");
        assert_eq!(fs::read(&output[0]).unwrap(), b"new");
        assert_eq!(output[0].file_name().unwrap(), "春天 (1).jpg");
        assert_eq!(fs::read(output[1].join("相机.jpg")).unwrap(), b"camera");
        assert!(publish(&[dest.join("春天.jpg")], &inbox, &dest).is_err());
    }
    #[test]
    #[ignore = "使用发布包内的真实引擎，检查当前 Windows 会话里的独占管道"]
    fn offline_engine_handshake_without_radio_or_elevation() {
        let dir = tempfile::tempdir().unwrap();
        unpack(dir.path()).unwrap();
        runtime().unwrap().block_on(async {
            let ipc = server(&inner_name().unwrap()).unwrap();
            let mut backend = Engine(exe(dir.path()).arg("--engine").spawn().unwrap());
            connect_child(&ipc, backend.0.id()).await.unwrap();
            let (r, mut w) = tokio::io::split(ipc);
            let mut lines = BufReader::new(r).lines();
            let line = timeout(TIMEOUT, lines.next_line())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let msg: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(msg["t"], "hello");
            assert_eq!(msg["role"], "engine");
            assert_eq!(msg["pid"], backend.0.id());
            send(&mut w, &json!({"t":"shutdown"})).await.unwrap();
            assert!(timeout(TIMEOUT, lines.next_line())
                .await
                .unwrap()
                .unwrap()
                .is_none());
            assert!(backend.0.wait().unwrap().success());
        });
    }
}
