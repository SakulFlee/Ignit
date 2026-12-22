# Distrobox

[Distrobox](https://distrobox.it/) creates a mutable Linux environment on top of
Podman or Docker that is tightly integrated with the host. It shares your home
directory, display, audio, and GPU, and creates a user matching your host UID
and GID. It is intended as a development environment, not as a sandbox.

The repository includes a `distrobox.ini` manifest based on the published
`ignit-cli` image. It provides the CLI, the pinned Rust toolchain, and the
desktop build and runtime dependencies without installing them on the host.

## Prerequisites

- Linux with Distrobox installed and a working rootless Podman or Docker
  setup.
- An x86_64 host. The published `ignit-cli` image is currently built for
  `linux/amd64`.

## Quick start

From the repository root, where `distrobox.ini` is picked up automatically:

```shell
distrobox assemble create
distrobox enter ignit
```

The container shares `$HOME`, so a checkout under your home directory is
available at the same path inside the container. Run the examples from there:

```shell
cargo run -p template_minimal_3d
cargo run -p template_all_in_one
```

Distrobox starts a login shell inside the container. On bash hosts,
`/etc/profile` resets `PATH`, which would otherwise drop the image's
`/usr/local/cargo/bin`. The manifest's `init_hooks` entry symlinks the Rust
toolchain into `/usr/local/bin`, so `cargo` and `rustup` stay available in all
shells.

If the checkout is outside `$HOME`, add a bind mount at the same path to
`distrobox.ini` before creating the container, then recreate it:

```ini
[ignit]
image=registry.gitlab.com/ignit-gfx/ignit/ignit-cli:latest
volume="/path/to/Ignit:/path/to/Ignit"
```

You can also create and run a generated project inside the container:

```shell
ignit init my-game --template all-in-one
cd my-game
ignit run
```

Projects and caches created under `$HOME` persist on the host. The container
itself is mutable and persistent until it is removed or replaced.

## Graphics, audio, and Blender

Distrobox forwards the host display sockets and audio devices. Intel and AMD
GPUs are available through `/dev/dri` and the Mesa drivers in the image;
software Vulkan (`llvmpipe`) is also included.

NVIDIA driver integration is enabled by default (`nvidia=true`) and is a
no-op on hosts without NVIDIA drivers. Set `nvidia=false` in `distrobox.ini`
to skip it, then recreate the container for the change to take effect.

The image does not include Blender. When `ignit convert` or a build needs to
convert assets, the CLI downloads its pinned Blender build into
`~/.cache/Ignit/blender`, which is shared through `$HOME`. The manifest adds
the extra `libsm6` and `libice6` libraries that Blender needs. Normal builds
of the shipped templates and examples use finished assets and do not need
Blender. For non-interactive asset conversion, set
`IGNIT_BLENDER_AUTO_INSTALL=1`.

## Shell configuration

Distrobox installs a shell inside the container that matches your host user's
login shell; it does not inherit host packages. The container shares `$HOME`,
so the host `.zshrc` runs inside the container too. If that file sources
plugins from host system paths such as `/usr/share`, the container will report
missing files because only the container's own `/usr/share` is visible.

Prefer keeping shell plugins under `$HOME`, for example in a dotfiles checkout,
git submodules, or a plugin manager directory. Those files are visible at the
same path on the host and in the container:

```zsh
source "$HOME/.config/zsh/oh-my-zsh/oh-my-zsh.sh"
source "$HOME/.config/zsh/plugins/zsh-autosuggestions/zsh-autosuggestions.zsh"
source "$HOME/.config/zsh/plugins/powerlevel10k/powerlevel10k.zsh-theme"
```

If plugins are only installed system-wide on the host, the host root is
mounted read-only under `/run/host`, so `/usr/share/...` paths are available as
`/run/host/usr/share/...`. You can fall back to those paths when `/run/host`
exists, though plugin helper binaries may still expect host libraries. As a
last resort, install the Debian packages in the container through
`additional_packages` in `distrobox.ini`.

## Updating and removing

The manifest uses the `latest` image tag. To recreate the container from the
current image, which pulls it again:

```shell
distrobox assemble create --replace
```

Replacing the container keeps files under `$HOME`, but discards packages and
other changes made to the container filesystem. Pin a release tag instead of
`latest` if you want a fixed environment.

Remove the container with:

```shell
distrobox assemble rm
```

## Customising

Edit `additional_packages` in `distrobox.ini` to install extra Debian packages
when the container is created. You can also point `image` at a local build of
the repository `Containerfile`:

```shell
podman build -f Containerfile -t ignit-cli .
```

Then set `image=ignit-cli` and `pull=false` in the manifest. Use the same
container manager (Podman or Docker) that Distrobox is configured to use.
