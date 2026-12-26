#!/usr/bin/env bash
# Runs all the simulated rides and random tests, side by side, with the strict build that stops at every overflow.
# usage: tools/simulate.sh MAP.vpak WORK_DIR [ROUNDS]     tools/test_map.py makes a map; more rounds try more
[ $# -ge 2 ] || { sed -n '/^# usage/s/^# //p' "$0" >&2; exit 2; }
set -e
cd "$(dirname "$0")/.."
MAP=$(realpath "$1")
WORK=$(mkdir -p "$2" && realpath "$2")
export MAP WORK SIM=$PWD/target/strict/sim
# All workers inherit the lock. A second run must not reset a simulated chip still in use.
exec 9<"$WORK"
flock -n 9 || { echo "Simulation already running in $WORK. Use another work directory." >&2; exit 1; }
ROUNDS=${3:-1}
cargo build --locked --profile strict -q -p sim -p mapc
one() { # NAME ARGS...
  local name=$1 log=$WORK/$1.txt from=$SECONDS; shift
  set -- "${@/#@MAP@/$MAP}"  # its name may have spaces
  mkdir -p "$WORK/$name"
  # Some do without a part of the memory all the time.
  case $name in scarce*) export REFUSE=$((${name#scarce-} * 13 + 28)) ;; esac
  # Stay in the caller's process group so stopping the suite also stops its rides.
  if (cd "$WORK/$name" && timeout --foreground 300 "$SIM" "$@") > "$log" 2>&1; then echo "ok   $name ($((SECONDS - from)) s)$(sed -n 's/^not tried: /, not tried: /p' "$log")"
  else echo "BAD  $name: sim $*"; tail -n 30 "$log"; return 1; fi
}
export -f one
{
  for i in $(seq $((12 * ROUNDS))); do echo "monkey-$i monkey @MAP@ --seed $i --steps 30000 --storage store"; done      # somebody who presses everything
  for i in $(seq $((4 * ROUNDS))); do echo "scarce-$i monkey @MAP@ --seed 10$i --steps 30000 --storage store"; done    # the same with too little memory
  for i in $(seq $((6 * ROUNDS))); do echo "damaged-$i fuzz @MAP@ --seed $i --steps 60000 --samples ."; done            # damaged files
  for i in $(seq $((8 * ROUNDS))); do echo "loops-$i loops @MAP@ --seed $i --n 12"; echo "starts-$i starts @MAP@ --seed $i --n 12"; done
  for i in $(seq $((8 * ROUNDS))); do echo "again-$i again --seed $i --n 30"; done                                      # loops from the history
  for i in $(seq $((2 * ROUNDS))); do echo "turns-$i turns @MAP@ --seed $i --n 20 --error 5 --least 90"; done         # turns of recorded tracks
  for i in $(seq $((3 * ROUNDS))); do echo "far-$i far @MAP@ --seed $i --n 30"; echo "back-$i far @MAP@ --seed $i --n 30 --back"; echo "ways-$i ways @MAP@ --seed $i --n 100 --free 2600"; echo "gaps-$i gaps @MAP@ --seed $i --n 40"; echo "shifted-$i shifted @MAP@ --seed $i --n 40"; done
  for w in 130 230 330; do echo "climb-$w climb @MAP@ ride --watts $w"; done
  echo "ride ride @MAP@ pictures --every 60"
  echo "saved rode @MAP@ chip"
  echo "bends bends @MAP@"
  echo "long long 72"                                                                                                # three days and over 1,000 km
  echo "mapmem mapmem @MAP@"
  for i in $(seq $((2 * ROUNDS))); do echo "hard-$i hard @MAP@ --seed $i --n 5"; done                                  # each piece of memory is refused once
} | xargs -P "$(nproc)" -L 1 bash -c 'one "$@"' _ || { echo "something is wrong"; exit 1; }
echo "all well"
