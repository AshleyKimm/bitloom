#!/bin/sh
# Builds the tests once, then runs every suite at the same time.
cd "$(dirname "$0")/.." || exit 1
mkdir -p target/logs
cargo test --no-run >target/logs/build.log 2>&1 || { grep -E "^error" -A9 target/logs/build.log | head -60; exit 1; }
grep -E "^warning" -A9 target/logs/build.log
for t in tests/*.rs; do
  n=$(basename "$t" .rs)
  (cargo test --test "$n" -- --show-output >"target/logs/$n.log" 2>&1; echo $? >"target/logs/$n.code") &
done
wait
bad=0
cargo test --lib >target/logs/lib.log 2>&1 || { bad=1; tail -30 target/logs/lib.log; }
grep "^test result" target/logs/lib.log | sed "s/^/lib: /"
for t in tests/*.rs; do
  n=$(basename "$t" .rs)
  grep "^test result" "target/logs/$n.log" | sed "s/^/$n: /"
  if [ "$(cat "target/logs/$n.code")" != 0 ]; then
    bad=1
    grep -A8 -E "panicked|^error" "target/logs/$n.log" | cut -c1-700 | head -60
  fi
done
exit $bad
