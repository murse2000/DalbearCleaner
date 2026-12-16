# DalbearCleaner

Windows 전용 Rust 트레이 메모리 클리너. 시스템 트레이에 상주하면서 실제·가상·워킹 셋 메모리 사용률을 보여 주고, 수동 또는 자동으로 메모리를 정리합니다.

## 주요 기능

- **트레이 아이콘**: 호버 툴팁에 실제·가상(커밋)·워킹 셋 사용률 표시. 정리 중에는 달곰이 청소 아이콘(ID 2)과 `정리 중...` 툴팁으로 바뀝니다.
- **트레이 좌클릭**: 기본값은 즉시 정리. 설정에서 끄면 메인 창을 엽니다.
- **트레이 우클릭 메뉴**: 열기 / 지금 정리 / (업데이트가 있으면) vX.Y.Z 업데이트 설치 / 업데이트 확인 / Windows 시작 시 실행 / 종료.
- **메인 창(홈)**: 커스텀 GDI 사용률 막대(큰 % + 진행 바)와 실제 메모리·가상 메모리·워킹 셋·캐시됨 지표, `정리하기` 버튼, 마지막 정리 결과.
- **설정 화면**: 자동 정리 / 정리 항목 / 일반 3개 그룹. 변경 즉시 `%LOCALAPPDATA%\DalbearCleaner\config.json`에 저장됩니다.
- **관리자 권한**: 매니페스트(`requireAdministrator`)로 항상 관리자 권한으로 실행됩니다.
- **Windows 시작 시 실행**: 작업 스케줄러에 `HighestAvailable` 로그온 작업을 등록(`--autostart`, UAC 프롬프트 없음).
- **자동 업데이트**: GitHub Releases를 확인해 새 버전을 내려받고 SHA-256을 검증한 뒤 스스로 교체·재시작합니다.

## 사용법

1. `DalbearCleaner.exe`를 실행하면 트레이에 아이콘만 나타납니다(창은 숨김).
2. 트레이 아이콘을 **좌클릭**하면 즉시 정리하고, 설정에서 `트레이 아이콘 클릭 시 바로 정리`를 끄면 메인 창이 열립니다.
3. **우클릭** 메뉴에서 창 열기·지금 정리·업데이트·시작 시 실행·종료를 선택할 수 있습니다.
4. 창의 X 버튼이나 최소화는 트레이로 숨깁니다. 실제 종료는 트레이 메뉴의 `종료`(확인 대화상자)로 합니다. 정리 중 종료하면 정리가 끝난 뒤 종료됩니다.
5. 수동 정리 완료 시에만 `메모리 정리 완료 · N 확보` 풍선 알림이 표시됩니다. 자동 정리는 조용히 갱신됩니다.

### 정리 항목 (기본값)

| 항목 | 기본값 |
| --- | --- |
| 파일 캐시 | 켜짐 |
| 워킹 셋 | 켜짐 |
| 스탠바이 목록(저우선) | 켜짐 |
| 레지스트리 캐시 | 켜짐 |
| 메모리 병합 | 켜짐 |
| 스탠바이 목록 * | 꺼짐 |
| 수정된 페이지 목록 * | 꺼짐 |

`*` 표시 항목은 시스템 전체 캐시를 비우므로 다른 앱이 잠시 느려질 수 있습니다. 모든 정리 항목이 꺼져 있으면 홈의 `정리하기` 버튼이 비활성화됩니다.

### 자동 정리

- **사용률 임계치**: 실제 메모리 / 가상 메모리(커밋) / 워킹 셋 사용률을 각각 체크하고 30~90%(5% 단위) 초과 시 전체 정리. 사용률 기준 정리는 300초 쿨다운이 있습니다.
- **시간 간격**: 체크하고 5/10/20/30/40/50/60분마다 정리. 수동 정리와 자동 전체 정리 모두 간격 기준 시각과 사용률 쿨다운을 갱신합니다.
- **게임 끊김 예방**: 캐시가 지정값(512/1024/2048/4096 MB) 이상이고 여유 메모리가 지정값(1024/2048/4096/8192/16384 MB) 미만일 때 스탠바이 캐시만 비웁니다(60초 쿨다운).
- **전체 화면 시 건너뛰기**: 기본 켜짐. 게임·영상·발표 모드 등 전체 화면 앱이 전면이면 자동 정리를 건너뜁니다.

### 파일 위치

- 설정: `%LOCALAPPDATA%\DalbearCleaner\config.json`
- 로그: `%LOCALAPPDATA%\DalbearCleaner\logs\app.log` (512 KB 초과 시 `app.log.old`로 1회 로테이션)
- 업데이트 임시 파일: `%LOCALAPPDATA%\DalbearCleaner\update\`

## 자동 업데이트

공개 저장소 [`murse2000/DalbearCleaner`](https://github.com/murse2000/DalbearCleaner)의 GitHub Releases를 사용합니다.

- 시작 3초 후와 이후 24시간마다 자동 확인(설정 `업데이트 자동 확인`), 설정 화면의 버튼이나 트레이 메뉴로 수동 확인.
- 새 버전을 찾으면 풍선 알림, 트레이 메뉴의 `vX.Y.Z 업데이트 설치` 항목, 설정 버튼 라벨 변경으로 알립니다.
- 설치 흐름: 확인 대화상자 → 다운로드 → 크기·`MZ` 헤더·SHA-256 검증 → 실행 중 exe를 `DalbearCleaner.exe.old`로 이름 변경 → 새 exe 배치 → `--updated <이전 버전>`으로 새 프로세스 시작 → 기존 프로세스 종료. 교체 실패 시 백업으로 롤백합니다.
- 새 버전이 시작되면 `업데이트 완료` 풍선을 표시하고 남은 `.old` 파일을 지연 재시도로 정리합니다.
- 릴리스 자산 이름은 반드시 `DalbearCleaner.exe`와 `DalbearCleaner.exe.sha256`이어야 합니다. 체크섬 파일은 `sha256sum` 형식(`<64자리 hex>  DalbearCleaner.exe`)입니다.

## 빌드

요구 사항: Windows 10/11, Rust stable(edition 2024 지원, 1.85+), Visual Studio Build Tools.

```powershell
cargo test
cargo clippy --all-targets
cargo build --release --locked
```

- 결과물: `target/release/DalbearCleaner.exe` (단일 실행 파일).
- `build.rs`가 `assets/icon.ico`(ID 1), `assets/icon_cleaning.ico`(ID 2), `assets/app.manifest`(관리자 권한, PerMonitorV2, Common Controls v6)를 리소스로 임베드합니다.
- 아이콘 미리보기: `assets/icon-preview.png`, 아이콘 생성 스크립트: `tools/make_icons.py`.
- 바이너리는 `requireAdministrator` 매니페스트를 포함하므로 일반 권한 셸에서는 `cargo test` 대상이 라이브러리로 한정됩니다(`[[bin]] test = false`).

### 실행 파일을 비관리자 셸에서 테스트할 때

`cargo test`는 라이브러리 단위 테스트 46개(설정, 메모리 샘플링, 정리 엔진, 스케줄러 정책, 업데이트 파싱/검증, 트레이 툴팁, UI 문자열/DPI 스케일, 인자 파싱 등)를 실행합니다. 실제 GUI·트레이·UAC 동작은 관리자 권한으로 `target/release/DalbearCleaner.exe`를 직접 실행해 확인해야 합니다.

## 릴리스

1. `Cargo.toml`의 `version`을 올립니다(예: `0.1.1`).
2. 변경 사항을 커밋하고 `v0.1.1` 형식의 태그를 푸시합니다.
3. GitHub Actions(`.github/workflows/release.yml`)가 `windows-latest`에서 `cargo test --locked` → `cargo build --release --locked`를 실행하고, `DalbearCleaner.exe`와 `DalbearCleaner.exe.sha256`을 첨부한 GitHub Release를 `--generate-notes`로 생성합니다.

```powershell
git tag v0.1.0
git push origin v0.1.0
```
