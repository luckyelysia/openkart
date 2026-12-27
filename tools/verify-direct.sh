#!/usr/bin/env bash
# Isolated Linux acceptance job. Supply a locally licensed pack on the runner.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# == 0 ]]; then
    python3 -c 'if not __debug__: raise SystemExit("Direct verification requires Python assertions. Disable -O and PYTHONOPTIMIZE.")'
fi
: "${OPENKART_TEST_P3563_DATA:?Set OPENKART_TEST_P3563_DATA to the Data directory}"
test -r "$OPENKART_TEST_P3563_DATA/aaa.pk"
export OPENKART_GHOST_DIR
OPENKART_GHOST_DIR=$(mktemp -d)
trap 'rm -rf "$OPENKART_GHOST_DIR"' EXIT
git rev-parse HEAD
rustc -V
uname -sm

# The Linux RSS high-water mark includes every earlier test in a process.
# Use fresh processes and keep the lowest contiguous tier across all runs.
verify_capacity() {
    local trial course test_name rooms minimum required="${OPENKART_MIN_ROOMS:-1}"
    local log="$OPENKART_GHOST_DIR/capacity.log" failed=0
    if [[ ! $required =~ ^(0|[1-9][0-9]?)$ ]] || (( required > 32 )); then
        echo "OPENKART_MIN_ROOMS must be between 0 and 32" >&2
        return 2
    fi
    for course in static dynamic; do
        test_name=m5_capacity
        if [[ $course == dynamic ]]; then
            test_name=m5_dynamic_capacity
        fi
        minimum=0
        for trial in 1 2 3; do
            echo "Capacity on $course course, trial $trial of 3"
            # Enforce the requested minimum after all six measurements.
            env -u OPENKART_MIN_ROOMS cargo test --locked --release -p openkart-direct --lib -- \
                --exact "room::soak::$test_name" --ignored --test-threads=1 --nocapture | tee "$log"
            rooms=$(sed -n 's/^CAP accepted_rooms=\([0-9]*\) .*/\1/p' "$log")
            [[ "$rooms" =~ ^[0-9]+$ ]] || { echo "Missing capacity result" >&2; return 1; }
            if (( trial == 1 || rooms < minimum )); then
                minimum=$rooms
            fi
        done
        echo "CAP course=$course trials=3 minimum_rooms=$minimum required_rooms=$required"
        if (( minimum < required )); then
            echo "$course capacity below target" >&2
            failed=1
        fi
    done
    return "$failed"
}

if [[ $# == 1 && $1 == --capacity ]]; then
    verify_capacity
    exit 0
elif [[ $# != 0 ]]; then
    echo "Usage: $0 [--capacity]" >&2
    exit 2
fi

# libtest succeeds on zero matches and combines filters with OR. Check each
# against its own package's test names, excluding benchmarks and summaries.
names="$OPENKART_GHOST_DIR/tests"
list_tests() {
    cargo test --locked --release "$@" --list | sed -En 's/^([^[:space:]]+): test$/\1/p' > "$names"
    if [[ ! -s $names ]]; then
        echo "No Direct acceptance tests found for $*" >&2
        return 1
    fi
}

require_filters() {
    local package=$1 match=$2 filter
    shift 2
    for filter in "$@"; do
        if ! grep "$match" -- "$filter" "$names"; then
            echo "Missing Direct acceptance test for $package filter $filter" >&2
            return 1
        fi
    done
}

python3 -B crates/direct/tests/test_examples.py
cargo build --locked --release -p openkart-direct --bins
pack=(-p openkart-rl --test pack -- --ignored)
list_tests "${pack[@]}"
cargo test --locked --release "${pack[@]}" --test-threads=1

direct=(room::m6:: room::display:: room::record:: room::native:: room::soak::room_deadlines
        m5_wal_restart room::tests::spectator_never_inherits_a_driver_input_stream
        room::tests::m5_spectator_cannot_drive m5_room_isolation m5_100_races)
host=(world_session:: host::session::inputs:: performance_build_completes)
cargo test --locked --release -p openkart-direct -p openkart-race-host --lib --no-run
list_tests -p openkart-direct --lib -- --include-ignored
require_filters openkart-direct -Fq "${direct[@]}"
list_tests -p openkart-race-host --lib -- --include-ignored
require_filters openkart-race-host -Fq "${host[@]}"
cargo test --locked --release -p openkart-direct -p openkart-race-host --lib -- \
    "${direct[@]}" "${host[@]}" --include-ignored --test-threads=1 --nocapture
# Only the desktop build resolves display media. Keep the room tests headless.
desktop=(-p openkart-race-host --features desktop --lib -- --ignored --exact)
exact=(world_session::authority::m2_authority::display_resolves_course_markers_before_comparing_layout
       world_session::m2_checkpoint::direct_results_keep_each_drivers_fastest_completed_lap)
list_tests "${desktop[@]}" "${exact[@]}"
require_filters openkart-race-host -Fxq "${exact[@]}"
cargo test --locked --release "${desktop[@]}" "${exact[@]}" --test-threads=1 --nocapture
for rtt in 50 100 200; do
    for loss in 0 5; do
        python3 crates/direct/tests/desktop.py "$rtt" "$loss"
    done
done
python3 crates/direct/tests/process.py 2 --release --m6 --check-deadlines
python3 crates/direct/tests/process.py 8 --release --m6 --check-deadlines
python3 crates/direct/tests/impaired.py
verify_capacity
