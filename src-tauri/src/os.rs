//! Native OS integrations: launch-at-login registration, desktop notifications,
//! Windows DPAPI secret encryption, restrictive Unix file permissions, browser
//! URL launch, and structured log file writing.

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{mpsc, OnceLock},
};

use chrono::Local;
use tokio::process::Command;

use crate::protocol::{AppSettings, LogLevel};

/// Registers or removes Nil Agent from the user's OS login startup items.
pub fn sync_autostart(enabled: bool) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe_str = exe.to_string_lossy().to_string();

    #[cfg(target_os = "windows")]
    {
        let value = format!("\"{exe_str}\"");
        tauri::async_runtime::spawn(async move {
            let mut cmd = Command::new("reg");
            if enabled {
                cmd.args([
                    "add",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "Nil Agent",
                    "/t",
                    "REG_SZ",
                    "/d",
                    &value,
                    "/f",
                ]);
            } else {
                cmd.args([
                    "delete",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "Nil Agent",
                    "/f",
                ]);
            }
            hide_windows_console(&mut cmd);
            let _ = cmd.output().await;
        });
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = crate::state::home_dir() {
            let plist = home
                .join("Library")
                .join("LaunchAgents")
                .join("dev.nilagent.desktop.plist");
            if enabled {
                if let Some(parent) = plist.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let content = format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>dev.nilagent.desktop</string>
  <key>ProgramArguments</key><array><string>{exe_str}</string></array>
  <key>RunAtLoad</key><true/>
</dict>
</plist>
"#
                );
                let _ = std::fs::write(plist, content);
            } else {
                let _ = std::fs::remove_file(plist);
            }
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(home) = crate::state::home_dir() {
            let entry = home
                .join(".config")
                .join("autostart")
                .join("nil-agent.desktop");
            if enabled {
                if let Some(parent) = entry.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let content = format!(
                    "[Desktop Entry]\nType=Application\nName=Nil Agent\nExec=\"{exe_str}\"\nX-GNOME-Autostart-enabled=true\n"
                );
                let _ = std::fs::write(entry, content);
            } else {
                let _ = std::fs::remove_file(entry);
            }
        }
    }
}

/// Sends a non-blocking native OS desktop notification when the app is unfocused or in tray.
pub fn send_desktop_notification(title: String, body: String) {
    if title.trim().is_empty() && body.trim().is_empty() {
        return;
    }

    tauri::async_runtime::spawn(async move {
        let _ = send_desktop_notification_async(&title, &body).await;
    });
}

/// Awaits delivery of a native OS desktop notification (used by both the Messages skill & test action).
pub async fn send_desktop_notification_async(title: &str, body: &str) -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    {
        let safe_title = xml_escape(title);
        let safe_body = xml_escape(body);
        let script = format!(
            r#"[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] > $null
$xml = New-Object Windows.Data.Xml.Dom.XmlDocument
$xml.LoadXml('<toast><visual><binding template="ToastText02"><text id="1">{safe_title}</text><text id="2">{safe_body}</text></binding></visual></toast>')
$toast = [Windows.UI.Notifications.ToastNotification]::new($xml)
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('dev.nilagent.desktop').Show($toast)"#
        );
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script]);
        hide_windows_console(&mut cmd);
        let out = cmd.output().await?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(anyhow::anyhow!("Desktop notification failed: {err}"));
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            esc(body),
            esc(title)
        );
        let out = Command::new("osascript")
            .args(["-e", &script])
            .output()
            .await?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(anyhow::anyhow!("Desktop notification failed: {err}"));
        }
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let out = Command::new("notify-send")
            .args([title, body])
            .output()
            .await?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(anyhow::anyhow!("Desktop notification failed: {err}"));
        }
        Ok(())
    }
}

/// Opens a file, folder or web address in whatever Windows uses for it. No
/// shell reads the target, so nothing in a name or address, such as an `&`, can
/// run as a command.
#[cfg(target_os = "windows")]
pub fn shell_open(target: &std::ffi::OsStr) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            window: *mut std::ffi::c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }
    const SHOW_NORMAL: i32 = 1;

    let wide: Vec<u16> = target.encode_wide().chain([0]).collect();
    // SAFETY: `wide` ends in a zero and outlives the call; null is allowed for
    // every other pointer
    let code = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SHOW_NORMAL,
        )
    };
    // Anything up to 32 is an error code
    if code > 32 {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "Windows could not open it (code {code})"
        )))
    }
}

/// Opens an `http://` or `https://` URL in the user's default system web browser.
pub async fn open_url_in_browser(url: &str) -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    {
        shell_open(std::ffi::OsStr::new(url))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn()?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(url).spawn()?;
        Ok(())
    }
}

/// Create Nil-owned directories privately without chmod'ing existing user folders.
pub(crate) fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

fn private_options() -> OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut options = OpenOptions::new();
        options.mode(0o600);
        options
    }
    #[cfg(not(unix))]
    OpenOptions::new()
}

/// Claim the name and set the private mode before writing the first byte.
pub(crate) fn write_private_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = private_options().write(true).create_new(true).open(path)?;
    let written = file.write_all(bytes);
    drop(file);
    if written.is_err() {
        let _ = fs::remove_file(path);
    }
    written
}

/// Publish in one same-directory rename. Never unlink the last good copy first.
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let pid = std::process::id();
    for _ in 0..128 {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_file_name(format!(".nil-{pid}-{id}.tmp"));
        match write_private_new(&tmp, bytes) {
            Ok(()) => {
                let published = fs::rename(&tmp, path);
                if published.is_err() {
                    let _ = fs::remove_file(&tmp);
                }
                return published;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "Could not reserve a temporary file for this save",
    ))
}

// ---------- Structured File Logging ----------

/// Fast rank comparison used to skip log formatting/cloning when filtered out.
pub fn level_rank(level: LogLevel) -> u8 {
    match level {
        LogLevel::Error => 0,
        LogLevel::Warn => 1,
        LogLevel::Info => 2,
        LogLevel::Debug => 3,
    }
}

fn level_tag(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Error => "ERROR",
        LogLevel::Warn => "WARN ",
        LogLevel::Info => "INFO ",
        LogLevel::Debug => "DEBUG",
    }
}

struct LogJob {
    dir: PathBuf,
    line: String,
}

fn log_sender() -> &'static mpsc::Sender<LogJob> {
    static TX: OnceLock<mpsc::Sender<LogJob>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<LogJob>();
        let _ = std::thread::Builder::new()
            .name("nil-logger".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    write_log_line(&job.dir, &job.line);
                }
            });
        tx
    })
}

fn write_log_line(dir: &Path, line: &str) {
    let _ = create_private_dir(dir);
    let log_path = dir.join("nil-agent.log");

    // Simple 2 MB rotation so logs never grow unbounded
    if let Ok(meta) = fs::metadata(&log_path) {
        if meta.len() > 2 * 1024 * 1024 {
            let old = dir.join("nil-agent.log.old");
            let _ = fs::remove_file(&old);
            let _ = fs::rename(&log_path, &old);
        }
    }

    if let Ok(mut file) = private_options().create(true).append(true).open(&log_path) {
        let _ = writeln!(file, "{line}");
    }
}

/// Appends a timestamped log line to `<data_dir>/nil-agent.log` asynchronously when `level`
/// meets or exceeds `settings.diagnostics.log_level`. Rotates cleanly at 2 MB.
pub fn log_event(settings: &AppSettings, level: LogLevel, target: &str, message: &str) {
    if level_rank(level) > level_rank(settings.diagnostics.log_level) {
        return;
    }
    let dir = crate::state::data_dir_for(settings);
    let ts = Local::now().format("%Y-%m-%d %H:%M:%S");
    let clean = message.replace(['\r', '\n'], " ");
    let line = format!("{ts} [{}] {target}: {clean}", level_tag(level));
    let _ = log_sender().send(LogJob { dir, line });
}

// ---------- Secret Protection at Rest (Windows DPAPI + Cross-Platform Envelope) ----------

const DPAPI_PREFIX: &str = "dpapi:";

/// A failed OS encryption must not persist a plain credential. The stripped
/// copy can still carry chat history, but cannot replace the settings file.
pub fn encrypt_settings_secrets(settings: &AppSettings) -> (AppSettings, bool) {
    protected_settings_with(settings, protect_secret)
}

fn protected_settings_with(
    settings: &AppSettings,
    protect: impl Fn(&str) -> Option<String>,
) -> (AppSettings, bool) {
    let mut complete = true;
    let mut out = settings.clone();
    let mut protect_field = |field: &mut String| {
        *field = protect(field).unwrap_or_else(|| {
            complete = false;
            String::new()
        });
    };
    for p in &mut out.providers {
        protect_field(&mut p.api_key);
    }
    protect_field(&mut out.local_server.api_key);
    protect_field(&mut out.web_search.api_key);
    protect_field(&mut out.messaging.webhook_url);
    protect_field(&mut out.messaging.bot_token);
    (out, complete)
}

/// Restores decrypted API keys and webhook tokens after loading `AppSettings` from disk.
/// Plaintext values (e.g. from legacy files or user JSON imports) pass through untouched.
pub fn decrypt_settings_secrets(settings: &mut AppSettings) {
    for p in &mut settings.providers {
        p.api_key = unprotect_secret(&p.api_key);
    }
    settings.local_server.api_key = unprotect_secret(&settings.local_server.api_key);
    settings.web_search.api_key = unprotect_secret(&settings.web_search.api_key);
    settings.messaging.webhook_url = unprotect_secret(&settings.messaging.webhook_url);
    settings.messaging.bot_token = unprotect_secret(&settings.messaging.bot_token);
}

fn protect_secret(plain: &str) -> Option<String> {
    if plain.is_empty() || plain.starts_with(DPAPI_PREFIX) {
        return Some(plain.to_string());
    }
    #[cfg(target_os = "windows")]
    {
        let cipher = dpapi_protect(plain.as_bytes())?;
        Some(format!("{DPAPI_PREFIX}{}", base64_encode(&cipher)))
    }
    #[cfg(not(target_os = "windows"))]
    Some(plain.to_string())
}

pub fn unprotect_secret(stored: &str) -> String {
    let Some(b64) = stored.strip_prefix(DPAPI_PREFIX) else {
        return stored.to_string();
    };
    #[cfg(target_os = "windows")]
    {
        if let Some(cipher) = base64_decode(b64) {
            if let Some(plain_bytes) = dpapi_unprotect(&cipher) {
                if let Ok(s) = String::from_utf8(plain_bytes) {
                    return s;
                }
            }
        }
    }
    let _ = b64;
    String::new()
}

#[cfg(target_os = "windows")]
mod win_dpapi {
    use std::ptr;

    #[repr(C)]
    pub struct DataBlob {
        pub cb_data: u32,
        pub pb_data: *mut u8,
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut std::ffi::c_void,
            p_prompt_struct: *mut std::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut std::ffi::c_void,
            p_prompt_struct: *mut std::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h_mem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    }

    pub fn protect(plain: &[u8]) -> Option<Vec<u8>> {
        let mut input_copy = plain.to_vec();
        let in_blob = DataBlob {
            cb_data: u32::try_from(input_copy.len()).ok()?,
            pb_data: input_copy.as_mut_ptr(),
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            return None;
        }
        let bytes = unsafe {
            std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize).to_vec()
        };
        unsafe {
            LocalFree(out_blob.pb_data as *mut std::ffi::c_void);
        }
        Some(bytes)
    }

    pub fn unprotect(cipher: &[u8]) -> Option<Vec<u8>> {
        let mut input_copy = cipher.to_vec();
        let in_blob = DataBlob {
            cb_data: u32::try_from(input_copy.len()).ok()?,
            pb_data: input_copy.as_mut_ptr(),
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                ptr::null_mut(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            return None;
        }
        let bytes = unsafe {
            std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize).to_vec()
        };
        unsafe {
            LocalFree(out_blob.pb_data as *mut std::ffi::c_void);
        }
        Some(bytes)
    }
}

#[cfg(target_os = "windows")]
fn dpapi_protect(plain: &[u8]) -> Option<Vec<u8>> {
    win_dpapi::protect(plain)
}

#[cfg(target_os = "windows")]
fn dpapi_unprotect(cipher: &[u8]) -> Option<Vec<u8>> {
    win_dpapi::unprotect(cipher)
}

#[cfg(any(target_os = "windows", test))]
fn base64_encode(data: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(data)
}

#[cfg(any(target_os = "windows", test))]
fn base64_decode(input: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let trimmed = input.trim();
    if trimmed.bytes().any(|b| b.is_ascii_whitespace()) {
        let cleaned: Vec<u8> = trimmed
            .bytes()
            .filter(|b| !b.is_ascii_whitespace())
            .collect();
        base64::engine::general_purpose::STANDARD.decode(cleaned).ok()
    } else {
        base64::engine::general_purpose::STANDARD.decode(trimmed).ok()
    }
}

#[cfg(target_os = "windows")]
pub fn hide_windows_console(cmd: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(target_os = "windows")]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_writes_replace_only_on_success_and_clean_up() {
        let root = std::env::temp_dir().join(format!("nil-save-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let dir = root.join("data");
        create_private_dir(&dir).unwrap();
        let file = dir.join("state.json");
        atomic_write(&file, b"first").unwrap();
        assert_eq!(
            write_private_new(&file, b"other").unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&file).unwrap(), b"first");
        atomic_write(&file, b"second").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"second");
        let folder = dir.join("folder");
        create_private_dir(&folder).unwrap();
        assert!(atomic_write(&folder, b"contents").is_err());
        assert!(folder.is_dir());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        write_log_line(&dir, "Started");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [&dir, &file, &dir.join("nil-agent.log")] {
                assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn base64_roundtrip() {
        for sample in [b"".as_slice(), b"a", b"ab", b"abc", b"sk-ant-secret-key-12345"] {
            let enc = base64_encode(sample);
            let dec = base64_decode(&enc).expect("valid base64");
            assert_eq!(dec, sample);
        }
    }

    #[test]
    fn incomplete_protection_omits_failed_fields_and_preserves_live_settings() {
        let mut settings = AppSettings::default();
        let sample = "temporary example";
        settings.providers[0].api_key = sample.into();
        settings.web_search.api_key = sample.into();
        settings.local_server.api_key = sample.into();
        settings.messaging.bot_token = sample.into();
        settings.messaging.webhook_url = "other example".into();
        let (for_disk, complete) = protected_settings_with(&settings, |value| match value {
            "" => Some(String::new()),
            "other example" => Some("protected value".into()),
            _ => None,
        });
        assert!(!complete);
        assert!(!serde_json::to_string(&for_disk).unwrap().contains(sample));
        assert_eq!(for_disk.messaging.webhook_url, "protected value");
        assert_eq!(settings.providers[0].api_key, sample);
        assert_eq!(settings.messaging.webhook_url, "other example");
    }

    #[test]
    fn secret_protection_roundtrip_preserves_plaintext() {
        let secret = "sk-test-nil-agent-987654321";
        let protected = protect_secret(secret).expect("credential protection");
        #[cfg(target_os = "windows")]
        {
            assert!(protected.starts_with(DPAPI_PREFIX));
            assert_ne!(protected, secret);
        }
        assert_eq!(unprotect_secret(&protected), secret);
        // Legacy plaintext passes through safely
        assert_eq!(unprotect_secret("sk-legacy-plain"), "sk-legacy-plain");
    }
}
