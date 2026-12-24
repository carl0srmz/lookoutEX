# LookoutEX

Records your screen and webcam to a timelapse MP4 on your own computer. No account, no server, no uploads.

Pick a screen or window, optionally a camera too, then drag on the preview to size the camera. One frame is captured every 2 seconds and played back at 30 fps. Videos are saved to `~/Videos/LookoutEX/`.

## Build and install (Linux)

Needs Rust and GStreamer with `x264enc` (`gst-plugins-good`, `gst-plugins-ugly`, `gst-plugin-pipewire`).

```sh
./install.sh
```

## Origin

Derived from [hackclub/lookout](https://github.com/hackclub/lookout), licensed AGPL-3.0 (see `LICENCE`). This project is not affiliated with its authors. `vendor/` holds patched GPUI crates.
