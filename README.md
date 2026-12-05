<p align="center">
  <img src="apm-logo.png" alt="Aya Playlist Maker logo">
</p>

# Aya Playlist Maker - APM

**THIS PROJECT IS VIBECODED!!! MORE INFO AT THE BOTTOM**

APM is an app for Windows and Linux that helps people create live, m3u playlists with multiple features alongside being very easy to use and very low on ram usage due to being coded in rust.

## How does APM work?

You can create a new profile stream (you can also save these profiles as .apm files and save and load them as needed) and add videos, the videos are listed in the bar on the right side of the screen and the ones that play on top play first and they then go lower. (i.e. the 1st video on top plays first, then the one below it and so on. There isnt a limit on how many videos)

You can double click a video on the list to enter the videos settings, such as being able to trim the length of the video for the playlist (this is an ease of use feature for APM, does not affect the actual file. This gets rid of the issue to re-edit the video and render it again.)

If you have 2 of the same videos in the playlist thats fine too!! They act completely separate of each other and you can enter one of their settings and that doesn't affect the other video

Another feature is the preview, with the right side of the screen being for the playout. The other side is a preview of the playlist so you can check if it looks alright.

Alongside the preview, there are watermarks! You can get an image file and the program prompts you to where you want to put it, unlike other programs where you need to manually put the numbers in APM’s way it's completely visual. A screen pops up with a 16:9 screen and your image, you can scale your image however you want till it looks right for you! Click okay and then boom your watermark is set. You can always modify your watermark or change the image later, the watermark will show up on every video in the playlist. However in a videos settings you can check a box for it not to show up on that SPECIFIC video.

After your done setting up your playlist, your device will stream it locally and you can access that stream with a .m3u file the app gives you. Then play with vlc or a program of your choosing and then boom!! When your streaming there are a few options APM gives you, such as starting the stream over again and ending it.

Thats the jist basically.

As said earlier, APM only supports 16:9 things and if videos not in 16:9 are inserted they are letterboxed. The watermark stays put regardless of leterboxing.

Keep in mind APM is vibecoded! I mainly made this for personal use but PLEASE make sure to remember that i vibecoded this!! I dont plan for any updates but if you want to you can download the source and make your own!!

## How to build from source

### Linux

To build on linux, you need rust (1.81 or higher) and ffmpeg

```bash
sudo apt install ffmpeg build-essential pkg-config libxkbcommon-dev libwayland-dev \
  libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libgtk-3-dev libssl-dev
cargo run --release
```

To make the .deb (needs imagemagick)

```bash
./build-deb.sh
```

### Windows

To build on windows, you need rust, visual studio c++ build tools, an ffmpeg essentials build and Inno Setup!!

In powershell

```powershell
powershell -ExecutionPolicy Bypass -File .\build-windows.ps1 -FfmpegDir "C:\path\to\ffmpeg-folder"
```

This builds APM, if Inno isnt installed it will not build the installer.

### Apm-cli

Apm-cli is a even more lightweight version of apm you can use in the command line

```bash
cargo run --bin apm-cli -- play my-playlist.apm
```
