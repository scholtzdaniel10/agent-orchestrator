#!/usr/bin/env bash
# Rattle toolchain smoke test. Good programs must verify, sabotaged ones must be refused.
# Usage: smoke.sh [TOOLCHAIN_DIR] [REPEATS]
set -eu
T=${1:-$HOME/rattlr/toolchain/rattle-x86_64-linux}
REPEATS=${2:-3}
W=$(mktemp -d)
trap 'rm -rf "$W"' EXIT
LOGS=$HOME/rattlr/logs/$(date +%Y%m%dT%H%M%S)
mkdir -p "$LOGS"
FAILED=0

# check NAME WANTED_BUILD(ok|refused) WANTED_RUN_EXIT CRATE [TEXT_THE_LOG_MUST_CONTAIN]
check() {
  local name=$1 want=$2 want_run=$3 crate=$4 reason=${5:-} out=$W/exe cache run=- got=refused result=PASS stats
  rm -f "$out"
  cache=$(mktemp -d "$W/cache.XXXX")   # fresh proof cache every time
  stats=$(XDG_CACHE_HOME=$cache python3 -I - "$LOGS/$name.log" "$T/bin/rattle-run" --proved --build-only -o "$out" "$crate" <<'PY'
import resource, subprocess, sys, time
start = time.time()
with open(sys.argv[1], "w") as log:
    code = subprocess.call(sys.argv[2:], stdout=log, stderr=subprocess.STDOUT)
peak = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss / 1048576
print(f"{code} {time.time() - start:.1f}s {peak:.2f}GiB")
PY
)
  if [ "${stats%% *}" = 0 ] && [ -x "$out" ]; then
    got=ok; run=0; timeout 10 "$out" >> "$LOGS/$name.log" 2>&1 || run=$?
  fi
  if [ "$got" != "$want" ] || { [ "$want" = ok ] && [ "$run" != "$want_run" ]; }; then result=FAIL; FAILED=1; fi
  grep -qiE -- "$reason" "$LOGS/$name.log" || { result=FAIL; FAILED=1; }
  echo "$result $name build=$got run_exit=$run build_exit/time/peak=$stats"
  rm -rf "$cache"
}

# sabotage NAME SED_EXPRESSION FILE: copy width, change it, insist that the change landed
sabotage() {
  cp -r "$T/examples/width" "$W/$1"
  sed -i "$2" "$W/$1/$3"
  ! cmp -s "$T/examples/width/$3" "$W/$1/$3" || { echo "FAIL $1: the edit did not apply"; exit 1; }
}

echo "compiler $(sha256sum "$T/bin/rattle" | cut -d' ' -f1)  upstream $(cat "$T/UPSTREAM_COMMIT")"
for i in $(seq "$REPEATS"); do
  check "hello-$i" ok 0 "$T/examples/hello.rt"
  check "width-$i" ok 6 "$T/examples/width"
done
sabotage wrong_contract 's/result ≡ a + b }/result ≡ a + b + 1 }/' src/main.rt
sabotage wrong_code 's/^    a + b$/    a/' src/main.rt
sabotage no_requires '/requires { a + b </d' src/main.rt
for name in wrong_contract wrong_code no_requires; do check "$name" refused - "$W/$name" "goals that its tactic doesn't prove"; done

# by_hand NAME [AXIOM_LINE] PROOF: the same crate with a handwritten proof of add's contract
by_hand() {
  cp -r "$T/examples/width" "$W/$1"
  { echo 'from RattleGenerated.Prelude use ThisTarget'
    echo 'mod proofs ⦃this_target : ThisTarget⦄ where'
    echo 'pub from Rattle.core.specs.Lemmas.Auto use auto as default_tactic'
    echo "from Rattle.$1.crate.needs use add-returns-goal"
    printf '%s\n' "${@:2}"; } > "$W/$1/proofs/Lib.antt"
}
sig='pub add-returns {𝓁} : add-returns-goal {𝓁}'
by_hand real_proof "$sig" 'add-returns known = grind_qf'
by_hand hole "$sig" 'add-returns known = ?'
by_hand own_axiom 'axiom cheat {𝓁} : add-returns-goal {𝓁}' "$sig" 'add-returns = cheat'
check real_proof ok 6 "$W/real_proof"
check hole refused - "$W/hole" 'this hole needs'
check own_axiom refused - "$W/own_axiom" 'rests on the axiom'

# Known limit, not a bug: contracts only speak about calls that return. A function that never
# returns "meets" a false contract unless the crate is #![total].
mkdir -p "$W/endless/src" "$W/endless_total/src"
cat > "$W/endless/src/main.rt" <<'E'
fn add(a: usize, b: usize) -> usize
    ensures { result ≡ a + b + 1 }
{
    loop {}
}

fn main() -> u8 {
    if add(1, 2) > 0 { 6 } else { 0 }
}
E
{ echo '#![total]'; cat "$W/endless/src/main.rt"; } > "$W/endless_total/src/main.rt"
check endless ok 124 "$W/endless"
check endless_total refused - "$W/endless_total"
echo "logs $LOGS"
exit $FAILED
