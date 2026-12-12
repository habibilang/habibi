#!/usr/bin/env bash
# Differential test: build every example for a target, run it through an emulator (or natively
# on a matching runner), and compare stdout and exit code with the host build.
#
#   scripts/cross-check.sh <os> <cpu> [runner...]
#   scripts/cross-check.sh linux arm64 qemu-aarch64 -L /usr/aarch64-linux-gnu
#   scripts/cross-check.sh windows amd64 wine
#   scripts/cross-check.sh macosx arm64            # on a macOS arm64 runner: runs natively
set -u
os=$1 cpu=$2
shift 2
runner=(${@+"$@"})
habibi=${HABIBI:-target/release/habibi}
out=$(mktemp -d)
export HABIBI_SEED=cross HABIBI_ZAKAT=1 WINEDEBUG=-all
fail=0 ran=0
for src in examples/hello.habibi examples/souq.habibi examples/checkout.habibi examples/cycle.habibi \
           examples/haggle.habibi examples/demos/*.habibi; do
  name=$(basename "$src" .habibi)
  case $name in 20_welcome_server) continue ;; esac   # needs a client
  ext=""; [ "$os" = windows ] && ext=".exe"
  "$habibi" build "$src" -o "$out/$name.host" >/dev/null 2>&1 || { echo "host build failed: $name"; fail=1; continue; }
  "$habibi" build "$src" --os "$os" --cpu "$cpu" -o "$out/$name$ext" >"$out/$name.log" 2>&1 || {
    echo "FAIL build $name for $os/$cpu"; tail -3 "$out/$name.log"; fail=1; continue; }
  "$out/$name.host" </dev/null >"$out/$name.want" 2>"$out/$name.want.err"; want=$?
  ${runner[@]+"${runner[@]}"} "$out/$name$ext" </dev/null >"$out/$name.got" 2>"$out/$name.got.err"; got=$?
  tr -d '\r' <"$out/$name.got" >"$out/$name.got.clean"
  ran=$((ran + 1))
  if [ "$want" != "$got" ] || ! cmp -s "$out/$name.want" "$out/$name.got.clean"; then
    echo "FAIL $name: exit $want vs $got"; diff "$out/$name.want" "$out/$name.got.clean" | head -5
    echo "  stderr: $(head -c 400 "$out/$name.got.err")"; fail=1
  fi
done
echo "$ran programs compared for $os/$cpu"
exit $fail
