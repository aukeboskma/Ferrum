//! The calls to Windows and WebView2 that wry and tao do not have. The only `unsafe` code of
//! the client.
#![allow(unsafe_code)]

use super::cert;
use anyhow::{Context, Result};
use std::path::Path;
use std::time::{Duration, Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2_14, COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_ALWAYS_ALLOW,
    COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL, COREWEBVIEW2_WEB_ERROR_STATUS,
    COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
};
use webview2_com::{
    take_pwstr, NavigationCompletedEventHandler, ProcessFailedEventHandler,
    ServerCertificateErrorDetectedEventHandler,
};
use windows::core::{w, Interface, HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONERROR, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST,
    MB_YESNO, MESSAGEBOX_STYLE,
};
use wry::{WebView, WebViewExtWindows};

/// What a page reports back.
pub struct Hooks {
    /// Address and SHA-256 of a certificate that Windows does not trust. `true` accepts it.
    pub certificate: Box<dyn Fn(String, String) -> bool>,
    /// A page did not load.
    pub failed: Box<dyn Fn()>,
    /// The process behind the page stopped.
    pub crashed: Box<dyn Fn()>,
}

/// Listen to a webview. Call before it loads anything from a server.
pub fn hook(view: &WebView, hooks: Hooks) -> Result<()> {
    let core = view.webview();
    let Hooks {
        certificate,
        failed,
        crashed,
    } = hooks;
    let mut token = 0i64;
    // SAFETY: COM calls on the thread that made the webview, with arguments that live for the
    // duration of the call. WebView2 keeps its own reference to the handlers.
    unsafe {
        core.cast::<ICoreWebView2_14>()
            .context("WebView2 is too old; install the newest WebView2 Runtime")?
            .add_ServerCertificateErrorDetected(
                &ServerCertificateErrorDetectedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    // Refuse first: whatever goes wrong below must not accept anything.
                    args.SetAction(COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL)?;
                    let (mut uri, mut pem) = (PWSTR::null(), PWSTR::null());
                    args.RequestUri(&mut uri)?;
                    let uri = take_pwstr(uri);
                    args.ServerCertificate()?.ToPemEncoding(&mut pem)?;
                    let pem = take_pwstr(pem);
                    if cert::fingerprint(&pem).is_some_and(|f| certificate(uri, f)) {
                        args.SetAction(COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_ALWAYS_ALLOW)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        core.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                let mut ok = Default::default();
                if let Some(args) = args {
                    let mut why = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                    args.IsSuccess(&mut ok)?;
                    args.WebErrorStatus(&mut why)?;
                    // Cancelled: the page went on to another one before this was loaded.
                    if !ok.as_bool() && why != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                        failed();
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
        core.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, _| {
                crashed();
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

/// Held for as long as the client runs.
pub struct OnlyOne(HANDLE);

/// `None` when this user already runs the client.
/// Waits up to `patience` for the other one to stop.
pub fn only_one(patience: Duration) -> Option<OnlyOne> {
    let start = Instant::now();
    loop {
        // SAFETY: plain call; `OnlyOne` closes the handle.
        let (one, first) = unsafe {
            let h = CreateMutexW(None, false, w!("Local\\SkipperClient")).ok()?;
            let first = GetLastError() != ERROR_ALREADY_EXISTS;
            (OnlyOne(h), first)
        };
        if first {
            return Some(one);
        }
        drop(one);
        if start.elapsed() >= patience {
            return None;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

impl Drop for OnlyOne {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and nobody uses it after this.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Keep the monitors on (or not any more). Counts for the calling thread, so call it on the
/// thread that lives as long as the client.
pub fn keep_awake(on: bool) {
    let state = if on {
        ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    // SAFETY: no pointers involved.
    unsafe { SetThreadExecutionState(state) };
}

fn message(text: &str, style: MESSAGEBOX_STYLE) -> bool {
    // SAFETY: both strings live until the call returns.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("Skipper"),
            style | MB_SETFOREGROUND | MB_TOPMOST,
        ) == IDYES
    }
}

pub fn error(text: &str) {
    message(text, MB_ICONERROR);
}

pub fn ask(text: &str) -> bool {
    message(text, MB_ICONQUESTION | MB_YESNO | MB_DEFBUTTON2)
}

/// Start with Windows, for this user only: that needs no administrator.
pub fn autostart(on: bool, exe: &Path) -> Result<()> {
    let key = windows_registry::CURRENT_USER
        .create("Software\\Microsoft\\Windows\\CurrentVersion\\Run")
        .context("cannot change starting with Windows")?;
    if on {
        key.set_string("SkipperClient", format!("\"{}\"", exe.display()))
            .context("cannot change starting with Windows")?;
    } else if key.get_string("SkipperClient").is_ok() {
        key.remove_value("SkipperClient")
            .context("cannot change starting with Windows")?;
    }
    Ok(())
}

/// Starting with Windows was set up under the old name of the product: start this program
/// instead. Without it both clients would start.
pub fn autostart_old_name() {
    const OLD: &str = "FerrumClient";
    let Ok(key) = windows_registry::CURRENT_USER
        .options()
        .read()
        .write()
        .open("Software\\Microsoft\\Windows\\CurrentVersion\\Run")
    else {
        return;
    };
    if key.get_string(OLD).is_err() {
        return;
    }
    let started = std::env::current_exe().is_ok_and(|exe| autostart(true, &exe).is_ok());
    if started {
        let _ = key.remove_value(OLD);
    }
}
