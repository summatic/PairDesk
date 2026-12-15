#!/usr/bin/env python3
"""UserPromptSubmit hook: 브레인스토밍 키워드 감지 후 듀얼 스킬 호출 규칙 주입."""
import sys
import json
import re


def main():
    data = json.loads(sys.stdin.read())
    # Claude Code는 사용자 메시지를 "prompt" 필드로 넘긴다("message"는 구버전 호환용).
    message = data.get("prompt") or data.get("message", "")

    if not re.search(r"(브레인스토밍|brainstorm)", message, re.IGNORECASE):
        return

    result = {
        "hookSpecificOutput": {
            "hookEventName": "UserPromptSubmit",
            "additionalContext": (
                "[BRAINSTORMING RULE] 두 스킬을 순서대로 모두 호출하세요: "
                "1) grill-me — 요구사항 심층 인터뷰, "
                "2) superpowers:brainstorming — 구조화된 설계 프로세스. "
                "Skill 툴로 grill-me 먼저, 그 다음 superpowers:brainstorming을 호출하세요."
            ),
        }
    }
    print(json.dumps(result, ensure_ascii=False))


if __name__ == "__main__":
    try:
        main()
    except Exception:
        pass
