<div align="center">

# 🐧⚡ Waddle
### Next-Generation Linux Terminal Emulator with 100% Local AI Integration

![Banner](images/waddle-banner1.svg)

[![Built with Tauri](https://img.shields.io/badge/Tauri-2.0-24C8D8?style=for-the-badge&logo=tauri&logoColor=white)](https://tauri.app/)
[![Rust](https://img.shields.io/badge/Rust-1.80+-orange?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![React](https://img.shields.io/badge/React-19-61DAFB?style=for-the-badge&logo=react&logoColor=black)](https://react.dev/)
[![Ollama](https://img.shields.io/badge/Ollama-Local_AI-white?style=for-the-badge&logo=ollama&logoColor=black)](https://ollama.com/)
[![Platform](https://img.shields.io/badge/Platform-Linux_(Wayland_/_X11)-FCC624?style=for-the-badge&logo=linux&logoColor=black)](https://www.kernel.org/)
[![Tested On](https://img.shields.io/badge/Tested_On-CachyOS_(COSMIC)-00C49F?style=for-the-badge&logo=archlinux&logoColor=white)](#environment-notice)
[![Vibe Coding](https://img.shields.io/badge/Built_with-AI_Vibe_Coding-8A2BE2?style=for-the-badge&logo=sparkles&logoColor=white)](#vibe-coding)
[![License: MIT](https://img.shields.io/badge/License-MIT-green?style=for-the-badge)](LICENSE)

<p align="center">
  <strong>Ultra-Fast PTY Core × 100% Local AI (Ollama) × Lightweight Embedded Editor × Dynamic Neon Themes</strong><br>
  A private, intelligent Linux terminal emulator that never leaks your data to external clouds.
</p>

<p align="center">
  <strong>English</strong> | <a href="README.ja.md">日本語</a>
</p>

</div>

---

<a id="environment-notice"></a>
> [!WARNING]
> ### ⚠️ Critical Environment Notice
> Waddle is developed, tested, and validated exclusively on **CachyOS with the COSMIC Desktop Environment**.  
> **Other desktop environments (KDE Plasma, GNOME, XFCE, etc.) or distributions are untested.** Due to differences in window managers, compositors, Wayland protocols, and font rendering, behavior and UI appearance may vary.

---

## 📸 Screenshots

| 🐧 Ultra-Fast Terminal & Layout Selector | 🤖 Agent Mode — Approval-Gated Execution |
| :---: | :---: |
| ![Terminal View with Layout Selector](images/screenshots/waddle-ss01.jpg) | ![Agent Run in Waddle Dock](images/screenshots/waddle-ss02.jpg) |
| *CachyOS, Fish Shell, Powerline Nerd Fonts, File Tree, Transparent Wallpaper & 10-preset Layout Selector* | *Waddle Dock Agent tab with step-by-step plan, session lock, and explicit approval card showing policy reason & side effects* |

| 🔗 Visual Pipeline Builder (`Ctrl + Shift + P`) | 📝 Lightweight Embedded Editor (`Ctrl + E`) |
| :---: | :---: |
| ![Pipeline Builder in Waddle Dock](images/screenshots/waddle-ss03.jpg) | ![Embedded Editor](images/screenshots/waddle-ss04.jpg) |
| *Waddle Dock Pipeline tab with stage editing, presets, command preview, and execution result (LLM-free)* | *Embedded editor alongside terminal and file tree with multi-tab view, read-only guard, preview, AI edit & one-click run* |

---

## 🚀 Quick Start

### 1. Prerequisites

- **Validated OS**: **CachyOS + COSMIC Desktop Environment**
  - *Note: Other desktop environments or distributions are untested.*
- [Rust (Cargo)](https://rustup.rs/) (1.80+, latest Stable recommended / Tested: 1.98.1)
- [Node.js & npm](https://nodejs.org/) (Node 22.18+, recommended: Node 24 LTS)
- **Tauri 2.0 / WebKitGTK System Build Dependencies**:
  - **Arch Linux / CachyOS**:
    ```bash
    sudo pacman -S base-devel webkit2gtk-4.1 openssl
    ```
  - **Debian / Ubuntu / Pop!_OS**:
    ```bash
    sudo apt install build-essential libwebkit2gtk-4.1-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
    ```
  - *See also: [Tauri 2.0 Linux Prerequisites](https://v2.tauri.app/start/prerequisites/#linux)*
- [Ollama](https://ollama.com/) (Local AI Engine)
- **Nerd Fonts (Recommended)**: Waddle does not bundle fonts. For optimal icon and powerline glyph rendering, installing JetBrainsMono NF or FiraCode NF on your host system is recommended (see [Fonts & Licensing](#fonts--licensing)).

### 2. Local AI Backend Setup (Ollama / OpenAI-Compatible)

Waddle supports **Ollama** as well as local **OpenAI-compatible** servers (such as **LM Studio** or **llama.cpp** `llama-server`). Endpoints are strictly restricted to `http(s)://127.0.0.1:<1024..=65535>` (default Ollama: `http://127.0.0.1:11434`, OpenAI-compatible: `http://127.0.0.1:1234/v1`).

```bash
# Start the Ollama daemon
ollama serve

# Pull recommended model (fast & lightweight)
ollama pull llama3.2

# Or pull a coding-specialized model
ollama pull qwen2.5-coder
```

> 📖 **For OpenAI-compatible backend setup (LM Studio / llama.cpp), model selection, and credential storage (`ai_credentials.json`), see [docs/FEATURES.md §9](docs/FEATURES.md#9--local-ai-backends-ollama--openai-compatible--line-buffered-streaming).**

### 3. Launch Development Mode

```bash
# Clone repository
git clone https://github.com/wammed/Waddle.git
cd Waddle

# Install dependencies & launch dev server
npm install
npm run tauri dev
```

### 4. Local Installation ($HOME/.local/bin & COSMIC Launcher Registration)

An automated installation script is provided to install the release binary to `$HOME/.local/bin/waddle` and register application icon assets and desktop entries for the COSMIC Launcher (and application library / dock).

```bash
# One-liner to install binary, icon assets, and refresh desktop caches
./install.sh

# Or run via npm script
npm run install:local

# Force re-compiling the latest release binary from source before installing:
./install.sh --build
```

**Automated Steps Performed by the Installer:**
- 📦 **Binary Installation**: Installs `src-tauri/target/release/waddle` to `$HOME/.local/bin/waddle` with executable permissions (`755`).
- 🎨 **Icon Deployment**: Deploys scalable SVG and raster PNG icons across all standard launcher resolutions (16px to 512px) into `$HOME/.local/share/icons/hicolor/`.
- 🚀 **Desktop Entry Creation**: Generates `$HOME/.local/share/applications/waddle.desktop` and `com.waddle.terminal.desktop`.
- 🔄 **Cache Refresh**: Executes `update-desktop-database`, `gtk-update-icon-cache`, and `gtk4-update-icon-cache` for instant recognition by the COSMIC Launcher and dock.

> 💡 **Launching**: After installation, press the `Super` key to open the COSMIC Launcher and search for **"Waddle"**, or run `waddle` directly from any terminal (ensure `$HOME/.local/bin` is in your `$PATH`).

### 5. Production Build & Local Packaging

Waddle is distributed as **source code only** (pre-built binaries and packages are not published). The script below is provided strictly for building and installing locally on your own Arch Linux / CachyOS machine:

```bash
# Build native Pacman package (.pkg.tar.zst) locally for Arch Linux / CachyOS
npm run package

# Install locally built package (Arch Linux / CachyOS / Manjaro):
sudo pacman -U src-tauri/target/release/bundle/pacman/waddle-1.0.0-1-x86_64.pkg.tar.zst
```
*Standalone binary output: `src-tauri/target/release/waddle` (~18 MB).*

---

## 💡 Key Features

- 🤖 **100% Local AI Integration**: Powered by Ollama with zero external telemetry. Provides command generation (`Ctrl + K`), autonomous error diagnostics (Watchdog), and context-aware chat.
- ⚡ **Zero-Latency PTY Core**: 32KB output coalescing and kernel-coordinated flow control keep the terminal responsive even under high-throughput streaming. Memory usage depends on the workload (see Known Limitations); the automated memory audit caps the test harness at 300MB heap / 10,000 DOM nodes to catch regressions.
- 📝 **Lightweight Config-Focused Editor (`Ctrl + E`)**: Purpose-built for config files (dotfiles, YAML, TOML, JSON, env) and scripts. Fast dual-layer architecture, ReDoS prevention, UID ownership verification, and 6-generation AutoSave.
- 🪟 **Flexible Multi-Pane Splitting**: 1 to 4 split panes with 10 presets, keyboard/drag resizing, pane swapping, and instant zoom (`Alt + Z`).
- 🖼️ **Kitty Graphics Protocol Support**: Direct in-terminal image rendering for CLI/TUI tools (`yazi`, `ranger`, `fastfetch`) protected by a strict security sandbox.
- 🛡️ **Rust-Native Security Boundary (`CommandPolicy`)**: Deterministic evaluation (`Safe`, `Review`, `Block`) on every command, local-only AI endpoint isolation (`127.0.0.1` allowlist, `.no_proxy()`, no redirects), and live secret masking (`SecretMasker`).
- 🎨 **22 Neon Themes & Custom Wallpapers**: 60 FPS real-time blur/opacity preview and seamless compatibility with locally installed Nerd Fonts.

> 📖 **For exhaustive specifications of all 24 features and the editor design matrix, see [💡 Feature Specifications (docs/FEATURES.md)](docs/FEATURES.md).**

---

## ⌨️ Essential Shortcuts

| Shortcut | Description |
| :--- | :--- |
| `Ctrl + K` | Toggle **Waddle Dock (Chat tab, Command mode)** |
| `Ctrl + E` | Toggle **Lightweight Embedded Editor** |
| `Ctrl + B` | Toggle **File Tree Sidebar** |
| `Alt + 1 ~ 4` | Switch Layout (**Single, 2-Split, 3-Split, 2x2 Grid**) |
| `Alt + Z` | **Zoom / Unzoom** active split pane |
| `Ctrl + T` / `Ctrl + W` | Open new terminal tab / Close active tab |
| `Ctrl + Shift + H` | Open the **History tab** in **Waddle Dock** |
| `Ctrl + Shift + F` | Toggle **Terminal Log Search** bar |
| `Ctrl + ,` | Open **Settings Modal** (theme, fonts, AI, wallpaper, etc.) |

> 📖 **For complete keybindings including editing shortcuts, clipboard synchronization, and split-pane fine tuning, see [⌨️ Shortcuts & Operations Guide (docs/SHORTCUTS.md)](docs/SHORTCUTS.md).**

---

## 📚 Documentation Portal

Detailed technical documentation and guides are organized under `docs/` and root:

- **[📚 Documentation Portal (docs/PORTAL.md)](docs/PORTAL.md)**: Central hub and index of all project documentation
- **[💡 Feature Specifications (docs/FEATURES.md)](docs/FEATURES.md)**: Comprehensive deep dive into all 24 features & architecture decisions
- **[⌨️ Shortcuts Guide (docs/SHORTCUTS.md)](docs/SHORTCUTS.md)**: Complete keybinding reference and navigation guide
- **[📐 Architecture Guide (docs/ARCHITECTURE.md)](docs/ARCHITECTURE.md)**: PTY engine, IPC boundaries, WebKitGTK optimization
- **[🛡️ Security Policy (docs/SECURITY.md)](docs/SECURITY.md)**: Threat modeling, defense-in-depth, local-only AI endpoint isolation (`127.0.0.1` allowlist, `.no_proxy()`, no redirects)
- **[📄 Licensing & Third-Party Notice (LICENSES.md)](LICENSES.md)**: Source distribution model, crate compliance (`cargo-deny`), font governance
- **[🛡️ IP Compliance Due Diligence (IP_COMPLIANCE.md)](IP_COMPLIANCE.md)**: Icon provenance, similarity audit, and IP due-diligence record
- **[🎨 Icon Design & IP Review History (ICON_DESIGN_HISTORY.md)](ICON_DESIGN_HISTORY.md)**: AI icon generation logs and design iterations for Waddle

---

## 🧪 Testing & Quality Assurance

Waddle includes an automated multi-layer test suite connected with Git hooks (Lefthook) and GitHub Actions CI (6 jobs: `Security & Dependency Audit`, `Rust Backend Tests & Clippy`, `Frontend Unit & Coverage`, `Build Verification`, `Playwright Memory Audit`, and `Playwright Visual Regression`):

```bash
# Run the full automated test suite (Security + Unit/Coverage + Visual + Memory)
npm run test:all

# Run individual test layers
npm run test:unit      # Vitest (V8 coverage) + Cargo test
npm run test:security  # Gitleaks + Secretlint + cargo-audit + cargo-deny + security_regression
npm run test:visual    # Playwright visual regression snapshots
npm run test:memory    # Playwright CDP memory & DOM leak audit
```

---

## ⚠️ Known Limitations

The following limitations were observed under extreme synthetic output flood testing (Step 10.6, recorded at HEAD `c2dc182`) and are **not** observed during normal builds, tests, or interactive use:

- **Memory growth under sustained heavy output**: When multiple panes continuously emit high-rate output floods (e.g., 4-pane continuous flood), Web process memory can grow substantially (measured peak combined PSS: ~3.26 GB). After output stops, memory does not fully return to idle levels (measured plateau: ~758 MB vs. ~532 MB idle).
- **Display lag during flood**: Typing echo can lag behind during sustained flood output. Interrupting with `Ctrl+C` remains effective.

---

<a id="vibe-coding"></a>
## 🤖 About This Project (AI Vibe Coding)

> [!IMPORTANT]
> ### 💡 Built with AI Vibe Coding
> **Waddle** was built through interactive pair-programming (AI Vibe Coding) with **Google DeepMind's Antigravity (Gemini)**.
> Combining human architectural direction with AI-driven implementation and optimization, every component was built from scratch — from low-level Rust POSIX PTY process supervision and `/proc/<pid>/cwd` live path tracking to WebKitGTK tuning, React 19 frontend, transparent xterm.js rendering, local Ollama streaming, and safe in-terminal editing.

---

## 📄 License

This project is licensed under the [MIT License](LICENSE).

For detailed licensing policies, third-party dependency compliance, and asset provenance records, please see:

* **[Licensing & Third-Party Notice (LICENSES.md)](LICENSES.md)**: Source-code-only distribution policy, third-party dependency compliance (`cargo-deny` permissive policy), dynamic linking of system libraries (GTK3, WebKitGTK), and guidance on extracting dependency notices for redistributable packaging.
* **[Icon Design & IP Compliance Due Diligence Record (IP_COMPLIANCE.md)](IP_COMPLIANCE.md)**: Waddle icon provenance, similarity audit findings, and due diligence.
* **[Icon Design & IP Review History (ICON_DESIGN_HISTORY.md)](ICON_DESIGN_HISTORY.md)**: Chronological archive of AI icon generation and similarity reviews for Waddle.

An in-app **About / Licenses** section is also available directly in the application Settings (`Ctrl + ,`).

### Fonts & Licensing

Waddle **supports Nerd Fonts** but **does not bundle or redistribute font files**.

The application references fonts installed on the user's host operating system through local `font-family` declarations. Users who wish to utilize Nerd Font presets or icon glyphs should install the corresponding fonts themselves on their host system. For the best compatibility with predefined settings, installing font families listed in Waddle's Presets is recommended:

* JetBrains Mono / JetBrainsMono Nerd Font
* MesloLGS NF / MesloLGS Nerd Font
* Fira Code / FiraCode Nerd Font
* Hack / Hack Nerd Font
* Cascadia Code / CaskaydiaCove Nerd Font
* Source Code Pro / SauceCodePro Nerd Font
* Symbols Nerd Font Mono / Symbols Nerd Font

Waddle also supports standard system UI font stacks such as `Inter`, `Outfit`, `system-ui`, and platform-provided sans-serif/monospace fonts.

These font files are **not included in the Waddle source repository or distribution packages**. Users who install third-party fonts are responsible for obtaining and using them in accordance with their respective licenses.

Because Waddle does not redistribute these font binaries, their individual font licenses are not incorporated into the Waddle distribution.

<p align="center">
  Crafted via <strong>AI Vibe Coding</strong> 🐧⚡ · Built with ❤️ for Linux Developers
</p>
