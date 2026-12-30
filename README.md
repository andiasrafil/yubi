# yubi (指)

**Zero-dependency native UI automation CLI, E2E flow runner, and MCP server for iOS Simulator & Android Emulator.**

One **`757 KB`** single binary built in pure Rust + a tiny Objective-C bridge + an embedded **`7.3 KB`** Android `UiAutomation` `.dex` micro-agent (`zero crates`, `no Node.js`, `no Python`, `no JVM on host`, `no FBSimulatorControl`, `no idb`, `no WDA`).

- **iOS Simulator (Direct `CoreSimulator` + `SimulatorKit` + `IOSurface` + Headless `AXPTranslator`):** In-process `SimDevice` caching + direct `IOSurface` zero-copy PNG capture + direct batched `Type:5` `AXPTranslatorRequest` accessibility walk (with one-time lazy headless DTX bootstrap) + resident keep-alive Unix-socket daemon (`yubi serve`) — **ZERO `xcrun simctl` fork/exec & ZERO WDA** for `devices` (**`1.25 ms`** warm MCP / **`10.7–14.4 ms`** daemon), headless `describe-ui` (**`20.0 ms`** warm median, min **`18.8 ms`**, **206× faster than AXe**), `screenshot` (**`36.0 ms`** daemon, min **`24.5 ms`**, **17.9× faster than `simctl io`**), `list-apps` (**`21.7–28.2 ms`**), `launch-app` (**`51.5–103.6 ms`**), `terminate-app` (**`26.6 ms`**), and VSync-safe `IndigoHID` taps (**`40–55 ms`**, **165× faster than XCTest**). Includes **`yubi posture`** (`folded` / `unfolded` / `half` / `geometry WxH`) for dual-display **iPhone Duo** and resizable displays.
- **Android Emulator & Physical Devices (Direct QEMU Console TCP + Embedded `7.3 KB` `UiAutomation` Agent + ADB Wire Protocol):** Connects directly to QEMU console TCP (`127.0.0.1:<port>`) with `TCP_NODELAY` for **`9.5 ms`** warm MCP / **`12.3 ms`** CLI verified taps, **`0.14 ms`** foldable posture switching, **`247–327 ms`** 6-step gesture flows; plus auto-bootstraps an embedded **`7.3 KB`** on-device `UiAutomation` `.dex` over raw ADB TCP `:5037` (zero APK install, zero `ANDROID_HOME`) for **`7.0 ms`** live UI tree dumps (**282× faster than `uiautomator dump`**) and **`70.0 ms`** live screenshots.
- **Maestro-Compatible YAML v2 & Batch Runner:** Run `.flow` or Maestro `.yaml` (`appId`, `launchApp`, `stopApp`, `clearState`, `tapOn`, `inputText`, `swipe`, `%` coordinates, `scroll`, `scrollUntilVisible`, `repeat`, `extendedWaitUntil`, `pressKey`, `back`, `openLink`, `waitForAnimationToEnd`, `assertVisible` w/ smart auto-retry, `assertNotVisible`, `takeScreenshot`, `runFlow`, `${ENV_VAR}`) with `yubi test <dir/> --junit report.xml` — **14.1× faster than Maestro**.
- **Zero-LLM Record & Replay (`yubi record`):** Record any Claude Code / Antigravity MCP or CLI session (`yubi record start` → `yubi record export flow.yaml`) into a deterministic Maestro `.yaml` test that replays in CI with **0 LLM API keys & 0 token cost** — plus `--artifacts <dir>` (auto-saves failure screenshot + crash logs + UI tree) and `--markdown summary.md` for GitHub PR comments.
- **Native MCP Server (`yubi mcp`):** Built-in JSON-RPC 2.0 stdio server exposing **20 native tools** (including `yubi_record`, `yubi_posture` for foldables/form-factor validation, `yubi_sentei`, `yubi_map`, `yubi_logs`, `yubi_screenshot`, `yubi_flow`, and app lifecycle) with **`5.36 ms`** cold startup (`4.22 ms` min).
- **Sentei (剪定) Simulator Pruning & APFS CoW Cloning (`yubi sentei` / `yubi sentei clone`):** Live `launchctl disable` + `remove` across 4 parallel threads (no reboot needed), pre-boot `disabled.plist`, Android bloatware slimming + QuickBoot golden snapshot (`--save-snapshot`), and **instant APFS CoW cloning** (`4.25 s` iOS via `simctl clone`, **`10 ms`** for a 3.4 GB Android AVD via `cp -cR`, `~0 MB` extra disk) preserving Keychain, Passkeys, logged-in sessions & apps.

---

## Live 25-Step Demo: iOS Simulator & Android Emulator (`yubi` v0.6.0)

> Recorded live at **1× real-time speed** — **25 steps each** covering scrolling, navigation, Dark/Light mode & Airplane toggles, horizontal sliders (`Text Size` & `Media volume`), and live typing (`4.10 s` pure `yubi` action on iOS Simulator, `6.02 s` on Android Emulator).

![yubi v0.6.0 25-step live demo on iOS Simulator and Android Emulator](assets/yubi-ios-android-25step.gif)

- **Side-by-Side MP4 (`1.25 MB`, 30fps):** [yubi-ios-android-25step.mp4](assets/yubi-ios-android-25step.mp4)
- **iOS Simulator Only (`1.12 MB`, iPhone 16 · iOS 27.2):** [yubi-ios-25step.mp4](assets/yubi-ios-25step.mp4)
- **Android Emulator Only (`0.78 MB`, ARM64 · QEMU TCP):** [yubi-android-25step.mp4](assets/yubi-android-25step.mp4)

---

## Side-by-Side Live Video Comparison (25-Step iPhone 16 E2E Flow)

> **XCTest (`35.19 s`)** vs **`yubi` Rust (`6.09 s`)** vs **`akayubi` Blood (`6.14 s`)** — recorded live on iPhone 16 (iOS 27.2).

![XCTest vs yubi (Rust) vs akayubi (Blood) 25-step iOS E2E comparison](assets/xctest-vs-yubi-vs-akayubi.gif)

[Watch full-resolution MP4 (`2.0 MB`)](assets/xctest-vs-yubi-vs-akayubi.mp4)

---

## Benchmarks (Apple Silicon Mac)

### 0. Head-to-Head vs Existing Tools (Measured on Same Machine)

| Metric | **`yubi`** (Rust) | **`akayubi`** (Blood) | **AXe 2.3.0** (Swift) | **`mobile-mcp`** (Node) | **Maestro** (JVM) | **XCTest** (Apple) |
|---|---:|---:|---:|---:|---:|---:|
| **Disk Footprint** | **`674 KB`** | **`512 KB`** | `91.8 MB` (**139×**) | `104.3 MB` (+Node, **158×**) | `378.3 MB` (+JVM, **575×**) | Xcode |
| **CLI Cold Startup** | **`4.55 ms`** | **`4.71 ms`** | `25.15 ms` (**5.5×**) | — | `2,694.33 ms` (**592×**) | — |
| **MCP Cold Init + `tools/list`** | **`4.76 ms`** (18 tools) | — | — | `151.22 ms` (37 tools, **31.8×**) | `1,158.06 ms` (10 tools, **243×**) | — |
| **Live iOS 27.2 `tap` (headless)** | **`51.9 ms`** (daemon) | **`306.5 ms`** (1-shot) | *Failed* (`Display info timeout`) | — | — | `6,685 ms` (**129×**) |
| **Live iOS 27.2 `swipe` (headless)** | **`309.7 ms`** (daemon) | — | *Failed* (`Inconsistent layout`) | — | — | — |
| **Live Android `.yaml` Flow** *(gesture flow)* | **`1.23 s`** (`1,229 ms`) | — | *iOS only* | — | `17.34 s` (`17,338 ms`, **14.1×**) | *iOS only* |
| **Live Android `.yaml` v2** *(`extendedWaitUntil` + `repeat` + `scrollUntilVisible`)* | **`5.85 s`** (`5,845 ms`) | — | *iOS only* | — | `13.68 s` (`13,683 ms`, **2.34×**) | *iOS only* |

### 0b. Head-to-Head: `yubi` v0.7.0 vs Mobilewright v1.6.0 (`mobile-next`, Measured on Same Machine)

| Metric | **`yubi` v0.7.0** (Rust + Obj-C + `7.3 KB` dex) | **Mobilewright v1.6.0** (`mobilecli` + Node) | Speedup / Advantage |
|---|---:|---:|---|
| **Disk Footprint** | **`757 KB`** (`0.74 MB`, single binary) | `104.8 MB` (`node_modules` + Node; `mobilecli` `17.0 MB`) | **`142×` smaller** |
| **CLI Cold Startup (`--version`)** | **`4.20 ms`** *(min `3.37 ms`)* | `56.84 ms` (`mobilewright`) / `5.21 ms` (`mobilecli`) | **`13.5×` / `1.24×`** |
| **MCP Cold Init + `tools/list`** | **`3.52 ms`** *(20 tools)* | `161.47 ms` *(37 tools, `@mobilewright/mcp`)* | **`45.9×` faster** |
| **Android `describe-ui` / `snapshot`** | **`7.0 ms`** *(min `6.5 ms`, embedded `7.3 KB` agent)* | `40.4 ms` *(on-device agent)* | **`5.8×` faster** *(282× vs `uiautomator`)* |
| **Android `screenshot` (PNG)** | **`70.0 ms`** *(min `68.7 ms`)* | `105.4 ms` (`mobilecli`) / `74.8 ms` (JS) | **`1.07× – 1.51×` faster** |
| **Android `tap` (CLI / daemon)** | **`12.3 ms`** *(QEMU TCP; `9.5 ms` warm MCP)* | `21.3 ms` (`mobilecli`) / `11.5 ms` (JS) | **`1.7×` CLI / `1.2×` in-proc** |
| **Android `swipe`** | **`270.0 ms`** | `1,063.5 ms` | **`3.9×` faster** |
| **Android `list-apps`** | **`9.0 ms`** | `55.6 ms` | **`6.2×` faster** |
| **Android 6-step gesture flow** | **`247–327 ms`** | `4,367 ms` *(+ `2,155 ms` connect)* | **`13.3× – 20×` faster** |
| **Android semantic E2E flow** *(Settings nav + assert)* | **`2,371.9 ms`** *(min `2,103.8 ms`, 0 ms connect)* | `4,343.7 ms` *(+ `2,155 ms` connect = `6.50 s`)* | **`1.83× – 2.74×` faster** |
| **iOS Simulator setup / connect** | **`0 s`** *(zero install)* | `13.83 s` (`agent install`) + `13.11 s` connect | **Instant vs `26.9 s`** |
| **iOS `describe-ui` / `snapshot` (headless iOS 27.2)** | **`20.0 ms`** *(min `18.8 ms`, batched `Type:5` AX)* | *Timed out* (`mobilecli`) / requires WDA | **`206×` vs AXe (`4.13 s`)** |
| **iOS `screenshot` (Retina PNG)** | **`36.0 ms`** *(min `24.5 ms`, direct `IOSurface`)* | `102.0 ms` *(on-device agent JS)* | **`2.83×` faster** *(17.9× vs `simctl io`)* |
| **iOS `tap` (headless)** | **`55.8 ms`** *(min `49.7 ms`, IndigoHID)* | `392.4 ms` (`mobilecli`) / `340.5 ms` (JS) | **`6.1× – 7.0×` faster** |
| **iOS 6-step gesture flow** | **`1,198.3 ms`** *(total, 0 connect)* | `2,175.6 ms` *(+ `13,112 ms` connect = `15.29 s`)* | **`1.8×` action / `12.8×` total** |
| **iOS 8-step pure semantic YAML E2E flow** *(headless)* | **`1,717.5 ms`** *(min `1,566.5 ms`, 5/5 pass)* | `2,944.5 ms` *(+ `13.83 s` install + `13.11 s` connect)* | **`1.71×` flow / zero WDA install** |

### 1. v0.6.0 Hyper-Optimization: Live iOS Simulator (`iPhone 16`, iOS 27.2)

| Operation | `yubi` v0.5.1 | **`yubi` v0.6.0** (Daemon) | **`yubi` v0.6.0** (Warm MCP) | Speedup |
|---|---:|---:|---:|---:|
| **`devices`** | `172.5 ms` | **`10.68 ms`** | **`1.25 ms`** | **16.2× – 138×** |
| **`launch-app`** *(steady-state)* | `9,943 ms` (`xcrun`) | **`51.5 – 103.6 ms`** | — | **96×+** |
| **`terminate-app`** | `503.8 ms` (`xcrun`) | **`26.62 ms`** | — | **18.9×** |
| **`list-apps`** | `228.2 ms` (`xcrun`) | **`28.19 ms`** | **`21.65 ms`** | **8.1× – 10.5×** |
| **`type` (11 chars)** | `264.1 ms` | **`131.88 ms`** | — | **2.0×** |
| **`tap` (18ms VSync-safe HID)** | `50.4 ms` (`6,685 ms` XCTest) | **`40.38 ms`** *(min `33.6 ms`)* | — | **1.25×** (**165×** vs XCTest) |
| **`button home`** | `71.7 ms` | **`43.65 ms`** | — | **1.64×** |

### 2. v0.6.0 Hyper-Optimization: Live Android Emulator (ARM64 AVD, Direct QEMU TCP + ADB TCP)

| Operation | Baseline (`adb` / v0.5.1) | **`yubi` v0.6.0** (CLI/Daemon) | **`yubi` v0.6.0** (Warm MCP) | Speedup |
|---|---:|---:|---:|---:|
| **`type` (12 chars)** | `63.61 ms` (`adb`) | **`8.92 ms`** *(cold `10.1 ms`)* | **`0.23 ms`** | **7.1× – 280×** |
| **`posture unfolded`** | `26.79 ms` (v0.5.1 `adb emu`) | **`7.29 ms`** *(cold)* | **`0.14 ms`** | **3.7× – 193×** |
| **`tap`** *(verified UI click)* | `110.46 ms` (`adb shell input`) | **`18.27 ms`** *(cold `19.8 ms`)* | **`9.54 ms`** | **6.1× – 11.6×** |
| **6-step gesture flow** | `453.00 ms` (v0.5.1 ADB TCP) | **`51.48 ms`** *(cold `64.4 ms`)* | — | **8.8×** |
| **`list-apps`** | `110.31 ms` (`adb pm`) | **`22.19 ms`** | — | **5.0×** |
| **`screenshot`** | `1,259.9 ms` (`adb exec-out`) | **`117.4 ms`** *(warm)* | — | **10.7×** |

### 3. CLI, Parsing, YAML & MCP Overhead (Offline, n=20–30)

| Operation | Median | Min |
|---|---:|---:|
| **`version`** (CLI cold startup) | **`3.73 ms`** | `3.28 ms` |
| **`mcp`** (cold init + `tools/list`, 11 tools) | **`3.49 ms`** | `3.09 ms` |
| **`test`** (Maestro YAML + `runFlow` + `${ENV_VAR}` + JUnit XML) | **`3.58 ms`** | `3.33 ms` |
| **`describe-ui`** (500-node Android XML + TSV ref cache) | **`4.72 ms`** | `4.35 ms` |
| **`tap @e250`** / **`tap --label`** (cached ref lookup) | **`3.51–3.57 ms`** | `3.29 ms` |

---

## Quick Usage

```bash
# Auto-detects iOS (UDID) vs Android (serial)
yubi devices

# Actions (works identically on iOS & Android)
yubi tap    -t <UDID|SERIAL> -x 196 -y 368
yubi tap    -t <UDID|SERIAL> @e1               # cached ref from describe-ui
yubi tap    -t <UDID|SERIAL> --label "General" # semantic label lookup
yubi tap    -t <UDID|SERIAL> --id "login_btn"  # semantic accessibility ID
yubi swipe  -t <UDID|SERIAL> --x1 196 --y1 680 --x2 196 --y2 200
yubi type   -t <UDID|SERIAL> --text "general"
yubi button -t <UDID|SERIAL> home
yubi wait-idle   -t <UDID|SERIAL> --timeout 10
yubi wait-for    -t <UDID|SERIAL> "Dashboard" --timeout 10
yubi screenshot  -t <UDID|SERIAL> -o /tmp/screen.png
yubi open-url    -t <UDID|SERIAL> "myapp://home"

# Resident daemon mode (~50 ms iOS tap, ~14 ms Android tap)
yubi serve -t <UDID|SERIAL>
yubi stop  -t <UDID|SERIAL>

# Run single flow or batch folder suite (.flow & Maestro .yaml)
yubi flow -t <UDID|SERIAL> flows/login.yaml
yubi test -t <UDID|SERIAL> flows/ --junit report.xml
```

### Maestro-Style YAML Flow Example

```yaml
appId: com.example.app
---
- clearState
- launchApp
- waitForAnimationToEnd
- runFlow: sub/login.yaml
- tapOn:
    id: "email_input"
- inputText: "${TEST_EMAIL}"
- swipe:
    start: "196,680"
    end: "196,200"
    duration: 250
- assertVisible: "Dashboard"
- takeScreenshot: /tmp/dashboard.png
- pressKey: home
```

### MCP Server Configuration (Claude Code / Cursor / Antigravity)

```json
{
  "mcpServers": {
    "yubi": {
      "command": "yubi",
      "args": ["mcp"]
    }
  }
}
```

## Build from Source

```bash
cargo build --release
# -> target/release/yubi (~757 KB single binary, zero external crates)
```

## License

MIT
