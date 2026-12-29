#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod github;
mod publish;
mod remote;
mod server;
mod steam;
mod sync;

use anyhow::{ensure, Context, Result};
use remote::{Config, Links, Manifest, Note};
use serde::Serialize;
use std::{collections::BTreeSet, env, path::PathBuf, sync::Mutex, thread, time::Duration};
use tauri::{AppHandle, Emitter, Manager};

struct Runtime {
    config: Config,
    manifest: Mutex<Option<Manifest>>,
}

impl Runtime {
    fn current(&self) -> Option<Manifest> {
        self.manifest.lock().unwrap().clone()
    }

    fn links(&self) -> Links {
        let links = self.current().map(|m| m.links).unwrap_or_default();
        Links {
            github: remote::link(links.github, &["github.com"]).or_else(|| self.config.repository()),
            virus_total: remote::link(self.config.virus_total.clone().or(links.virus_total),
                &["www.virustotal.com", "virustotal.com"]),
        }
    }
}

type Reply<T> = std::result::Result<T, String>;

fn home() -> Result<PathBuf> {
    Ok(PathBuf::from(env::var_os("LOCALAPPDATA").context("로컬 앱 데이터 경로를 찾을 수 없습니다.")?)
        .join("NindoranPalworldLauncher"))
}

async fn worker<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Reply<T> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|_| "작업을 완료하지 못했습니다.".to_string())?
        .map_err(|e| e.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Info {
    connected: bool,
    configured: bool,
    publisher: bool,
    links: Links,
    changelog: Vec<Note>,
}

#[tauri::command]
async fn refresh(app: AppHandle) -> Reply<Info> {
    worker(move || {
        let rt = app.state::<Runtime>();
        let url = rt.config.manifest();
        let manifest = url.as_deref().and_then(|u| Manifest::fetch(u).ok());
        let connected = manifest.is_some();
        let changelog = manifest.as_ref().map(|m| m.changelog.clone()).unwrap_or_default();
        *rt.manifest.lock().unwrap() = manifest;
        Ok(Info { connected, configured: url.is_some(), publisher: rt.config.publisher, links: rt.links(), changelog })
    }).await
}

#[tauri::command]
async fn server_status(app: AppHandle) -> server::Status {
    let rt = app.state::<Runtime>();
    let server = rt.config.server.clone().or_else(|| rt.current()?.server
        .and_then(|s| serde_json::from_value(s).ok())).unwrap_or_default();
    server::status(server).await
}

#[tauri::command]
async fn load_cover(app: AppHandle, update: bool) -> Reply<String> {
    worker(move || {
        let remote = if update { app.state::<Runtime>().current().and_then(|m| m.cover) } else { None };
        remote::cover(&home()?, remote)
    }).await
}

#[tauri::command]
async fn game_dir(choose: bool) -> Reply<Option<PathBuf>> {
    worker(move || {
        let home = home()?;
        let picked = if choose {
            rfd::FileDialog::new().set_title("팰월드 설치 폴더 선택").pick_folder()
        } else { None };
        let _lock = sync::lock(&home)?;
        let mut state = sync::State::read(&home)?;
        if let Some(dir) = picked {
            ensure!(steam::valid(&dir), "Palworld.exe가 있는 폴더를 선택하세요.");
            state.game_dir = Some(dir);
            state.save(&home)?;
        } else if !state.game_dir.as_deref().is_some_and(steam::valid) {
            state.game_dir = steam::detect();
            state.save(&home)?;
        }
        Ok(state.game_dir)
    }).await
}

#[tauri::command]
async fn installed(app: AppHandle) -> Reply<Vec<sync::Mod>> {
    worker(move || {
        let state = sync::State::read(&home()?)?;
        let rt = app.state::<Runtime>();
        if !rt.config.publisher { return Ok(state.installed()); }
        // 서버장은 모드를 직접 넣으므로 배포한 목록 중 폴더에 있는 것을 보여 준다.
        let (Some(root), Some(m)) = (state.game_dir, rt.current()) else { return Ok(vec![]) };
        let list: BTreeSet<_> = m.files.iter().filter(|f| root.join(&f.path).is_file()
                || f.path.rsplit('/').next().is_some_and(|n| root.join(publish::PAKS).join(n).is_file()))
            .map(|f| (f.name.clone(), f.version.clone())).collect();
        Ok(list.into_iter().map(|(name, version)| sync::Mod { name, version }).collect())
    }).await
}

fn publisher(app: &AppHandle) -> Result<(PathBuf, PathBuf, github::Api)> {
    let config = &app.state::<Runtime>().config;
    ensure!(config.publisher, "서버장 PC에서만 쓸 수 있습니다.");
    let home = home()?;
    let root = sync::State::read(&home)?.game_dir.filter(|d| steam::valid(d)).context("설정에서 팰월드 폴더를 선택하세요.")?;
    let _ = app.emit("progress", sync::Progress { label: "GitHub 로그인 확인 중", percent: None });
    let api = github::Api::login(&config.slug().context("배포 저장소가 연결되지 않았습니다.")?)?;
    Ok((home, root, api))
}

fn compare(app: &AppHandle, home: &std::path::Path, root: &std::path::Path, head: &github::Head) -> Result<publish::Plan> {
    let _ = app.emit("progress", sync::Progress { label: "모드 폴더 확인 중", percent: None });
    publish::diff(&head.pack, &publish::scan(root, || {})?, &publish::Excluded::read(home))
}

#[tauri::command]
async fn publish_plan(app: AppHandle) -> Reply<publish::Plan> {
    worker(move || {
        let (home, root, api) = publisher(&app)?;
        let _lock = sync::lock(&home)?;
        compare(&app, &home, &root, &api.head()?)
    }).await
}

// 참가자가 받을 수 있게 된 것까지 확인하면 true를 돌려준다.
#[tauri::command]
async fn publish_apply(app: AppHandle, signature: String, ids: BTreeSet<String>, date: String) -> Reply<bool> {
    worker(move || {
        let (home, root, api) = publisher(&app)?;
        let _lock = sync::lock(&home)?;
        let head = api.head()?;
        let plan = compare(&app, &home, &root, &head)?;
        ensure!(plan.signature == signature, "그 사이 모드가 바뀌었습니다. 목록을 다시 확인해 주세요.");
        let chosen: Vec<_> = plan.items.iter().filter(|i| ids.contains(&i.id)).collect();
        let update = publish::compose(&head.pack, &head.changelog, &chosen, &date)?;
        api.publish(&root, &head, &chosen, &update, |p| {
            let _ = app.emit("progress", sync::Progress { label: "모드 올리는 중", percent: Some(p) });
        })?;
        let mut skip = publish::Excluded::read(&home);
        for i in plan.items.iter().filter(|i| i.change == publish::Change::Added) {
            if ids.contains(&i.id) { skip.0.remove(&i.id); } else { skip.0.insert(i.id.clone()); }
        }
        skip.save(&home)?;
        let _ = app.emit("progress", sync::Progress { label: "참가자에게 배포 중", percent: None });
        let rt = app.state::<Runtime>();
        let url = rt.config.manifest().context("배포 저장소가 연결되지 않았습니다.")?;
        for _ in 0..36 {
            thread::sleep(Duration::from_secs(5));
            if let Ok(m) = Manifest::fetch(&url) {
                if m.version == update.version {
                    *rt.manifest.lock().unwrap() = Some(m);
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }).await
}

#[tauri::command]
async fn synchronize(app: AppHandle, apply: bool) -> Reply<bool> {
    worker(move || {
        // 서버장 폴더가 원본이다. 아직 올리지 않은 변경을 이전 배포본으로 되돌리지 않는다.
        if app.state::<Runtime>().config.publisher { return Ok(false); }
        let manifest = app.state::<Runtime>().current().context("업데이트 정보를 받을 수 없습니다.")?;
        if manifest.files.is_empty() && manifest.removed_paths.is_empty() { return Ok(false); }
        let home = home()?;
        let _lock = sync::lock(&home)?;
        let mut state = sync::State::read(&home)?;
        if state.game_dir.is_none() && !apply { return Ok(!manifest.files.is_empty()); }
        sync::run(&home, &mut state, &manifest, apply, |p| { let _ = app.emit("progress", p); })
    }).await
}

#[tauri::command]
async fn launch() -> Reply<()> {
    worker(|| {
        let state = home().and_then(|dir| sync::State::read(&dir)).unwrap_or_default();
        steam::launch(state.game_dir.as_deref())
    }).await
}

#[tauri::command]
fn open_link(rt: tauri::State<'_, Runtime>, kind: String) -> Reply<()> {
    let links = rt.links();
    let url = match kind.as_str() {
        "github" => links.github,
        "virusTotal" => links.virus_total,
        _ => None,
    };
    if url.as_deref().is_some_and(steam::open) { Ok(()) } else { Err("링크를 열 수 없습니다.".into()) }
}

fn main() {
    tauri::Builder::default()
        .manage(Runtime { config: Config::load(), manifest: Mutex::new(None) })
        .invoke_handler(tauri::generate_handler![refresh, server_status, load_cover, game_dir,
            installed, synchronize, publish_plan, publish_apply, launch, open_link])
        .run(tauri::generate_context!())
        .expect("런처 창을 열지 못했습니다.");
}