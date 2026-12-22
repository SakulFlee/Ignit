# Nix and NixOS

The repository's `flake.nix` packages the `ignit` CLI. It provides no dev shell
— install the binary and let Cargo build your project:

```shell
nix shell github:SakulFlee/Ignit#ignit-cli
# or
nix profile install github:SakulFlee/Ignit#ignit-cli
```

## Building projects on NixOS

On NixOS, build from a shell that provides the engine's system libraries, and
enable `hardware.graphics` for the Vulkan drivers:

```shell
nix-shell -p cargo pkg-config systemd wayland libxkbcommon vulkan-loader mesa alsa-lib \
  --run 'ignit build'
```

Android builds need a container or `programs.nix-ld`, because the CLI-managed
SDK and JDK are generic Linux builds.

## Containers as an alternative

The published CLI container works on NixOS too and avoids managing the system
libraries in a shell. See [Containers](containers.md) for the image and commands.
For a persistent shell environment, see [Distrobox](distrobox.md).
