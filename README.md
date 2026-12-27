<p align="center">
  <img src="skuycode/mark.svg" width="96" height="96" alt="SKUYCODE logo" />
</p>

<h1 align="center">SKUYCODE</h1>

<p align="center">
  Native AI coding agent desktop client for Windows and Linux — fast, self-updating, and built with Rust + Rune.
</p>

<p align="center">
  <strong>Latest release:</strong>
  <a href="https://github.com/BarskuyAurelian/SKUYCODE/releases/latest">SKUYCODE 1.9.0</a>
  — SkuyRouter WARP + Proxy combined recovery
</p>

<p align="center">
  <a href="https://github.com/BarskuyAurelian/SKUYCODE/releases/latest"><strong>Download Latest Release</strong></a>
  ·
  <a href="#whats-new-in-190">What's New</a>
  ·
  <a href="#features">Features</a>
  ·
  <a href="#commands--shortcuts">Commands</a>
  ·
  <a href="#installation">Installation</a>
  ·
  <a href="#build-from-source">Build from Source</a>
</p>

---

## Overview

**SKUYCODE** is a native desktop client powered by Rust, the Rune GPU UI framework, and the bundled OpenCode v2 service (`opencode-cli`). It provides a fast coding workspace with integrated file browsing, diffs, terminal, browser pane, connectors, custom task guides, SkuyRouter routing, and automatic GitHub Releases updates.

Maintained by **BarskuyAurelian** — [github.com/BarskuyAurelian/SKUYCODE](https://github.com/BarskuyAurelian/SKUYCODE).

---

## What's New in 1.9.0

**SKUYCODE 1.9.0** is the SkuyRouter release. It replaces the old Egress router with two verified exits — Cloudflare WARP and Proxy Pool — and unifies free-usage recovery around both.

| Area | What changed in 1.9.0 |
| --- | --- |
| **SkuyRouter** | Renamed from Egress to SkuyRouter with exactly two backends: Cloudflare WARP and Proxy. Tor and WireGuard were removed from the UI, configuration, workers, helper crate, and environment handling. Preferences move to `skuyrouter.json`; an existing `egress.json` is migrated once. The helper crate is now `crates/skuycode-router`. |
| **Combined recovery** | Free-usage recovery now tries Cloudflare WARP and the Proxy Pool through one combined exit pool. The composer and draft stay mounted while a recovery exit remains; the exhausted panel appears only after every tried exit fails. |
| **Proxy Pool** | Manual list (up to 15 verified proxies, fastest working exit selected) or Auto pool (public lists filtered for private/loopback/reserved addresses, DNS-resolved and latency-verified, dead exits refreshed automatically). Manual lists are never overwritten. |
| **Stricter routing** | Explicit SkuyRouter state machine (`Off`, `Checking`, `Enabling`, `On`, `Needs attention`, `Disabling`), real Cloudflare trace verification, fail-closed `127.0.0.1:9` sentinel, Repair / Reconnect actions, redacted diagnostics, and safer WARP Trusted Networks and proxy environment handling. |
| **Free-usage probe & reset** | Strict CLI probe across the default free models with per-route, UTC-day caching. Reset usage and automatic recovery share the combined path, require two successful checks out of three per exit in the reset worker, back up credentials before clearing only the saved free-tier sign-in, and pause WARP registration for 45 minutes on refusal while Proxy Pool exits keep rotating. |
| **Bundled defaults** | First launch seeds 23 bundled skills, default MCP servers (`exa`, `serpapi`, `browse`; Windows also gets `office` and `word`), and the Superpowers plugin without overwriting existing configuration. |
| **API Keys** | New API Keys dialog stores Exa and SerpApi keys in the OS keyring with masked fields and a show/hide toggle. A local `SKUYCODE.exe mcp-bridge` reads the saved key only for outbound MCP requests; keys never enter `opencode.json`, environment variables, prompts, or model context. |
| **Platform & packaging** | Version, installer, README, `START-HERE.txt`, Linux packaging metadata, and the Arch `PKGBUILD` are updated for 1.9.0. Linux packages carry the bundled skills, and unpacked Linux in-app updates preserve the `Bundled` folder. |

Existing users on **SKUYCODE 0.9.0 or earlier** receive the update through the built-in GitHub Releases updater once the non-draft `v1.9.0` release includes `SKUYCODE-Setup-1.9.0.exe` and its SHA-256. See [Publishing a New Update](#publishing-a-new-update-auto-updater) for the release checklist.

---

## Features

### Workspace & Coding Agent
- **Native GPU UI** — smooth, low-memory Rust desktop interface (`opencode-desktop`) built on Rune with dark and light themes.
- **Bundled OpenCode v2 Engine** — runs an isolated local engine instance (`opencode-cli 2.6.3`) for tool execution, file edits, permissions, diffs, and session history without interfering with other OpenCode apps.
- **Integrated Tools** — file explorer, side-by-side diffs/review, integrated terminal, session search, tabs, and command palette.
- **Starter Shelf & Task Guides** — quick-start prompts (`Explore project`, `Review changes`, `Run checks`) plus reusable one-task skills and per-window profiles (`SKUYCODE.profile.md`).
- **Bundled Defaults** — fresh installs ship 23 user skills, default MCP servers (`exa`, `serpapi`, `browse`, plus Office COM and Word on Windows) and the Superpowers plugin. The first launch seeds skills and merges missing entries into the engine's `opencode.json` without overwriting existing settings; see [Bundled Defaults](#bundled-defaults).
- **API Keys Dialog** — paste Exa and SerpApi keys into the OS keyring with masked fields and a show/hide eye toggle; keys never enter `opencode.json`, environment variables, prompts, or model context.
- **Built-in Browser Pane** — inspect live web apps, capture screenshots, and let the agent test workflows directly inside Windows sessions (`Ctrl+Alt+B`).
- **Connectors (`SKUYCODE Connect`)** — optional local helper (`SKUYCODE Connect.exe`) for read-only GitHub, Gmail, Google Drive, Google Calendar, and third-party MCP integrations with DPAPI credential protection on Windows.

### Automatic Updates
- **In-App GitHub Releases Updater** — SKUYCODE automatically checks `https://github.com/BarskuyAurelian/SKUYCODE/releases/latest` shortly after launch and every 6 hours.
- **One-Click Update Modal** — when a newer release (`v1.8.0`, `v1.9.0`, etc.) is published, a compact modal appears with release notes and an **Update SKUYCODE** button.
- **Verified Silent Upgrade** — downloads `SKUYCODE-Setup-<version>.exe` with live progress, verifies its SHA-256 checksum when listed in the release notes, upgrades in place, and restarts SKUYCODE automatically.
- **Manual Check Anytime** — run **Check for SKUYCODE updates** from the Command Palette or click **Check updates** in the SkuyRouter dialog footer.

### SkuyRouter Routing, Connectivity & Usage Recovery

SkuyRouter routes only the bundled engine's traffic; the rest of the PC is unaffected. It has exactly two backends:

- **Cloudflare WARP (default)** — uses WARP's local proxy on `127.0.0.1:40000`. Routing turns on only after SKUYCODE verifies real traffic passes through WARP (`warp=on`). If WARP reports Connected but the route does not answer, SKUYCODE shows the concrete reason and offers **Repair WARP** / **Reconnect**. If WARP is missing, **Install Cloudflare WARP** downloads the official installer inside SKUYCODE, verifies Cloudflare's signature, and installs it after the Windows administrator prompt. Declining changes nothing.
- **Proxy Pool** — routes through HTTP(S) or SOCKS5 proxies using the local loopback bridge from the zero-dependency `crates/skuycode-router` crate.
  - **Manual list** — paste one or more proxy URLs. A trailing `/` is normalized; a missing port defaults to `80` for `http`, `443` for `https`, and `1080` for `socks5`. Duplicates are removed, up to 15 entries are kept, every entry is verified, and the fastest working proxy is selected.
  - **Auto pool** — fetches public proxy lists, rejects private, loopback, and reserved addresses, DNS-resolves and verifies candidates under a latency limit, and automatically refreshes dead or exhausted exits. Auto pool never overwrites your Manual list. The dialog honestly reports when fewer than three exits work.
  - **Credentials** — manual proxy credentials are stored in the OS keyring, shown masked in the dialog, and redacted from diagnostics and logs. They are never written to `skuyrouter.json`.

**Routing safety**
- **Explicit state machine** — `Off` / `Checking` / `Enabling` / `On` (verified) / `Needs attention` / `Disabling`. Turning Routing on or off restarts the local engine so new requests use the new route; **Rotate IP** switches to the next working exit.
- **Verification and fail-closed behavior** — SkuyRouter verifies the active route before enabling it and again after every router job. If the route is dead or unready at engine start, it falls back to the loopback sentinel `127.0.0.1:9` instead of silently going direct. The sidebar and titlebar show a warning dot, and the dialog explains why with **Repair** / **Reconnect** actions and redacted one-click diagnostics copy.
- **No silent bypass or migration** — inherited `ALL_PROXY` values are ignored and `*` is removed from `NO_PROXY` while routing. WARP's Ethernet/Wi-Fi Trusted Networks settings are switched off while WARP routing is on and restored when Routing is off. Preferences live in `%APPDATA%\skuycode\skuyrouter.json`; legacy `egress.json` is migrated once, and old Tor/WireGuard routes are never silently carried over to a direct connection.
- **WARP registration cooldown** — if Cloudflare refuses a new WARP registration, only WARP registration pauses for 45 minutes; Proxy Pool exits keep rotating and recovery continues.

**How combined free-usage recovery works**
1. When the free limit is hit, the usage guard enters `Recovering` and keeps your composer and draft mounted while a recovery exit remains.
2. SkuyRouter tries Cloudflare WARP and Proxy Pool exits through one combined recovery pool. The strict probe checks the default free models through the bundled CLI on a throwaway profile, so a route is not treated as recovered on a false positive; results are cached per route and UTC day.
3. On a verified working exit, SKUYCODE switches to it, restarts the engine, and clears the saved free-tier limit. Only the saved free-tier sign-in is cleared after verified success — other providers stay signed in, and a backup is kept under `%APPDATA%\skuycode\backups\`.
4. If every tried exit fails, the guard enters `Exhausted` and replaces the composer only then, showing the reset time plus **Retry recovery**, **Reset usage**, and **Connect** actions. While automatic recovery is off, the panel explains why no recovery exit was tried.
5. **Reset usage** closes and reopens SKUYCODE under a console running its built-in reset worker. The worker stops the bundled engine, checks the current exit, then runs the same combined WARP + Proxy Pool recovery. Each exit must pass two successful CLI checks out of three before it counts. SKUYCODE always reopens afterwards and sends `continue` in the same chat. If reset fails, the saved sign-in and recovery panel remain. Reset usage offers to install Cloudflare WARP when missing and keeps the engine routed through WARP's local proxy when WARP runs on port 40000.

### Prompt Profiles (`/jailbreak`)
- Applies to every model: writes a model-matched prompt from `https://github.com/BarskuyAurelian/Jailbreak-SKUYCODE.git` to the engine's global `AGENTS.md` (`<data>/engine/config/opencode/AGENTS.md`) and updates it automatically when the active model changes.
- Selection order: manual per-model choice, longest model-ID prefix, provider fallback, then the generic `DeepSeek/Deepseek.md` prompt.
- Prompts are fetched on demand from upstream and cached locally under `<data>/jailbreaks/prompts/`. An existing `AGENTS.md` is backed up to `<data>/jailbreaks/AGENTS.original.md` and restored when the switch is off.
- Commands: `/jailbreak`, `/jailbreak on|off`, `/jailbreak auto [all]`, `/jailbreak sync`, `/jailbreak apply <name>`, `/jailbreak status`.

---

## Commands & Shortcuts

| Action | How to open / run |
| --- | --- |
| **SkuyRouter** | Click the **SkuyRouter** button in the sidebar footer, or the compact SkuyRouter button in the titlebar when the sidebar is hidden. |
| **API Keys** | Run **API Keys** (`skuycode.api_keys`) from the Command Palette. Exa and SerpApi keys are stored in the OS keyring. |
| **Check for updates** | Run **Check for SKUYCODE updates** from the Command Palette, or click **Check updates** in the SkuyRouter dialog footer. |
| **Browser pane** (Windows) | Press `Ctrl+Alt+B` in a project chat, or click **Browser**. |
| **Prompt profiles** | Type `/jailbreak` in the composer, or open the jailbreak panel from the composer or starter shelf. |

Prompt profile commands:

| Command | Effect |
| --- | --- |
| `/jailbreak on` / `/jailbreak off` | Master switch for writing the active prompt to the engine's global `AGENTS.md`. |
| `/jailbreak auto [all]` | Clear the manual prompt choice for the active model, or for all models. |
| `/jailbreak sync` | Download or refresh prompts from the upstream prompt repository. |
| `/jailbreak apply <name>` | Assign a prompt to the selected model (wins over the automatic choice). |
| `/jailbreak status` | Show what applies to the selected model. |

---

## Installation

### Windows x64 (Recommended)
1. Download **`SKUYCODE-Setup-1.9.0.exe`** from the [Releases page](https://github.com/BarskuyAurelian/SKUYCODE/releases/latest).
2. Verify the download against the `SHA-256` published in that release's notes:

   ~~~powershell
   Get-FileHash .\SKUYCODE-Setup-1.9.0.exe -Algorithm SHA256
   ~~~

3. Run the installer and follow the prompts (no administrator rights required; installs to `%LOCALAPPDATA%\Programs\SKUYCODE`).
4. Launch **SKUYCODE** from the Start menu or Desktop shortcut.

> SKUYCODE installers are self-published and not code-signed. Only bypass a Windows SmartScreen prompt (**More info** → **Run anyway**) after the SHA-256 matches the release notes and you downloaded the file from the official repository.

### Updating from an Older Version
- **Automatic:** SKUYCODE 0.9.0 and later check GitHub Releases shortly after launch and every 6 hours. When `v1.9.0` is published, an update modal appears with release notes and an **Update SKUYCODE** button; the installer is downloaded, its SHA-256 is verified when present in the release notes, and the upgrade runs silently before relaunching.
- **Manual:** run `SKUYCODE-Setup-1.9.0.exe` from the release page. Existing data in `%APPDATA%\skuycode\` (sessions, engine configuration, SkuyRouter preferences, and skills) stays in place, and saved API keys and proxy credentials remain in the OS keyring.

### Portable Install (Windows x64)
If using a portable package, extract the entire folder and run `Install.bat` to copy files to `%LOCALAPPDATA%\Programs\SKUYCODE`, clear download marks, and create shortcuts.

### Linux (x64 / arm64)
Linux packages (`.tar.zst`, `.deb`, `.rpm`, `.AppImage`) can be built with `Build-SKUYCODE-Linux.sh` or downloaded from tagged GitHub releases when published.

```bash
# Example: extract portable XDG tarball
tar -I zstd -xf SKUYCODE-1.9.0-linux-x64.tar.zst -C ~/.local
~/.local/bin/skuycode
```

Arch Linux users can build/install using [`packaging/arch/PKGBUILD`](packaging/arch/PKGBUILD):

```bash
cd packaging/arch
makepkg -si
```

---

## Setup & Configuration

| Item | Windows Path |
| --- | --- |
| App Install | `%LOCALAPPDATA%\Programs\SKUYCODE\SKUYCODE.exe` |
| App Data & Database | `%APPDATA%\skuycode\` |
| SkuyRouter Config | `%APPDATA%\skuycode\skuyrouter.json` (legacy `egress.json` is migrated once; proxy credentials stay in the OS keyring) |
| Connectors Credentials | `%LOCALAPPDATA%\SKUYCODE\Connect\` |
| Desktop Logs | `%LOCALAPPDATA%\skuycode\Logs\` |
| Custom Instructions | `SKUYCODE.profile.md` (next to `SKUYCODE.exe`, UTF-8, ≤ 16 KiB) |
| Engine Config & Skills | `%APPDATA%\skuycode\engine\config\opencode\` (`opencode.json`, `skills\`, `AGENTS.md`) |
| Engine Runtimes | `%APPDATA%\skuycode\engine\runtime\` (`browse`, `node`, `uv`, `word`, `office`, `cache`) |
| Free-Tier Reset Backups | `%APPDATA%\skuycode\backups\` (created before a verified reset clears the saved free-tier sign-in) |

API keys (Exa, SerpApi) and manual Proxy Pool credentials are stored in the OS keyring — Windows Credential Manager, macOS Keychain, or Linux Secret Service — never in `opencode.json`, `skuyrouter.json`, logs, prompts, or model context.

### Bundled Defaults

The package ships a `Bundled\` folder beside `SKUYCODE.exe` (Linux packages use `/usr/share/opencode-rune/Bundled`). On launch, before the bundled engine starts, SKUYCODE seeds missing defaults and then finishes the slower downloads and installs on a background thread. Existing skill files, plugin entries, MCP servers and credentials in `opencode.json` are preserved; an existing entry always wins, and invalid JSON is left untouched.

| Default | Where it goes | Details |
| --- | --- | --- |
| 23 user skills | `engine\config\opencode\skills\<name>\` | Copied only when absent. `rune-ui` is the generated system skill and stays separate. |
| Exa MCP | `opencode.json` → `mcp.servers.exa` | Local `SKUYCODE.exe mcp-bridge exa` bridge to `https://mcp.exa.ai/mcp`; reads the Exa key from the OS keyring (entered in **API Keys**) or falls back to `EXA_API_KEY`. |
| SerpApi MCP | `opencode.json` → `mcp.servers.serpapi` | Local `SKUYCODE.exe mcp-bridge serpapi` bridge to `https://mcp.serpapi.com/mcp`; reads the SerpApi key from the OS keyring (entered in **API Keys**) or falls back to `SERPAPI_API_KEY`. |
| Browse MCP | `opencode.json` → `mcp.servers.browse` | Fetches the pinned stable `browse` CLI manifest (~5 MB), verifies its SHA-256, installs it under `engine\runtime\bin` and runs `browse install --agent opencode`. |
| Office COM MCP (Windows) | `opencode.json` → `mcp.servers.office` | First run downloads `uv` 0.14.0, installs a managed Python 3.12 and syncs `office-com` into `engine\runtime\office`. |
| Word MCP (Windows) | `opencode.json` → `mcp.servers.word` | First run downloads Node.js 26.7.0, runs `npm ci` for the bundled Word server and copies the prebuilt WinAx addon. |
| Superpowers plugin | `opencode.json` → `plugins` | Appends `superpowers@git+https://github.com/obra/superpowers.git`. |

The first run therefore needs internet access once (to download `browse`, plus Node.js, `uv` and Python packages on Windows). Local MCP processes are added only after their runtime is ready, and a failed download/install is logged and retried on the next launch. The `word` and `office` entries default their allowed-directory variables to the user's home folder; edit those entries in `opencode.json` to narrow access. Linux packages ship the skills and set up Exa, SerpApi, browse and Superpowers, while the Windows-only Office/Word runtimes are skipped.

Open **API Keys** in the app (`skuycode.api_keys` command) to paste Exa and SerpApi keys. They are stored in the OS keyring (Windows Credential Manager, macOS Keychain, Linux Secret Service), masked by default with a show/hide eye toggle, and never written to `opencode.json`, environment variables, prompts, or model context. The local stdio bridge reads the saved key only for that provider's outbound MCP request; earlier exact legacy remote `exa`/`serpapi` entries are migrated to the bridge while customized entries and legacy top-level `mcp.<name>` entries are preserved. Without a saved key the bridge falls back to `EXA_API_KEY` / `SERPAPI_API_KEY` when set, and keyless Exa search/fetch and SerpApi tool discovery still work.

---

## Build from Source

### Prerequisites (Windows x64)
- [Rust](https://rustup.rs/) stable toolchain (`x86_64-pc-windows-msvc`) + Visual Studio Build Tools (C++ workload)
- [Node.js](https://nodejs.org/) 18+
- [Go](https://go.dev/) 1.24.5+ (builds `SKUYCODE Connect.exe`)
- [Inno Setup 6](https://jrsoftware.org/isinfo.php) (optional, builds `SKUYCODE-Setup-<version>.exe`)

### Build Windows Binary & Package
```powershell
# Build optimized SKUYCODE.exe, SKUYCODE Connect.exe, and stage target\SKUYCODE\
.\Build-SKUYCODE.ps1 -Optimized
```

Or double-click **`Run-SKUYCODE.cmd`** to build (if needed) and launch automatically.

To compile the Windows setup installer:
```powershell
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" .\skuycode-setup.iss
```
Output is written to `userdesktop\SKUYCODE-Setup-1.9.0.exe`.

### Build Linux Packages
Install the native dependencies (`clang`, `cmake`, `pkg-config`, `nasm`, `libfontconfig1-dev`, `libxkbcommon-dev`, `libwayland-dev`, `libx11-dev`, `libxcb1-dev`, `libdbus-1-dev`, `libudev-dev`, `libssl-dev`, `rpm`, `squashfs-tools`, `zstd`, `binutils`), then run:

```bash
bash scripts/setup-linux-zig-cc.sh --glibc 2.31 --mode desktop
bash Build-SKUYCODE-Linux.sh
```

Output artifacts are written to `target/SKUYCODE-Linux/`.

---

## Publishing a New Update (Auto-Updater)

To ship an update to every installed SKUYCODE user:

1. Bump `SKUYCODE_VERSION` in [`apps/desktop/src/skuycode/version.rs`](apps/desktop/src/skuycode/version.rs), `OPENCODE_RUNE_VERSION` in [`Build-SKUYCODE.ps1`](Build-SKUYCODE.ps1), and `AppVersion` / `OutputBaseFilename` in [`skuycode-setup.iss`](skuycode-setup.iss).
2. Rebuild with `.\Build-SKUYCODE.ps1 -Optimized` and compile `skuycode-setup.iss`. Record the installer size and SHA-256 (`Get-FileHash <installer> -Algorithm SHA256`).
3. Verify the build, create the release tag `v<version>` at the tested commit on `main`, and push the commit and tag to GitHub.
4. Create a **draft** GitHub Release for that tag. Attach `SKUYCODE-Setup-<version>.exe` and include the user-facing changes, installer name, size, and a line such as `SHA-256: <64-hex-digest>` in the notes. The in-app updater reads the first 64-character hex token on a line containing `SHA-256` or `SHA256` and verifies the downloaded installer against it. The updater prefers asset names that start with `SKUYCODE-Setup-` and end with `.exe`.
5. Publish the release once the Windows installer is attached. Drafts and prereleases are ignored by `/releases/latest`. Installed copies then detect the strictly newer semantic version shortly after launch (and every 6 hours), show the **SKUYCODE Update** modal with notes, download the installer with live progress, verify the SHA-256, install silently, and relaunch. Users can also trigger **Check for SKUYCODE updates** manually.

---

## Troubleshooting

- **The update modal does not appear** — Confirm the newest GitHub Release is published (not a draft or prerelease), uses a strictly newer semantic version tag than the running app (`v1.9.0`), and includes a `SKUYCODE-Setup-*.exe` asset. Run **Check for SKUYCODE updates** from the Command Palette. The app checks shortly after launch and every 6 hours; drafts and prereleases are ignored by `/releases/latest`.
- **Checksum verification failed** — The downloaded installer does not match the `SHA-256` in the release notes. Retry the update, or download `SKUYCODE-Setup-1.9.0.exe` manually from the official [Releases page](https://github.com/BarskuyAurelian/SKUYCODE/releases) and verify it with `Get-FileHash`. Maintainers should confirm the notes hash matches the attached installer before publishing.
- **SkuyRouter says Needs attention** — Open the SkuyRouter dialog for the concrete reason and use **Repair** / **Reconnect**. Routing stays fail-closed to `127.0.0.1:9` instead of silently going direct; copy the redacted diagnostics if further help is needed.
- **Free usage is exhausted** — Use **Retry recovery**, **Reset usage**, or **Connect** from the panel. Finish sending before resetting: Reset usage closes and reopens SKUYCODE under the reset worker, then sends `continue` in the same chat. A failed reset keeps your saved sign-in and leaves the recovery panel available. A refused Cloudflare WARP registration pauses only WARP registration for 45 minutes while Proxy Pool exits keep rotating.
- **A bundled MCP server is not available yet** — The first launch needs internet access once to download the `browse` CLI (and, on Windows, Node.js, `uv`, Python packages, and Word/Office runtimes). Each MCP entry is added only after its runtime is ready; failures are logged and retried on the next launch. Check `%LOCALAPPDATA%\skuycode\Logs\`. Existing skills, MCP servers, plugins, and credentials are never overwritten.
- **Browser pane on Linux** — Linux packages ship no bundled browser engine, so the browser pane is Windows-only; the rest of the workspace, SkuyRouter, and bundled skills are available on Linux.
- **Proxy or API credentials** — Exa/SerpApi keys and manual Proxy Pool credentials live in the OS keyring, not in JSON files, environment variables, logs, prompts, or model context. Enter them from **API Keys** or the SkuyRouter Proxy tab; if no saved API key exists, the MCP bridge falls back to `EXA_API_KEY` / `SERPAPI_API_KEY`.

---

## Project Layout

```text
apps/desktop/             Main Rust desktop application (`opencode-desktop`)
apps/desktop/src/skuycode/   Home shelf, wordmark, API Keys, MCP bridge, SkuyRouter, version & auto-updater
apps/desktop/src/skuycode/provision/   First-run skills, MCP servers, runtimes and Superpowers setup
apps/desktop/src/skuycode/router/worker/   WARP / Proxy Pool / recovery / route / probe worker modules
apps/desktop/src/usage/    Usage probe and Reset usage worker modules
apps/desktop/src/jailbreak/   Prompt library panel, matching, AGENTS.md sync and state
crates/skuycode-router/   Zero-dependency proxy/SOCKS5 URL parsing, loopback bridge and validation helper crate
crates/opencode-*/        Core runtime, UI, storage, i18n, and plugin crates
features/                 Modular UI/feature crates (settings, review, files, terminal, ...)
skuycode/                 SKUYCODE Connect (Go), skills, bundled Word/Office sources, profile template, SVG mark, START-HERE guide
packaging/                Linux packaging scripts and Arch PKGBUILD
skuycode-setup.iss        Inno Setup installer script for Windows
```

---

## License

SKUYCODE is released under the **MIT License** — see [`LICENSE`](LICENSE) and [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) for full copyright and attribution notices.
Built on [OpenCode Rune](https://github.com/anomalyco/opencode-rune).
