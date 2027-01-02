#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CARGO_TARGET_ROOT="${CARGO_TARGET_DIR:-$ROOT/target}"
CLI="$CARGO_TARGET_ROOT/debug/ignit"
TEMPLATE_TARGET_DIR="$CARGO_TARGET_ROOT/template-check"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/ignit-templates.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT


required_example_assets=(
    "Examples/minimal-3d/Assets/Scenes/minimal_3d.ron"
    "Examples/minimal-2d/Assets/Scenes/minimal_2d.ron"
    "Examples/all-in-one/Assets/Models/DamagedHelmet.glb"
    "Examples/all-in-one/Assets/Models/Fox-Survey.glb"
    "Examples/all-in-one/Assets/Models/Fox-Walk.glb"
    "Examples/all-in-one/Assets/Models/Fox-Run.glb"
    "Examples/all-in-one/Assets/Models/CREDITS.md"
    "Examples/all-in-one/Assets/Scenes/procgeo_demo.ron"
    "Examples/all-in-one/Assets/Scenes/physics_2d.ron"
    "Examples/all-in-one/Assets/Textures/ignit-bc1.dds"
    "Examples/all-in-one/Assets/Textures/marble_albedo.png"
    "Examples/all-in-one/Assets/Textures/marble_roughness.png"
    "Examples/all-in-one/Assets/Audio/room_ambience.wav"
    "Examples/all-in-one/Assets/Audio/room_enter.wav"
    "Examples/all-in-one/Assets/Audio/hrtf_ping.wav"
    "Examples/all-in-one/Assets/Audio/CREDITS.md"
)

for asset in "${required_example_assets[@]}"; do
    if [[ ! -f "$ROOT/$asset" ]]; then
        echo "Missing example asset: $asset" >&2
        exit 1
    fi
done

# The publishable CLI crate carries copies of the example template sources.
# Keep them byte-for-byte identical to the canonical workspace examples.
vendored_templates=(
    "Examples/minimal-3d/src/lib.rs:Crates/cli/src/template/app/minimal-3d.rs"
    "Examples/minimal-2d/src/lib.rs:Crates/cli/src/template/app/minimal-2d.rs"
    "Examples/minimal-3d/Assets/Scenes/minimal_3d.ron:Crates/cli/src/template/app/minimal_3d.ron"
    "Examples/minimal-2d/Assets/Scenes/minimal_2d.ron:Crates/cli/src/template/app/minimal_2d.ron"
    "Examples/all-in-one/src/lib.rs:Crates/cli/src/template/app/all-in-one.rs"
    "Examples/all-in-one/src/custom_shader.wgsl:Crates/cli/src/template/app/all-in-one-custom-shader.wgsl"
    "Examples/all-in-one/Assets/Scenes/procgeo_demo.ron:Crates/cli/src/template/app/procgeo_demo.ron"
    "Examples/all-in-one/Assets/Scenes/physics_2d.ron:Crates/cli/src/template/app/physics_2d.ron"
    "Examples/all-in-one/Assets/Models/DamagedHelmet.glb:Crates/cli/src/template/app/DamagedHelmet.glb"
    "Examples/all-in-one/Assets/Models/Fox-Survey.glb:Crates/cli/src/template/app/Fox-Survey.glb"
    "Examples/all-in-one/Assets/Models/Fox-Walk.glb:Crates/cli/src/template/app/Fox-Walk.glb"
    "Examples/all-in-one/Assets/Models/Fox-Run.glb:Crates/cli/src/template/app/Fox-Run.glb"
    "Examples/all-in-one/Assets/Models/CREDITS.md:Crates/cli/src/template/app/CREDITS.md"
    "Examples/all-in-one/Assets/Textures/ignit-bc1.dds:Crates/cli/src/template/app/ignit-bc1.dds"
    "Examples/all-in-one/Assets/Textures/marble_albedo.png:Crates/cli/src/template/app/marble_albedo.png"
    "Examples/all-in-one/Assets/Textures/marble_roughness.png:Crates/cli/src/template/app/marble_roughness.png"
    "Examples/all-in-one/Assets/Audio/room_ambience.wav:Crates/cli/src/template/app/room_ambience.wav"
    "Examples/all-in-one/Assets/Audio/room_enter.wav:Crates/cli/src/template/app/room_enter.wav"
    "Examples/all-in-one/Assets/Audio/hrtf_ping.wav:Crates/cli/src/template/app/hrtf_ping.wav"
    "Examples/all-in-one/Assets/Audio/CREDITS.md:Crates/cli/src/template/app/audio-CREDITS.md"
)

for pair in "${vendored_templates[@]}"; do
    source="${pair%%:*}"
    copy="${pair##*:}"

    if ! cmp -s "$ROOT/$source" "$ROOT/$copy"; then
        echo "Vendored template is out of date: $copy" >&2
        echo "Copy it from $source" >&2
        exit 1
    fi
done

echo "Building the ignit CLI..."
cargo build --manifest-path "$ROOT/Cargo.toml" -p ignit-cli

for template in minimal-3d all-in-one minimal-2d; do
    project="$TMP/$template"

    echo "Checking template '$template'..."
    "$CLI" init "template-check-$template" \
        --yes \
        --template "$template" \
        --project-path "$project" \
        --engine-path "$ROOT"

    for file in \
        Cargo.toml \
        Ignit.toml \
        src/lib.rs \
        src/main.rs \
        Assets/.gitkeep \
        Assets/Sources/.gitkeep \
        Assets/Models/.gitkeep; do
        if [[ ! -e "$project/$file" ]]; then
            echo "Missing generated file: $project/$file" >&2
            exit 1
        fi
    done

    if ! grep -q '^\[assets\]' "$project/Ignit.toml"; then
        echo "Generated Ignit.toml is missing the [assets] section" >&2
        exit 1
    fi

    case "$template" in
        minimal-3d)
            scene_file="Assets/Scenes/minimal_3d.ron"
            ;;
        minimal-2d)
            scene_file="Assets/Scenes/minimal_2d.ron"
            ;;
        *)
            scene_file=""
            ;;
    esac
    if [[ -n "$scene_file" && ! -s "$project/$scene_file" ]]; then
        echo "Missing generated template scene: $project/$scene_file" >&2
        exit 1
    fi

    if [[ "$template" == "all-in-one" ]]; then
        for file in \
            src/custom_shader.wgsl \
            Assets/Scenes/procgeo_demo.ron \
            Assets/Scenes/physics_2d.ron \
            Assets/Models/DamagedHelmet.glb \
            Assets/Models/Fox-Survey.glb \
            Assets/Models/Fox-Walk.glb \
            Assets/Models/Fox-Run.glb \
            Assets/Models/CREDITS.md \
            Assets/Textures/ignit-bc1.dds \
            Assets/Textures/marble_albedo.png \
            Assets/Textures/marble_roughness.png \
            Assets/Audio/room_ambience.wav \
            Assets/Audio/room_enter.wav \
            Assets/Audio/hrtf_ping.wav \
            Assets/Audio/CREDITS.md; do
            if [[ ! -s "$project/$file" ]]; then
                echo "Missing generated all-in-one asset: $project/$file" >&2
                exit 1
            fi
        done
    fi

    if grep -Rq "{{PROJECT_NAME}}" "$project/src"; then
        echo "Unreplaced {{PROJECT_NAME}} placeholder in $project/src" >&2
        exit 1
    fi

    # Reuse the workspace lockfile so dependency resolution does not drift
    # between the engine and the generated project.
    cp "$ROOT/Cargo.lock" "$project/Cargo.lock"

    (
        cd "$project"
        # Template builds are compile checks only; drop debug info and LTO and
        # keep parallelism modest so the shared runner stays within memory.
        CARGO_PROFILE_DEV_DEBUG=0 \
        CARGO_PROFILE_DEV_LTO=false \
        CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" \
        CARGO_TARGET_DIR="$TEMPLATE_TARGET_DIR" cargo check
    )
done

echo "All templates generated and checked successfully."
