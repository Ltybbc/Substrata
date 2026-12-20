# Substrata

**Substrata** is a high-performance generative live wallpaper and 3D spatial audio-reactive desktop environment for Windows 10/11 (x64), built with **Rust**, **WGPU (DirectX 12)**, **Tauri 2**, and **Svelte 5**.

![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11-blue)
![Rust](https://img.shields.io/badge/Rust-WGPU%20%2F%20DX12-orange)
![License](https://img.shields.io/badge/license-MIT-green)

---

## Key Features

* **GPU-Accelerated Generative Engine (DX12 / WGPU):**
  * Built-in compute & fragment shaders (`AuroraFlow`, `BioluminescentField`, `Physarum`, `ParticleVortex`) and hardware-accelerated video wallpapers (Windows Media Foundation DXVA).
  * **Multi-Monitor Support:** `Unified Canvas`, `Independent`, `Mirror`, and `Linked Pair` modes (including negative virtual display coordinates).
  * **Interactive Desktop Brush (`Ctrl+Shift+D`):** draw obstacles, attractors, and vortices directly on your wallpaper.
* **Custom Shaders & Live Hot-Reload:**
  * Native `.wgsl` and **Shadertoy `.glsl` / `.frag`** support via `naga` (including `iChannel0` 512×2 FFT spectrum + waveform texture).
  * Automatic UI slider, toggle, and color-picker generation from **ISF JSON** headers and `// @param` annotations.
  * Live hot-reload (~120 ms) with isolated error scopes — syntax errors never crash the desktop renderer.
* **3D Spatial Soundscape & Audio-Reactive Mood Engine:**
  * Interactive 3D radar for procedural ambient audio (rain, wind, fire, pads) and custom `.wav`/`.ogg` loops with real-time low-pass window occlusion.
  * **WASAPI Loopback & SMTC Integration:** automatic album-art palette extraction, 100-mood acoustic detector with smooth palette morphing, and custom 2-color mood presets.
  * **Audio Modulation Matrix:** route `Sub-Bass`, `Bass`, `Mid`, `High`, `Spectral Flux`, `RMS`, or `Cursor Speed` to shader speed, Post-FX, and simulation parameters.
* **Layer Composer, Post-FX & GPU Savers:**
  * Overlay `Physarum` or `ParticleVortex` on top of any shader or video with per-monitor targeting and `Additive / Screen / Alpha` blending.
  * Configurable Bloom, Chromatic Aberration, Vignette, Film Grain, Hue Shift, and Saturation.
  * Opt-in GPU optimizations: **Render Scale (50–100%) + AMD CAS / FSR 1.0 sharpening** (HUD always stays native 100%), **Half-Res Bloom**, **Per-Monitor Occlusion**, and **Eco Idle**.
* **Interactive HUD Constructor & System Integration:**
  * Desktop widgets (Clock, Now Playing with media controls, Brush toolbar, Mood & Wave visualizer) with premultiplied alpha, direct desktop drag-and-drop, position lock, and automatic anti-overlap layout.
  * Automation rules (`If → Then` by running `.exe`, time range, music playback, or battery), hardware **MP4 Loop Recorder** (`IMFSinkWriter`), preset import/export (`.substrata.json`), Single-Instance guard, Windows Autostart, and full **EN / RU** localization.

---

## Workspace Architecture (Hexagonal / Ports & Adapters)

```text
Substrata/
├── Cargo.toml
├── apps/
│   └── control-center/       # Thin UI Control Center (Tauri 2 + Svelte 5 + Tailwind CSS v4)
├── crates/
│   ├── shared-protocol/      # Config schema, IPC, Shared Memory (V3 seqlock), i18n, automation, HUD layout
│   ├── audio-engine/         # Lock-free real-time 3D DSP (cpal + fundsp + WASAPI loopback)
│   ├── renderer-native/      # Multi-monitor wgpu DX12 renderer (WorkerW, naga, MF DXVA & MP4)
│   └── core-daemon/          # Orchestrator, Named Pipe server, SMTC, Performance Guard, system tray
├── assets/shaders/           # Starter custom shader examples (.wgsl / .glsl)
├── installer/Substrata.iss   # Inno Setup 6 installer script
└── scripts/build-release.ps1 # Automated release build & installer packaging
```

* **Thin UI Architecture:** closing `control-center.exe` completely unloads WebView2 (`0 MB` RAM in background), while `core-daemon` idles at `<1%` CPU.
* **Hybrid Storage:** if `substrata.toml` is placed next to `core-daemon.exe` in a writable folder, Substrata runs in **Portable mode**; otherwise, config and custom shaders are stored in `%APPDATA%\Substrata\`, and snapshots/clips in `%USERPROFILE%\Pictures\Substrata\`.

---

## Installation

1. Download **`Substrata-Setup-1.0.0.exe`** from the [Releases](https://github.com/Ltybbc/Substrata/releases) page.
2. Run the installer (supports in-place upgrades and optional Windows startup).

---

## Building from Source

**Requirements:** Windows 10/11 (x64), Rust (`x86_64-pc-windows-msvc`), Visual Studio C++ Build Tools / Windows SDK, Node.js 20+, and Inno Setup 6 (optional, for `.exe` installer packaging).

```powershell
# Full release build + Inno Setup 6 installer (dist-release/Substrata-Setup-1.0.0.exe)
.\scripts\build-release.ps1
```

### Manual Build & Tests

```powershell
# Frontend & i18n parity check (EN/RU)
npm --prefix apps/control-center run check
npm --prefix apps/control-center run build

# Rust tests & release binaries
cargo test --workspace
cargo build --workspace --release
cargo build -p control-center --release --features tauri/custom-protocol
```

---

## Windows 10 & Windows 11 (`WorkerW`) Compatibility

The `win32_workerw` adapter supports both the classic top-level `WorkerW` hierarchy behind `SHELLDLL_DefView` (Windows 10 and Windows 11 up to 23H2) and the updated Windows 11 24H2+ structure where `SHELLDLL_DefView` and the background `WorkerW` remain child windows inside `Progman`, with automatic fallback to windowed mode if unavailable.

---

## License

[MIT](LICENSE)