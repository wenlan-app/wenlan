// SPDX-License-Identifier: Apache-2.0
//! Task Scheduler XML keeps the executable separate from its arguments.

pub(super) fn task_name(root: Option<&std::path::Path>) -> String {
    let Some(root) = root else {
        return "WenlanServer".into();
    };
    use sha2::{Digest, Sha256};
    format!(
        "WenlanServer-{:x}",
        Sha256::digest(normalized_root(root).as_bytes())
    )
}

pub(super) fn same_root(left: &std::path::Path, right: &std::path::Path) -> bool {
    normalized_root(left) == normalized_root(right)
}

fn normalized_root(root: &std::path::Path) -> String {
    // The final directory may not exist yet. Canonicalize its nearest existing
    // ancestor too, so short Windows names and junctions cannot change the task
    // identity merely because installation creates the final directory.
    let absolute = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    let root = absolute
        .ancestors()
        .find_map(|ancestor| {
            let mut resolved = std::fs::canonicalize(ancestor).ok()?;
            let suffix = absolute.strip_prefix(ancestor).ok()?;
            for part in suffix.components() {
                match part {
                    std::path::Component::ParentDir => {
                        resolved.pop();
                    }
                    std::path::Component::CurDir => {}
                    _ => resolved.push(part.as_os_str()),
                }
            }
            Some(resolved)
        })
        .unwrap_or(absolute);
    let normalized = root.to_string_lossy().replace('\\', "/");
    let normalized = normalized.strip_prefix("//?/").unwrap_or(&normalized);
    let normalized = normalized
        .strip_prefix("UNC/")
        .or_else(|| normalized.strip_prefix("unc/"))
        .map(|path| format!("//{path}"))
        .unwrap_or_else(|| normalized.to_owned());
    normalized
}

fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Quote one Windows argv member, including trailing backslashes before `"`.
fn quote(value: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0;
    for ch in value.chars() {
        if ch == '\\' {
            slashes += 1;
            continue;
        }
        if ch == '"' {
            out.push_str(&"\\".repeat(slashes * 2 + 1));
        } else {
            out.push_str(&"\\".repeat(slashes));
        }
        slashes = 0;
        out.push(ch);
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

#[cfg(windows)]
pub(super) fn parse_arguments(arguments: &str) -> std::io::Result<Vec<String>> {
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "shell32")]
    extern "system" {
        fn CommandLineToArgvW(command: *const u16, count: *mut i32) -> *mut *mut u16;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(memory: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    }
    // argv[0] follows different quoting rules. Supply a harmless executable
    // and parse only its arguments using the Windows parser itself.
    let input: Vec<u16> = format!("wenlan-server.exe {arguments}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut count = 0;
    // SAFETY: input is NUL-terminated; the OS owns a count-element argv array
    // and NUL-terminated strings until the matching LocalFree below.
    unsafe {
        let argv = CommandLineToArgvW(input.as_ptr(), &mut count);
        if argv.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let mut result = Vec::new();
        for index in 1..count {
            let value = *argv.add(index as usize);
            let mut length = 0;
            while *value.add(length) != 0 {
                length += 1;
            }
            result.push(
                std::ffi::OsString::from_wide(std::slice::from_raw_parts(value, length))
                    .to_string_lossy()
                    .into_owned(),
            );
        }
        LocalFree(argv.cast());
        Ok(result)
    }
}

pub(super) fn task_xml(
    program: &str,
    data_root: Option<&str>,
    bind: std::net::SocketAddr,
) -> String {
    let mut args = vec![
        "--port".to_string(),
        bind.port().to_string(),
        "--bind-addr".to_string(),
        bind.to_string(),
    ];
    if let Some(root) = data_root {
        args.extend(["--data-dir".into(), root.into()]);
    }
    let arguments = args
        .iter()
        .map(|arg| quote(arg))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<Triggers><LogonTrigger><Enabled>true</Enabled></LogonTrigger></Triggers>
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT0S</ExecutionTimeLimit></Settings>
<Actions><Exec><Command>{}</Command><Arguments>{}</Arguments></Exec></Actions>
</Task>"#,
        xml(program),
        xml(&arguments)
    )
}

/// The login task 0.23.x registered for the icon; only tests write one now.
#[cfg(test)]
pub(crate) fn tray_task_xml_with_token(
    program: &str,
    root: &str,
    host: &str,
    token: &str,
) -> String {
    let arguments = ["--data-dir", root, "--host", host]
        .iter()
        .map(|arg| quote(arg))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<RegistrationInfo><Description>{}</Description></RegistrationInfo>
<Triggers><LogonTrigger><Enabled>true</Enabled></LogonTrigger></Triggers>
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT0S</ExecutionTimeLimit></Settings>
<Actions><Exec><Command>{}</Command><Arguments>{}</Arguments></Exec></Actions>
</Task>"#,
        xml(token),
        xml(program),
        xml(&arguments)
    )
}

pub(crate) fn task_xml_uses_executable(xml: &[u8], executable: &std::path::Path) -> bool {
    let Ok(xml) = std::str::from_utf8(xml) else {
        return false;
    };
    let Some(start) = xml.find("<Command>") else {
        return false;
    };
    let value = &xml[start + "<Command>".len()..];
    let Some(end) = value.find("</Command>") else {
        return false;
    };
    let command = value[..end]
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    let normalize = |path: &str| {
        let path = path.trim().trim_matches('"').replace('/', "\\");
        let path = path.strip_prefix("\\\\?\\").unwrap_or(&path);
        path.to_ascii_lowercase()
    };
    normalize(&command) == normalize(&executable.to_string_lossy())
}

#[cfg(windows)]
pub(crate) fn pending_task_matches(actual: &[u8], expected_xml: &str) -> bool {
    let Ok(actual) = std::str::from_utf8(actual) else {
        return false;
    };
    normalize_task_xml(actual) == normalize_task_xml(expected_xml)
}

#[cfg(windows)]
fn normalize_task_xml(xml: &str) -> String {
    let xml = xml.trim_start_matches('\u{feff}');
    let xml = if let Some(end) = xml.find("?>") {
        if xml[..end].trim_start().starts_with("<?xml") {
            &xml[end + 2..]
        } else {
            xml
        }
    } else {
        xml
    };
    let chars: Vec<char> = xml.chars().collect();
    let mut normalized = String::with_capacity(xml.len());
    let mut index = 0;
    while index < chars.len() {
        if chars[index].is_whitespace() && normalized.ends_with('>') {
            let mut next = index;
            while next < chars.len() && chars[next].is_whitespace() {
                next += 1;
            }
            if next < chars.len() && chars[next] == '<' {
                index = next;
                continue;
            }
        }
        normalized.push(chars[index]);
        index += 1;
    }
    normalized
}

/// Close the writer before Task Scheduler opens the XML. Keep automatic
/// cleanup through TempPath until registration has finished.
pub(crate) fn write_task_definition(xml: &str) -> std::io::Result<tempfile::TempPath> {
    let mut definition = tempfile::Builder::new().suffix(".xml").tempfile()?;
    std::io::Write::write_all(&mut definition, xml.as_bytes())?;
    Ok(definition.into_temp_path())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleanup_matches_only_the_task_executable_path() {
        let xml = br#"<Task><Actions><Exec><Command>C:\Program Files\Wenlan\wenlan-tray.exe</Command></Exec></Actions></Task>"#;
        assert!(task_xml_uses_executable(
            xml,
            std::path::Path::new(r"c:/program files/wenlan/wenlan-tray.exe")
        ));
        assert!(!task_xml_uses_executable(
            xml,
            std::path::Path::new(r"C:\Users\user\npm\wenlan-tray.exe")
        ));
    }

    #[cfg(windows)]
    #[test]
    fn task_definition_is_closed_before_an_external_reader_opens_it() {
        use std::os::windows::fs::OpenOptionsExt;
        let xml = "<Task>fixture</Task>";
        let definition = write_task_definition(xml).unwrap();
        let path = definition.to_path_buf();
        let reader = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .expect("Task Scheduler must be able to open the XML exclusively");
        drop(reader);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), xml);
        drop(definition);
        assert!(!path.exists());
    }

    #[test]
    #[cfg(windows)]
    fn scheduler_parses_the_production_action_without_registering_a_task() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("definition.xml");
        let program = r"C:\Program Files\中文 & Co\wenlan-server.exe";
        std::fs::write(
            &path,
            task_xml(
                program,
                Some(r"D:\Notes & Data"),
                "127.0.0.1:17917".parse().unwrap(),
            ),
        )
        .unwrap();
        let result = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference='Stop'; $service=New-Object -ComObject Schedule.Service; $task=$service.NewTask(0); $task.XmlText=[IO.File]::ReadAllText($env:WENLAN_TASK_XML_FIXTURE); if ($task.Actions.Item(1).Path -cne $env:WENLAN_TASK_PROGRAM_FIXTURE) {throw 'executable path changed'}; if (-not $task.Actions.Item(1).Arguments.Contains('17917')) {throw 'bind address missing'}; Write-Output 'TASK_XML_OK'"])
            .env("WENLAN_TASK_XML_FIXTURE", &path).env("WENLAN_TASK_PROGRAM_FIXTURE", program)
            .output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(String::from_utf8_lossy(&result.stdout).contains("TASK_XML_OK"));
    }
    #[test]
    fn executable_and_runtime_are_independent_xml_fields() {
        let value = task_xml(
            r"C:\Program Files\中文 & Co\wenlan-server.exe",
            Some("D:\\Notes & Data\\"),
            "127.0.0.1:17917".parse().unwrap(),
        );
        assert!(
            value.contains(r"<Command>C:\Program Files\中文 &amp; Co\wenlan-server.exe</Command>")
        );
        assert!(value.contains("&quot;--bind-addr&quot; &quot;127.0.0.1:17917&quot;"));
        assert!(value.contains("&quot;D:\\Notes &amp; Data\\\\&quot;"));
        let owned = tray_task_xml_with_token(
            "wenlan-tray.exe",
            "C:\\data",
            "http://127.0.0.1:17917",
            "pending-token",
        );
        assert!(owned.contains("<Description>pending-token</Description>"));
    }
    #[test]
    #[cfg(windows)]
    fn pending_token_does_not_authorize_a_changed_definition() {
        let program = r"C:\Program Files\wenlan-tray.exe";
        let root = r"C:\Data";
        let host = "http://127.0.0.1:17917";
        let expected = tray_task_xml_with_token(program, root, host, "pending-token");
        assert!(pending_task_matches(expected.as_bytes(), &expected));
        assert!(pending_task_matches(
            expected.replace(">\n<", ">  \n  <").as_bytes(),
            &expected
        ));
        for modified in [
            expected.replace("17917", "7878"),
            expected.replace("<Enabled>true</Enabled>", "<Enabled>false</Enabled>"),
            expected.replace(
                "<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>",
                "<ExecutionTimeLimit>PT1H</ExecutionTimeLimit>",
            ),
            expected.replace(
                "</Actions>",
                "<Exec><Command>other.exe</Command><Arguments></Arguments></Exec></Actions>",
            ),
        ] {
            assert!(!pending_task_matches(modified.as_bytes(), &expected));
        }
    }
    #[test]
    fn argument_quotes_round_trip_trailing_slashes() {
        assert_eq!(quote("C:\\data\\"), "\"C:\\data\\\\\"");
        assert_eq!(quote("a\"b"), "\"a\\\"b\"");
    }
    #[test]
    #[cfg(windows)]
    fn arguments_round_trip_through_the_native_windows_parser() {
        let expected = vec![
            "--data-dir",
            "C:\\中文 Notes & Co\\",
            "a\"b",
            "--bind-addr",
            "127.0.0.1:17917",
        ];
        let encoded = expected
            .iter()
            .map(|arg| quote(arg))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(parse_arguments(&encoded).unwrap(), expected);
    }
    #[test]
    fn custom_roots_do_not_control_the_default_task() {
        assert_eq!(task_name(None), "WenlanServer");
        let first = task_name(Some(std::path::Path::new("scratch-a")));
        assert_ne!(first, "WenlanServer");
        assert_ne!(first, task_name(Some(std::path::Path::new("scratch-b"))));
    }
    #[test]
    fn creating_the_data_root_cannot_change_the_task_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("new-root");
        let before = task_name(Some(&root));
        std::fs::create_dir(&root).unwrap();
        assert_eq!(before, task_name(Some(&root)));
    }
    #[test]
    fn missing_roots_use_the_existing_parents_filesystem_identity() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("中文 long parent");
        std::fs::create_dir(&parent).unwrap();
        let canonical_parent = std::fs::canonicalize(&parent).unwrap();
        let missing = parent.join("not-created/../new-root");
        assert_eq!(
            task_name(Some(&missing)),
            task_name(Some(&canonical_parent.join("new-root")))
        );
        std::fs::create_dir_all(&missing).unwrap();
        assert_eq!(
            task_name(Some(&missing)),
            task_name(Some(&canonical_parent.join("new-root")))
        );
    }
    #[test]
    #[cfg(windows)]
    fn windows_short_parent_names_keep_the_same_task_identity() {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        #[link(name = "kernel32")]
        extern "system" {
            fn GetShortPathNameW(path: *const u16, short: *mut u16, size: u32) -> u32;
        }
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("Long parent with spaces");
        std::fs::create_dir(&parent).unwrap();
        let input: Vec<_> = parent.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut short = vec![0u16; 32768];
        // SAFETY: both buffers are valid for their declared lengths; input is
        // NUL-terminated and the returned length bounds the output below.
        let length =
            unsafe { GetShortPathNameW(input.as_ptr(), short.as_mut_ptr(), short.len() as u32) };
        assert!(length > 0 && (length as usize) < short.len());
        let alias =
            std::path::PathBuf::from(std::ffi::OsString::from_wide(&short[..length as usize]));
        let selected = alias.join("new-root");
        let expected = std::fs::canonicalize(&parent).unwrap().join("new-root");
        let task = task_name(Some(&expected));
        assert_eq!(task_name(Some(&selected)), task);
        std::fs::create_dir(&selected).unwrap();
        assert_eq!(task_name(Some(&selected)), task);
    }
    #[test]
    fn case_sensitive_roots_are_not_collapsed_into_one_task() {
        let dir = tempfile::tempdir().unwrap();
        assert_ne!(
            task_name(Some(&dir.path().join("Case-A"))),
            task_name(Some(&dir.path().join("case-a")))
        );
    }
}
