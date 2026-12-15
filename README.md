# YT Library

A small, modern desktop app (Windows / macOS / Linux) that downloads YouTube videos with
[yt-dlp](https://github.com/yt-dlp/yt-dlp) and files them into one folder per creator.

    <library>/<creator>/<title> [<id>].mp4
                        <title> [<id>].jpg        (thumbnail, shown in the UI)
                        <title> [<id>].info.json  (title / duration metadata)

## Requirements
- Rust (stable) to build
- `yt-dlp` and `ffmpeg` on your PATH (or set the yt-dlp path in Settings)
- Linux only: a working GL/Wayland/X11 stack (and `xdg-desktop-portal` for the folder picker)

## Build & run
    cargo run --release

## Features
- Paste one or more links -> queued, live progress, cancel
- Auto-sorted by creator (sidebar lists every creator with a count)
- Thumbnail grid, search, sort, click to play in your default player
- Right-click a card: Play / Show in folder / Delete
- Quality: best, 1080p, 720p, audio-only (mp3); optional whole-playlist downloads
- Settings are stored in your OS config dir (`yt-library/settings.json`)
