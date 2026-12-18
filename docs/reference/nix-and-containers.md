# Nix and containers

## Nix

The repository's `flake.nix` packages the `ignit` CLI. It provides no dev shell
— install the binary and let Cargo build your project:

```shell
nix shell github:SakulFlee/Ignit#ignit-cli
# or
nix profile install github:SakulFlee/Ignit#ignit-cli
```

On NixOS, build from a shell that provides the engine's system libraries, and
enable `hardware.graphics` for the Vulkan drivers:

```shell
nix-shell -p cargo pkg-config systemd wayland libxkbcommon vulkan-loader mesa alsa-lib \
  --run 'ignit build'
```

Android builds need a container or `programs.nix-ld`, because the CLI-managed
SDK and JDK are generic Linux builds.

## Container

The `Containerfile` packages the `ignit` CLI with the desktop build
dependencies generated projects need. Release workflows publish the image to
two registries:

```shell
docker pull registry.gitlab.com/ignit-gfx/ignit/ignit-cli:latest
docker pull ghcr.io/sakulflee/ignit-cli:latest
```

Images are tagged with the release version (for example `1.6.3`) and `latest`.
The examples below use the GitLab image; substitute the GitHub image if you
prefer:

```shell
docker run --rm -it -v "$PWD:/workspace" \
  registry.gitlab.com/ignit-gfx/ignit/ignit-cli:latest \
  init my-game --template all-in-one
docker run --rm -it -v "$PWD/my-game:/workspace" \
  registry.gitlab.com/ignit-gfx/ignit/ignit-cli:latest build
```

To build the image locally, use `docker build -f Containerfile -t ignit-cli .`
or `podman build -t ignit-cli .`, then pass `ignit-cli` instead of the registry
image.

The image runs as root, so files it creates in a bind mount are owned by root.
Pass your host UID/GID to keep ownership:

```shell
docker run --rm -it \
  --user "$(id -u):$(id -g)" \
  -e HOME=/tmp \
  -v "$PWD:/workspace" \
  ignit-cli build
```

`ignit run` needs access to the host display and GPU. For Wayland, pass through
`XDG_RUNTIME_DIR` and the Wayland socket, and add `--device /dev/dri`. Android
builds download the SDK and JDK into the container; mount a volume over
`/root/.cache/Ignit` (or `$HOME/.cache/Ignit` with `--user`) to keep them
between runs.
