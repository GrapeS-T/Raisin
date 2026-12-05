#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MANDA="${MANDA_BIN:-$(command -v manda || echo "$ROOT/../../../manda")}"

GEN="${RAISIN_GEN:-$(command -v raisin-gen || echo "$ROOT/../../tools/raisin-gen/target/release/raisin-gen")}"

cd "$ROOT"
mkdir -p ExteraWeather/res/dex builds

"$GEN" --config raisin.kdl
"$MANDA" verify
"$MANDA" test manda_src/weather_models.manda
"$MANDA" check
"$MANDA" build

OUT="$ROOT/builds/ExteraWeather-1.0.0.elyx"
rm -f "$OUT"
zip -q -r -n .mp4 "$OUT" refmap.yml ExteraWeather -x "*/__pycache__/*" "*.pyc"

echo "[DONE] $OUT ($(wc -c < "$OUT") bytes)"
