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
  <img src="https://img.shields.io/badge/platform-Linux-333" alt="Platform: Linux">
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
- 🔒 **Local only.** Videos are plain MP4 files in `~/Videos/LookoutEX/`.

## Installation

LookoutEX is built from source. It is developed on Arch Linux with KDE Plasma; other distributions need the equivalent packages.

**1. Install the requirements** (Arch):

```sh
sudo pacman -S --needed rust git base-devel pipewire gstreamer gst-plugins-base \
  gst-plugins-good gst-plugins-ugly gst-plugin-pipewire
```

**2. Build and install:**

```sh
git clone https://github.com/carl0srmz/lookoutEX
cd lookoutEX
./install.sh
```

This puts the program in `~/.local/bin/lookoutex` and adds **LookoutEX** to your app menu. The first build takes several minutes.

**Uninstall:**

```sh
rm ~/.local/bin/lookoutex ~/.local/share/applications/lookoutex.desktop
```

Your videos and unfinished recordings are left in place.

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

| What | Where |
|---|---|
| Finished videos | `~/Videos/LookoutEX/` |
| Unfinished recordings | `~/.local/share/lookoutex/recordings/` |
| Settings | `~/.config/lookoutex/state.json` |

**How do I delete an unfinished recording?**
Delete its folder in `~/.local/share/lookoutex/recordings/`.

**Can it record sound?**
No. LookoutEX makes silent timelapses.

**Does it run on macOS or Windows?**
No, Linux only.

## Development

```sh
cargo test                    # needs ffmpeg (for ffprobe)
cargo test -- --ignored       # also uses your real webcam and display
RUST_LOG=debug cargo run -p lookoutex
```

| Path | Contents |
|---|---|
| `app/` | The window, recorder, timer and saved recordings |
| `core/` | Screen capture (PipeWire and X11) and the camera overlay |
| `vendor/` | Patched [GPUI](https://gpui.rs) crates |

Bug reports and pull requests are welcome in [issues](https://github.com/carl0srmz/lookoutEX/issues).

## Acknowledgements

- Derived from [hackclub/lookout](https://github.com/hackclub/lookout). LookoutEX is not affiliated with its authors.
- The timer is [livesplit-core](https://github.com/LiveSplit/livesplit-core) (MIT / Apache-2.0).
- The interface is built with [GPUI](https://gpui.rs).

## License

[AGPL-3.0](LICENCE)
