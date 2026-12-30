#!/bin/sh
# Builds the tests once, then runs every suite at the same time.
cd "$(dirname "$0")/.." || exit 1
cargo test --no-run 2>&1 | grep -E "^(error|warning)" -A9
mkdir -p target/logs
for t in tests/*.rs; do
  n=$(basename "$t" .rs)
  (cargo test --test "$n" >"target/logs/$n.log" 2>&1; echo $? >"target/logs/$n.code") &
done
wait
bad=0
for t in tests/*.rs; do
  n=$(basename "$t" .rs)
  grep "^test result" "target/logs/$n.log" | sed "s/^/$n: /"
  if [ "$(cat "target/logs/$n.code")" != 0 ]; then
    bad=1
    grep -A8 -E "panicked|^error" "target/logs/$n.log" | cut -c1-700 | head -60
  fi
done
exit $bad
