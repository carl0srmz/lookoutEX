# LookoutEX

Records your screen and webcam to a timelapse MP4 on your own computer. No account, no server, no uploads.

Pick a screen or window, optionally a camera too, then drag on the preview to size the camera. Frames are played back at 30 fps; choose how often one is captured, from every 2 seconds (60× speed) to every 0.1 seconds (3×, smoothest, bigger files). An optional LiveSplit timer ([livesplit-core](https://github.com/LiveSplit/livesplit-core), MIT/Apache-2.0) counts in the bottom-left corner, excluding pauses. Videos are saved to `~/Videos/LookoutEX/`.

Press **Finish** to make the MP4, or **Save for later** to keep adding to it. Closing the app or shutting down also keeps the recording (at most the last few seconds are lost); resume it from **Current recordings**. Unfinished recordings live in `~/.local/share/lookoutex/recordings/`.

## Build and install (Linux)

Needs Rust and GStreamer with `x264enc` (`gst-plugins-good`, `gst-plugins-ugly`, `gst-plugin-pipewire`).

```sh
./install.sh
```

## Origin

Derived from [hackclub/lookout](https://github.com/hackclub/lookout), licensed AGPL-3.0 (see `LICENCE`). This project is not affiliated with its authors. `vendor/` holds patched GPUI crates.
