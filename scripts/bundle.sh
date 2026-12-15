#!/usr/bin/env bash
# 릴리스 빌드 → dist/Pairdesk.app 조립 → 자체 서명 인증서(comm-tool-dev)로 서명.
# 손쉬운 사용 권한은 서명(인증서 + 번들 ID)에 붙으므로, 같은 인증서로 서명하면 다시 빌드해도 권한이 유지된다.
set -euo pipefail
cd "$(dirname "$0")/.."

IDENTITY="${COMM_TOOL_SIGN_IDENTITY:-comm-tool-dev}"
BUNDLE_ID="com.hanseok.pairdesk"
APP="dist/Pairdesk.app"

if ! security find-identity -p codesigning | grep -q "\"$IDENTITY\""; then
  cat >&2 <<MSG
코드 서명 인증서 "$IDENTITY"가 없습니다. 한 번만 만들면 됩니다:
  1) 키체인 접근 앱 → 메뉴 "키체인 접근" → 인증서 지원 → 인증서 생성…
  2) 이름: $IDENTITY / 신원 유형: 자체 서명 루트 / 인증서 유형: 코드 서명 → 생성
  3) security find-identity -p codesigning 에 "$IDENTITY"가 보이는지 확인(신뢰 설정은 필요 없음)
MSG
  exit 1
fi

cargo build --release
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp target/release/pairdesk "$APP/Contents/MacOS/pairdesk"
cp assets/Info.plist "$APP/Contents/Info.plist"
codesign --force --sign "$IDENTITY" --identifier "$BUNDLE_ID" "$APP"
codesign --verify --verbose=1 "$APP"
echo "만듦: $APP"
