//! Native OS integrations: launch-at-login registration, desktop notifications,
//! and restrictive file permissions for stored settings/keys.

use std::path::Path;

use tokio::process::Command;

/// Registers or removes Null Agent from the user's OS login startup items.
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
                    "Null Agent",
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
                    "Null Agent",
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
                .join("dev.nullagent.desktop.plist");
            if enabled {
                if let Some(parent) = plist.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let content = format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>dev.nullagent.desktop</string>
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
                .join("null-agent.desktop");
            if enabled {
                if let Some(parent) = entry.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let content = format!(
                    "[Desktop Entry]\nType=Application\nName=Null Agent\nExec=\"{exe_str}\"\nX-GNOME-Autostart-enabled=true\n"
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
        #[cfg(target_os = "windows")]
        {
            let safe_title = xml_escape(&title);
            let safe_body = xml_escape(&body);
            let script = format!(
                r#"[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] > $null
$xml = New-Object Windows.Data.Xml.Dom.XmlDocument
$xml.LoadXml('<toast><visual><binding template="ToastText02"><text id="1">{safe_title}</text><text id="2">{safe_body}</text></binding></visual></toast>')
$toast = [Windows.UI.Notifications.ToastNotification]::new($xml)
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('dev.nullagent.desktop').Show($toast)"#
            );
            let mut cmd = Command::new("powershell");
            cmd.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script]);
            hide_windows_console(&mut cmd);
            let _ = cmd.output().await;
        }

        #[cfg(target_os = "macos")]
        {
            let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
            let script = format!(
                "display notification \"{}\" with title \"{}\"",
                esc(&body),
                esc(&title)
            );
            let _ = Command::new("osascript")
                .args(["-e", &script])
                .output()
                .await;
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let _ = Command::new("notify-send")
                .args([&title, &body])
                .output()
                .await;
        }
    });
}

/// Tightens permissions on sensitive local files (e.g. `settings.json` containing API keys).
pub fn restrict_secret_file(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(path) {
            let mut perms = meta.permissions();
            perms.set_mode(0o600);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

#[cfg(target_os = "windows")]
fn hide_windows_console(cmd: &mut Command) {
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
