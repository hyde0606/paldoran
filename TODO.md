# 닌도란 팰월드 런처 — 배포 및 오픈 전 해야 할 일

> 다른 AI(GitHub 연동 환경)나 서버장이 이 체크리스트를 보고 바로 배포까지 진행할 수 있도록 정리한 문서입니다.

## 현재 완료된 상태
- Tauri v2 기반 Windows 단일 포터블 런처(`NindoranPalworldLauncher.exe`, 약 12.3MB) 구현·테스트·로컬 빌드·화면 검증 완료
- 매니페스트 자동 생성기(`scripts/generate-manifest.mjs`) 및 GitHub Actions 워크플로 2종 작성 완료
- 로컬 Git 초기화(`git init`)만 완료된 상태이며, **커밋과 GitHub 원격 저장소 연결은 아직 하지 않음**
- 미연결 항목: GitHub 공개 저장소 URL, 전용 서버 주소, 1차 배포 모드 목록, VirusTotal/SignPath

---

## 1단계: 로컬 런처 동작 확인 (선택 · 1분)
- [ ] `src-tauri/target/release/NindoranPalworldLauncher.exe` 실행
- [ ] 메인 화면 UI, 팝업 3종(업데이트 내역 · 설치된 모드 · 설정) 확인
- [ ] 설정(톱니바퀴)에서 Steam 팰월드 설치 폴더 자동 감지 및 `게임 실행` 동작 확인

## 2단계: GitHub 공개 저장소 생성 및 초기 푸시
- [ ] GitHub에 **공개(Public)** 저장소 생성 (예: `<OWNER>/nindoran-palworld-launcher`)
  - 참가자 배포 및 SignPath 무료 서명을 위해 반드시 공개 저장소로 생성
- [ ] `modpack/modpack.json` 수정:
  - `"repository": "<OWNER>/<REPO>"` (실제 GitHub 영문 ID로 변경)
  - `"ref": "main"` (기본 브랜치명과 일치 확인)
- [ ] 프로젝트 파일 초기 커밋 및 `main` 브랜치 푸시
  - `.gitignore`로 `node_modules/`, `dist/`, `src-tauri/target/`, `launcher.config.json` 제외됨
  - `.codex-tasks/`는 `.git/info/exclude`에 자동 제외되어 있어 푸시되지 않음
- [ ] GitHub 저장소 `Settings → Actions → General → Workflow permissions`에서 워크플로 쓰기 권한 허용 여부 확인

## 3단계: 팰월드 전용 서버 준비 및 주소 연결
- [ ] 서버장 PC 사양 확인 (RAM 32GB·CPU 8코어 권장) 및 참가자 전원 Steam PC 버전 여부 확인
- [ ] 전용 서버 설치 및 외부 접속 설정:
  - 공유기 **UDP 8211** 포트포워딩 (막히면 `playit.gg` 대안 사용)
  - 서버 상태 조회용 포트(A2S UDP Query Port, 예: `27015`) 개방 또는 HTTP 상태 엔드포인트 준비
- [ ] `PalWorldSettings.ini` 월드 설정 작성 (경험치, 포획률, 길드당 거점 `BaseCampMaxNumInGuild=4`, 바닥 아이템 제한 `DropItemMaxNum`/`PhysicsActiveDropItemMaxNum`, PvP 여부)
- [ ] 하루 1회 새벽 서버 자동 재시작 및 프로세스 우선순위(보통 이하) 등록
- [ ] `modpack/modpack.json`의 `server` 설정 입력:
  - A2S UDP 조회: `{"queryType": "a2s", "host": "<서버주소>", "port": 27015}`
  - HTTP JSON 조회: `{"queryType": "http", "url": "https://<상태API주소>"}` (응답 형식: `{"online": true, "players": 6, "maxPlayers": 12}`)
  - 서버 주소 미정 시 `{"queryType": "none"}` 유지 가능

## 4단계: 1차 모드 세트 및 패치노트 등록
- [ ] 1차 배포 모드 확정 (**자작 모드와 재배포 허가된 모드만 포함**, 시즌 중 삭제 금지)
  - 서버 전용 부하 완화 모드 검토: `Server Optimizer`, `Stuck Pal Rescuer`
- [ ] **100 MiB 이하 모드**: `modpack/files/`에 파일을 넣고 `modpack/modpack.json`의 `files`에 등록
  ```json
  {
    "name": "모드 이름",
    "version": "1.0",
    "source": "example.pak",
    "path": "Pal/Content/Paks/~mods/example.pak"
  }
  ```
- [ ] **100 MiB 초과 모드**: 저장소에 올리지 말고 별도 공개 GitHub Release(예: 태그 `mods-1.0.0`)에 먼저 첨부한 뒤 `modpack/modpack.json`의 `files`에 등록 (`source` 생략 시 Actions가 Release에서 직접 해시 계산)
  ```json
  {
    "name": "대용량 모드",
    "version": "1.0",
    "releaseTag": "mods-1.0.0",
    "releaseAsset": "large.pak",
    "path": "Pal/Content/Paks/~mods/large.pak"
  }
  ```
  - 허용 설치 경로 접두사: `Pal/Content/Paks/~mods/`, `Pal/Binaries/Win64/ue4ss/`, `Pal/Binaries/Win64/Mods/`
- [ ] `modpack/changelog.json`에 첫 패치노트 기록:
  ```json
  [
    { "date": "2026-12-29", "version": "1.0.0", "summary": "시즌 1 기본 모드팩을 배포했습니다." }
  ]
  ```
- [ ] (선택) 대문 이미지 변경 시 `modpack/cover.jpg`를 추가하고 `modpack/modpack.json`의 `cover`를 `"modpack/cover.jpg"`로 변경 (16 MiB 이하 JPG/PNG/WebP)

## 5단계: GitHub Actions 배포 실행
- [ ] `main`에 변경사항 푸시 (또는 GitHub Actions → **모드 매니페스트 배포** 수동 실행)
  - `modpack-current` Release에 `manifest.json`이 생성·업로드됐는지 확인
- [ ] `v1.0.0` 태그 생성 및 푸시 (또는 GitHub Actions → **Windows 런처 배포** 수동 실행)
  - 워크플로가 `NINDORAN_REPOSITORY`로 현재 저장소 주소를 자동 내장해 빌드함
  - Release에 `NindoranPalworldLauncher.exe`와 `sha256sums.txt`가 첨부됐는지 확인

## 6단계: 신뢰 대책 (VirusTotal · SignPath)
- [ ] Release에서 내려받은 `NindoranPalworldLauncher.exe`의 SHA-256을 `sha256sums.txt`와 대조
- [ ] 최종 `.exe`를 [VirusTotal](https://www.virustotal.com/gui/home/upload)에서 검사
- [ ] 검사 결과 URL을 `modpack/modpack.json`의 `"links": { "virusTotal": "https://www.virustotal.com/..." }`에 추가하고 푸시 (`manifest.json` 자동 갱신)
- [ ] (선택) [SignPath Foundation](https://signpath.org/) 오픈소스 무료 코드 서명 심사 신청
  - 승인 후 `.github/workflows/build-launcher.yml`의 주석 위치(빌드와 SHA-256 생성 사이)에 SignPath 서명 단계 추가 및 토큰을 GitHub Secrets에 등록
  - 미적용 시 참가자에게 첫 실행 1회 SmartScreen `추가 정보 → 실행` 안내

## 7단계: 시범 접속 및 시즌 시작
- [ ] 소수 인원(1~2명)에게 Release의 `NindoranPalworldLauncher.exe` 전달
- [ ] 확인 항목:
  - [ ] 모드 자동 다운로드·해시 비교(재실행 시 재다운로드 안 함)
  - [ ] 대문 이미지 원격 교체 및 서버 인원 배지 표시
  - [ ] `게임 실행` → 전용 서버 접속
  - [ ] 다른 길드(팀) 상자 권한 및 보스·자원 리젠 시간 확인
- [ ] 문제 없으면 전체 모임(8~12명)에 배포하고 시즌 시작

---

## 다른 AI 참고용 핵심 경로 · 명령어
- 설정 및 모드 목록: `modpack/modpack.json`
- 패치노트: `modpack/changelog.json`
- 매니페스트 생성기: `scripts/generate-manifest.mjs` (테스트: `node --test scripts/generate-manifest.test.mjs`)
- 매니페스트 배포 워크플로: `.github/workflows/generate-manifest.yml`
- Windows 런처 빌드 워크플로: `.github/workflows/build-launcher.yml`
- 상세 운영 안내: `README.md`
- 로컬 연결 테스트용 오버라이드 파일(선택, `.gitignore`됨): 실행 파일 옆에 `launcher.config.json` 생성 (`{"repository": "<OWNER>/<REPO>"}`)
