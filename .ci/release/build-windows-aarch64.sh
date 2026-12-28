#!/usr/bin/env bash
#
# Cross-compile a Windows ARM64 release with cargo-xwin (MSVC toolchain).
#
# Usage: .ci/release/build-windows-aarch64.sh <version>
set -euo pipefail

version="${1:?usage: build-windows-aarch64.sh <version>}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

export XWIN_CACHE_DIR="${XWIN_CACHE_DIR:-$root/.xwin-cache}"
export RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=+crt-static"

# Only the CRT/SDK is cached; clear the clang shims cargo-xwin creates so a
# restored cache cannot collide with them.
rm -f "$XWIN_CACHE_DIR/clang" "$XWIN_CACHE_DIR/clang++" "$XWIN_CACHE_DIR/clang-cl"

# zstd's aarch64 NEON intrinsics lower to compiler-rt builtins that cargo-xwin
# does not link for aarch64-windows. Use zstd's scalar paths for the cross
# build; xxhash is disabled for the same reason.
export CFLAGS="${CFLAGS:-} -DZSTD_NO_INTRINSICS -DXXH_VECTOR=0"

# ring's build script forces plain `clang` for aarch64 Windows, but cargo-xwin
# passes MSVC-style `/imsvc` include flags. Translate them so the assembly and
# C sources build with the clang driver.
wrapper_dir="$(mktemp -d)"
trap 'rm -rf "$wrapper_dir"' EXIT

cat > "$wrapper_dir/clang" <<'WRAPPER'
#!/usr/bin/env bash
args=()
while [ "$#" -gt 0 ]; do
    case "$1" in
        /imsvc)
            args+=("-I")
            shift
            ;;
        *)
            args+=("$1")
            shift
            ;;
    esac
done
exec /usr/bin/clang "${args[@]}"
WRAPPER
chmod +x "$wrapper_dir/clang"
export PATH="$wrapper_dir:$PATH"

rustup target add aarch64-pc-windows-msvc

target="aarch64-pc-windows-msvc"
binaries=(
    ignit-cli
    ignit-launcher
    template_minimal_3d
    template_minimal_2d
    template_all_in_one
    template_ui
    ignit_editor_demo
)

excludes=()
for package in "${binaries[@]}"; do
    excludes+=(--exclude "$package")
done

cargo xwin build --release --target "$target" --workspace "${excludes[@]}" -j 4

for package in "${binaries[@]}"; do
    echo "Building $package for $target"
    cargo xwin build --release --target "$target" -p "$package" -j 1
done

bash .ci/release/stage-desktop.sh "$target" "$version"
