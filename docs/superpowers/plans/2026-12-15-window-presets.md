# comm-tool 창 배치 메뉴 막대 앱 — 구현 계획

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Slack·Chrome·뮤즈·피클 창을 MacBook 화면에 두 개씩 짝지어 ⌃⌥1~3으로 바꾸는 Rust 메뉴 막대 앱을 만든다.

**Architecture:** 크레이트 하나. 플랫폼과 무관한 `core`(설정·레이아웃·전환 절차, 가짜 backend로 테스트)와 `platform::macos`(손쉬운 사용 API·NSWorkspace·NSScreen), 둘을 잇는 `app`(tao 이벤트 루프, 메뉴 막대, 단축키, 작업 스레드)으로 나눈다. 메인 스레드는 UI와 화면 측정만, 전환은 작업 스레드 하나가 한다.

**Tech Stack:** Rust 1.94, tao, tray-icon 0.28(muda 메뉴), global-hotkey 0.11, objc2 / objc2-app-kit / objc2-application-services / objc2-core-foundation / objc2-core-graphics 0.3 계열, serde, toml, dirs.

**Spec:** `docs/superpowers/specs/2026-12-15-window-presets-design.md` (승인됨). 합격 기준: `docs/acceptance/00-spikes.md` ~ `04-app-bundle.md`.

## Global Constraints

- 번들 ID `com.hanseok.comm-tool`, 앱 이름 `Comm Tool`, `LSUIElement = true`.
- 설정 경로 `~/Library/Application Support/comm-tool/config.toml`, 로그 `~/Library/Logs/comm-tool/comm-tool.log`(최근 1 MB, 숫자·코드만, R1).
- 기본 프리셋: ⌃⌥1 slack|pickle split 0.5 focus slack · ⌃⌥2 muse|pickle 0.5 focus muse · ⌃⌥3 muse|chrome 0.4 focus muse. 번들 ID: `com.tinyspeck.slackmacgap`, `com.google.Chrome`, `com.meta.endo`, `com.pickle.desktop`.
- 반올림 `left = floor(W×split+0.5)`, `right = W−left`. 제자리 허용 오차: 각 차이 ≤ 2 pt면 옮기지 않음(R2).
- 실행 대기 250 ms 간격 최대 10초, AX 메시징 타임아웃 1.0초, 전환 1회 최대 10초(R3, R4).
- split 0.2~0.8. 같은 앱 좌우 금지. 단축키 겹침 금지(R5).
- 창 제목·내용을 읽지 않는다. 외부 전송 없음. 터미널에 손쉬운 사용 권한을 주지 않는다 — 권한이 필요한 확인은 항상 `open "dist/Comm Tool.app"`로 실행(`.claude/rules/app-safety.md`).
- 실제 앱 시험에서 입력이 생길 수 있으면 `[apps]`를 TextEdit·미리보기로 바꾼 시험용 설정에서 한다.
- 커밋은 사용자가 승인할 때만(하네스 규칙). 각 태스크 끝의 커밋 단계는 "커밋 제안"이다.
- `cargo clippy --all-targets -- -D warnings` 통과(R11).

## Review Focus

1. 전환 도중 대상 앱이 종료됨(찾은 창이 `set_frame` 때 사라짐) → 그 앱만 경고("응답 없음" 또는 "창을 찾지 못함"), 다른 앱은 계속 처리. → Task 5 `app_quits_mid_apply` 테스트.
2. 같은 단축키를 빠르게 여러 번 누름 → 크래시 없이 마지막 요청만 끝까지 실행. → Task 5 `rapid_requests_run_last_only`.
3. 설정 폴더 자체가 없음(첫 실행) → 폴더와 기본 설정 파일을 만들고 기본값으로 동작. → Task 4 `missing_dir_creates_default`.
4. 앱이 숨겨져 있고 창도 최소화됨 → 숨김 해제와 최소화 해제를 모두 하고 배치. → Task 5 `hidden_and_minimized_both_prepared`.
5. 로그 파일을 쓸 수 없음(권한·디스크) → 앱은 계속 동작하고 로그만 건너뜀. → Task 7 `log_unwritable_is_ignored`.

---

## 파일 구조

```
Cargo.toml
src/
  main.rs                 진입점: --spike 처리(Task 2~6 한정) 후 app::run()
  core/mod.rs
  core/geom.rs            Rect, Side
  core/layout.rs          split_area, cocoa_to_ax, pick_target, fit_min_widths, within_tolerance
  core/config.rs          Config, Preset, load, DEFAULT_TOML, load_or_create
  core/apply.rs           WindowBackend, Clock, CancelToken, Applier, Outcome, Warning
  platform/mod.rs
  platform/macos/mod.rs
  platform/macos/ax.rs         AXUIElement 래퍼(속성 읽기·쓰기, 타임아웃)
  platform/macos/backend.rs    MacBackend: WindowBackend
  platform/macos/screens.rs    screens() — 메인 스레드 전용
  platform/macos/permissions.rs is_trusted, prompt, open_settings
  app/mod.rs              run(): tao 루프, tray, hotkey, worker 연결
  app/state.rs            MenuState와 menu_model(순수 함수)
  app/hotkeys.rs          parse_hotkey, Registrar 트레이트
  app/worker.rs           작업 스레드, 요청 채널, 취소
  app/log.rs              파일 로그(R1)
  spike.rs                Task 2 실험 모드(Task 8에서 삭제)
scripts/bundle.sh         빌드 → dist/Comm Tool.app → 서명
assets/Info.plist         번들 정보
```

---

### Task 1: 프로젝트 뼈대, 의존성, `.app` 묶음과 서명

**Acceptance:** `docs/acceptance/00-spikes.md`(objc2 버전 일치), `04-app-bundle.md`(L1 묶음·서명 항목)

**Files:**
- Create: `Cargo.toml`, `src/main.rs`, 모듈 `mod.rs`들(빈 껍데기), `assets/Info.plist`, `scripts/bundle.sh`

**Interfaces:**
- Produces: `scripts/bundle.sh` → `dist/Comm Tool.app`(서명됨). 이후 모든 실제 실행 확인은 이 스크립트 뒤 `open`으로 한다.

- [ ] **Step 1: 사용자에게 코드 서명 인증서 생성을 요청**
  키체인 접근 → 인증서 지원 → 인증서 생성: 이름 `comm-tool-dev`, 신원 유형 "자체 서명 루트", 인증서 유형 "코드 서명". 만든 뒤 신뢰 설정이 필요한지(Q6) 확인 결과를 `_workspace/00_spikes.md`에 적는다. 확인: `security find-identity -v -p codesigning`에 `comm-tool-dev`가 보임.
- [ ] **Step 2: `Cargo.toml` 작성** — 패키지 `comm-tool`, edition 2024. 의존성은 Tech Stack 목록. objc2 계열 피처는 쓰는 클래스(NSWorkspace, NSRunningApplication, NSScreen, NSWorkspaceOpenConfiguration, AXUIElement, AXValue, CGDisplayIsBuiltin)만 켠다.
- [ ] **Step 3: `assets/Info.plist`** — `CFBundleIdentifier com.hanseok.comm-tool`, `CFBundleName Comm Tool`, `CFBundleExecutable comm-tool`, `LSUIElement true`, `LSMinimumSystemVersion 14.0`.
- [ ] **Step 4: `scripts/bundle.sh`** — `cargo build --release` → `dist/Comm Tool.app/Contents/{MacOS/comm-tool,Info.plist}` 조립 → `codesign --force -s comm-tool-dev --identifier com.hanseok.comm-tool "dist/Comm Tool.app"`. 인증서가 없으면 Step 1 안내를 출력하고 실패 종료.
- [ ] **Step 5: 확인**
  Run: `cargo build && cargo clippy --all-targets -- -D warnings && cargo tree -d | grep -E "^objc2" ; scripts/bundle.sh && codesign -d -r- "dist/Comm Tool.app"`
  Expected: 빌드·clippy 통과, `cargo tree -d`에 objc2 계열 중복 버전 없음(있으면 피처/버전 조정), 서명 요구 조건에 `com.hanseok.comm-tool`과 인증서가 나옴.
- [ ] **Step 6: 커밋 제안** — `chore: scaffold rust menu bar app and signed bundle script`

---

### Task 2: 실험(spike) — Q8, Q9, Q11, Q12, Q1/Q2, R10

**Acceptance:** `docs/acceptance/00-spikes.md` 전체

**Files:**
- Create: `src/spike.rs`, `src/platform/macos/permissions.rs`(이 태스크에서 실제 구현)
- Modify: `src/main.rs`(인자 `--spike <name> [args]`이면 `spike::run` 후 종료)
- Create(기록): `_workspace/00_spikes.md`

**Interfaces:**
- Produces: `platform::macos::permissions::{is_trusted() -> bool, prompt(), open_settings()}`

실험은 모두 `open "dist/Comm Tool.app" --args --spike <name> ...`로 실행하고 결과를 로그 파일(R1 경로)에 숫자·코드로 쓴다. 창 제목은 쓰지 않는다.

- [ ] **Step 1: `permissions` 구현** — `AXIsProcessTrusted`, `AXIsProcessTrustedWithOptions(prompt)`, `open x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility`. 첫 실행으로 권한 요청 → 사용자가 켬.
- [ ] **Step 2: `--spike windows <bundle>`** — `AXWindows` 각 창의 subrole, 위치, 크기, `AXMinimized`, `AXFullScreen`, `AXMain` 여부와 `AXMainWindow`/`AXFocusedWindow` 존재 여부를 기록. **Q8:** 사용자가 피클 창을 다른 데스크탑으로 옮기고·전체 화면으로 바꾸고 다시 실행 → 목록에 나오는지. **Q2/R10:** 뮤즈 주 창의 subrole(표준 창/패널), 크롬에서 개발자 도구를 별도 창으로 띄운 상태의 subrole.
- [ ] **Step 3: `--spike activate <bundle>`** — **Q9:** (a) `NSRunningApplication.activateWithOptions` 후 200 ms 뒤 `NSWorkspace.frontmostApplication` pid 비교, (b) 앱 AX에 `AXFrontmost=true` + 창 `AXMain=true` 후 같은 비교. 단축키로 부른 상황을 흉내 내려고 1초 지연 뒤 실행(그동안 사용자가 다른 앱 클릭). 되는 방식 하나를 고른다.
- [ ] **Step 4: `--spike hotkey`** — **Q11:** ⌃⌥9를 tao 루프 + global-hotkey로 등록하고 눌림을 기록. 입력 모니터링 권한 요청이 뜨는지 관찰.
- [ ] **Step 5: `--spike minsize <bundle>`** — **Q1:** 사용자 허락을 받고 그 앱 창을 300×300으로 줄여 실제 크기를 읽고 원래 크기로 되돌린다. 네 앱 모두.
- [ ] **Step 6: Q12 기록** — Step 1~5를 쓰며 `MainThreadMarker`를 요구한 API 목록(NSScreen, NSWorkspace 실행, unhide, activate)을 적는다.
- [ ] **Step 7: 설계 반영** — `_workspace/00_spikes.md`에 실험마다 환경·방법·관찰·결론·반영 위치를 쓰고, 설계 문서 9절의 Q1·Q2·Q8·Q9·Q11·Q12와 관련 절(5.3, 6.3, R10)을 고친다. **설계 동작이 바뀌면 사용자 승인을 받은 뒤** Task 3으로.
- [ ] **Step 8: 커밋 제안** — `chore: record platform spikes`

---

### Task 3: `core::geom`, `core::layout`

**Acceptance:** `01-core.md`(레이아웃·최소 크기 항목)

**Files:** Create `src/core/geom.rs`, `src/core/layout.rs` (테스트는 각 파일 `#[cfg(test)]`)

**Interfaces:**
- Produces:
  - `#[derive(Clone, Copy, Debug, PartialEq)] pub struct Rect { pub x: f64, pub y: f64, pub w: f64, pub h: f64 }`
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub enum Side { Left, Right }`
  - `pub struct ScreenInfo { pub builtin: bool, pub visible_cocoa: Rect, pub frame_cocoa: Rect }` — 배열 0번이 주 화면
  - `pub fn pick_target(screens: &[ScreenInfo]) -> Option<Rect>` (AX 좌표로 반환)
  - `pub fn cocoa_to_ax(r: Rect, primary_height: f64) -> Rect`
  - `pub fn split_area(area: Rect, split: f64) -> (Rect, Rect)`
  - `pub fn fit_min_widths(area: Rect, split: f64, left_min: Option<f64>, right_min: Option<f64>) -> (Rect, Rect)`
  - `pub fn within_tolerance(a: Rect, b: Rect) -> bool` (각 값 차이 ≤ 2.0)

- [ ] **Step 1: 실패하는 테스트**
```rust
#[test] fn split_half_1352() { let a = Rect{x:3440.,y:530.,w:1352.,h:849.};
  let (l,r)=split_area(a,0.5); assert_eq!((l.x,l.w,r.x,r.w),(3440.,676.,4116.,676.)); assert_eq!(l.h,849.); }
#[test] fn split_40_1352() { let (l,r)=split_area(A,0.4); assert_eq!((l.w,r.w),(541.,811.)); }
#[test] fn split_half_odd_rounds_up() { let (l,r)=split_area(Rect{w:1351.,..A},0.5); assert_eq!((l.w,r.w),(676.,675.)); }
#[test] fn cocoa_to_ax_builtin_right_of_ultrawide() { // 주 화면 높이 1440, 내장 visibleFrame (3440,61,1352,849)
  assert_eq!(cocoa_to_ax(Rect{x:3440.,y:61.,w:1352.,h:849.},1440.), Rect{x:3440.,y:530.,w:1352.,h:849.}); }
#[test] fn pick_builtin_left_negative_x() { /* 내장 화면 x=-1352 → 결과 x = -1352 */ }
#[test] fn pick_primary_below() { /* 주 화면이 아래, 내장이 위(cocoa y=1440) → ax y 음수 */ }
#[test] fn pick_falls_back_to_primary_when_no_builtin() { /* builtin 없음 → screens[0] 영역 */ }
#[test] fn pick_none_when_empty() { assert_eq!(pick_target(&[]), None); }
#[test] fn fit_right_overflow_moves_right_window_left() { // right_min 720 on 1352, split .5
  let (l,r)=fit_min_widths(A,0.5,None,Some(900.)); assert_eq!((l.x,l.w,r.x,r.w),(3440.,452.,3892.,900.)); } // 기준 L2-M2
#[test] fn fit_both_overflow_anchor_outer_edges() { let (l,r)=fit_min_widths(A,0.5,Some(800.),Some(800.));
  assert_eq!((l.x,l.w),(3440.,800.)); assert_eq!((r.x+r.w),3440.+1352.); }
#[test] fn tolerance_2_skips_3_moves() { assert!(within_tolerance(R, Rect{x:R.x+2.,..R})); assert!(!within_tolerance(R, Rect{x:R.x+3.,..R})); }
```
  (기본 영역은 실측값 A = (3440, 530, 1352, 849): `ax_y = 1440 − (61+849) = 530`. 나머지 좌표 기대값은 `docs/acceptance/01-core.md`의 L2-L*·L2-M* 표를 그대로 테스트로 옮긴다.)
- [ ] **Step 2: 실패 확인** — Run: `cargo test core::layout` / Expected: 컴파일 오류 또는 FAIL
- [ ] **Step 3: 구현** — `pick_target`: `builtin`인 첫 화면, 없으면 `screens[0]`; `visible_cocoa`를 `screens[0].frame_cocoa.h` 기준으로 변환. `fit_min_widths`: 설계 6.3 1·2번(넘친 창 너비 우선, 둘 다 넘치면 바깥 끝 고정).
- [ ] **Step 4: 통과 확인** — Run: `cargo test core::` / Expected: PASS
- [ ] **Step 5: 커밋 제안** — `feat(core): layout and coordinate conversion`

---

### Task 4: `core::config`

**Acceptance:** `01-core.md`(설정 항목)

**Files:** Create `src/core/config.rs`

**Interfaces:**
- Produces:
  - `pub const DEFAULT_TOML: &str` (설계 6.5의 내용 그대로)
  - `pub struct Config { pub apps: BTreeMap<String, AppIds>, pub presets: Vec<Preset> }`, `pub struct AppIds { pub macos: Option<String> }`
  - `pub struct Preset { pub name: String, pub hotkey: String, pub left: String, pub right: String, pub split: f64, pub focus: String }`
  - `pub enum ConfigError { Syntax(String), UnknownApp{preset:String,app:String}, SplitOutOfRange{preset:String}, SameAppBothSides{preset:String}, BadFocus{preset:String}, BadHotkey{preset:String}, DuplicateHotkey{preset:String} }`
  - `pub struct Loaded { pub config: Config, pub errors: Vec<ConfigError> }`
  - `pub fn parse(text: &str, hotkey_ok: impl Fn(&str) -> bool) -> Loaded` (R5)
  - `pub fn load_or_create(path: &Path, hotkey_ok: impl Fn(&str) -> bool) -> Loaded`

- [ ] **Step 1: 실패하는 테스트** — `default_has_three_presets`(이름·split·focus가 Global Constraints와 같음), `syntax_error_uses_defaults_and_reports`, `unknown_app_drops_only_that_preset`, `split_0_1_dropped`, `split_0_2_and_0_8_ok`, `same_app_both_sides_dropped`, `focus_must_be_left_or_right_app`, `bad_hotkey_dropped`(hotkey_ok가 false), `duplicate_hotkey_drops_second`, `all_invalid_falls_back_to_defaults`, `missing_dir_creates_default`(tempdir에 하위 폴더 없음 → 파일 생성, 내용 == DEFAULT_TOML), `existing_bad_file_not_overwritten`.
- [ ] **Step 2: 실패 확인** — `cargo test core::config` / FAIL
- [ ] **Step 3: 구현** — serde로 파싱 → 프리셋별 검증 → R5 규칙. 파일은 없을 때만 쓴다.
- [ ] **Step 4: 통과 확인** — `cargo test core::config` / PASS
- [ ] **Step 5: 커밋 제안** — `feat(core): config parsing and validation`

---

### Task 5: `core::apply` — 전환 절차

**Acceptance:** `01-core.md`(전환 절차 항목)

**Files:** Create `src/core/apply.rs` (가짜 backend·가짜 시계는 같은 파일 `#[cfg(test)] mod fake`)

**Interfaces:**
- Consumes: Task 3 `Rect, split_area, fit_min_widths, within_tolerance`, Task 4 `Preset`
- Produces:
```rust
pub enum Found<W> { Window(W), NoWindow, FullScreen }
pub enum BackendError { NotResponding, LaunchFailed, Gone }
pub trait WindowBackend { type W: Clone;
  fn is_running(&self, app: &str) -> bool;
  fn launch(&self, app: &str) -> Result<(), BackendError>;
  fn find_window(&self, app: &str) -> Result<Found<Self::W>, BackendError>;
  fn prepare(&self, app: &str, w: &Self::W) -> Result<(), BackendError>;   // 숨김·최소화 해제
  fn frame(&self, w: &Self::W) -> Result<Rect, BackendError>;
  fn set_frame(&self, w: &Self::W, r: Rect) -> Result<Rect, BackendError>; // 실제 영역
  fn raise(&self, w: &Self::W) -> Result<(), BackendError>;
  fn focus(&self, app: &str, w: &Self::W) -> Result<(), BackendError>; }
pub trait Clock { fn now(&self) -> Duration; fn sleep(&self, d: Duration); }
#[derive(Clone)] pub struct CancelToken(Arc<AtomicU64>, u64); // is_cancelled(): 세대 번호가 바뀌었는가
pub enum Warning { NotInstalled(String), NoWindowAfterLaunch(String), NoWindow(String), FullScreen(String), NotResponding(String), Overflow(String) }
pub struct Job { pub preset_index: usize, pub left: String, pub right: String, pub split: f64, pub focus: Side, pub area: Rect } // app 값은 번들 ID
pub struct LogEntry { pub app: String, pub target: Rect, pub actual: Option<Rect>, pub warning: Option<&'static str> }
pub struct Outcome { pub cancelled: bool, pub warnings: Vec<Warning>, pub log: Vec<LogEntry> }
pub struct Applier { min_widths: HashMap<String, f64> }
impl Applier { pub fn new() -> Self; pub fn apply<B: WindowBackend>(&mut self, b: &B, clock: &dyn Clock, cancel: &CancelToken, job: &Job) -> Outcome; }
```

- [ ] **Step 1: 실패하는 테스트** (가짜 backend는 호출 기록 `Vec<Call>`과 앱별 시나리오를 가진다)
  - `places_both_windows_half` — 두 창 set_frame이 (3440,530,676,849)/(4116,530,676,849).
  - `already_in_place_skips_set_frame` — frame이 목표와 2 pt 이내면 set_frame 호출 0회.
  - `launches_and_waits_for_window` — is_running false → launch 1회, 가짜 시계로 750 ms 뒤 창 생김 → 배치됨, 실제 sleep 없음.
  - `gives_up_after_10s` — 창이 안 생기면 `NoWindowAfterLaunch`, sleep 합계 10 s(250 ms×40).
  - `launch_failed_is_not_installed` — `NotInstalled`.
  - `no_window_warns_and_skips_activation` — 그 앱은 raise/focus 없음.
  - `fullscreen_untouched` — set_frame·prepare 없이 `FullScreen`.
  - `not_responding_skips_only_that_app` — 한 앱이 `NotResponding` → 다른 앱은 배치.
  - `app_quits_mid_apply` — set_frame이 `Gone` → 경고 `NoWindow`, 다른 앱 계속. (Review Focus 1)
  - `hidden_and_minimized_both_prepared` — prepare 1회 호출 후 set_frame. (Review Focus 4)
  - `overflow_remembers_min_width_and_second_press_is_still` — 1회차: 피클(right) set_frame 실제 너비 900 → 피클은 x 3892로 위치만 옮기고 Slack은 452로 다시 설정(기준 L2-A20), `Overflow`. 2회차: set_frame 0회.
  - `raise_order_non_focus_then_focus_then_focus_app` — 호출 순서 [raise(비포커스), raise(포커스), focus(포커스 앱)].
  - `cancelled_during_wait_stops` — 대기 중 토큰 세대 증가 → `cancelled: true`, 이후 set_frame 없음.
  - `rapid_requests_run_last_only` — (worker 없이) 토큰 5번 증가 후 마지막 세대 job만 완료. (Review Focus 2)
  - `log_has_numbers_only` — LogEntry에 번들 ID·영역·코드만.
- [ ] **Step 2: 실패 확인** — `cargo test core::apply` / FAIL
- [ ] **Step 3: 구현** — 설계 6.1 순서 그대로. 대기는 `clock.sleep(250ms)` 반복, 매 반복과 앱 사이에 `cancel.is_cancelled()` 확인(R8). min_widths는 3단계에서 `fit_min_widths`에 넣는다.
- [ ] **Step 4: 통과 확인** — `cargo test` / PASS (Task 3·4 포함 전체)
- [ ] **Step 5: 커밋 제안** — `feat(core): preset apply procedure`

---

### Task 6: `platform::macos` backend

**Acceptance:** `02-macos-backend.md`

**Files:** Create `src/platform/macos/{ax.rs,backend.rs,screens.rs}`

**Interfaces:**
- Consumes: Task 5 `WindowBackend, Found, BackendError`, Task 3 `ScreenInfo, Rect`
- Produces: `pub struct MacBackend;` + `impl WindowBackend for MacBackend { type W = AxWindow; }`, `pub fn screens(mtm: MainThreadMarker) -> Vec<ScreenInfo>`

- [ ] **Step 1: `ax.rs`** — `AxElement`(CFRetain/Release 소유), `app(pid)`, `set_timeout(1.0)`, `get_bool/get_point/get_size/get_string(subrole 전용)`, `set_bool/set_point/set_size`, `perform_raise`. 오류 코드 `kAXErrorCannotComplete`·타임아웃 → `NotResponding`, `kAXErrorInvalidUIElement` → `Gone`. 제목 속성 접근 함수는 만들지 않는다.
- [ ] **Step 2: `backend.rs`** — 설계 5.3 그대로: 창 찾기(Main → Focused → Windows, 모두 표준 창 검사, 크롬 다중 창은 Main 우선, Task 2 결과 반영), prepare(unhide + AXMinimized=false), set_frame(위치→크기→위치 후 다시 읽기), raise, focus(Task 2 Q9에서 고른 방식 하나). `is_running`은 매번 `runningApplicationsWithBundleIdentifier`. launch는 `openApplicationAtURL` + `activates=false`. Task 2 Q12에서 메인 스레드 전용으로 확인된 호출은 `dispatch` 메인 큐로 동기 실행.
- [ ] **Step 3: `screens.rs`** — `NSScreen::screens(mtm)`에서 `NSScreenNumber` → `CGDisplayIsBuiltin`, `frame`, `visibleFrame`.
- [ ] **Step 4: 실행 확인 (시험용 설정)** — `src/spike.rs`에 `--spike apply <preset>` 추가(시험용 `[apps]` = TextEdit `com.apple.TextEdit`, 미리보기 `com.apple.Preview`). `scripts/bundle.sh && open "dist/Comm Tool.app" --args --spike apply 1` → 로그의 actual이 목표와 2 pt 이내. 앱 꺼진 상태·숨김·최소화·전체 화면도 같은 방법으로.
- [ ] **Step 5: 확인** — `cargo clippy --all-targets -- -D warnings` / 경고 0
- [ ] **Step 6: 커밋 제안** — `feat(macos): accessibility window backend`

---

### Task 7: `app::state`, `app::hotkeys`, `app::log` (순수 부분)

**Acceptance:** `03-menubar-hotkeys.md`(메뉴 모델·경고·단축키 실패 표시), R1·R6·R7·R9

**Files:** Create `src/app/{state.rs,hotkeys.rs,log.rs}`

**Interfaces:**
- Consumes: Task 4 `Loaded, ConfigError`, Task 5 `Outcome, Warning, LogEntry`
- Produces:
```rust
pub struct MenuState { pub trusted: bool, pub presets: Vec<(String /*name*/, String /*hotkey label*/, bool /*hotkey ok*/)>,
  pub last_applied: Option<usize>, pub warnings: Vec<String>, pub config_errors: Vec<String> }
pub enum MenuItemSpec { Preset{index:usize,label:String,accel:String,checked:bool}, Reapply{enabled:bool}, Warning(String), OpenPermission, OpenConfig, Quit, Separator }
pub fn menu_model(s: &MenuState) -> Vec<MenuItemSpec>;
pub fn on_outcome(s: &mut MenuState, preset: usize, o: &Outcome, app_names: &dyn Fn(&str)->String);
pub fn warning_text(w: &Warning, name: &str) -> String;
pub trait Registrar { fn register(&mut self, hk: &str) -> Result<u32, ()>; }
pub fn register_all(r: &mut dyn Registrar, presets: &[Preset]) -> Vec<Option<u32>>;
pub fn hotkey_ok(s: &str) -> bool;   // global_hotkey::hotkey::HotKey::from_str 성공 여부
pub fn display_label(s: &str) -> String; // "Ctrl+Alt+Digit1" → "⌃⌥1"
pub struct FileLog { path: PathBuf } impl FileLog { pub fn write(&self, preset: usize, entries: &[LogEntry]); } // 실패 무시, 1 MB 넘으면 앞쪽 절반 버림
```
- [ ] **Step 1: 실패하는 테스트** — `untrusted_shows_permission_first_and_disables_presets_label`(목업의 첫 실행 상태), `checkmark_moves_on_apply_with_warnings`(R6), `checkmark_stays_when_aborted_untrusted`, `warnings_replaced_each_apply`, `reapply_disabled_before_first_apply`(R7), `failed_hotkey_shows_unavailable_line`(가짜 Registrar, R9), `default_hotkeys_parse`(`hotkey_ok("Ctrl+Alt+Digit1")` 등 3개 true), `label_ctrl_alt_digit`(`"⌃⌥1"`), `warning_texts_match_spec`(설계 4절·6.6 문구: "창을 찾지 못함 — 다른 데스크탑이나 전체 화면에 있을 수 있음", "칸보다 넓음(최소 너비) — 짝 창을 줄여 맞춤", "실행 후 10초 안에 창이 나타나지 않음", "설치되지 않음", "응답 없음"), `log_rotates_over_1mb`, `log_unwritable_is_ignored`(읽기 전용 폴더 경로 → 패닉 없음, Review Focus 5), `log_has_no_titles`(줄 형식: `ts_ms elapsed_ms preset app x y w h ax ay aw ah code`, R1).
- [ ] **Step 2: 실패 확인** — `cargo test app::` / FAIL
- [ ] **Step 3: 구현**
- [ ] **Step 4: 통과 확인** — `cargo test` / PASS
- [ ] **Step 5: 커밋 제안** — `feat(app): menu model, hotkeys parsing, file log`

---

### Task 8: 이벤트 루프·메뉴 막대·단축키·작업 스레드 연결, 실험 모드 삭제

**Acceptance:** `03-menubar-hotkeys.md`(나머지), `04-app-bundle.md`

**Files:** Create `src/app/{mod.rs,worker.rs}` · Modify `src/main.rs` · Delete `src/spike.rs`

**Interfaces:**
- Consumes: Task 3~7 전부, `platform::macos::{MacBackend, screens, permissions}`
- Produces: `pub fn run() -> !`

- [ ] **Step 1: `worker.rs`** — `Worker::spawn(proxy) -> Worker`, `Worker::submit(job: Job)`(세대 번호 증가 → 이전 job 취소), 스레드 하나가 `Applier`와 `MacBackend`를 소유. 결과는 `EventLoopProxy<UserEvent::Applied{preset, outcome}>`로 보낸다. 실제 시계는 `std::thread::sleep`.
- [ ] **Step 2: `mod.rs`** — tao `EventLoopBuilder::with_user_event`; `StartCause::Init`에서 `load_or_create` → `TrayIconBuilder`(템플릿 아이콘, `menu_model`로 muda 메뉴 구성) → `GlobalHotKeyManager::new()` + `register_all`. 단축키·메뉴 이벤트를 받으면: `permissions::is_trusted()` 재확인 → 없으면 상태 갱신만 → 있으면 `screens(mtm)` → `pick_target` → `Job` 만들어 `worker.submit`. `Applied` 이벤트 → `on_outcome` → `FileLog::write` → 메뉴 다시 구성. 메뉴를 열 때도 권한 재확인. "설정 파일 열기"는 `NSWorkspace openURL`.
- [ ] **Step 3: `main.rs`에서 spike 분기 삭제, `spike.rs` 삭제** — 실험 결과는 `_workspace/00_spikes.md`와 설계 문서에 남아 있다.
- [ ] **Step 4: 시험용 설정으로 실행 확인** — `config.toml`을 TextEdit·미리보기로 바꾼 시험용 설정으로 `scripts/bundle.sh && open "dist/Comm Tool.app"` → ⌃⌥1~3 눌러 로그 좌표 확인, 앱 실행 대기 중 메뉴가 열리는지, 대기 중 다른 단축키를 누르면 마지막 것만 적용되는지.
- [ ] **Step 5: 다시 빌드 후 권한 유지 확인** — `codesign -d -r-` 출력이 빌드 전후 같고, 권한 재요청 없이 동작.
- [ ] **Step 6: 커밋 제안** — `feat(app): menu bar app wiring`

---

### Task 9: 실제 네 앱 확인(Layer 3)과 마무리

**Acceptance:** `04-app-bundle.md`(Layer 3 전체), 그리고 00~03의 Layer 3 남은 항목

- [ ] **Step 1: 기본 설정으로 되돌림** — 시험용 설정 파일을 지우고 앱을 다시 켜 기본값 생성 확인.
- [ ] **Step 2: acceptance-evaluator 판정 요청** — Layer 1·2 재확인 후 Layer 3 체크리스트를 사용자에게 안내. 뮤즈 입력 충돌 시험은 시험용 화면(Slack 대신 TextEdit) 또는 본인 DM에서.
- [ ] **Step 3: code-review-expert 리뷰** — 전체 `src/`.
- [ ] **Step 4: 하네스 기록** — `CLAUDE.md` 변경 이력에 v1 완료와 실험으로 바뀐 설계 항목을 적는다.
- [ ] **Step 5: 커밋 제안** — `feat: comm-tool v1`

---

## 설계 대응표 (자체 점검)

| 설계 | 태스크 |
| --- | --- |
| D1~D9, 4절 화면·반올림 | 3, 5 |
| 4절 메뉴 목업·경고 줄 | 7, 8 |
| 5절 모듈 구조·트레이트 | 1, 5, 6 |
| 5.1 스레드·겹친 요청·AX 타임아웃 | 5, 6, 8 |
| 5.2 크레이트·버전 일치 | 1 |
| 5.3 macOS 구현 메모 | 2, 6 |
| 6.1 전환 절차 | 5 |
| 6.2 대상 영역·좌표 변환 | 3, 6 |
| 6.3 최소 크기 넘침 | 3, 5 |
| 6.4 공존 규칙 | 5, 9 |
| 6.5 설정 파일 | 4 |
| 6.6 R1~R11 | 3(R2), 4(R5), 5(R3·R4·R8), 6(R10), 7(R1·R6·R7·R9), 1(R11) |
| 7절 권한·서명 | 1, 2, 8 |
| 8절 테스트 3층 | 3~9 |
| 9절 Q1·Q2·Q8·Q9·Q11·Q12 | 2 |
