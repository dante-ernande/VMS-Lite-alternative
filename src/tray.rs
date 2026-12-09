//! Ícone na bandeja do sistema e início com o Windows.
//!
//! "Ir para a bandeja" minimiza a janela e tira o botão da barra de tarefas.
//! A janela não é escondida (SW_HIDE) porque o eframe para de chamar
//! `update` com a janela oculta — e a detecção de movimento, a gravação por
//! movimento e os eventos precisam continuar rodando.

#![allow(unsafe_code)]

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Arc;

pub struct Tray {
    #[cfg(windows)]
    _icon: Option<tray_icon::TrayIcon>,
    hwnd: Arc<AtomicIsize>,
    /// "Sair" escolhido no menu da bandeja.
    pub quit: Arc<AtomicBool>,
    pub in_tray: Arc<AtomicBool>,
}

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "VMS Lite";

impl Tray {
    #[cfg(windows)]
    pub fn new(ctx: &egui::Context, labels: (&str, &str)) -> Self {
        use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
        use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

        let hwnd = Arc::new(AtomicIsize::new(0));
        let quit = Arc::new(AtomicBool::new(false));
        let in_tray = Arc::new(AtomicBool::new(false));
        let menu = Menu::new();
        let open = MenuItem::new(labels.0, true, None);
        let exit = MenuItem::new(labels.1, true, None);
        let _ = menu.append(&open);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&exit);
        let (open_id, exit_id) = (open.id().clone(), exit.id().clone());
        let rgba = crate::theme::app_icon_rgba(32);
        let icon = tray_icon::Icon::from_rgba(rgba, 32, 32).ok();
        let mut b = TrayIconBuilder::new().with_tooltip("VMS Lite").with_menu(Box::new(menu)).with_menu_on_left_click(false);
        if let Some(i) = icon {
            b = b.with_icon(i);
        }
        let built = b.build().ok();

        {
            let (h, t, c) = (hwnd.clone(), in_tray.clone(), ctx.clone());
            TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
                let restore = matches!(
                    e,
                    TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }
                        | TrayIconEvent::DoubleClick { button: MouseButton::Left, .. }
                );
                if restore {
                    win::restore(h.load(Ordering::Relaxed));
                    t.store(false, Ordering::Relaxed);
                    c.request_repaint();
                }
            }));
        }
        {
            let (h, t, q, c) = (hwnd.clone(), in_tray.clone(), quit.clone(), ctx.clone());
            MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
                if e.id == open_id {
                    win::restore(h.load(Ordering::Relaxed));
                    t.store(false, Ordering::Relaxed);
                } else if e.id == exit_id {
                    q.store(true, Ordering::Relaxed);
                    c.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                c.request_repaint();
            }));
        }
        {
            let (t, c) = (in_tray.clone(), ctx.clone());
            win::on_second_launch(move || {
                win::restore(win::find_main_window());
                t.store(false, Ordering::Relaxed);
                c.request_repaint();
            });
        }
        Self { _icon: built, hwnd, quit, in_tray }
    }

    #[cfg(not(windows))]
    pub fn new(_ctx: &egui::Context, _labels: (&str, &str)) -> Self {
        Self { hwnd: Arc::new(AtomicIsize::new(0)), quit: Arc::new(AtomicBool::new(false)), in_tray: Arc::new(AtomicBool::new(false)) }
    }

    /// Localiza a janela principal (uma vez).
    fn hwnd(&self) -> isize {
        let mut h = self.hwnd.load(Ordering::Relaxed);
        if h == 0 {
            h = win::find_main_window();
            self.hwnd.store(h, Ordering::Relaxed);
        }
        h
    }

    pub fn hide(&self) {
        let h = self.hwnd();
        if h != 0 {
            win::to_tray(h);
            self.in_tray.store(true, Ordering::Relaxed);
        }
    }

    pub fn is_hidden(&self) -> bool {
        self.in_tray.load(Ordering::Relaxed)
    }
}

/// `false` se o app já está aberto; com `show`, pede para a outra cópia
/// mostrar a janela.
pub fn claim_instance(show: bool) -> bool {
    win::claim_instance(show)
}

/// O VMS Lite está configurado para iniciar com o Windows?
pub fn autostart_enabled() -> bool {
    reg(&["query", RUN_KEY, "/v", RUN_NAME]).map(|o| o.contains(RUN_NAME)).unwrap_or(false)
}

/// Liga/desliga o início com o Windows (minimizado na bandeja).
pub fn set_autostart(on: bool) -> Result<(), String> {
    if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let cmd = format!("\"{}\" --minimized", exe.display());
        reg(&["add", RUN_KEY, "/v", RUN_NAME, "/t", "REG_SZ", "/d", &cmd, "/f"]).map(|_| ())
    } else if autostart_enabled() {
        reg(&["delete", RUN_KEY, "/v", RUN_NAME, "/f"]).map(|_| ())
    } else {
        Ok(())
    }
}

fn reg(args: &[&str]) -> Result<String, String> {
    if !cfg!(windows) {
        return Err("disponível só no Windows".into());
    }
    let mut cmd = std::process::Command::new("reg");
    cmd.args(args).stdin(std::process::Stdio::null());
    crate::video::hidden(&mut cmd);
    let o = cmd.output().map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::{GetLastError, BOOL, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{CreateEventW, GetCurrentProcessId, SetEvent, WaitForSingleObject, INFINITE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, EnumWindows, ASFW_ANY, GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId, SetForegroundWindow, SetWindowLongPtrW,
        ShowWindow, GWL_EXSTYLE, SW_HIDE, SW_RESTORE, SW_SHOWMINNOACTIVE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    /// Evento do Windows que marca a cópia aberta e serve para chamá-la.
    static OPEN_EVENT: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

    pub fn claim_instance(show: bool) -> bool {
        let name: Vec<u16> = "Local\\VMSLite.abrir\0".encode_utf16().collect();
        // SAFETY: nome terminado em zero; o evento fica aberto até o fim do
        // processo.
        unsafe {
            let h = CreateEventW(std::ptr::null(), 0, 0, name.as_ptr());
            if h.is_null() {
                return true;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                if show {
                    AllowSetForegroundWindow(ASFW_ANY);
                    SetEvent(h);
                }
                return false;
            }
            OPEN_EVENT.store(h as isize, std::sync::atomic::Ordering::Relaxed);
        }
        true
    }

    pub fn on_second_launch(f: impl Fn() + Send + 'static) {
        let h = OPEN_EVENT.load(std::sync::atomic::Ordering::Relaxed);
        if h == 0 {
            return;
        }
        // SAFETY: o evento criado em `claim_instance` nunca é fechado.
        std::thread::spawn(move || {
            while unsafe { WaitForSingleObject(h as HANDLE, INFINITE) } == WAIT_OBJECT_0 {
                f();
            }
        });
    }

    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid == GetCurrentProcessId() {
            let mut buf = [0u16; 64];
            let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
            if String::from_utf16_lossy(&buf[..n.max(0) as usize]) == "VMS Lite" {
                *(out as *mut isize) = h as isize;
                return 0;
            }
        }
        1
    }

    pub fn find_main_window() -> isize {
        let mut found: isize = 0;
        // SAFETY: o callback só escreve em `found`, que vive durante a chamada.
        unsafe { EnumWindows(Some(each), &mut found as *mut isize as LPARAM) };
        found
    }

    pub fn to_tray(h: isize) {
        let h = h as HWND;
        // SAFETY: `h` é a janela principal deste processo.
        unsafe {
            ShowWindow(h, SW_HIDE);
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            SetWindowLongPtrW(h, GWL_EXSTYLE, (ex | WS_EX_TOOLWINDOW as isize) & !(WS_EX_APPWINDOW as isize));
            ShowWindow(h, SW_SHOWMINNOACTIVE);
        }
    }

    pub fn restore(h: isize) {
        if h == 0 {
            return;
        }
        let h = h as HWND;
        // SAFETY: `h` é a janela principal deste processo.
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            if ex & WS_EX_TOOLWINDOW as isize != 0 {
                ShowWindow(h, SW_HIDE);
                SetWindowLongPtrW(h, GWL_EXSTYLE, ex & !(WS_EX_TOOLWINDOW as isize));
            }
            ShowWindow(h, SW_RESTORE);
            SetForegroundWindow(h);
        }
    }
}

#[cfg(not(windows))]
mod win {
    pub fn claim_instance(_show: bool) -> bool {
        true
    }
    pub fn on_second_launch(_f: impl Fn() + Send + 'static) {}
    pub fn find_main_window() -> isize {
        0
    }
    pub fn to_tray(_h: isize) {}
    pub fn restore(_h: isize) {}
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn segunda_copia_e_recusada() {
        assert!(super::claim_instance(false));
        assert!(!super::claim_instance(false));
    }
}
