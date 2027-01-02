#!/usr/bin/env bash
#
# Stage one desktop target for release packaging.
#
# Usage: .ci/release/stage-desktop.sh <rust-target> <version>
#
# Produces dist/<rust-target>/ with the CLI, launcher, every example binary, the
# all-in-one assets, and the license files. archive.sh turns this into the
# downloadable archives.
set -euo pipefail

target="${1:?usage: stage-desktop.sh <target> <version>}"
version="${2:?usage: stage-desktop.sh <target> <version>}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
out="$root/dist/$target"

rm -rf "$out"
mkdir -p "$out"

for manifest in "$root"/Examples/*/Cargo.toml; do
    package="$(sed -n 's/^name = "\(.*\)"/\1/p' "$manifest" | head -n1)"

    if [ -z "$package" ]; then
        echo "Could not read the package name from $manifest" >&2
        exit 1
    fi

    mkdir -p "$out/$package"

    binary="$root/target/$target/release/$package"
    if [ -f "$binary.exe" ]; then
        binary="$binary.exe"
    fi

    if [ ! -f "$binary" ]; then
        echo "Missing binary: $binary" >&2
        exit 1
    fi

    cp "$binary" "$out/$package/"
done

mkdir -p "$out/template_all_in_one/Assets/Scenes"
mkdir -p "$out/template_all_in_one/Assets/Models"
cp "$root/Examples/all-in-one/Assets/Scenes/procgeo_demo.ron" \
    "$out/template_all_in_one/Assets/Scenes/"
cp "$root/Examples/all-in-one/Assets/Scenes/physics_2d.ron" \
    "$out/template_all_in_one/Assets/Scenes/"
cp "$root/Examples/all-in-one/Assets/Models/DamagedHelmet.glb" \
    "$out/template_all_in_one/Assets/Models/"

mkdir -p "$out/template_minimal_3d/Assets/Scenes"
cp "$root/Examples/minimal-3d/Assets/Scenes/minimal_3d.ron" \
    "$out/template_minimal_3d/Assets/Scenes/"

mkdir -p "$out/template_minimal_2d/Assets/Scenes"
cp "$root/Examples/minimal-2d/Assets/Scenes/minimal_2d.ron" \
    "$out/template_minimal_2d/Assets/Scenes/"

cli="$root/target/$target/release/ignit"
if [ -f "$cli.exe" ]; then
    cli="$cli.exe"
fi

if [ ! -f "$cli" ]; then
    echo "Missing CLI binary: $cli" >&2
    exit 1
fi

cp "$cli" "$out/ignit-cli"

launcher="$root/target/$target/release/ignit-launcher"
if [ -f "$launcher.exe" ]; then
    launcher="$launcher.exe"
fi

if [ ! -f "$launcher" ]; then
    echo "Missing launcher binary: $launcher" >&2
    exit 1
fi

cp "$launcher" "$out/ignit-launcher"
cp "$root/LICENSE" "$out/LICENSE"
cp "$root/Crates/text/assets/Inter-OFL.txt" "$out/Inter-OFL.txt"

{
    printf 'Ignit examples %s (%s).\n\n' "$version" "$target"
    printf 'Each example lives in its own directory. Run it from that directory:\n'
    printf '  cd template_minimal_3d\n'
    printf '  ./template_minimal_3d\n'
    printf '  cd template_ui\n'
    printf '  ./template_ui\n\n'
    printf 'The scene-based templates need their Assets/ directory next to the executable.\n\n'
    printf 'On Windows, use the .exe files.\n'
} > "$out/README.txt"
