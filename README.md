<p align="center">
  <img src="docs/logo.svg" width="128" alt="LookoutEX logo">
</p>

<h1 align="center">LookoutEX</h1>

<p align="center">
  <b>Turn hours of work into a short timelapse, with your screen, your webcam and a speedrun timer.</b><br>
  Everything stays on your computer. No account, no server, no uploads.
</p>

<p align="center">
  <a href="LICENCE"><img src="https://img.shields.io/badge/license-AGPL--3.0-blue" alt="License: AGPL-3.0"></a>
  <img src="https://img.shields.io/badge/platform-Linux%20%7C%20Windows%20%7C%20macOS-333" alt="Platforms: Linux, Windows, macOS">
  <img src="https://img.shields.io/badge/built%20with-Rust-orange" alt="Built with Rust">
</p>

<p align="center">
  <a href="#features">Features</a> ·
  <a href="#installation">Installation</a> ·
  <a href="#usage">Usage</a> ·
  <a href="#faq">FAQ</a> ·
  <a href="#development">Development</a>
</p>

<p align="center">
  <img src="docs/screenshots/new-recording.png" width="320" alt="LookoutEX with a screen added, ready to record">
  &nbsp;&nbsp;
  <img src="docs/screenshots/recording.png" width="320" alt="A recording in progress with the green timer in its bottom-left corner">
</p>

<p align="center">
  <img src="docs/screenshots/frame.png" width="760" alt="A sample video frame: a Rust Tetris project in an IDE, a webcam in the bottom-right corner and a green timer in the bottom-left">
  <br>
  <sub>What a video frame looks like: your screen, your webcam and the timer. (Sample with a demo desktop.)</sub>
</p>

## Features

- 🖥️ **Screens, windows and webcam together.** Press **Add +** and add them in any order.
- 🪞 **Mirrored webcam**, placed in the bottom-right corner, at the size you choose.
- ⏱️ **LiveSplit speedrun timer** in the bottom-left corner. It skips pauses and can be resized or turned off.
- 🎞️ **Adjustable smoothness.** Capture a frame every 2 s (60× speed) down to every 0.1 s (3×).
- 💾 **Resume any time.** Pause, quit or shut down, then carry on with the same recording later.
- 👀 **Live preview** of exactly what will be in the video. Drag on it to resize.
- 🔒 **Local only.** Videos are plain MP4 files in your Videos folder.

## Installation

Download the file for your computer from the [latest release](https://github.com/carl0srmz/lookoutEX/releases/latest). Nothing else needs installing.

| System | File |
|---|---|
| Windows 10 / 11 | `windows-x64.exe`, or `windows-arm64.exe` for ARM |
| macOS 11 or newer | `macos-apple-silicon.zip` (M1 and later) or `macos-intel.zip` |
| Linux | `linux-x64.AppImage` or `linux-arm64.AppImage` |

**Windows:** open the file. The app isn't signed, so SmartScreen may warn you: choose **More info**, then **Run anyway**.

**macOS:** unzip it and move LookoutEX to Applications. The app isn't notarized, so the first time macOS refuses to open it: go to **System Settings → Privacy & Security** and choose **Open Anyway**. Allow Screen Recording when asked, then open the app again.

**Linux:** make it executable and open it:

```sh
chmod +x LookoutEX-*.AppImage
./LookoutEX-*.AppImage
```

It needs glibc 2.31 or newer (any big distribution since 2020). On Wayland, sharing a screen uses PipeWire and your desktop's portal, which GNOME, KDE and most others include.

### Build it yourself (Linux)

With Rust, a C++ compiler, Clang and the PipeWire, xkbcommon, XCB, Wayland and fontconfig headers installed:

```sh
git clone https://github.com/carl0srmz/lookoutEX
cd lookoutEX
./install.sh
```

This puts the program in `~/.local/bin/lookoutex` and adds **LookoutEX** to your app menu. [`packaging/`](packaging) has the scripts that build every release file from one Linux machine.

## Usage

1. Press **Add +** and choose **Screen or window** or **Camera**. Repeat to add more.
2. Size the camera and timer: drag on the preview (left half for the timer, right half for the camera) or use **Smaller** / **Bigger**.
3. Choose how often to capture, then press **Start Recording**.
4. When you are done, press **Finish** to make the video, or **Save for later** to continue another time.

<p align="center">
  <img src="docs/screenshots/add-menu.png" width="320" alt="The Add + menu offering a screen or a camera">
  &nbsp;&nbsp;
  <img src="docs/screenshots/resume-popup.png" width="320" alt="Popup offering to resume an unfinished recording">
</p>

### Your recordings

**Current recordings** holds unfinished ones, to resume or finish. **Finalized recordings** lists your videos.

<p align="center">
  <img src="docs/screenshots/current.png" width="420" alt="Unfinished recordings with Resume and Finish buttons">
  <br>
  <img src="docs/screenshots/finalized.png" width="420" alt="Finished videos with Play and Folder buttons">
</p>

## FAQ

**How long will my video be?**
Video length = recorded time ÷ speed. One hour at 60× is one minute; at 3× it is twenty minutes.

**What happens if my computer shuts down mid-recording?**
Each frame is written to disk as it is captured, so at most the last few seconds are lost. Open LookoutEX again and it offers to resume. You pick the screen again, because screen sharing does not survive a restart.

**Where are my files?**

| | Linux | Windows | macOS |
|---|---|---|---|
| Finished videos | `~/Videos/LookoutEX` | `Videos\LookoutEX` | `~/Movies/LookoutEX` |
| Unfinished recordings | `~/.local/share/lookoutex` | `%LOCALAPPDATA%\lookoutex` | `~/Library/Application Support/lookoutex` |
| Settings | `~/.config/lookoutex` | `%APPDATA%\lookoutex` | `~/Library/Application Support/lookoutex` |

**How do I delete an unfinished recording?**
Delete its folder in `recordings`, inside the unfinished recordings folder above.

**Can it record sound?**
No. LookoutEX makes silent timelapses.

## Development

```sh
cargo test                    # needs ffmpeg (for ffprobe)
cargo test -- --ignored       # also uses your real webcam and display
RUST_LOG=debug cargo run -p lookoutex
```

| Path | Contents |
|---|---|
| `app/` | The window, recorder, timer and saved recordings |
| `core/` | Screen capture on each system, and the camera overlay |
| `packaging/` | Scripts that build the release files |
| `vendor/` | Patched [GPUI](https://gpui.rs) crates |

Bug reports and pull requests are welcome in [issues](https://github.com/carl0srmz/lookoutEX/issues).

## Acknowledgements

- Derived from [hackclub/lookout](https://github.com/hackclub/lookout). LookoutEX is not affiliated with its authors.
- Video is encoded with Cisco's [OpenH264](https://github.com/cisco/openh264) ([BSD-2-Clause](docs/licenses/OpenH264.txt)).
- The timer is [livesplit-core](https://github.com/LiveSplit/livesplit-core) (MIT / Apache-2.0).
- The interface is built with [GPUI](https://gpui.rs).

## License

[AGPL-3.0](LICENCE)
