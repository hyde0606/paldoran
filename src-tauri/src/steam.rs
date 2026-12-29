use anyhow::{ensure, Context, Result};
use std::{fs, path::{Path, PathBuf}, process::Command, ptr::null};
use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
use winreg::{enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE}, RegKey};

// Valve KeyValues의 따옴표 문자열 쌍만 읽고 주석과 중첩 경계는 건너뛴다.
fn pairs(data: &str) -> Vec<(String, String)> {
    let mut chars = data.chars().peekable();
    let mut key = None;
    let mut out = Vec::new();
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.peek() == Some(&'/') => { chars.by_ref().take_while(|c| *c != '\n').count(); }
            '{' | '}' => key = None,
            '"' => {
                let mut value = String::new();
                loop {
                    match chars.next() {
                        None => return out,
                        Some('"') => break,
                        Some('\\') if matches!(chars.peek(), Some('\\' | '"')) => value.push(chars.next().unwrap()),
                        Some(v) => value.push(v),
                    }
                }
                if let Some(k) = key.take() { out.push((k, value)); }
                else { key = Some(value.to_ascii_lowercase()); }
            }
            _ => {}
        }
    }
    out
}

fn libraries(vdf: &str) -> Vec<PathBuf> {
    pairs(vdf).into_iter()
        .filter(|(k, _)| k == "path" || k.parse::<u32>().is_ok())
        .map(|(_, v)| PathBuf::from(v)).filter(|p| p.is_absolute()).collect()
}

fn install_dir(acf: &str) -> Option<String> {
    pairs(acf).into_iter().find(|(k, v)| k == "installdir" && !v.is_empty()
        && !v.contains(['/', '\\', ':']) && v != "." && v != "..").map(|(_, v)| v)
}

pub fn valid(dir: &Path) -> bool {
    dir.is_absolute() && dir.join("Palworld.exe").is_file() && dir.join("Pal").is_dir()
}

pub fn detect() -> Option<PathBuf> {
    for (hive, sub, field) in [
        (HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
    ] {
        let Ok(key) = RegKey::predef(hive).open_subkey(sub) else { continue };
        let Ok(base) = key.get_value::<String, _>(field) else { continue };
        let root = PathBuf::from(base);
        let vdf = fs::read_to_string(root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
        for lib in std::iter::once(root).chain(libraries(&vdf)) {
            let apps = lib.join("steamapps");
            let Ok(acf) = fs::read_to_string(apps.join("appmanifest_1623730.acf")) else { continue };
            if let Some(name) = install_dir(&acf) {
                let dir = apps.join("common").join(name);
                if valid(&dir) { return Some(dir); }
            }
        }
    }
    None
}

pub fn open(url: &str) -> bool {
    let wide: Vec<_> = url.encode_utf16().chain([0]).collect();
    // 인자를 명령 셸에 전달하지 않고 Windows의 등록된 URI 처리기를 호출한다.
    let result = unsafe {
        ShellExecuteW(std::ptr::null_mut(), null(), wide.as_ptr(), null(), null(), SW_SHOWNORMAL)
    };
    result as isize > 32
}

pub fn launch(root: Option<&Path>) -> Result<()> {
    if open("steam://rungameid/1623730") { return Ok(()); }
    let dir = root.context("설정에서 팰월드 폴더를 선택하세요.")?;
    ensure!(valid(dir), "팰월드 폴더를 확인하세요.");
    Command::new(dir.join("Palworld.exe")).current_dir(dir).spawn()
        .context("Steam과 팰월드 설치 상태를 확인하세요.")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modern_and_legacy_vdf() {
        let vdf = r#""libraryfolders" { "0" { "path" "C:\\Steam" "apps" { "1623730" "111" } }
            // "path" "F:\\ignore"
            "1" "D:\\Steam Library" "2" { "path" "E:/게임" } }"#;
        assert_eq!(libraries(vdf), [PathBuf::from(r"C:\Steam"), PathBuf::from(r"D:\Steam Library"), PathBuf::from("E:/게임")]);
    }
    #[test]
    fn acf_folder() {
        assert_eq!(install_dir(r#""AppState" { "InstallDir" "Palworld Test" }"#).as_deref(), Some("Palworld Test"));
        assert_eq!(install_dir(r#""installdir" "../Palworld""#), None);
        assert_eq!(install_dir(r#""installdir" "bad"#), None);
    }
}
