#!/usr/bin/env bash
# Веб-движок: wasm → JavaScript (src/generated/engine-web.js). Общий для CI и прогона мастера.
# Нужны: собранный target/wasm32-unknown-unknown/release/dnd_engine_web.wasm и npm install.
set -uo pipefail
mkdir -p src/generated
WASM=target/wasm32-unknown-unknown/release/dnd_engine_web.wasm
ALIGNED=target/dnd_engine_web.aligned.wasm
OUT=src/generated/engine-web.js
FEATURES="--enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
  --enable-mutable-globals --enable-multivalue --enable-reference-types"
# wasm2js не умеет невыровненные записи в память. Обычно хватает его собственной
# оптимизации; если она падает на такой записи — сначала оптимизирует wasm-opt и
# последним проходом выравнивает записи. Берётся первый удавшийся вариант (чем раньше,
# тем меньше файл).
try() {
  echo "== $1"
  if out=$(eval "$2" 2>&1); then
    ls -l "$OUT"
    return 0
  fi
  echo "$out" | grep -m1 -E 'Assertion|Error' || echo "$out" | tail -n 3
  return 1
}
try "wasm2js -O2" "npx --no-install wasm2js $WASM $FEATURES -O2 -o $OUT" \
|| try "wasm-opt -O2 + выравнивание, wasm2js -O2" \
     "npx --no-install wasm-opt $FEATURES -O2 --alignment-lowering $WASM -o $ALIGNED && npx --no-install wasm2js $ALIGNED $FEATURES -O2 -o $OUT" \
|| try "wasm-opt -O2 + выравнивание, wasm2js -O1" \
     "npx --no-install wasm2js $ALIGNED $FEATURES -O1 -o $OUT" \
|| try "wasm-opt -O2 + выравнивание, wasm2js без оптимизации" \
     "npx --no-install wasm2js $ALIGNED $FEATURES -o $OUT" \
|| { echo "::error title=wasm2js::ни один вариант не удался"; exit 1; }
