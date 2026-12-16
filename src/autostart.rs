//! "Run at Windows startup" via a Task Scheduler logon task (highest privileges, no UAC prompt).

use std::os::windows::process::CommandExt;
use std::process::Command;

pub const TASK_NAME: &str = "DalbearCleaner";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Current `DOMAIN\UserName` used for the logon trigger.
pub fn current_user_id() -> String {
    let user = std::env::var("USERNAME").unwrap_or_default();
    match std::env::var("USERDOMAIN") {
        Ok(domain) if !domain.is_empty() => format!("{domain}\\{user}"),
        _ => user,
    }
}

/// Task Scheduler 1.2 XML registering the exe at logon with highest privileges.
pub fn task_xml(exe_path: &str, user_id: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>DalbearCleaner startup task (runs elevated without UAC prompt)</Description>
    <URI>\{task}</URI>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
      <Delay>PT10S</Delay>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>--autostart</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        task = TASK_NAME,
        user = xml_escape(user_id),
        exe = xml_escape(exe_path),
    )
}

fn run_schtasks(raw_args: &str) -> Result<std::process::Output, String> {
    Command::new("schtasks.exe")
        .raw_arg(raw_args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("schtasks 실행 실패: {e}"))
}

/// True when the scheduled task currently exists.
pub fn is_enabled() -> bool {
    match run_schtasks(&format!("/Query /TN {TASK_NAME}")) {
        Ok(output) => output.status.success(),
        Err(_) => false,
    }
}

/// Create or delete the logon task.
pub fn set_enabled(enable: bool) -> Result<(), String> {
    if enable {
        let exe = std::env::current_exe()
            .map_err(|e| format!("실행 파일 경로를 찾을 수 없습니다: {e}"))?;
        let exe_str = exe.to_string_lossy().to_string();
        let xml = task_xml(&exe_str, &current_user_id());

        let dir = crate::config::data_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("폴더 생성 실패: {e}"))?;
        let xml_path = dir.join("autostart-task.xml");
        write_utf16le_with_bom(&xml_path, &xml).map_err(|e| format!("작업 XML 저장 실패: {e}"))?;

        let args = format!(
            "/Create /TN {TASK_NAME} /XML \"{}\" /F",
            xml_path.to_string_lossy()
        );
        let output = run_schtasks(&args)?;
        let _ = std::fs::remove_file(&xml_path);
        if output.status.success() && is_enabled() {
            Ok(())
        } else {
            Err("작업 스케줄러 등록에 실패했습니다.".to_string())
        }
    } else {
        if !is_enabled() {
            return Ok(());
        }
        let output = run_schtasks(&format!("/Delete /TN {TASK_NAME} /F"))?;
        if output.status.success() || !is_enabled() {
            Ok(())
        } else {
            Err("작업 스케줄러 등록 해제에 실패했습니다.".to_string())
        }
    }
}

fn write_utf16le_with_bom(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let mut bytes = Vec::with_capacity(2 + text.len() * 2);
    bytes.extend_from_slice(&[0xFF, 0xFE]);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(path, bytes)
}

/// Keep the task's executable path pointed at the running exe when startup is enabled.
pub fn refresh_task_if_enabled(configured_enabled: bool) -> bool {
    if configured_enabled {
        if let Err(err) = set_enabled(true) {
            crate::log::warn(&format!("자동 시작 작업 갱신 실패: {err}"));
            return is_enabled();
        }
        true
    } else {
        is_enabled()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_xml_special_characters() {
        assert_eq!(xml_escape(r#"A&B<C>"D'"#), "A&amp;B&lt;C&gt;&quot;D&apos;");
    }

    #[test]
    fn task_xml_contains_required_settings() {
        let xml = task_xml(r"D:\Apps\Dal bear\DalbearCleaner.exe", r"PC\user");
        assert!(xml.contains("<LogonTrigger>"));
        assert!(xml.contains("<UserId>PC\\user</UserId>"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(xml.contains("<Command>D:\\Apps\\Dal bear\\DalbearCleaner.exe</Command>"));
        assert!(xml.contains("<Arguments>--autostart</Arguments>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(xml.contains("<Delay>PT10S</Delay>"));
        // Ampersands in paths must be escaped to keep the XML valid.
        let xml2 = task_xml(r"C:\A&B\app.exe", "PC\\user");
        assert!(xml2.contains("<Command>C:\\A&amp;B\\app.exe</Command>"));
    }
}
