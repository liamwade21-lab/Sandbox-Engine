# Sourced by the test and benchmark scripts. Resolve from this file even when
# the caller is outside the checkout or a script later changes directories.
REPO="$(CDPATH= cd -- "$(dirname -- "$BASH_SOURCE")/../.." && pwd -P)" || return 1
if [[ ! -f "$REPO/crates/se_engine/Cargo.toml" ]]; then
    echo "Sandbox Engine project missing at $REPO" >&2
    return 1
fi

# Optional local Python for the image comparisons. Keep it private to these scripts.
if [[ -x "$REPO/.optimize/scratch/python/Scripts/python.exe" && "$PATH" != "$REPO/.optimize/scratch/python/Scripts:"* ]]; then
    export PATH="$REPO/.optimize/scratch/python/Scripts:$PATH"
fi

# Some benchmarks prefer the optional agent build. A fresh build only has release.
BENCH_BIN="$REPO/target/agent/spaceengine-rs.exe"
if [[ ! -f "$BENCH_BIN" ]]; then
    BENCH_BIN="$REPO/target/release/spaceengine-rs.exe"
fi
