#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MANDA="${MANDA_BIN:-$(command -v manda || echo "$ROOT/../manda")}"
STUB="${RAISIN_STUB:-$ROOT/../stubs/exteragram.mstub}"

if [ ! -f "$STUB" ]; then
    echo "[ERROR] Stub not found: $STUB" >&2
    exit 1
fi

mkdir -p "$ROOT/.mstub" "$ROOT/dist"

SRCS=()
while IFS= read -r -d '' f; do
    SRCS+=("$f")
done < <(find "$ROOT/src" -maxdepth 1 -name '*.manda' -print0 | sort -z)

"$MANDA" stubs "$ROOT" -o "$ROOT/.mstub/abi.kdl"
"$MANDA" check "${SRCS[@]}" -s "$STUB" --contracts guard
"$MANDA" test "${SRCS[@]}" -s "$STUB"
"$MANDA" build "${SRCS[@]}" -s "$STUB" -o "$ROOT/dist/raisin.dex" --contracts guard

if command -v jadx >/dev/null 2>&1; then
    JADX_TMP="$(mktemp -d "${TMPDIR:-/tmp}/raisin_jadx.XXXXXX")"
    trap 'rm -rf "$JADX_TMP"' EXIT
    jadx -d "$JADX_TMP" --no-res --no-imports "$ROOT/dist/raisin.dex" >/dev/null 2>&1 || true
    if grep -rnE "JADX WARN:|Code decompiled incorrectly" "$JADX_TMP" >/dev/null 2>&1; then
        echo "[FAIL] JADX reported warnings!" >&2
        exit 1
    fi
    echo "[OK] JADX audit passed: 0 warnings"
fi

echo "[DONE] $ROOT/dist/raisin.dex"
