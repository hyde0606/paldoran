# 닌도란 팰월드 런처

참가자는 Windows용 `NindoranPalworldLauncher.exe` 하나를 받아 실행합니다. Steam PC판과 WebView2 런타임이 필요합니다. 일반 사용자 권한으로 모드 폴더에 쓸 수 있어야 합니다.

## 서버장 첫 배포

1. 이 프로젝트를 GitHub 공개 저장소에 올립니다. `modpack/modpack.json`의 `repository`를 `소유자/저장소` 형태의 실제 영문 ID로, `ref`를 기본 브랜치로 바꿉니다. Actions는 현재 저장소와 커밋을 자동으로 사용합니다.
2. 아래 예시에 맞춰 파일과 변경 내역을 등록합니다. 기본 브랜치에서 `modpack/**`를 갱신하거나 Actions의 **모드 매니페스트 배포**를 수동 실행합니다. `dist/manifest.json`이 `modpack-current` Release에 공개됩니다. 이 Release는 첨부 파일 교체가 가능해야 합니다.
3. `v1.0.0` 같은 태그를 올리거나 Actions의 **Windows 런처 배포**를 수동 실행합니다. 수동 브랜치 빌드는 `launcher-build-실행번호`로 배포합니다. Release의 실행 파일과 `sha256sums.txt`를 확인합니다. 저장소 주소는 빌드할 때 자동으로 내장됩니다.
4. 이후 모드나 대문만 바꿀 때는 2번만 진행합니다. Actions가 Release에 올리려면 저장소에서 워크플로의 콘텐츠 쓰기를 허용해야 합니다.

## 모드 동기화 (서버장)

서버장 PC에서는 실행 파일 옆에 `launcher.config.json`을 만들고 `{ "publisher": true }`를 넣습니다. **모드 동기화** 버튼이 나타납니다.

1. 자기 팰월드 폴더에 모드를 넣거나 바꾸거나 지웁니다.
2. **모드 동기화**를 누르고 추가, 변경, 삭제 목록을 확인합니다. 올리지 않을 모드는 체크를 뺍니다. 체크를 뺀 새 모드는 다음에도 빠진 채로 보입니다.
3. 동기화하면 커밋 하나로 저장소에 올라가고 패치노트도 자동으로 기록됩니다. 참가자는 런처를 다시 열면 받습니다. 삭제한 모드는 런처가 설치한 그대로인 파일만 참가자 폴더에서 지워집니다.

- `Paks` 폴더에 바로 넣은 pak 모드도 찾아서 참가자에게는 `Paks/~mods`로 보냅니다. 게임 원본 pak은 올리지 않습니다.
- 로그인은 Git for Windows의 GitHub 로그인 창을 사용합니다. 이 설정을 켜도 저장소 쓰기 권한이 없는 계정으로는 올릴 수 없습니다.
- 20 MiB가 넘는 파일은 `mod-files` Release에 자동으로 첨부됩니다. 로그와 임시 파일은 올리지 않습니다.
- 서버장 런처는 자기 모드 폴더를 원본으로 보므로 배포본을 내려받지 않습니다.

## 모드 직접 등록

자작 모드와 재배포 허가를 받은 파일만 사용하세요. 아래는 `modpack/modpack.json`의 `files` 배열 예시입니다. 모드 하나에 파일이 여러 개면 같은 이름과 버전으로 각각 등록합니다.

```json
[
  {
    "name": "예시 모드", "version": "1.0",
    "source": "example.pak",
    "path": "Pal/Content/Paks/~mods/example.pak"
  },
  {
    "name": "대용량 모드", "version": "2.0",
    "releaseTag": "mods-2.0", "releaseAsset": "large.pak",
    "path": "Pal/Content/Paks/~mods/large.pak"
  }
]
```

- 일반 파일은 `modpack/files/example.pak`에 넣습니다. Raw 주소는 배포 커밋으로 고정됩니다.
- 100 MiB 초과 파일은 저장소에 넣지 말고 별도 공개 Release에 먼저 첨부합니다. 태그는 `mods-2.0`처럼 정하고 첨부 이름은 영문, 숫자, 점, 하이픈, 밑줄을 씁니다. 두 번째 예시처럼 `source`를 생략하면 생성기가 Release에서 직접 읽어 해시를 계산합니다. 파일을 교체할 때는 새 태그를 권장합니다.
- 로컬 `source`가 100 MiB를 넘으면 생성기는 파일명과 `releaseTag`로 Release 주소를 만듭니다. 실제 첨부는 직접 하고 Actions용 설정에는 `releaseAsset`을 명시하세요.
- 허용 경로는 `Pal/Content/Paks/~mods/`, `Pal/Content/Paks/LogicMods/`, `Pal/Binaries/Win64/ue4ss/`, `Pal/Binaries/Win64/Mods/` 아래와 `Pal/Binaries/Win64/`의 `dwmapi.dll`, `UE4SS.dll`, `UE4SS-settings.ini`입니다. 슬래시를 사용하세요. 직접 설치한 파일은 덮어쓰지 않습니다.
- 목록에서 빼도 파일은 유지됩니다. **시즌 종료 후** 삭제할 때만 `files`에서 빼고 `removedPaths`에 설치 상대 경로를 넣습니다. 해당 폴더에서 런처가 설치했고 마지막 설치 해시와 일치하는 파일만 삭제됩니다.

## 대문, 패치노트, 서버

- 새 이미지는 `modpack/cover.jpg`로 올리고 `cover`를 그 경로로 바꿉니다. JPG, PNG, WebP를 16 MiB까지 지원합니다. 내장 대문은 그대로 둡니다.
- `modpack/changelog.json` 예시로 `[{"date":"2026-12-29","version":"1.0.1","summary":"거점 모드를 추가했습니다."}]`를 사용합니다.
- `server`는 `{"queryType":"none"}`, `{"queryType":"a2s","host":"server.example.org","port":27015}` 또는 `{"queryType":"http","url":"https://server.example.org/status"}`로 지정합니다. A2S는 실제 조회용 UDP 포트를 넣습니다. HTTP 응답 예시는 `{"online":true,"players":6,"maxPlayers":12}`입니다. 주소는 공개되므로 비밀 키를 넣지 마세요.

## 로컬 실행과 설정

Node.js 24, Rust stable MSVC, Visual Studio C++ 빌드 도구와 Windows SDK가 필요합니다.

```powershell
npm install
node --test scripts/generate-manifest.test.mjs
node scripts/generate-manifest.mjs
npm run build
cargo test --manifest-path src-tauri/Cargo.toml
npm run tauri build
```

출력은 `src-tauri/target/release/NindoranPalworldLauncher.exe`입니다. 개발 창은 `npm run tauri dev`로 엽니다.

로컬 빌드는 기본적으로 미연결 상태입니다. 실행 파일 옆 `launcher.config.json`에 아래처럼 실제 주소를 넣으면 연결됩니다.

```json
{ "repository": "https://github.com/YOUR_OWNER/YOUR_REPO" }
```

선택 항목 `manifestUrl`(HTTPS 직접 주소), `server`, `virusTotal`은 각 기본값보다 우선합니다. 연결이 안 되면 설치된 상태로 실행합니다. Steam 자동 감지가 실패하면 설정에서 `Palworld.exe`가 있는 폴더를 선택하세요. **모드 파일 검사(복구)**는 게임 실행 없이 최신 목록을 다시 확인합니다. 기록과 대문 캐시는 `%LOCALAPPDATA%\NindoranPalworldLauncher`의 `state.json`과 `cache\cover`에 저장됩니다.

## 서명과 검사

1. [SignPath Foundation](https://signpath.org/)에 공개 프로젝트 심사를 신청합니다. 승인 후 프로젝트와 서명 정책을 연결하고 토큰은 Actions Secrets로만 전달합니다. [GitHub Actions 연동 안내](https://docs.signpath.io/trusted-build-systems/github)대로 빌드와 해시 생성 사이에 서명 단계를 넣고 결과로 실행 파일을 교체합니다. 초안은 서명 없이 빌드합니다.
2. `Get-FileHash .\NindoranPalworldLauncher.exe -Algorithm SHA256` 결과를 `sha256sums.txt`와 대조합니다. 공개할 최종 파일만 [VirusTotal](https://www.virustotal.com/gui/home/upload)에서 검사합니다.
3. 검사 결과 주소를 `modpack.json`의 `links.virusTotal`에 넣고 매니페스트를 갱신합니다. 런처를 새로 배포할 때마다 결과 주소를 바꿉니다.
