// 서버장 전용. 로그인은 Git에 들어 있는 GitHub 로그인 창에 맡기고 토큰을 직접 저장하지 않는다.
use crate::publish::{asset, Item, Local, Update, INLINE, RELEASE};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{blocking::{Body, Client, RequestBuilder}, Method, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs::{self, File}, io::Write, path::Path, process::{Command, Stdio}, time::Duration};

fn git(action: &str, input: &str) -> Result<String> {
    let mut last = None;
    for exe in ["git", r"C:\Program Files\Git\cmd\git.exe"] {
        let mut cmd = Command::new(exe);
        cmd.args(["credential", action]).env("GIT_TERMINAL_PROMPT", "0").env("GCM_INTERACTIVE", "auto")
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
        match cmd.spawn() {
            Ok(mut child) => {
                child.stdin.take().unwrap().write_all(input.as_bytes())?;
                let out = child.wait_with_output()?;
                ensure!(out.status.success(), "GitHub 로그인을 마치지 못했습니다.");
                return Ok(String::from_utf8(out.stdout)?);
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap()).context("Git for Windows를 설치한 뒤 다시 눌러 주세요.")
}

pub struct Login { raw: String, token: String }

impl Login {
    pub fn ask(user: &str) -> Result<Self> {
        let raw = git("fill", &format!("protocol=https\nhost=github.com\nusername={user}\n\n"))?;
        let token = raw.lines().find_map(|l| l.strip_prefix("password=")).filter(|t| !t.is_empty())
            .context("GitHub 로그인을 마치지 못했습니다.")?.to_string();
        Ok(Self { raw, token })
    }
    fn tell(&self, action: &str) { let _ = git(action, &format!("{}\n\n", self.raw.trim_end())); }
}

pub struct Api { http: Client, base: String, uploads: String, repo: String, token: String }

pub struct Head { pub branch: String, pub commit: String, pub pack: Value, pub changelog: Value }

impl Api {
    pub fn new(repo: &str, token: &str) -> Result<Self> {
        Self::at("https://api.github.com", "https://uploads.github.com", repo, token, true)
    }

    fn at(base: &str, uploads: &str, repo: &str, token: &str, https: bool) -> Result<Self> {
        Ok(Self { http: Client::builder().https_only(https).connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(3600)).user_agent("NindoranPalworldLauncher/1.0").build()?,
            base: base.into(), uploads: uploads.into(), repo: repo.into(), token: token.into() })
    }

    // 로그인한 계정에 올릴 권한이 있을 때만 돌려준다.
    pub fn login(repo: &str) -> Result<Self> {
        let user = repo.split('/').next().unwrap_or("");
        for _ in 0..2 {
            let login = Login::ask(user)?;
            let api = Self::new(repo, &login.token)?;
            let (code, me) = api.raw(api.req(Method::GET, "/user"))?;
            if code == StatusCode::UNAUTHORIZED { login.tell("reject"); continue; }
            ensure!(code.is_success(), "GitHub에 연결하지 못했습니다. ({code})");
            let (code, info) = api.raw(api.req(Method::GET, &format!("/repos/{repo}")))?;
            if !code.is_success() || info["permissions"]["push"] != true {
                login.tell("reject");
                bail!("{} 계정에는 올릴 권한이 없습니다. 브라우저에서 {user} 계정으로 로그인한 뒤 다시 눌러 주세요.",
                    me["login"].as_str().unwrap_or("이"));
            }
            login.tell("approve");
            return Ok(api);
        }
        bail!("GitHub 로그인이 만료되었습니다. 다시 눌러 주세요.")
    }

    fn req(&self, method: Method, path: &str) -> RequestBuilder {
        self.http.request(method, format!("{}{path}", self.base)).bearer_auth(&self.token)
            .header("Accept", "application/vnd.github+json").header("X-GitHub-Api-Version", "2022-11-28")
    }
    fn raw(&self, r: RequestBuilder) -> Result<(StatusCode, Value)> {
        let response = r.send().context("GitHub에 연결하지 못했습니다.")?;
        let code = response.status();
        Ok((code, response.json().unwrap_or(Value::Null)))
    }
    fn send(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        let mut r = self.req(method, &format!("/repos/{}{path}", self.repo));
        if let Some(b) = &body { r = r.json(b); }
        let (code, value) = self.raw(r)?;
        ensure!(code.is_success(), "GitHub 요청 실패 ({}) {}", code.as_u16(), value["message"].as_str().unwrap_or(""));
        Ok(value)
    }

    pub fn head(&self) -> Result<Head> {
        let branch = self.send(Method::GET, "", None)?["default_branch"].as_str().context("기본 브랜치 없음")?.to_string();
        let commit = self.send(Method::GET, &format!("/git/ref/heads/{branch}"), None)?["object"]["sha"]
            .as_str().context("커밋 없음")?.to_string();
        let file = |name: &str| -> Result<Value> {
            let response = self.req(Method::GET, &format!("/repos/{}/contents/modpack/{name}.json?ref={commit}", self.repo))
                .header("Accept", "application/vnd.github.raw+json").send()?.error_for_status()
                .context("저장소의 모드 목록을 읽지 못했습니다.")?;
            Ok(serde_json::from_slice(&response.bytes()?)?)
        };
        Ok(Head { pack: file("modpack")?, changelog: file("changelog")?, branch, commit })
    }

    fn release(&self, branch: &str) -> Result<Value> {
        let (code, found) = self.raw(self.req(Method::GET, &format!("/repos/{}/releases/tags/{RELEASE}", self.repo)))?;
        if code.is_success() { return Ok(found); }
        ensure!(code == StatusCode::NOT_FOUND, "GitHub 요청 실패 ({})", code.as_u16());
        self.send(Method::POST, "/releases", Some(json!({ "tag_name": RELEASE, "target_commitish": branch,
            "name": "큰 모드 파일", "body": "런처가 받는 큰 모드 파일입니다.", "prerelease": true, "make_latest": "false" })))
    }

    fn attach(&self, release: &Value, root: &Path, f: &Local) -> Result<()> {
        let name = asset(f);
        for page in 1..=10 {
            let list = self.send(Method::GET, &format!("/releases/{}/assets?per_page=100&page={page}", release["id"]), None)?;
            let list = list.as_array().cloned().unwrap_or_default();
            if let Some(a) = list.iter().find(|a| a["name"] == name.as_str()) {
                if a["state"] == "uploaded" && a["size"] == f.size { return Ok(()); }
                // 올리다 끊긴 첨부는 지우고 다시 올린다.
                let r = self.req(Method::DELETE, &format!("/repos/{}/releases/assets/{}", self.repo, a["id"]));
                ensure!(r.send()?.status().is_success(), "끊긴 업로드를 정리하지 못했습니다.");
                break;
            }
            if list.len() < 100 { break; }
        }
        let url = format!("{}/repos/{}/releases/{}/assets?name={name}", self.uploads, self.repo, release["id"]);
        let (code, _) = self.raw(self.http.post(url).bearer_auth(&self.token)
            .header("Content-Type", "application/octet-stream").body(Body::sized(File::open(root.join(&f.source))?, f.size)))?;
        ensure!(code.is_success(), "큰 파일을 올리지 못했습니다. ({}) {}", code.as_u16(), f.path);
        Ok(())
    }

    // 파일을 모두 올린 뒤 커밋 하나로 바꾸므로 중간에 끊겨도 참가자에게는 이전 목록이 그대로 보인다.
    pub fn publish(&self, root: &Path, head: &Head, chosen: &[&Item], update: &Update, mut report: impl FnMut(u32)) -> Result<()> {
        let files: Vec<&Local> = chosen.iter().flat_map(|i| &i.files).collect();
        let total = files.iter().map(|f| f.size).sum::<u64>().max(1);
        let mut done = 0;
        let mut tree = vec![];
        let mut release = None;
        for f in files {
            report((done * 100 / total) as u32);
            if f.size > INLINE {
                if release.is_none() { release = Some(self.release(&head.branch)?); }
                self.attach(release.as_ref().unwrap(), root, f)?;
                ensure!(crate::sync::hash(&root.join(&f.source))?.as_deref() == Some(f.sha256.as_str()),
                    "올리는 중에 파일이 바뀌었습니다. {}", f.path);
            } else {
                let data = fs::read(root.join(&f.source))?;
                ensure!(format!("{:x}", Sha256::digest(&data)) == f.sha256, "올리는 중에 파일이 바뀌었습니다. {}", f.path);
                let blob = self.send(Method::POST, "/git/blobs", Some(json!({ "content": STANDARD.encode(data), "encoding": "base64" })))?;
                tree.push(json!({ "path": format!("modpack/files/{}", f.path), "mode": "100644", "type": "blob", "sha": blob["sha"] }));
            }
            done += f.size;
        }
        report(100);
        for path in &update.stale {
            tree.push(json!({ "path": format!("modpack/files/{path}"), "mode": "100644", "type": "blob", "sha": null }));
        }
        for (name, value) in [("modpack", &update.pack), ("changelog", &update.changelog)] {
            tree.push(json!({ "path": format!("modpack/{name}.json"), "mode": "100644", "type": "blob",
                "content": serde_json::to_string_pretty(value)? + "\n" }));
        }
        let (code, me) = self.raw(self.req(Method::GET, "/user"))?;
        ensure!(code.is_success(), "GitHub 계정을 확인하지 못했습니다.");
        let login = me["login"].as_str().unwrap_or("launcher");
        // 공개 저장소에 개인 이메일이 남지 않게 GitHub의 비공개 주소를 쓴다.
        let author = json!({ "name": login, "email": format!("{}+{login}@users.noreply.github.com", me["id"]) });
        let base = self.send(Method::GET, &format!("/git/commits/{}", head.commit), None)?["tree"]["sha"].clone();
        let tree = self.send(Method::POST, "/git/trees", Some(json!({ "base_tree": base, "tree": tree })))?;
        let commit = self.send(Method::POST, "/git/commits", Some(json!({
            "message": format!("모드 동기화 {}\n\n{}", update.version, update.summary),
            "tree": tree["sha"], "parents": [head.commit], "author": author })))?;
        self.send(Method::PATCH, &format!("/git/refs/heads/{}", head.branch), Some(json!({ "sha": commit["sha"], "force": false })))
            .context("그 사이 저장소가 바뀌었습니다. 다시 눌러 주세요.")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::publish::{compose, diff, scan, Excluded};

    // MOCK_GITHUB에 시험용 서버 주소가 있을 때만 전체 흐름을 확인한다.
    #[test]
    fn full_flow() -> Result<()> {
        let Ok(base) = std::env::var("MOCK_GITHUB") else { return Ok(()) };
        let api = Api::at(&base, &base, "o/r", "t", false)?;
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("Pal/Content/Paks/~mods");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("../작은 모드.pak"), b"small")?;
        fs::write(dir.join("Big.pak"), vec![7u8; INLINE as usize + 1])?;
        let step = |expected: usize| -> Result<()> {
            let head = api.head()?;
            let plan = diff(&head.pack, &scan(tmp.path(), || {})?, &Excluded::default())?;
            assert_eq!(plan.items.len(), expected);
            let all: Vec<_> = plan.items.iter().collect();
            let update = compose(&head.pack, &head.changelog, &all, "2026-12-29")?;
            api.publish(tmp.path(), &head, &all, &update, |_| {})
        };
        step(2)?;
        fs::remove_file(dir.join("../작은 모드.pak"))?;
        step(1)?;
        let head = api.head()?;
        assert_eq!(head.pack["version"], "1.0.2");
        assert_eq!(head.pack["removedPaths"], json!(["Pal/Content/Paks/~mods/작은 모드.pak"]));
        assert_eq!(head.pack["files"].as_array().unwrap().len(), 1);
        Ok(())
    }
}
