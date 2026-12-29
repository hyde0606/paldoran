#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod remote;
mod server;
mod steam;
mod sync;

use anyhow::{ensure, Context, Result};
use remote::{Config, Links, Manifest, Note};
use serde::Serialize;
use std::{env, path::PathBuf, sync::Mutex};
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
        Ok(Info { connected, configured: url.is_some(), links: rt.links(), changelog })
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
async fn installed() -> Reply<Vec<sync::Mod>> {
    worker(|| Ok(sync::State::read(&home()?)?.installed())).await
}

#[tauri::command]
async fn synchronize(app: AppHandle, apply: bool) -> Reply<bool> {
    worker(move || {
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
            installed, synchronize, launch, open_link])
        .run(tauri::generate_context!())
        .expect("런처 창을 열지 못했습니다.");
}