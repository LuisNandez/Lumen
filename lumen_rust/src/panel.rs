#[path = "desktop.rs"]
mod desktop;
#[path = "visual.rs"]
mod visual;
thread_local! {static TRAY_READY:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
thread_local! {static ADMIN_OPENED:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
/// Opens the web administration in a chromeless Edge window with its own
/// profile, so it looks like an app and never mixes with the user's browser.
/// Without Edge it falls back to the default browser.
fn open_admin(w: HWND, url: &str, requests: bool) {
    let url = if requests {
        url.replacen("/#", "/?p=requests#", 1)
    } else {
        url.to_owned()
    };
    let profile = dir().join("admin-window");
    let edge = ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|base| PathBuf::from(base).join(r"Microsoft\Edge\Application\msedge.exe"))
        .filter(|exe| exe.is_file());
    for exe in edge {
        let launched = Command::new(exe)
            .arg(format!("--app={url}"))
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("--window-size=1360,880")
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-features=Translate")
            .spawn();
        if launched.is_ok() {
            return;
        }
    }
    unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            w,
            wide("open").as_ptr(),
            wide(&url).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}
#[path = "panel_editor.rs"]
mod editor;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    ffi::OsStr,
    fs,
    io::{self, BufRead, BufReader, Write},
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver},
    thread,
};
use windows_sys::Win32::{
    Foundation::*, Graphics::Gdi::COLOR_WINDOW, System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};

const ROOT: i32 = 101;
const PORT: i32 = 102;
const START: i32 = 103;
const STOP: i32 = 104;
const STATE: i32 = 105;
const ACCESS: i32 = 106;
const SCAN: i32 = 107;
const LOG: i32 = 108;
const KEY: i32 = 109;
const BROWSE: i32 = 110;
fn browse(w: HWND) {
    use windows_sys::Win32::{System::Com::*, UI::Shell::*};
    unsafe {
        let com = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let title = wide("Elige tu biblioteca de videos");
        let mut display = [0u16; 260];
        let info = BROWSEINFOW {
            hwndOwner: w,
            pszDisplayName: display.as_mut_ptr(),
            lpszTitle: title.as_ptr(),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
            ..std::mem::zeroed()
        };
        let item = SHBrowseForFolderW(&info);
        if !item.is_null() {
            let mut path = [0u16; 260];
            if SHGetPathFromIDListW(item, path.as_mut_ptr()) != 0 {
                SetDlgItemTextW(w, ROOT, path.as_ptr());
            }
            CoTaskMemFree(item.cast());
        }
        if com >= 0 {
            CoUninitialize();
        }
    }
}

pub(crate) fn choose_many(filter: &str) -> Vec<String> {
    editor::file_dialog_many(null_mut(), filter, true)
}
pub(crate) fn choose(filter: &str) -> Option<String> {
    editor::file_dialog(null_mut(), filter)
}
struct Session {
    restart: bool,
    console: String,
    child: Child,
    lines: Receiver<String>,
    open: bool,
}
thread_local! {static SESSION:RefCell<Option<Session>>=const{RefCell::new(None)};}
fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}
fn dir() -> PathBuf {
    std::env::var_os("LUMEN_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("MiStreaming")
        })
}
fn set(w: HWND, id: i32, s: &str) {
    unsafe {
        SetDlgItemTextW(w, id, wide(s).as_ptr());
    }
}
fn get(w: HWND, id: i32) -> String {
    unsafe {
        let h = GetDlgItem(w, id);
        let mut b = vec![0; GetWindowTextLengthW(h) as usize + 1];
        let n = GetWindowTextW(h, b.as_mut_ptr(), b.len() as i32);
        String::from_utf16_lossy(&b[..n as usize])
    }
}
fn control(
    w: HWND,
    class: &str,
    text: &str,
    id: i32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    style: u32,
) {
    unsafe {
        let child = CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(text).as_ptr(),
            WS_CHILD
                | WS_VISIBLE
                | style
                | if class == "BUTTON" && id > 3 {
                    BS_OWNERDRAW as u32 | WS_TABSTOP
                } else {
                    0
                },
            x,
            y,
            width,
            height,
            w,
            id as _,
            GetModuleHandleW(null()),
            null(),
        );

        SendMessageW(child, WM_SETFONT, visual::typeface(id) as usize, 1);
    }
}
fn rpc(child: &mut Child, op: &str, args: Value) -> io::Result<()> {
    let input = child
        .stdin
        .as_mut()
        .ok_or_else(|| io::Error::other("Canal cerrado"))?;
    writeln!(
        input,
        "{}",
        json!({"id":if op=="snapshot"{0}else{1},"op":op,"args":args})
    )
}
fn start(w: HWND) -> io::Result<Session> {
    let root = get(w, ROOT);
    let port = get(w, PORT)
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or_else(|| io::Error::other("Puerto inválido"))?;
    if !std::path::Path::new(&root).is_dir() {
        return Err(io::Error::other(
            "Selecciona una carpeta de videos existente",
        ));
    }
    let data = dir();
    fs::create_dir_all(&data)?;
    let settings =
        json!({"root":root,"port":port,"open":get(w,ACCESS)=="Acceso abierto","tmdb":get(w,KEY)});
    super::store::atomic(
        &data.join("panel-rust.json"),
        &serde_json::to_vec(&settings)?,
    )?;
    let open = settings["open"] == true;
    let mut cmd = Command::new(std::env::current_exe()?);
    if !get(w, KEY).is_empty() {
        cmd.env("TMDB_KEY", get(w, KEY));
    }
    let mut child = cmd
        .arg(root)
        .arg(port.to_string())
        .env("LUMEN_DATA", data)
        .env("LUMEN_DESKTOP", "1")
        .env("LUMEN_MANAGED", "1")
        .env("LUMEN_OPEN", if open { "1" } else { "0" })
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let (tx, lines) = mpsc::channel();
    fn pump(r: impl io::Read + Send + 'static, tx: mpsc::Sender<String>) {
        thread::spawn(move || {
            for s in BufReader::new(r).lines().map_while(Result::ok) {
                if tx.send(s).is_err() {
                    break;
                }
            }
        });
    }
    pump(child.stdout.take().unwrap(), tx.clone());
    pump(child.stderr.take().unwrap(), tx);
    Ok(Session {
        child,
        lines,
        open,
        restart: false,
        console: String::new(),
    })
}
fn stop(s: &mut Session) {
    let _ = rpc(&mut s.child, "stop", Value::Null);
    s.child.stdin.take();
}
unsafe extern "system" fn proc(w: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    unsafe {
        if let Some(result) = visual::message(w, m, a, b, false) {
            return result;
        }
        if let Some(result) = desktop::message(w, m, a, b) {
            return result;
        }
        match m {
            WM_CREATE => {
                let cfg: Value = fs::read(dir().join("panel-rust.json"))
                    .ok()
                    .and_then(|v| serde_json::from_slice(&v).ok())
                    .unwrap_or_default();
                control(w, "STATIC", "Carpeta de videos", 0, 20, 18, 600, 24, 0);
                control(
                    w,
                    "EDIT",
                    cfg["root"].as_str().unwrap_or(""),
                    ROOT,
                    20,
                    45,
                    445,
                    28,
                    WS_BORDER | ES_AUTOHSCROLL as u32,
                );
                control(w, "BUTTON", "Examinar…", BROWSE, 475, 45, 120, 28, 0);
                control(w, "STATIC", "Puerto HTTP", 0, 20, 88, 125, 22, 0);
                control(
                    w,
                    "EDIT",
                    &cfg["port"].as_u64().unwrap_or(8080).to_string(),
                    PORT,
                    20,
                    114,
                    110,
                    28,
                    WS_BORDER,
                );
                control(w, "STATIC", "Clave TMDB (opcional)", 0, 155, 88, 325, 22, 0);
                control(
                    w,
                    "EDIT",
                    cfg["tmdb"].as_str().unwrap_or(""),
                    KEY,
                    155,
                    114,
                    440,
                    28,
                    WS_BORDER | ES_PASSWORD as u32 | ES_AUTOHSCROLL as u32,
                );
                control(w, "BUTTON", "Iniciar", START, 20, 164, 105, 34, 0);
                control(w, "BUTTON", "Detener", STOP, 135, 164, 105, 34, 0);
                control(
                    w,
                    "BUTTON",
                    if cfg["open"] == true {
                        "Acceso abierto"
                    } else {
                        "Exigir PIN"
                    },
                    ACCESS,
                    250,
                    164,
                    160,
                    34,
                    0,
                );
                control(w, "BUTTON", "Reescanear", SCAN, 420, 164, 175, 34, 0);
                control(w, "STATIC", "Servidor detenido", STATE, 20, 212, 575, 25, 0);
                control(
                    w,
                    "BUTTON",
                    "Abrir administración",
                    1101,
                    20,
                    248,
                    575,
                    40,
                    WS_TABSTOP,
                );
                control(w, "STATIC", "", LOG, 20, 300, 575, 42, 0);

                TRAY_READY.set(desktop::init(w));
                SetTimer(w, 1, 250, None);
                0
            }
            WM_COMMAND => {
                let id = (a & 0xffff) as i32;
                if id == 1510 {
                    if !std::path::Path::new(&get(w, ROOT)).is_dir()
                        || !get(w, PORT).parse::<u16>().is_ok_and(|p| p > 0)
                    {
                        set(w, LOG, "Comprueba la carpeta y el puerto.");
                        return 0;
                    }
                    SESSION.with_borrow_mut(|slot| {
                        if let Some(s) = slot {
                            s.restart = true;
                            stop(s);
                        } else {
                            PostMessageW(w, WM_COMMAND, START as usize, 0);
                        }
                    });
                    return 0;
                }
                if id == 1101 || id == 1102 || id == 1103 {
                    // 1103 comes from the tray: with the server running it opens
                    // the administration, otherwise this settings window.
                    let opened = SESSION.with_borrow(|s| {
                        if let Some(s) = s.as_ref().filter(|s| !s.console.is_empty()) {
                            open_admin(w, &s.console, id == 1102);
                            true
                        } else {
                            if id == 1103 {
                                ShowWindow(w, SW_RESTORE);
                                SetForegroundWindow(w);
                            }
                            set(w, LOG, "Inicia el servidor para abrir la administración.");
                            false
                        }
                    });
                    // The administration is the main window; this one waits in the tray.
                    if opened && TRAY_READY.get() && IsWindowVisible(w) != 0 {
                        ShowWindow(w, SW_HIDE);
                        let hint = dir().join("tray-hint");
                        if !hint.exists() {
                            let _ = fs::write(&hint, b"1");
                            desktop::notice(
                                w,
                                "Lumen sigue en la bandeja del sistema. Desde su icono abres la administración o los ajustes del servidor.",
                            );
                        }
                    }
                    return 0;
                }

                if !matches!(id, START | STOP | ACCESS | SCAN | BROWSE) {
                    return 0;
                }
                if id == BROWSE {
                    browse(w);
                    return 0;
                }
                SESSION.with_borrow_mut(|slot| match (a & 0xffff) as i32 {
                    START if slot.is_none() => match start(w) {
                        Ok(s) => {
                            *slot = Some(s);
                            set(w, STATE, "Iniciando…");
                            set(w, LOG, "");
                        }
                        Err(e) => set(w, LOG, &e.to_string()),
                    },
                    STOP => {
                        if let Some(s) = slot {
                            stop(s);
                            set(w, STATE, "Deteniendo…");
                        }
                    }
                    ACCESS => {
                        let open = get(w, ACCESS) != "Acceso abierto";
                        set(
                            w,
                            ACCESS,
                            if open { "Acceso abierto" } else { "Exigir PIN" },
                        );
                        if let Some(s) = slot {
                            if rpc(&mut s.child, "open", json!({"open":open})).is_ok() {
                                let path = dir().join("panel-rust.json");
                                if let Ok(bytes) = fs::read(&path)
                                    && let Ok(mut saved) = serde_json::from_slice::<Value>(&bytes)
                                {
                                    saved["open"] = json!(open);
                                    if let Err(e) =
                                        super::store::atomic(&path, saved.to_string().as_bytes())
                                    {
                                        set(w, LOG, &e.to_string());
                                    }
                                }
                            }
                        }
                    }
                    SCAN => {
                        if let Some(s) = slot {
                            let _ = rpc(&mut s.child, "scan", Value::Null);
                        }
                    }
                    _ => (),
                });
                0
            }
            WM_TIMER => {
                SESSION.with_borrow_mut(|slot| {
                    let Some(session) = slot else { return };
                    let mut refresh = false;
                    for line in session.lines.try_iter() {
                        let Ok(message) = serde_json::from_str::<Value>(&line) else {
                            desktop::log(&line);set(w, LOG, &line);
                            continue;
                        };
                        if message["event"]=="request"{let r=&message["value"];let msg=format!("{}: {}",crate::store::string(&r["device"]),crate::store::string(&r["title"]));desktop::notice(w,&msg);desktop::log(&msg);}
                        if message["event"]=="panel"{
                            // Asked from the web administration: bring the settings in front of it.
                            ShowWindow(w,SW_RESTORE);
                            SetWindowPos(w,HWND_TOPMOST,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_SHOWWINDOW);
                            SetWindowPos(w,HWND_NOTOPMOST,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_SHOWWINDOW);
                            SetForegroundWindow(w);
                            continue;
                        }
                        if message["event"]=="console"{session.console=crate::store::string(&message["value"]).to_owned();if IsWindowVisible(w)!=0&&!ADMIN_OPENED.replace(true){PostMessageW(w,WM_COMMAND,1101,0);}continue;}
                        refresh |= matches!(message["event"].as_str(),Some("ready"|"changed"));
                        if message["reply"]==1 && message.get("error").is_none(){set(w,LOG,"Operación completada.");}
                        if let Some(error) = message["error"].as_str() {
                            desktop::log(error);set(w,LOG,error);
                        }
                        let state = &message["value"];
                        if let Some(count) = state["count"].as_u64() {
                            
                            let open = state["open"] == true;
                            if session.open != open {
                                session.open = open;
                                set(w,ACCESS,if open {"Acceso abierto"} else {"Exigir PIN"});
                                // The web administration can toggle access too; keep it for the next start.
                                let path = dir().join("panel-rust.json");
                                if let Ok(bytes) = fs::read(&path)
                                    && let Ok(mut saved) = serde_json::from_slice::<Value>(&bytes)
                                    && saved["open"] != open
                                {
                                    saved["open"] = json!(open);
                                    let _ = super::store::atomic(&path, saved.to_string().as_bytes());
                                }
                            }
                            let devices = state["devices"].as_array().map_or(0,Vec::len);
                            let pin = state["pin"].as_str().unwrap_or("");
                            set(w,STATE,&format!("En línea  ·  {count} videos  ·  {devices} dispositivos  ·  PIN {pin}"));
                        }
                    }
                    if refresh { let _ = rpc(&mut session.child,"snapshot",Value::Null); }
                    if matches!(session.child.try_wait(),Ok(Some(_))) {
                        let restart=session.restart;
                        if restart { ADMIN_OPENED.set(false); }
                        *slot = None;
                        if restart{PostMessageW(w,WM_COMMAND,START as usize,0);}
                        set(w, STATE, "Servidor detenido");
                    }
                });
                0
            }
            WM_CLOSE => {
                ShowWindow(
                    w,
                    if TRAY_READY.get() {
                        SW_HIDE
                    } else {
                        SW_MINIMIZE
                    },
                );
                0
            }
            WM_DESTROY => {
                SESSION.with_borrow_mut(|s| {
                    if let Some(s) = s {
                        stop(s);
                    }
                });
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(w, m, a, b),
        }
    }
}
pub fn run() -> io::Result<()> {
    unsafe {
        let name = wide("LumenRustAdmin");
        let h = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: h,
            lpszClassName: name.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as _,
            ..std::mem::zeroed()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(io::Error::last_os_error());
        }
        let w = CreateWindowExW(
            0,
            name.as_ptr(),
            wide("Lumen · Servidor").as_ptr(),
            (WS_OVERLAPPEDWINDOW & !(WS_THICKFRAME | WS_MAXIMIZEBOX)) | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            640,
            430,
            null_mut(),
            null_mut(),
            h,
            null(),
        );
        if w.is_null() {
            return Err(io::Error::last_os_error());
        }
        let minimized = std::env::args().any(|x| x == "--minimized");
        if !minimized || !TRAY_READY.get() {
            ShowWindow(w, SW_SHOW);
        }
        if !get(w, ROOT).is_empty() {
            PostMessageW(w, WM_COMMAND, START as usize, 0);
        }
        let mut msg = std::mem::zeroed();
        loop {
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                0 => break,
                -1 => return Err(io::Error::last_os_error()),
                _ => {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        Ok(())
    }
}
