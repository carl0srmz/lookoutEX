<p align="center">
  <img src="docs/logo.svg" width="128" alt="LookoutEX logo">
</p>

<h1 align="center">LookoutEX</h1>

Records your screen and webcam to a timelapse MP4 on your own computer. No account, no server, no uploads.

Pick a screen or window, optionally a camera too, then drag on the preview to size the camera. Frames are played back at 30 fps; choose how often one is captured, from every 2 seconds (60× speed) to every 0.1 seconds (3×, smoothest, bigger files). An optional LiveSplit timer ([livesplit-core](https://github.com/LiveSplit/livesplit-core), MIT/Apache-2.0) counts in the bottom-left corner, excluding pauses. Videos are saved to `~/Videos/LookoutEX/`.

Press **Finish** to make the MP4, or **Save for later** to keep adding to it. Closing the app or shutting down also keeps the recording (at most the last few seconds are lost); resume it from **Current recordings**. Unfinished recordings live in `~/.local/share/lookoutex/recordings/`.

## Screenshots

| Pick what to record | Recording, with the timer | Resume on launch |
|---|---|---|
| <img src="docs/screenshots/new-recording.png" width="270" alt="Choosing a screen and the capture rate"> | <img src="docs/screenshots/recording.png" width="270" alt="A recording in progress with the green timer in its bottom-left corner"> | <img src="docs/screenshots/resume-popup.png" width="270" alt="Popup offering to resume an unfinished recording"> |

| Current recordings | Finalized recordings |
|---|---|
| <img src="docs/screenshots/current.png" width="400" alt="Unfinished recordings with Resume and Finish buttons"> | <img src="docs/screenshots/finalized.png" width="400" alt="Finished videos with Play and Folder buttons"> |

## Build and install (Linux)

Needs Rust and GStreamer with `x264enc` (`gst-plugins-good`, `gst-plugins-ugly`, `gst-plugin-pipewire`).

```sh
./install.sh
```

## Origin

Derived from [hackclub/lookout](https://github.com/hackclub/lookout), licensed AGPL-3.0 (see `LICENCE`). This project is not affiliated with its authors. `vendor/` holds patched GPUI crates.
