# 🦀 rustfetch

[![Rust](https://img.shields.io/badge/Rust-2024-orange?logo=rust)](https://www.rust-lang.org/)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Linux-yellow?logo=linux)](https://kernel.org/)
[![Version](https://img.shields.io/badge/version-0.2.11-brightgreen)](https://github.com/hakergeniusz/rustfetch/releases)
[![fastfetch parity](https://img.shields.io/badge/output-parity%20%F0%9F%92%9E%20fastfetch%202.72.0-purple)](https://github.com/fastfetch-cli/fastfetch)
[![DeepWiki](https://img.shields.io/badge/DeepWiki-rustfetch-blue)](https://deepwiki.com/hakergeniusz/rustfetch)

> A **fastfetch-** and **hyfetch-inspired** system information tool, written in Rust.
> Fastfetch's output fidelity, HyFetch's pride flags, ~4 ms startup, one static binary.

<p align="center">
  <img src="docs/logo.svg" alt="rustfetch logo" width="420">
</p>

---

## ⚡ Install

### Linux

```sh
curl -fsSL https://hakergeniusz.github.io/rustfetch/install.sh | sh
```

Works in bash, zsh or POSIX sh. The one-liner downloads the release asset,
verifies its SHA-256, installs a `0755` binary to `~/.local/bin` (or
`/usr/local/bin` as root) and a zsh completion to `share/zsh/site-functions`.
**No fastfetch installation required.** Debian/Ubuntu (`.deb`), Fedora/RHEL
(`.rpm`) and Arch (`PKGBUILD`, binary `PKGBUILD`) packages are in
[`packaging/`](packaging/).

Build from source: `cargo build --release` → `target/release/rustfetch`.

### macOS

Homebrew:

```sh
brew tap hakergeniusz/rustfetch
brew trust hakergeniusz/rustfetch   # required by newer Homebrew for third-party taps
brew install rustfetch
```

Or the same curl one-liner (works in bash and zsh):

```sh
curl -fsSL https://hakergeniusz.github.io/rustfetch/install.sh | sh
```

### Windows

PowerShell one-liner:

```powershell
irm https://hakergeniusz.github.io/rustfetch/install.ps1 | iex
```

No PowerShell? Download `rustfetch-setup.exe` from the
[latest release](https://github.com/hakergeniusz/rustfetch/releases/latest),
double-click it, and it downloads, verifies and installs the binary for you.
It is a per-user install with no admin rights required. See
[docs/windows-installer.md](docs/windows-installer.md) for options and notes.

---

## 🪟 Other platforms

**Linux remains the parity target** — the main crate targets full
byte-for-byte fastfetch 2.72.0 parity. The native Windows and macOS builds are
standalone, core-module ports, **not** parity builds. See
[docs/platform-support.md](docs/platform-support.md) for the support matrix,
build commands and known limitations.

Both ports provide the core modules (`title`, `os`, `host`, `kernel`, `uptime`,
`shell`, `terminal`, `cpu`, `memory`, `disk`, `localip`) and the `--pipe`,
`--format json`, `--help`, `--version`, `--list-modules` and
`--hyfetch-preset` flags. The Homebrew tap is published alongside each release;
you can also install the formula directly from a checkout
(`brew install ./installers/rustfetch.rb`) or build from source, as described
in the platform doc.

---

## 🎨 Showcase

[`examples/showcase.jsonc`](examples/showcase.jsonc) — a fastfetch-style layout
with HyFetch's transgender flag gradient:

```bash
rustfetch --config examples/showcase.jsonc
```

The block below uses illustrative popular-spec data (not live output). To render the
config with colors preserved even when stdout is redirected, use
[`scripts/showcase.sh`](scripts/showcase.sh); `--out FILE` (or `--png FILE`)
writes the ANSI-colored capture for a screenshot.

```
      /\          user@archlinux
     /  \         ----------------
    /    \        OS  Arch Linux x86_64
   /      \       Host  ASUS ROG CROSSHAIR X870E HERO
  /   ,,   \      Kernel  Linux 7.3.5-zen1-1-zen
 /   |  |   \     Uptime  181 days, 6 hours, 7 mins
/_-''    ''-_\    Shell  zsh 5.9
                  Display  27" 2560x1440 @ 560 Hz
                  CPU  AMD Ryzen 9 9950X3D2 (16) @ 4.30 GHz
                  GPU 1  AMD Radeon Graphics [Integrated]
                  GPU 2  NVIDIA RTX PRO 6000 Blackwell 96GB [Discrete]
                  GPU 3  NVIDIA RTX PRO 6000 Blackwell 96GB [Discrete]
                  Memory  96.2 GiB / 192.0 GiB (50%)
                  Swap  12.4 GiB / 69.0 GiB (18%)
                  Disk  7.2 TiB / 16.0 TiB (45%) - btrfs
```

In a real terminal the logo is colored with the exact flag RGB values
`#55CDFD → #F6AAB7 → #FFFFFF → #F6AAB7 → #55CDFD`, spread once across every
line — byte-for-byte identical to HyFetch 2.1.1.

---

## ✨ Features

- **Byte-for-byte fastfetch 2.72.0 parity** in pipe, TTY and JSON modes,
  verified across the default preset, 76 modules, all built-in distro logos and
  the full CLI surface. Enable it with `RUSTFETCH_PARITY_VERSION=1 rustfetch`:
  this pins the upstream version string, forces fastfetch's
  `disableLinewrap=false` default so overlong lines are left to the terminal
  instead of being cut, and switches the Display module to fastfetch's
  sysfs-DRM detection. Automated comparisons cover every distro logo, 34 real
  distro identities, terminal-emulator and shell environment matrices, real
  shell launchers, and raw PTY output from 1 to 300 columns; see
  [parity testing](docs/fastfetch-parity-testing.md). Normal invocations keep
  rustfetch's own defaults (including cutting overlong lines).
- **Format-args engine** — every module's custom `format` string supports
  `{}`/`{N}`/`{name}`, conditionals, colors, padding, truncation, constants
  and ranges.
- **HyFetch mode** — 134 vendored presets, exact OKHSL lightness, 24-bit and
  256-color output, per-line gradients; enabled with `--hyfetch-preset NAME`
  or `"logo": { "hyfetch": { "preset": "NAME" } }`.
- **Module-specific custom keys** — `{index}`, `{name}`, `{type}`, `{guid}`
  etc. expand through the prebuilt-key layouts.
- **Fake uptime (rustfetch-only)** — freeze the Uptime module at an exact
  duration with `--uptime-fake "67 days"` (config `fakeUptime`), or pretend
  the machine booted at a given date/time with
  `--uptime-fake-boot-time "2024-01-01 08:00:00"` (config `fakeBootTime`) so
  uptime keeps counting up like a real boot. Durations accept units
  (`1h 30m`, `1.5 hours`; a bare number is seconds); boot times are local
  wall-clock unless a `Z`/`+HH:MM` suffix is given. The CLI wins over the
  config entry, an exact duration wins over a boot time, and parity mode
  (`RUSTFETCH_PARITY_VERSION=1`) ignores both. Nothing in the output marks
  the value as faked.
- **`--gen-config`**, `--format json`, `--pipe`, watch mode, key languages,
  per-module formatters, image-protocol logos, spin logo and zsh completion.
- **Fast**: the core modules read procfs/sysfs/DMI directly with no
  subprocesses. The root crate is unsafe-free except one quarantined
  module (in-process GNOME settings via libgio, with subprocess
  fallbacks); D-Bus media/devices and Vulkan/OpenGL/OpenCL/Codec/NVML/ZFS
  info shell out to their standard tools (gdbus, vulkaninfo, eglinfo,
  clinfo, vainfo, nvidia-smi, zpool) instead of linking those libraries.

---

## 📊 Benchmarks

`hyperfine` (5 warmup / 20 runs), same machine, `--pipe` where supported.
Lower is better. Full script: [`scripts/compare-tools.sh`](scripts/compare-tools.sh).
Measured 2026-12-13 on this host (GNOME session). The remaining wall-time
gap to fastfetch is two gdbus subprocesses for GNOME Shell version and
Mutter display state where fastfetch links libdbus in-process; the
subprocess-free core itself (e.g. `--structure Separator`) runs in under
1 ms, and GNOME settings are read in-process again via libgio.

![Wall time benchmark: rustfetch 15.2 ms, fastfetch 11.9 ms, hyfetch 15.7 ms, neofetch 362.8 ms](docs/bench-walltime.svg)

![Peak memory benchmark: rustfetch 10.2 MiB, fastfetch 10.5 MiB, hyfetch 12.1 MiB, neofetch 32.8 MiB](docs/bench-memory.svg)

| Tool | Wall time | Memory | vs rustfetch |
|---|---:|---:|---|
| **rustfetch 0.2.11** | **15.2 ms ± 0.5** | **10.2 MiB** | — |
| fastfetch 2.72.0 | 11.9 ms ± 1.3 | 10.5 MiB | 1.3× faster, 1.0× RAM |
| hyfetch 2.1.1 | 15.7 ms ± 1.1 | 12.1 MiB | ≈ same time, 1.2× RAM |
| neofetch 7.1.0 | 362.8 ms ± 14.0 | 32.8 MiB | 24× slower, 3.2× RAM |

> Neofetch was removed from Arch's repos; the benchmark runs its upstream
> standalone shell script from RAM rather than installing it system-wide.

---

## 🚀 Usage

```bash
rustfetch                       # default preset, logo auto-detected
rustfetch os cpu gpu            # only these modules, in this order
rustfetch --hyfetch-preset progress
rustfetch --hyfetch-preset rainbow --hyfetch-mode 8bit
rustfetch --config examples/showcase.jsonc
rustfetch --list-modules
rustfetch --logo none           # no logo
rustfetch --small               # small logo variant when available
rustfetch --pipe                # plain key: value lines for scripting
rustfetch --format json         # JSON, one object per module
rustfetch --gen-config -        # print the default JSONC config template
```

Colors follow `NO_COLOR` and are disabled automatically when stdout isn't a
TTY. All 109 documented fastfetch flags plus the rustfetch-only
`--hyfetch-*` flags are supported.

---

## 🧩 Config & completion

Existing fastfetch configs work unchanged — rustfetch reads
`~/.config/fastfetch/config.jsonc` for compatibility. Add `"logo": { "hyfetch": … }`
to enable flag colors. Unknown flags are rejected with upstream-style errors.

A zsh completion (`completions/_rustfetch`) covers every flag, enum value,
config file, module name, logo name and all 134 HyFetch presets. Installers
place it in `share/zsh/site-functions`; add that dir to `$fpath` before
`compinit` if installing manually.

---

## 🏗️ Build

```bash
cargo build --release
```

Only dependency: `libc`. GPU detection reads `pci.ids` (Arch: `hwdata`,
Debian: `pci.ids`); GNOME display detection uses `gdbus`.

---

## 📚 Documentation

- [DeepWiki](https://deepwiki.com/hakergeniusz/rustfetch) - an AI-generated
  wiki for this repository: architecture and module system overviews,
  configuration, platform ports and the fastfetch parity design.
- [`docs/`](docs/) - the canonical project docs: platform support matrix,
  parity testing guide, and the per-platform build/install guides
  (Termux/Android, FreeBSD, Windows, macOS).
- [`packaging/README.md`](packaging/README.md) - installers and packaging
  (`.deb`, `.rpm`, Arch PKGBUILDs, release tarballs).

## 🙏 Credits

- [fastfetch](https://github.com/fastfetch-cli/fastfetch) — logo database,
  color tables, module behavior and CLI surface (MIT).
- [hyfetch](https://github.com/hykilpikonna/hyfetch) — pride-flag presets and
  OKHSL color math; presets vendored with attribution (MIT).
- [neofetch](https://github.com/dylanaraps/neofetch) and
  [macchina](https://github.com/Macchina-CLI/macchina) — design references.

## 📄 License

MIT — see [LICENSE](LICENSE).
