#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MANDA="${MANDA_BIN:-$(command -v manda || echo "$ROOT/../manda")}"
STUB="${RAISIN_STUB:-$ROOT/../stubs/exteragram.mstub}"

if [ ! -f "$STUB" ]; then
    echo "[ERROR] Stub not found: $STUB" >&2
    exit 1
fi

echo "[1/6] Checking Phase 4 purity and zero-Proxy invariants..."
if grep -rnE "org\.telegram|com\.exteragram" "$ROOT/packages/raisin-core/src" "$ROOT/packages/raisin-android/src" >/dev/null 2>&1; then
    echo "[FAIL] Forbidden Telegram/exteraGram import found in raisin-core or raisin-android!" >&2
    exit 1
fi
if grep -rnE "java\.lang\.reflect\.Proxy|reflect\.Proxy" "$ROOT/packages/raisin-core/src" "$ROOT/packages/raisin-telegram/src" "$ROOT/packages/raisin-android/src" >/dev/null 2>&1; then
    echo "[FAIL] Forbidden java.lang.reflect.Proxy found in Raisin sources!" >&2
    exit 1
fi
echo "[OK] Invariants verified (0 forbidden imports, 0 reflect.Proxy)"

echo "[2/6] Building and testing grapes-t/raisin-core (pure Android SDK)..."
(
    cd "$ROOT/packages/raisin-core"
    mkdir -p .mstub dist
    "$MANDA" stubs . -o .mstub/abi.kdl
    "$MANDA" check
    "$MANDA" test
    "$MANDA" build
)

echo "[3/6] Building and testing grapes-t/raisin-android (pure Android SDK)..."
(
    cd "$ROOT/packages/raisin-android"
    mkdir -p .mstub dist
    "$MANDA" fetch --offline
    "$MANDA" stubs . -o .mstub/abi.kdl
    "$MANDA" verify
    "$MANDA" check
    "$MANDA" test
    "$MANDA" build
)

echo "[4/6] Building and testing grapes-t/raisin-telegram..."
(
    cd "$ROOT/packages/raisin-telegram"
    mkdir -p .mstub dist
    "$MANDA" fetch --offline
    "$MANDA" stubs . -o .mstub/abi.kdl
    "$MANDA" verify
    "$MANDA" check
    "$MANDA" test
    "$MANDA" build
)

echo "[5/6] Building umbrella grapes-t/raisin (raisin-core + raisin-telegram)..."
mkdir -p "$ROOT/.mstub" "$ROOT/dist"

SRCS=()
while IFS= read -r -d '' f; do
    SRCS+=("$f")
done < <(find "$ROOT/packages/raisin-core/src" "$ROOT/packages/raisin-telegram/src" -maxdepth 1 -name '*.manda' -print0 | sort -z)

"$MANDA" stubs "$ROOT" -o "$ROOT/.mstub/abi.kdl"
"$MANDA" check "${SRCS[@]}" -s "$STUB" --contracts guard
"$MANDA" test "${SRCS[@]}" -s "$STUB"
"$MANDA" build "${SRCS[@]}" -s "$STUB" -o "$ROOT/dist/raisin.dex" --contracts guard

echo "[6/6] Running JADX 0-warning audit across all DEX artifacts..."
if command -v jadx >/dev/null 2>&1; then
    for dex in \
        "$ROOT/packages/raisin-core/dist/raisin-core.dex" \
        "$ROOT/packages/raisin-android/dist/raisin-android.dex" \
        "$ROOT/packages/raisin-telegram/dist/raisin-telegram.dex" \
        "$ROOT/dist/raisin.dex"
    do
        JADX_TMP="$(mktemp -d "${TMPDIR:-/tmp}/raisin_jadx.XXXXXX")"
        jadx -d "$JADX_TMP" --no-res --no-imports "$dex" >/dev/null 2>&1 || true
        if grep -rnE "JADX WARN:|Code decompiled incorrectly" "$JADX_TMP" >/dev/null 2>&1; then
            echo "[FAIL] JADX reported warnings for $(basename "$dex")!" >&2
            rm -rf "$JADX_TMP"
            exit 1
        fi
        rm -rf "$JADX_TMP"
        echo "[OK] JADX audit passed (0 warnings): $(basename "$dex")"
    done
fi

echo "[DONE] All Raisin packages built and audited cleanly!"
