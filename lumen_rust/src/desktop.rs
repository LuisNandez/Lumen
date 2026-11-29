use super::*;
use std::collections::VecDeque;
use windows_sys::Win32::UI::Shell::*;
const TRAY: u32 = WM_APP + 23;
const SHOW: usize = 1501;
const EXIT: usize = 1502;
const LOGIN: usize = 1503;
const FIREWALL: usize = 1504;
const LOGS: usize = 1505;
const SETTINGS: usize = 1506;
thread_local! {static LINES:RefCell<VecDeque<String>>=RefCell::new(VecDeque::new());}
fn copy_text<const N: usize>(dest: &mut [u16; N], s: &str) {
    for (slot, ch) in dest.iter_mut().take(N - 1).zip(s.encode_utf16()) {
        *slot = ch;
    }
}
fn tray_info(w: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: w,
        uID: 1,
        ..unsafe { std::mem::zeroed() }
    }
}
pub fn log(line: &str) {
    LINES.with_borrow_mut(|q| {
        if q.len() == 1000 {
            q.pop_front();
        }
        q.push_back(line.into());
    });
}
pub fn notice(w: HWND, s: &str) {
    unsafe {
        let mut n = tray_info(w);
        n.uFlags = NIF_INFO;
        copy_text(&mut n.szInfoTitle, "Nueva petición en Lumen");
        copy_text(&mut n.szInfo, s);
        Shell_NotifyIconW(NIM_MODIFY, &n);
    }
}
pub fn init(w: HWND) -> bool {
    unsafe {
        let menu = CreateMenu();
        let commands = CreatePopupMenu();
        for (id, label) in [
            (1510, "Aplicar carpeta, puerto y clave"),
            (LOGIN, "Iniciar con Windows"),
            (FIREWALL, "Permitir acceso en redes privadas…"),
            (LOGS, "Abrir registro"),
            (EXIT, "Salir y detener servidor"),
        ] {
            AppendMenuW(commands, MF_STRING, id, wide(label).as_ptr());
        }
        AppendMenuW(menu, MF_POPUP, commands as usize, wide("Servidor").as_ptr());
        SetMenu(w, menu);
        if startup_enabled() {
            CheckMenuItem(commands, LOGIN as u32, MF_BYCOMMAND | MF_CHECKED);
        }
        let mut n = tray_info(w);
        n.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        n.uCallbackMessage = TRAY;
        n.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
        copy_text(&mut n.szTip, "Lumen Servidor");
        Shell_NotifyIconW(NIM_ADD, &n) != 0
    }
}
fn reg() -> Command {
    let mut c = Command::new("reg.exe");
    c.creation_flags(0x08000000);
    c
}
const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
fn startup_enabled() -> bool {
    reg()
        .args(["query", RUN, "/v", "LumenRust"])
        .output()
        .is_ok_and(|r| r.status.success())
}
pub fn message(w: HWND, m: u32, a: usize, b: isize) -> Option<isize> {
    unsafe {
        match m {
            TRAY => {
                match b as u32 {
                    NIN_BALLOONUSERCLICK => {
                        PostMessageW(w, WM_COMMAND, 1102, 0);
                    }
                    WM_LBUTTONUP => {
                        PostMessageW(w, WM_COMMAND, 1103, 0);
                    }
                    WM_RBUTTONUP => {
                        let menu = CreatePopupMenu();
                        AppendMenuW(menu, 0, SHOW, wide("Abrir administración").as_ptr());
                        AppendMenuW(menu, 0, SETTINGS, wide("Ajustes del servidor").as_ptr());
                        AppendMenuW(menu, MF_SEPARATOR, 0, null());
                        AppendMenuW(menu, 0, EXIT, wide("Salir y detener servidor").as_ptr());
                        let mut pt = std::mem::zeroed();
                        GetCursorPos(&mut pt);
                        SetForegroundWindow(w);
                        TrackPopupMenu(menu, TPM_RIGHTBUTTON, pt.x, pt.y, 0, w, null());
                        DestroyMenu(menu);
                    }
                    _ => {}
                }
                Some(0)
            }
            WM_DESTROY => {
                Shell_NotifyIconW(NIM_DELETE, &tray_info(w));
                None
            }
            WM_COMMAND => {
                match a & 0xffff {
                    SHOW => {
                        PostMessageW(w, WM_COMMAND, 1103, 0);
                    }
                    SETTINGS => {
                        ShowWindow(w, SW_RESTORE);
                        SetForegroundWindow(w);
                    }
                    EXIT => {
                        DestroyWindow(w);
                    }
                    LOGIN => {
                        let on = startup_enabled();
                        let out = if on {
                            reg()
                                .args(["delete", RUN, "/v", "LumenRust", "/f"])
                                .output()
                        } else {
                            let exe = std::env::current_exe().ok()?;
                            reg()
                                .args([
                                    "add",
                                    RUN,
                                    "/v",
                                    "LumenRust",
                                    "/t",
                                    "REG_SZ",
                                    "/d",
                                    &format!("\"{}\" --minimized", exe.display()),
                                    "/f",
                                ])
                                .output()
                        };
                        if out.is_ok_and(|o| o.status.success()) {
                            CheckMenuItem(
                                GetSubMenu(GetMenu(w), 0),
                                LOGIN as u32,
                                if on { MF_UNCHECKED } else { MF_CHECKED },
                            );
                        } else {
                            set(w, LOG, "No se pudo cambiar el inicio automático.");
                        }
                    }
                    FIREWALL => {
                        let Ok(port) = get(w, PORT).parse::<u16>() else {
                            set(w, LOG, "Puerto inválido");
                            return Some(0);
                        };
                        if port == 0 {
                            return Some(0);
                        }
                        let script = format!(
                            "-NoProfile -Command \"$ErrorActionPreference='Stop'; Get-NetFirewallRule -Name LumenRustTCP,LumenRustUDP -ErrorAction SilentlyContinue | Remove-NetFirewallRule; New-NetFirewallRule -Name LumenRustTCP -DisplayName 'Lumen TCP' -Direction Inbound -Action Allow -Protocol TCP -LocalPort {port} -Profile Private; New-NetFirewallRule -Name LumenRustUDP -DisplayName 'Lumen UDP' -Direction Inbound -Action Allow -Protocol UDP -LocalPort 41234 -Profile Private\""
                        );
                        let r = ShellExecuteW(
                            w,
                            wide("runas").as_ptr(),
                            wide("powershell.exe").as_ptr(),
                            wide(&script).as_ptr(),
                            null(),
                            SW_SHOW,
                        );
                        if r as isize <= 32 {
                            set(w, LOG, "Windows no inició la configuración del firewall.");
                        }
                    }
                    LOGS => open_log(w),
                    _ => return None,
                }
                Some(0)
            }
            _ => None,
        }
    }
}

fn open_log(owner: HWND) {
    unsafe {
        let class = wide("LumenRustLog");
        let instance = GetModuleHandleW(null());
        let existing = FindWindowW(class.as_ptr(), null());
        if !existing.is_null() {
            ShowWindow(existing, SW_RESTORE);
            SetForegroundWindow(existing);
            return;
        }
        let wc = WNDCLASSW {
            lpfnWndProc: Some(log_proc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as _,
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let w = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("Registro de Lumen").as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            690,
            440,
            owner,
            null_mut(),
            instance,
            null(),
        );
        ShowWindow(w, SW_SHOW);
    }
}
unsafe extern "system" fn log_proc(w: HWND, m: u32, a: usize, b: isize) -> isize {
    unsafe {
        match m {
            WM_CREATE => {
                control(
                    w,
                    "EDIT",
                    "",
                    1,
                    10,
                    10,
                    650,
                    330,
                    WS_BORDER | WS_VSCROLL | ES_MULTILINE as u32 | ES_READONLY as u32,
                );
                control(w, "BUTTON", "Copiar todo", 2, 10, 350, 140, 32, 0);
                control(w, "BUTTON", "Limpiar", 3, 165, 350, 140, 32, 0);
                SetTimer(w, 1, 500, None);
                0
            }
            WM_TIMER => {
                let lines =
                    LINES.with_borrow(|q| q.iter().cloned().collect::<Vec<_>>().join("\r\n"));
                if get(w, 1) != lines {
                    set(w, 1, &lines);
                }
                0
            }
            WM_COMMAND if a == 2 => {
                let h = GetDlgItem(w, 1);
                SendMessageW(h, windows_sys::Win32::UI::Controls::EM_SETSEL, 0, -1);
                SendMessageW(h, WM_COPY, 0, 0);
                0
            }
            WM_COMMAND if a == 3 => {
                LINES.with_borrow_mut(|q| q.clear());
                set(w, 1, "");
                0
            }
            _ => DefWindowProcW(w, m, a, b),
        }
    }
}
