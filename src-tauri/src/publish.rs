// 서버장 전용. 게임 폴더의 모드를 저장소의 모드 목록과 비교하고 새 목록을 만든다.
use crate::sync::{hash, validate_path, FILES, PREFIXES};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::{BTreeMap, BTreeSet, HashSet}, fs, path::{Path, PathBuf}};

// 저장소에 직접 넣을 최대 크기. 넘는 파일은 Release에 첨부한다.
pub const INLINE: u64 = 20 * 1024 * 1024;
pub const RELEASE: &str = "mod-files";
const MAX: u64 = 2 * 1024 * 1024 * 1024 - 1;
const UE4SS: &str = "UE4SS";
pub const PAKS: &str = "Pal/Content/Paks";
const BUILTIN: [&str; 13] = ["shared", "keybinds", "bpmodloadermod", "bpml_genericfunctions", "cheatmanagerenablermod",
    "consolecommandsmod", "consoleenablermod", "actordumpermod", "splitscreenmod", "linetracemod",
    "jsbluaprofilermod", "kismetdebuggermod", "eventviewermod"];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Local {
    // 참가자 폴더에 설치할 경로
    pub path: String,
    pub size: u64,
    pub sha256: String,
    // 서버장 폴더에서 실제로 읽을 경로
    #[serde(skip)]
    pub source: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Change { Added, Changed, Removed }

#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub change: Change,
    pub size: u64,
    pub excluded: bool,
    #[serde(skip)]
    pub files: Vec<Local>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub items: Vec<Item>,
    pub signature: String,
    // 배포한 모드가 하나도 안 보이면 폴더를 잘못 골랐거나 게임을 다시 설치했을 수 있다.
    pub all_missing: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Excluded(pub BTreeSet<String>);

impl Excluded {
    fn file(home: &Path) -> PathBuf { home.join("publish.json") }
    pub fn read(home: &Path) -> Self {
        fs::read(Self::file(home)).ok().and_then(|s| serde_json::from_slice(&s).ok()).unwrap_or_default()
    }
    pub fn save(&self, home: &Path) -> Result<()> { Ok(fs::write(Self::file(home), serde_json::to_vec(self)?)?) }
}

fn skipped(name: &str, dir: bool) -> bool {
    let n = name.to_lowercase();
    if dir { return ["cxxheaderdump", "uhtheaderdump", "cache", ".git"].contains(&n.as_str()); }
    [".log", ".dmp", ".tmp", ".bak"].iter().any(|e| n.ends_with(e))
        || ["imgui.ini", "desktop.ini", "thumbs.db"].contains(&n.as_str())
}

fn walk(root: &Path, rel: &str, out: &mut Vec<Local>, report: &mut dyn FnMut()) -> Result<()> {
    let full = root.join(rel);
    let Ok(meta) = fs::symlink_metadata(&full) else { return Ok(()) };
    ensure!(!meta.file_type().is_symlink(), "연결된(바로가기) 폴더나 파일은 올릴 수 없습니다. {rel}");
    if meta.is_dir() {
        for entry in fs::read_dir(&full)? {
            let entry = entry?;
            let name = entry.file_name().into_string().ok().context("읽을 수 없는 파일 이름이 있습니다.")?;
            if !skipped(&name, entry.file_type()?.is_dir()) { walk(root, &format!("{rel}/{name}"), out, report)?; }
        }
        return Ok(());
    }
    validate_path(rel).with_context(|| format!("올릴 수 없는 파일 이름입니다. {rel}"))?;
    ensure!(meta.len() <= MAX, "2GB가 넘는 파일은 올릴 수 없습니다. {rel}");
    report();
    out.push(Local { path: rel.into(), source: rel.into(), size: meta.len(), sha256: hash(&full)?.context("검사 중 파일이 사라졌습니다.")? });
    Ok(())
}

// Paks 폴더에 바로 넣은 모드. 게임 원본과 섞이지 않게 참가자에게는 ~mods 폴더로 보낸다.
fn loose(root: &Path, out: &mut Vec<Local>, report: &mut dyn FnMut()) -> Result<()> {
    let Ok(entries) = fs::read_dir(root.join(PAKS)) else { return Ok(()) };
    for entry in entries {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else { continue };
        let n = name.to_lowercase();
        let original = ["pal-windows", "global.", "pakchunk"].iter().any(|p| n.starts_with(p));
        if entry.file_type()?.is_dir() || original || ![".pak", ".utoc", ".ucas"].iter().any(|e| n.ends_with(e)) { continue; }
        let path = format!("{}{name}", PREFIXES[0]);
        validate_path(&path).with_context(|| format!("올릴 수 없는 파일 이름입니다. {name}"))?;
        let size = entry.metadata()?.len();
        ensure!(size <= MAX, "2GB가 넘는 파일은 올릴 수 없습니다. {name}");
        report();
        let sha256 = hash(&entry.path())?.context("검사 중 파일이 사라졌습니다.")?;
        if let Some(same) = out.iter().find(|f| f.path.to_lowercase() == path.to_lowercase()) {
            ensure!(same.sha256 == sha256, "이름이 같은 모드가 Paks와 ~mods 폴더에 하나씩 있습니다. 하나를 지워 주세요. {name}");
            continue;
        }
        out.push(Local { path, source: format!("{PAKS}/{name}"), size, sha256 });
    }
    Ok(())
}

pub fn scan(root: &Path, mut report: impl FnMut()) -> Result<Vec<Local>> {
    let mut out = vec![];
    for rel in PREFIXES.iter().map(|p| p.trim_end_matches('/')).chain(FILES) { walk(root, rel, &mut out, &mut report)?; }
    loose(root, &mut out, &mut report)?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

// Nexus가 붙이는 "-모드번호-버전-시각"과 언리얼의 "_P"를 이름에서 뺀다.
fn pretty(raw: &str) -> String {
    let mut parts: Vec<&str> = raw.split('-').collect();
    let nexus = parts.len() >= 4 && parts.last().is_some_and(|s| s.len() >= 9 && s.bytes().all(|b| b.is_ascii_digit()));
    if nexus {
        if let Some(i) = (1..parts.len()).find(|&i| parts[i..].iter().all(|s| !s.is_empty()
            && s.bytes().all(|b| b.is_ascii_alphanumeric()) && s.as_bytes()[0].is_ascii_digit())) { parts.truncate(i); }
    }
    let name = parts.join("-");
    let name = name.strip_suffix("_P").or_else(|| name.strip_suffix("_p")).unwrap_or(&name).trim();
    if name.is_empty() { raw.into() } else { name.into() }
}

// 파일 경로에서 모드 하나를 가리키는 (식별자, 이름)을 정한다.
pub fn owner(path: &str) -> (String, String) {
    for prefix in &PREFIXES[..2] {
        if let Some(rest) = path.strip_prefix(prefix) {
            let name = match rest.split_once('/') {
                Some((folder, _)) => folder,
                None => rest.rsplit_once('.').map_or(rest, |(stem, _)| stem),
            };
            return (format!("{prefix}{name}").to_lowercase(), pretty(name));
        }
    }
    // PalSchema 안에 넣는 모드도 각각 따로 센다. 폴더가 먼저 맞는 쪽을 쓴다.
    for prefix in ["Pal/Binaries/Win64/ue4ss/Mods/PalSchema/mods/", "Pal/Binaries/Win64/Mods/PalSchema/mods/",
        "Pal/Binaries/Win64/ue4ss/Mods/", "Pal/Binaries/Win64/Mods/"] {
        if let Some((folder, _)) = path.strip_prefix(prefix).and_then(|r| r.split_once('/')) {
            if !BUILTIN.contains(&folder.to_lowercase().as_str()) {
                return (format!("{prefix}{folder}").to_lowercase(), pretty(folder));
            }
        }
    }
    (UE4SS.to_lowercase(), UE4SS.into())
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str { v[key].as_str().unwrap_or("") }
fn entries(pack: &Value) -> &[Value] { pack["files"].as_array().map_or(&[], |v| v) }

pub fn diff(pack: &Value, local: &[Local], excluded: &Excluded) -> Result<Plan> {
    let mut mine: BTreeMap<String, (String, Vec<Local>)> = BTreeMap::new();
    for f in local {
        let (id, name) = owner(&f.path);
        mine.entry(id).or_insert_with(|| (name, vec![])).1.push(f.clone());
    }
    let mut theirs: BTreeMap<String, (String, BTreeSet<(String, String)>)> = BTreeMap::new();
    for f in entries(pack) {
        let id = owner(text(f, "path")).0;
        theirs.entry(id).or_insert_with(|| (text(f, "name").into(), BTreeSet::new())).1
            .insert((text(f, "path").to_lowercase(), text(f, "sha256").into()));
    }
    let all_missing = !theirs.is_empty() && !theirs.keys().any(|id| mine.contains_key(id));
    let mut items = vec![];
    for (id, (name, _)) in theirs.iter().filter(|(id, _)| !mine.contains_key(*id)) {
        items.push(Item { id: id.clone(), name: name.clone(), change: Change::Removed, size: 0, excluded: false, files: vec![] });
    }
    for (id, (name, files)) in mine {
        let change = match theirs.get(&id) {
            None => Change::Added,
            Some((_, old)) => {
                let now: BTreeSet<_> = files.iter().map(|f| (f.path.to_lowercase(), f.sha256.clone())).collect();
                if &now == old { continue; }
                Change::Changed
            }
        };
        let excluded = change == Change::Added && excluded.0.contains(&id);
        items.push(Item { id, name, change, size: files.iter().map(|f| f.size).sum(), excluded, files });
    }
    items.sort_by_key(|i| (i.excluded, i.change as u8, i.name.to_lowercase()));
    let mut sha = Sha256::new();
    sha.update(serde_json::to_vec(pack)?);
    for i in &items { sha.update(serde_json::to_vec(&(&i.id, i.change, &i.files))?); }
    Ok(Plan { items, signature: format!("{:x}", sha.finalize()), all_missing })
}

fn bump(version: &str) -> String {
    match version.rsplit_once('.').and_then(|(a, b)| Some((a, b.parse::<u64>().ok()?))) {
        Some((head, n)) => format!("{head}.{}", n + 1),
        None => format!("{version}.1"),
    }
}

pub fn asset(f: &Local) -> String {
    let name: String = f.path.rsplit('/').next().unwrap_or("").chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' }).collect();
    let tail: String = name.chars().rev().take(60).collect::<Vec<_>>().into_iter().rev().collect();
    format!("{}-{tail}", &f.sha256[..16])
}

pub struct Update {
    pub pack: Value,
    pub changelog: Value,
    pub version: String,
    pub summary: String,
    // 저장소에서 더는 쓰지 않는 modpack/files 아래 경로
    pub stale: Vec<String>,
}

pub fn compose(pack: &Value, changelog: &Value, chosen: &[&Item], date: &str) -> Result<Update> {
    ensure!(!chosen.is_empty(), "동기화할 모드를 골라 주세요.");
    ensure!(date.len() == 10 && date.bytes().enumerate().all(|(i, b)|
        if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() }), "날짜 형식 오류");
    let ids: HashSet<&str> = chosen.iter().map(|i| i.id.as_str()).collect();
    let (old, mut files): (Vec<Value>, Vec<Value>) = entries(pack).iter().cloned()
        .partition(|f| ids.contains(owner(text(f, "path")).0.as_str()));
    for item in chosen {
        for f in &item.files {
            let mut entry = json!({ "name": item.name, "version": date, "path": f.path, "size": f.size, "sha256": f.sha256 });
            if f.size <= INLINE { entry["source"] = json!(f.path); }
            else { entry["releaseTag"] = json!(RELEASE); entry["releaseAsset"] = json!(asset(f)); }
            files.push(entry);
        }
    }
    let now: HashSet<String> = files.iter().map(|f| text(f, "path").to_lowercase()).collect();
    let mut seen = now.clone();
    let mut removed = vec![];
    for p in pack["removedPaths"].as_array().into_iter().flatten().filter_map(Value::as_str)
        .chain(old.iter().map(|f| text(f, "path"))) {
        if seen.insert(p.to_lowercase()) { removed.push(json!(p)); }
    }
    let used: HashSet<&str> = files.iter().map(|f| text(f, "source")).collect();
    let stale = old.iter().map(|f| text(f, "source")).filter(|s| !s.is_empty() && !used.contains(s))
        .map(Into::into).collect();
    let summary = [(Change::Added, "추가"), (Change::Changed, "변경"), (Change::Removed, "삭제")].iter()
        .filter_map(|(change, label)| {
            let names: Vec<_> = chosen.iter().filter(|i| i.change == *change).map(|i| i.name.as_str()).collect();
            (!names.is_empty()).then(|| format!("{label}: {}", names.join(", ")))
        }).collect::<Vec<_>>().join("\n");
    let version = bump(text(pack, "version"));
    let mut next = pack.clone();
    next["version"] = json!(version);
    next["files"] = json!(files);
    next["removedPaths"] = json!(removed);
    let mut notes = vec![json!({ "date": date, "version": version, "summary": summary })];
    notes.extend(changelog.as_array().cloned().unwrap_or_default());
    Ok(Update { pack: next, changelog: json!(notes), version, summary, stale })
}

#[cfg(test)]
mod tests {
    use super::*;
    const DATE: &str = "2026-12-29";
    fn put(root: &Path, rel: &str, body: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    fn plan(root: &Path, pack: &Value, ex: &Excluded) -> Plan { diff(pack, &scan(root, || {}).unwrap(), ex).unwrap() }
    fn names(p: &Plan) -> Vec<(&str, Change)> { p.items.iter().map(|i| (i.name.as_str(), i.change)).collect() }

    #[test]
    fn grouping() {
        for (path, name) in [
            ("Pal/Content/Paks/~mods/Big Bag-123-1-2-1700000000.pak", "Big Bag"),
            ("Pal/Content/Paks/~mods/BigBag_P.utoc", "BigBag"),
            ("Pal/Content/Paks/~mods/X-Ray.pak", "X-Ray"),
            ("Pal/Content/Paks/LogicMods/Map.pak", "Map"),
            ("Pal/Binaries/Win64/ue4ss/Mods/Fast/Scripts/main.lua", "Fast"),
            ("Pal/Binaries/Win64/ue4ss/Mods/PalSchema/dlls/main.dll", "PalSchema"),
            ("Pal/Binaries/Win64/ue4ss/Mods/PalSchema/mods/Thief/items/a.json", "Thief"),
            ("Pal/Binaries/Win64/ue4ss/Mods/Keybinds/Scripts/main.lua", UE4SS),
            ("Pal/Binaries/Win64/ue4ss/Mods/mods.txt", UE4SS),
            ("Pal/Binaries/Win64/dwmapi.dll", UE4SS),
        ] { assert_eq!(owner(path).1, name, "{path}"); }
        let id = |ext| owner(&format!("Pal/Content/Paks/~mods/a_P.{ext}")).0;
        assert_eq!(id("pak"), id("ucas"));
    }

    #[test]
    fn add_change_remove_and_restore() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        put(root, "Pal/Content/Paks/Pal-Windows.pak", "게임 원본");
        put(root, "Pal/Content/Paks/~mods/A.pak", "1");
        put(root, "Pal/Content/Paks/~mods/A.utoc", "1");
        put(root, "Pal/Content/Paks/~mods/B.pak", "b");
        put(root, "Pal/Binaries/Win64/ue4ss/UE4SS.log", "x");
        let ex = Excluded::default();
        let mut pack = json!({"version":"1.0.0","files":[],"removedPaths":[],"server":{"queryType":"none"}});
        let p = plan(root, &pack, &ex);
        assert_eq!(names(&p), [("A", Change::Added), ("B", Change::Added)]);
        let u = compose(&pack, &json!([]), &p.items.iter().collect::<Vec<_>>(), DATE)?;
        assert_eq!((u.version.as_str(), u.summary.as_str(), entries(&u.pack).len()), ("1.0.1", "추가: A, B", 3));
        assert_eq!(u.pack["server"]["queryType"], "none");
        pack = u.pack;
        assert!(plan(root, &pack, &ex).items.is_empty());

        put(root, "Pal/Content/Paks/~mods/A.pak", "2");
        fs::remove_file(root.join("Pal/Content/Paks/~mods/A.utoc"))?;
        fs::remove_file(root.join("Pal/Content/Paks/~mods/B.pak"))?;
        let p = plan(root, &pack, &ex);
        assert_eq!(names(&p), [("A", Change::Changed), ("B", Change::Removed)]);
        assert!(!p.all_missing);
        // B만 고르면 A의 변경은 그대로 남는다.
        let only = compose(&pack, &json!([]), &[&p.items[1]], DATE)?;
        assert_eq!(only.pack["removedPaths"], json!(["Pal/Content/Paks/~mods/B.pak"]));
        assert_eq!(entries(&only.pack).len(), 2);
        let u = compose(&pack, &u.changelog, &p.items.iter().collect::<Vec<_>>(), DATE)?;
        assert_eq!(u.pack["removedPaths"], json!(["Pal/Content/Paks/~mods/A.utoc", "Pal/Content/Paks/~mods/B.pak"]));
        assert_eq!(u.stale.len(), 2);
        assert_eq!(u.changelog[0]["version"], "1.0.2");
        assert_eq!(u.changelog.as_array().unwrap().len(), 2);
        pack = u.pack;

        put(root, "Pal/Content/Paks/~mods/B.pak", "b");
        let p = plan(root, &pack, &ex);
        let u = compose(&pack, &json!([]), &p.items.iter().collect::<Vec<_>>(), DATE)?;
        assert_eq!(u.pack["removedPaths"], json!(["Pal/Content/Paks/~mods/A.utoc"]));
        Ok(())
    }

    #[test]
    fn loose_paks() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        for original in ["Pal-Windows.pak", "global.utoc", "메모.txt"] { put(root, &format!("{PAKS}/{original}"), "원본"); }
        put(root, "Pal/Content/Paks/Stack_P.pak", "1");
        let found = scan(root, || {})?;
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].path.as_str(), found[0].source.as_str()),
            ("Pal/Content/Paks/~mods/Stack_P.pak", "Pal/Content/Paks/Stack_P.pak"));
        put(root, "Pal/Content/Paks/~mods/Stack_P.pak", "1");
        assert_eq!(scan(root, || {})?.len(), 1);
        put(root, "Pal/Content/Paks/~mods/Stack_P.pak", "2");
        assert!(scan(root, || {}).is_err());
        Ok(())
    }

    #[test]
    fn excluded_and_missing() {
        let tmp = tempfile::tempdir().unwrap();
        put(tmp.path(), "Pal/Content/Paks/~mods/Mine.pak", "1");
        let pack = json!({"version":"1","files":[{"name":"Old","path":"Pal/Content/Paks/~mods/Old.pak","sha256":"x"}]});
        let p = plan(tmp.path(), &pack, &Excluded([owner("Pal/Content/Paks/~mods/Mine.pak").0].into()));
        assert!(p.all_missing && p.items[1].excluded && p.items[0].change == Change::Removed);
        assert_ne!(p.signature, plan(tmp.path(), &json!({"files":[]}), &Excluded::default()).signature);
    }
}
