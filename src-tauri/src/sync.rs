use crate::{remote::{self, FileSpec, Manifest}, steam};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap, fs::{self, File}, io::{ErrorKind, Read, Write},
    os::windows::fs::MetadataExt, path::{Path, PathBuf},
};

pub const PREFIXES: [&str; 4] = [
    "Pal/Content/Paks/~mods/", "Pal/Content/Paks/LogicMods/", "Pal/Binaries/Win64/ue4ss/", "Pal/Binaries/Win64/Mods/",
];
// UE4SS가 게임 실행 파일 옆에 두는 파일. 게임 원본에는 없는 이름만 허용한다.
pub const FILES: [&str; 3] = [
    "Pal/Binaries/Win64/dwmapi.dll", "Pal/Binaries/Win64/UE4SS.dll", "Pal/Binaries/Win64/UE4SS-settings.ini",
];

pub fn validate_path(p: &str) -> Result<()> {
    ensure!(FILES.contains(&p) || PREFIXES.iter().any(|s| p.starts_with(s)), "모드 폴더 밖의 경로입니다.");
    for part in p.split('/') {
        let stem = part.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
        let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
            || ["COM", "LPT"].iter().any(|prefix| stem.strip_prefix(prefix).is_some_and(|n|
                n.chars().count() == 1 && "123456789¹²³".contains(n)));
        ensure!(!device && !part.is_empty() && part == part.trim() && !part.ends_with('.')
            && !part.chars().any(|c| c.is_control() || r#"<>:"\|?*"#.contains(c)), "잘못된 모드 경로입니다.");
    }
    Ok(())
}

// 이미 존재하는 모든 중간 폴더와 파일에서 Windows 정션 및 심볼릭 링크를 거부한다.
fn target(root: &Path, rel: &str, create: bool) -> Result<PathBuf> {
    validate_path(rel)?;
    let mut full = root.to_owned();
    let mut parts = rel.split('/').peekable();
    while let Some(part) = parts.next() {
        full.push(part);
        let parent = parts.peek().is_some();
        let meta = match fs::symlink_metadata(&full) {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                if !create || !parent { continue; }
                fs::create_dir(&full)?;
                fs::symlink_metadata(&full)?
            }
            Err(e) => return Err(e.into()),
        };
        ensure!(meta.file_attributes() & 0x400 == 0 && if parent { meta.is_dir() } else { meta.is_file() },
            "연결된 경로나 잘못된 파일 형식입니다.");
    }
    Ok(full)
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct State {
    pub game_dir: Option<PathBuf>,
    // 같은 상대 경로라도 다른 설치 폴더의 파일에는 소유권이 없다.
    managed: BTreeMap<PathBuf, BTreeMap<String, FileSpec>>,
}

#[derive(Serialize)]
pub struct Mod {
    pub name: String,
    pub version: String,
}

impl State {
    pub fn read(home: &Path) -> Result<Self> {
        match fs::read(home.join("state.json")) {
            Ok(raw) => serde_json::from_slice(&raw).context("설치 기록을 읽을 수 없습니다."),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, home: &Path) -> Result<()> {
        let mut tmp = tempfile::Builder::new().suffix(".tmp").tempfile_in(home)?;
        serde_json::to_writer_pretty(&mut tmp, self)?;
        tmp.as_file().sync_all()?;
        tmp.persist(home.join("state.json"))?;
        Ok(())
    }

    pub fn installed(&self) -> Vec<Mod> {
        let Some(root) = self.game_dir.as_ref().and_then(|p| p.canonicalize().ok()) else { return vec![] };
        let mut list = BTreeMap::new();
        if let Some(entries) = self.managed.get(&root) {
            for f in entries.values() {
                if target(&root, &f.path, false).is_ok_and(|p| p.is_file()) {
                    list.insert((f.name.clone(), f.version.clone()), ());
                }
            }
        }
        list.into_keys().map(|(name, version)| Mod {name, version}).collect()
    }
}

pub fn lock(home: &Path) -> Result<File> {
    fs::create_dir_all(home)?;
    let file = File::options().create(true).truncate(false).write(true).open(home.join("sync.lock"))?;
    file.try_lock().context("다른 런처에서 작업 중입니다.")?;
    Ok(file)
}

pub fn hash(path: &Path) -> Result<Option<String>> {
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut sha = Sha256::new();
    std::io::copy(&mut file, &mut sha)?;
    Ok(Some(format!("{:x}", sha.finalize())))
}

#[derive(Debug, PartialEq)]
enum Action { Keep, Download, Conflict, Remove }

fn plan(local: Option<&str>, wanted: Option<&str>, owned: Option<&str>) -> Action {
    match (local, wanted) {
        (Some(a), Some(b)) if a == b => Action::Keep,
        (Some(_), Some(_)) if owned.is_none() => Action::Conflict,
        (_, Some(_)) => Action::Download,
        (Some(a), None) if owned == Some(a) => Action::Remove,
        _ => Action::Keep,
    }
}

fn install(root: &Path, f: &FileSpec, before: Option<&str>, mut source: impl Read,
           mut progress: impl FnMut(f64)) -> Result<()> {
    let path = target(root, &f.path, true)?;
    let mut tmp = tempfile::Builder::new().suffix(".tmp").tempfile_in(path.parent().unwrap())?;
    let mut sha = Sha256::new();
    let mut size = 0u64;
    let mut buf = vec![0; 128 * 1024];
    let mut last = 0;
    loop {
        let n = source.read(&mut buf)?;
        if n == 0 { break; }
        size += n as u64;
        ensure!(size <= f.size, "다운로드 크기 오류");
        sha.update(&buf[..n]);
        tmp.write_all(&buf[..n])?;
        if size - last >= 1024 * 1024 {
            last = size;
            progress(size as f64 / f.size as f64);
        }
    }
    ensure!(size == f.size && format!("{:x}", sha.finalize()) == f.sha256, "파일 검증 실패");
    tmp.as_file().sync_all()?;
    let dest = target(root, &f.path, false)?;
    if before.is_some() {
        ensure!(hash(&dest)?.as_deref() == before, "검사 중 파일이 변경되었습니다.");
        tmp.persist(dest)?;
    } else {
        tmp.persist_noclobber(dest)?;
    }
    Ok(())
}

// 모드를 지운 뒤 비게 된 폴더만 정리한다. 모드 폴더 자체와 다른 파일이 있는 폴더는 남는다.
fn prune(root: &Path, rel: &str) {
    let Some(prefix) = PREFIXES.iter().find(|p| rel.starts_with(**p)) else { return };
    let mut dir = rel;
    while let Some((parent, _)) = dir.rsplit_once('/') {
        if parent.len() < prefix.len() || fs::remove_dir(root.join(parent)).is_err() { return; }
        dir = parent;
    }
}

#[derive(Serialize, Clone)]
pub struct Progress {
    pub label: &'static str,
    pub percent: Option<u32>,
}

pub fn run(home: &Path, state: &mut State, manifest: &Manifest, apply: bool,
           report: impl Fn(Progress)) -> Result<bool> {
    let dir = state.game_dir.as_ref().filter(|p| steam::valid(p)).context("설정에서 팰월드 폴더를 선택하세요.")?;
    let root = dir.canonicalize()?;
    let total = (manifest.files.len() + manifest.removed_paths.len()).max(1) as f64;
    let mut downloads = vec![];
    let mut removals = vec![];
    let mut metadata_changed = false;
    let records = state.managed.entry(root.clone()).or_default();
    for (i, rel) in manifest.files.iter().map(|f| &f.path).chain(&manifest.removed_paths).enumerate() {
        report(Progress { label: "모드 검사 중", percent: Some((100.0 * i as f64 / total) as u32) });
        let key = rel.to_lowercase();
        let wanted = manifest.files.get(i);
        let owned = records.get(&key);
        if wanted.is_none() && owned.is_none() { continue; }
        let local = hash(&target(&root, rel, false)?)?;
        match plan(local.as_deref(), wanted.map(|f| f.sha256.as_str()), owned.map(|f| f.sha256.as_str())) {
            Action::Conflict => bail!("직접 설치한 파일과 충돌합니다. {rel}"),
            Action::Download => downloads.push((wanted.unwrap(), local)),
            Action::Remove => removals.push((rel, local)),
            Action::Keep => {
                if let (Some(old), Some(new)) = (owned, wanted) {
                    if old.name != new.name || old.version != new.version || old.sha256 != new.sha256 {
                        records.insert(key, new.clone());
                        metadata_changed = true;
                    }
                } else if wanted.is_none() && local.is_none() {
                    records.remove(&key);
                    metadata_changed = true;
                }
            }
        }
    }
    if metadata_changed { state.save(home)?; }
    if !apply { return Ok(!downloads.is_empty() || !removals.is_empty()); }
    let count = downloads.len() as f64;
    for (i, (f, before)) in downloads.into_iter().enumerate() {
        let update = |part: f64| report(Progress {
            label: "모드 받는 중", percent: Some((100.0 * (i as f64 + part) / count) as u32),
        });
        update(0.0);
        let response = remote::get(&f.url, 1800).context("모드를 받지 못했습니다.")?;
        install(&root, f, before.as_deref(), response, update).context("모드 파일 검증 또는 저장 실패")?;
        state.managed.get_mut(&root).unwrap().insert(f.path.to_lowercase(), f.clone());
        state.save(home)?;
    }
    // 삭제는 명시된 항목 중 마지막 설치 해시까지 같은 파일에 한정한다.
    for (rel, before) in removals {
        let path = target(&root, rel, false)?;
        ensure!(hash(&path)? == before, "검사 중 파일이 변경되었습니다.");
        fs::remove_file(&path).context("모드를 지우지 못했습니다. 팰월드를 끄고 다시 눌러 주세요.")?;
        prune(&root, rel);
        state.managed.get_mut(&root).unwrap().remove(&rel.to_lowercase());
        state.save(home)?;
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    const MOD: &str = "Pal/Content/Paks/~mods/a.pak";
    #[test]
    fn allowlist() {
        for prefix in PREFIXES { assert!(validate_path(&format!("{prefix}a/b.lua")).is_ok()); }
        for file in FILES { assert!(validate_path(file).is_ok()); }
        for bad in ["Pal/Binaries/Win64/tbb.dll", "C:/a", "/abs", "Pal/Content/Paks/a", "Pal/Content/Paks/~mods2/x"] {
            assert!(validate_path(bad).is_err());
        }
        for bad in ["", "../x", "x/../../y", "a//b", "x\\..\\y", "C:x", "x:ads", "NUL.txt", "x.", "com1"] {
            assert!(validate_path(&format!("{}{bad}", PREFIXES[0])).is_err());
        }
    }
    #[test]
    fn empty_folders() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mods = temp.path().join("Pal/Binaries/Win64/ue4ss/Mods");
        fs::create_dir_all(mods.join("X/Scripts"))?;
        fs::write(mods.join("mods.txt"), b"")?;
        prune(temp.path(), "Pal/Binaries/Win64/ue4ss/Mods/X/Scripts/main.lua");
        assert!(!mods.join("X").exists() && mods.exists());
        Ok(())
    }
    #[test]
    fn diff_and_ownership() {
        assert_eq!(plan(None, Some("new"), None), Action::Download);
        assert_eq!(plan(Some("a"), Some("a"), None), Action::Keep);
        assert_eq!(plan(Some("a"), Some("b"), None), Action::Conflict);
        assert_eq!(plan(Some("bad"), Some("a"), Some("a")), Action::Download);
        assert_eq!(plan(Some("a"), None, None), Action::Keep);
        assert_eq!(plan(Some("b"), None, Some("a")), Action::Keep);
        assert_eq!(plan(Some("a"), None, Some("a")), Action::Remove);
    }
    #[test]
    fn verified_replace_and_cleanup() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let f = FileSpec { path:MOD.into(), name:"테스트".into(), version:"1".into(), url:String::new(),
            size:3, sha256:format!("{:x}", Sha256::digest(b"new")) };
        let dest = target(root, MOD, true)?;
        fs::write(&dest, b"old")?;
        let old = hash(&dest)?;
        assert!(install(root, &f, old.as_deref(), &b"bad"[..], |_| {}).is_err());
        assert!(install(root, &f, None, &b"new"[..], |_| {}).is_err());
        assert_eq!(fs::read(&dest)?, b"old");
        install(root, &f, old.as_deref(), &b"new"[..], |_| {})?;
        assert_eq!(hash(&dest)?, Some(f.sha256));
        assert_eq!(fs::read_dir(dest.parent().unwrap())?.count(), 1);
        Ok(())
    }
}
