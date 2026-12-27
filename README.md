# Video Converter

Drop videos on the window, pick a format, press **Convert**. For Windows 10 and 11.

![The window with the format menu open](assets/screenshot.png)

## Install

1. Download **Video-Converter-Setup.exe** from the [latest release](https://github.com/straightupali/video-converter/releases/latest).
2. Run it and click through.

The setup downloads FFmpeg (62 MB) by itself, so you need internet while installing. No admin rights needed. Windows may warn about an "unknown publisher" because the installer isn't code-signed: click **More info**, then **Run anyway**.

To remove it: Windows Settings > Apps > Video Converter. Your videos are not touched.

## What it can do

- **Opens any video FFmpeg can read** and converts it to MP4, MKV, MOV, WEBM, AVI, WMV, M4V, FLV, TS, MPG, 3GP, OGV, GIF, or only the sound as MP3, M4A or WAV.
- **Copies without quality loss** when the new format allows it, which takes seconds.
- **Many at once:** drop files or a whole folder, rename each one, watch the time left, stop any of them.
- **Enhance picture:** removes light grain and sharpens edges. It is a light clean-up, not AI.
- **Smoother motion:** doubles the frame rate by making new frames. Quick with an NVIDIA RTX card, slow without one.
- **Never overwrites:** a name that is taken becomes `name (1)`.

Hover over anything in the app for an explanation.

## Build it yourself

You need [Rust](https://rustup.rs) and FFmpeg:

```powershell
winget install Gyan.FFmpeg
cargo run --release
```

- Tests: `cargo test` makes tiny clips and converts them to every format, in about 30 seconds.
- Installer: `powershell -ExecutionPolicy Bypass -File build_setup.ps1` (also needs [Inno Setup](https://jrsoftware.org/isinfo.php) 6.5 or newer).
- New format: add one entry to `FORMATS` in `src/convert.rs`.

## Credits

All converting is done by [FFmpeg](https://ffmpeg.org) (GPL). The setup downloads the Windows build made by [Gyan Doshi](https://www.gyan.dev/ffmpeg/builds/). The window is made with [egui](https://github.com/emilk/egui).
