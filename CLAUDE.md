# comm-tool (앱 이름: Pairdesk)

Slack·Chrome·뮤즈·피클 Mac 앱 창을 MacBook 화면에 두 개씩 짝지어 단축키로 바꾸는 Rust 메뉴 막대 앱.
작업 브리프: https://claude.ai/artifact/RMbxoTbYYRtZhcwxUQ9iG7 · 승인된 설계: `docs/superpowers/specs/2026-12-15-tree-tabs-design.md`(4판, 우선) + `docs/superpowers/specs/2026-12-15-window-presets-design.md`(3판)

규칙은 `.claude/rules/`에 있다(Karpathy 행동 원칙, 앱 안전 규칙).

## 하네스: comm-tool 개발

**목표:** 디자인(설계)을 사용자와 먼저 확정하고, 합격 기준 → 단계별 구현 → 3층 검증으로 앱을 만든다.

**호출 조건:** 이 저장소의 설계·화면 디자인·기능 구현·버그 수정 요청은 `comm-tool-dev` 스킬을 사용한다. 단순 질문에는 직접 답해도 된다.

**변경 이력:**
| 날짜 | 변경 내용 | 대상 | 사유 |
| --- | --- | --- | --- |
| 2026-12-15 | Harness v2로 처음 구성. second-brain의 Karpathy 원칙·브레인스토밍 훅·Evaluator 3층 검증 패턴 반영 | 전체 | 사용자 요청: second-brain 코딩 룰 가져오기, 디자인 우선 |
| 2026-12-15 | Electron 웹뷰 앱 → Rust 메뉴 막대 창 배치 앱으로 설계 변경에 맞춰 규칙·스킬·에이전트 문구 갱신, Electron·Swift 도우미 삭제 | app-safety, comm-tool-dev, design-reviewer, acceptance-3layer | 설계 승인 |
| 2026-12-15 | 창 조작 허용 목록에 전체 화면 해제·다시 열기, 읽기 허용에 탭 전환 순간 맨 앞 앱 번들 ID 추가 | app-safety | 실험 뒤 사용자 결정, 4판(탭마다 창 트리) 설계 승인 |
| 2026-12-15 | Pairdesk v1(4판 탭마다 창 트리) 구현 완료. 사람 확인(L3)은 1회차까지만 하고 나머지는 사용자 결정으로 생략(`_workspace/12_L3_rounds.md`) | 전체 | 계획 Task 1~7 완료 |
