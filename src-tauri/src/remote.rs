use crate::{server::Server, sync::validate_path};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{blocking::{Client, Response}, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, env, fs, io::{Read, Write}, path::Path, time::Duration};

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub repository: Option<String>,
    pub manifest_url: Option<String>,
    pub virus_total: Option<String>,
    pub server: Option<Server>,
    // 서버장 PC에서만 켠다. 실제 권한은 GitHub가 확인한다.
    pub publisher: bool,
}

impl Config {
    pub fn load() -> Self {
        env::current_exe().ok().and_then(|p| fs::read(p.with_file_name("launcher.config.json")).ok())
            .and_then(|s| serde_json::from_slice(&s).ok()).unwrap_or_default()
    }

    pub fn repository(&self) -> Option<String> {
        let repo = self.repository.as_deref().unwrap_or(
            option_env!("NINDORAN_REPOSITORY").unwrap_or("YOUR_OWNER/YOUR_REPO"))
            .trim_end_matches('/').trim_start_matches("https://github.com/");
        let repo = repo.strip_suffix(".git").unwrap_or(repo);
        if repo.contains("YOUR_OWNER") || repo.contains("YOUR_REPO") || repo.split('/').count() != 2
            || !repo.split('/').all(|s| !s.is_empty() && !s.starts_with('.')
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))) {
            return None;
        }
        Some(format!("https://github.com/{repo}"))
    }

    pub fn slug(&self) -> Option<String> {
        self.repository().map(|r| r.trim_start_matches("https://github.com/").to_string())
    }

    pub fn manifest(&self) -> Option<String> {
        let url = self.manifest_url.clone().or_else(|| self.repository()
            .map(|repo| format!("{repo}/releases/download/modpack-current/manifest.json")))?;
        (secure(&url) && !url.contains("YOUR_OWNER") && !url.contains("YOUR_REPO")).then_some(url)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FileSpec {
    pub name: String,
    pub version: String,
    pub path: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Deserialize)]
pub struct Cover {
    pub url: String,
    pub sha256: String,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Links {
    pub github: Option<String>,
    pub virus_total: Option<String>,
}

pub fn link(value: Option<String>, hosts: &[&str]) -> Option<String> {
    value.filter(|s| secure(s) && Url::parse(s).ok()
        .and_then(|url| url.host_str().map(|h| hosts.contains(&h))).unwrap_or(false))
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Note {
    pub date: String,
    pub version: String,
    pub summary: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    schema_version: u32,
    pub version: String,
    pub files: Vec<FileSpec>,
    #[serde(default)]
    pub removed_paths: Vec<String>,
    #[serde(default)]
    pub changelog: Vec<Note>,
    #[serde(default)]
    pub links: Links,
    // 조회 설정이 잘못돼도 파일 동기화에는 영향이 없다.
    pub server: Option<serde_json::Value>,
    pub cover: Option<Cover>,
}

fn secure(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| u.scheme() == "https" && u.has_host()
        && u.username().is_empty() && u.password().is_none())
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub fn get(url: &str, seconds: u64) -> Result<Response> {
    ensure!(secure(url), "HTTPS 주소가 필요합니다.");
    Ok(Client::builder().https_only(true).connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(seconds)).user_agent("NindoranPalworldLauncher/1.0")
        .build()?.get(url).send()?.error_for_status()?)
}

impl Manifest {
    pub fn fetch(url: &str) -> Result<Self> {
        let bytes = limited(get(url, 8)?, 4 * 1024 * 1024)?;
        let manifest: Self = serde_json::from_slice(&bytes)?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.schema_version == 1 && !self.version.trim().is_empty(), "매니페스트 버전 오류");
        let mut seen = HashSet::new();
        for key in self.files.iter().map(|f| &f.path).chain(&self.removed_paths) {
            validate_path(key)?;
            ensure!(seen.insert(key.to_lowercase()), "설치 경로 중복");
        }
        for f in &self.files {
            ensure!(!f.name.trim().is_empty() && !f.version.trim().is_empty() && secure(&f.url)
                && valid_hash(&f.sha256) && f.size < u64::MAX, "모드 정보 오류");
        }
        Ok(())
    }
}

fn limited(reader: impl Read, max: u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    reader.take(max + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= max, "파일 크기 초과");
    Ok(data)
}

fn mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\xff\xd8\xff") { Some("image/jpeg") }
    else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") { Some("image/png") }
    else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") { Some("image/webp") }
    else { None }
}

pub fn cover(home: &Path, remote: Option<Cover>) -> Result<String> {
    const MAX: u64 = 16 * 1024 * 1024;
    let dir = home.join("cache");
    let path = dir.join("cover");
    let mut data = fs::File::open(&path).ok().and_then(|f| limited(f, MAX).ok()).unwrap_or_default();
    if let Some(c) = remote {
        ensure!(valid_hash(&c.sha256), "대문 해시 오류");
        if format!("{:x}", Sha256::digest(&data)) != c.sha256 {
            let bytes = limited(get(&c.url, 30)?, MAX)?;
            ensure!(mime(&bytes).is_some() && format!("{:x}", Sha256::digest(&bytes)) == c.sha256, "대문 검증 실패");
            fs::create_dir_all(&dir)?;
            let mut tmp = tempfile::Builder::new().suffix(".tmp").tempfile_in(dir)?;
            tmp.write_all(&bytes)?;
            tmp.persist(path)?;
            data = bytes;
        }
    }
    let kind = mime(&data).context("저장된 대문 없음")?;
    Ok(format!("data:{kind};base64,{}", STANDARD.encode(data)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repository_config() {
        let mut cfg = Config { repository: Some("YOUR_OWNER/YOUR_REPO".into()), ..Config::default() };
        assert!(cfg.manifest().is_none());
        cfg.repository = Some("https://github.com/example/pal/".into());
        assert_eq!(cfg.manifest().unwrap(), "https://github.com/example/pal/releases/download/modpack-current/manifest.json");
        for input in ["https://github.com/example/pal.git", "example/pal.git"] {
            cfg.repository = Some(input.into());
            assert_eq!(cfg.repository().as_deref(), Some("https://github.com/example/pal"));
        }
    }
}
