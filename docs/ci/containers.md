# Containers

The published `ignit-cli` container is an alternative to installing the CLI
locally. It includes the build dependencies that generated desktop projects
need, so you only need a working container runtime (Docker or Podman).

## Use the CLI container

```shell
docker pull registry.gitlab.com/ignit-gfx/ignit/ignit-cli:latest
# or the GitHub registry mirror:
docker pull ghcr.io/sakulflee/ignit-cli:latest
```

Images are tagged with the release version (for example `1.9.0`) and `latest`.
The examples below use the GitLab image; substitute the GitHub image if you
prefer:

```shell
docker run --rm -it -v "$PWD:/workspace" \
  registry.gitlab.com/ignit-gfx/ignit/ignit-cli:latest \
  init my-game --template all-in-one
docker run --rm -it -v "$PWD/my-game:/workspace" \
  registry.gitlab.com/ignit-gfx/ignit/ignit-cli:latest \
  build
```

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

## Build the image locally

To build the image locally, use `docker build -f Containerfile -t ignit-cli .`
or `podman build -t ignit-cli .`, then pass `ignit-cli` instead of the registry
image in the commands above.

## Distrobox

For a persistent shell environment integrated with the host home directory,
display, audio, and GPU, use the repository `distrobox.ini` manifest instead of
running one-off containers. See [Distrobox](distrobox.md).
