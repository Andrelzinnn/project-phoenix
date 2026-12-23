use std::io;
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "discord-phoenix.desktop";
pub const DIR_ENV: &str = "PHOENIX_AUTOSTART_DIR";
pub const WIN_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const WIN_RUN_VALUE: &str = "DiscordPhoenix";

pub fn windows_run_command(exe: &Path) -> String {
    format!("\"{}\"", exe.to_string_lossy())
}

fn dir_override() -> Option<PathBuf> {
    phoenix_base::paths::env_dir(DIR_ENV).filter(|d| !d.is_empty()).map(PathBuf::from)
}

pub fn dir() -> Option<PathBuf> {
    if let Some(d) = dir_override() {
        return Some(d);
    }
    Some(phoenix_base::paths::config_home()?.join("autostart"))
}

fn exec_arg(exe: &Path) -> String {
    let s = exe.to_string_lossy();
    if !s.chars().any(|c| c.is_whitespace() || "\"'\\><~|&;$*?#()`".contains(c)) {
        return s.into_owned();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

pub fn entry(exe: &Path) -> String {
    let name = exe.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| phoenix_base::APP_ID.to_owned());
    format!(
        "[Desktop Entry]\nType=Application\nExec={}\nHidden=false\nNoDisplay=false\nName={name}\nIcon={}\nComment=Text and voice chat for gamers.\nX-GNOME-Autostart-enabled=true\n",
        exec_arg(exe),
        phoenix_base::APP_ID,
    )
}

pub fn is_installed_in(dir: &Path) -> bool {
    dir.join(FILE_NAME).is_file()
}

pub fn install_in(dir: &Path, exe: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(FILE_NAME);
    let tmp = dir.join(format!(".{FILE_NAME}.tmp"));
    std::fs::write(&tmp, entry(exe))?;
    std::fs::rename(tmp, path)
}

pub fn uninstall_in(dir: &Path) -> io::Result<()> {
    match std::fs::remove_file(dir.join(FILE_NAME)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

#[cfg(windows)]
mod win_reg {
    use std::io;
    use std::path::Path;

    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows::core::HSTRING;

    use super::{WIN_RUN_KEY, WIN_RUN_VALUE, windows_run_command};

    fn os_err(err: windows::Win32::Foundation::WIN32_ERROR) -> io::Error {
        io::Error::from_raw_os_error(err.0 as i32)
    }

    pub fn read() -> Option<String> {
        let mut key = HKEY::default();
        let subkey = HSTRING::from(WIN_RUN_KEY);
        let value = HSTRING::from(WIN_RUN_VALUE);
        // SAFETY: subkey and value are valid null-terminated UTF-16 strings; key is closed before returning.
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER, &subkey, None, KEY_READ, &mut key) != ERROR_SUCCESS {
                return None;
            }
            let mut len = 0u32;
            let res = RegQueryValueExW(key, &value, None, None, None, Some(&mut len));
            if res != ERROR_SUCCESS || len == 0 {
                let _ = RegCloseKey(key);
                return None;
            }
            let mut buf = vec![0u8; len as usize];
            let res = RegQueryValueExW(key, &value, None, None, Some(buf.as_mut_ptr()), Some(&mut len));
            let _ = RegCloseKey(key);
            if res != ERROR_SUCCESS {
                return None;
            }
            let units: Vec<u16> = buf[..len as usize].chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
            let s = String::from_utf16_lossy(&units).trim_end_matches('\0').to_owned();
            (!s.is_empty()).then_some(s)
        }
    }

    pub fn install(exe: &Path) -> io::Result<()> {
        let mut key = HKEY::default();
        let subkey = HSTRING::from(WIN_RUN_KEY);
        let value = HSTRING::from(WIN_RUN_VALUE);
        let cmd = windows_run_command(exe);
        let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes: Vec<u8> = wide.into_iter().flat_map(u16::to_le_bytes).collect();
        // SAFETY: subkey and value are valid UTF-16 strings, bytes is NUL-terminated UTF-16, and key is closed before returning.
        unsafe {
            let err = RegOpenKeyExW(HKEY_CURRENT_USER, &subkey, None, KEY_SET_VALUE, &mut key);
            if err != ERROR_SUCCESS {
                return Err(os_err(err));
            }
            let res = RegSetValueExW(key, &value, None, REG_SZ, Some(&bytes));
            let _ = RegCloseKey(key);
            if res != ERROR_SUCCESS {
                return Err(os_err(res));
            }
        }
        Ok(())
    }

    pub fn uninstall() -> io::Result<()> {
        let mut key = HKEY::default();
        let subkey = HSTRING::from(WIN_RUN_KEY);
        let value = HSTRING::from(WIN_RUN_VALUE);
        // SAFETY: subkey and value are valid UTF-16 strings; key is closed before returning.
        unsafe {
            let err = RegOpenKeyExW(HKEY_CURRENT_USER, &subkey, None, KEY_SET_VALUE, &mut key);
            if err == ERROR_FILE_NOT_FOUND {
                return Ok(());
            }
            if err != ERROR_SUCCESS {
                return Err(os_err(err));
            }
            let res = RegDeleteValueW(key, &value);
            let _ = RegCloseKey(key);
            if res != ERROR_SUCCESS && res != ERROR_FILE_NOT_FOUND {
                return Err(os_err(res));
            }
        }
        Ok(())
    }
}

pub fn is_installed() -> bool {
    #[cfg(windows)]
    if dir_override().is_none() {
        return win_reg::read().is_some();
    }
    dir().is_some_and(|d| is_installed_in(&d))
}

pub fn set(on: bool) {
    #[cfg(windows)]
    if dir_override().is_none() {
        let res = if on { std::env::current_exe().and_then(|exe| win_reg::install(&exe)) } else { win_reg::uninstall() };
        if let Err(e) = res {
            tracing::warn!("autostart: {e}");
        }
        return;
    }
    let Some(d) = dir() else { return };
    let res = if on { std::env::current_exe().and_then(|exe| install_in(&d, &exe)) } else { uninstall_in(&d) };
    if let Err(e) = res {
        tracing::warn!("autostart: {e}");
    }
}

pub fn refresh() {
    #[cfg(windows)]
    if dir_override().is_none() {
        if let Some(current) = win_reg::read()
            && let Ok(exe) = std::env::current_exe()
            && current != windows_run_command(&exe)
            && let Err(e) = win_reg::install(&exe)
        {
            tracing::warn!("autostart: {e}");
        }
        return;
    }
    let Some(d) = dir() else { return };
    if is_installed_in(&d)
        && let Ok(exe) = std::env::current_exe()
        && std::fs::read_to_string(d.join(FILE_NAME)).ok().as_deref() != Some(entry(&exe).as_str())
    {
        let _ = install_in(&d, &exe);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("phoenix-autostart-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn entry_matches_the_client_layout() {
        let e = entry(Path::new("/opt/phoenix/discord-phoenix"));
        assert_eq!(
            e,
            "[Desktop Entry]\nType=Application\nExec=/opt/phoenix/discord-phoenix\nHidden=false\nNoDisplay=false\nName=discord-phoenix\nIcon=discord-phoenix\nComment=Text and voice chat for gamers.\nX-GNOME-Autostart-enabled=true\n"
        );
        assert!(entry(Path::new("/home/a b/my \"app\"")).contains("Exec=\"/home/a b/my \\\"app\\\"\"\n"));
    }

    #[test]
    fn install_and_uninstall_in_a_temp_dir() {
        let d = temp_dir("roundtrip");
        assert!(!is_installed_in(&d));
        install_in(&d, Path::new("/usr/bin/discord-phoenix")).unwrap();
        assert!(is_installed_in(&d));
        assert!(std::fs::read_to_string(d.join(FILE_NAME)).unwrap().contains("Exec=/usr/bin/discord-phoenix\n"));
        uninstall_in(&d).unwrap();
        assert!(!is_installed_in(&d));
        uninstall_in(&d).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn windows_run_command_quotes_executable_path() {
        assert_eq!(windows_run_command(Path::new(r"C:\Program Files\Discord Phoenix\discord-phoenix.exe")), "\"C:\\Program Files\\Discord Phoenix\\discord-phoenix.exe\"");
    }
}
