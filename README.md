# neri-play

English · [Русский](README.ru.md)

A video and music player for Wayland: its own window and controls, and everything about formats
left to libmpv, loaded at start: every container and codec ffmpeg knows, hardware decoding,
subtitles, audio tracks, streams by URL. Part of the [Neri](https://github.com/HamzaAkramv15/neri)
desktop, and works on its own on any Wayland compositor: no neri shell needed.

| neutral look (`plain`) | pixel look (`neri`) |
|---|---|
| ![neri-play in the neutral look](.github/assets/plain.png) | ![neri-play in the pixel look](.github/assets/pixel.png) |

## What it does

- Plays a file, a folder (as a playlist in natural name order) or a URL; music gets its cover.
- Remembers where you stopped, with the audio and subtitle tracks (forgotten after a year unopened).
- Speed, frame stepping, loop, a sharp «pixel» scaling for pixel art and old games, a frame saved as
  PNG into Pictures.
- Shows up as an MPRIS player on the session bus (`playerctl`, media keys and the Neri bar's media
  widget can see and control it; local D-Bus only).
- Keeps the screen awake while playing, hides the cursor, shows the letterbox in the theme's colour.

## Install

**One file** (x86_64, glibc 2.34 or newer) and libmpv from your distribution (`mpv` or `libmpv`):

```sh
curl -LO https://github.com/HamzaAkramv15/neri/releases/latest/download/neri-play
chmod +x neri-play
./neri-play install
```

No Rust and no root. `install` asks the language, the look and whether video and music should open
in it by default, lists what it will change and writes into `~/.local` only after your yes (`--yes`
takes the defaults, `--all` says yes to every question).

**From source** (Rust 1.89 or newer): `git clone https://github.com/HamzaAkramv15/neri-play`, then
`cargo build --release --locked` and `target/release/neri-play install`. libmpv is not needed to
build: it is opened at run time. The drawing library, neri-px, comes with the build from the
[Neri](https://github.com/HamzaAkramv15/neri) repository.

It needs wayland, libxkbcommon and libmpv (`neri-play deps`); `neri-play uninstall` takes
everything back.

## Use

```sh
neri-play [FILE|FOLDER|URL…]
neri-play shot -o DIR       # the window as PNG without Wayland and without mpv
NERI_PLAY_OPTS="hwdec=no,sub-font-size=40" neri-play film.mkv   # any mpv option
```

neri-play does not read mpv's own `mpv.conf`: `NERI_PLAY_OPTS` takes `key=value` pairs separated
by commas.

| Keys | |
|---|---|
| Space or K, Enter or F | pause, full screen |
| ←, →, J | seek back and forward, 10 seconds back |
| ↑, ↓, M | volume, mute |
| PageUp, PageDown or P, N | previous and next in the folder |
| [, ], Backspace | slower, faster, normal speed |
| , and . | a frame back and forward |
| A, S, L | next audio track, next subtitles, loop the file |
| X, C, I, E | pixel scaling, save the frame, details, open its folder |
| Home, Esc or Q | from the start, close |
| T | sleep timer: stops playback after 15, 30, 45, 60 or 90 minutes (the button in the bar does the same) |
| B | repeat a section: first press sets the start A, second the end B, third clears it |
| H, Shift+N, Shift+P | list of chapters (when the file has them; click a row to go there), next and previous chapter |
| Z, Shift+Z, Ctrl+Z | subtitles 0.1 s earlier, 0.1 s later, back to no delay |

| U | the queue: click a row to play it, arrows move it, the cross takes it out (not the one that plays); buttons save the queue as an `.m3u` playlist (you choose the folder in the Files dialog) or open one |
| G | sound presets: flat, bass, treble, voice (ffmpeg filters inside mpv), and a switch for gapless playback (on by default, kept between runs in `~/.local/state/neri/play/prefs`) |

A `.m3u` or `.m3u8` file given to `neri-play` (or opened from Files) becomes the queue; relative paths are relative to the playlist.

| O | the music library: choose folders on the "folders" tab (Files' dialog, local folders only, kept in the same `prefs` file), then browse **albums** or **artists** and click to play (it replaces the queue); the wheel scrolls |

The library reads tags from mp3 (ID3v2.3/2.4) and FLAC (Vorbis comments) itself; for other formats, and wherever a tag is missing, it uses the folder layout `Artist/Album/Track` (a single folder level is an album with an unknown artist; "CD 2" folders are not albums). An "album artist" tag keeps a compilation together. Hidden folders are skipped and links to folders are not followed. A `cover.jpg`, `folder.png` or similar beside the files is passed to MPRIS (`mpris:artUrl`), so the shell's widget can show it; embedded pictures and drawing covers in the window are not done yet.

The speed you set with `[`, `]` or Backspace is remembered for the folder (in
`~/.local/state/neri/play/speeds.tsv`) and used the next time something from that folder plays;
normal speed is not stored. The sleep timer lives for the run only.

Other programs control the player over MPRIS (`playerctl`, the shell's media widget): play, pause,
seek, volume, speed (`Rate`) and repeat (`LoopStatus`: none, this file, the whole list). Shuffle is
not offered.

## Look and themes

Without any configuration it takes a neutral look: the system font, rounded corners, soft shadows,
light or dark as your system is set. Every part of it can be changed in two files, and the window
restyles itself the moment you save them:

| File | What |
|---|---|
| `~/.config/neri/style.json` | the look of every neri program: write a theme once, all of them take it |
| `~/.config/neri/style.play.json` | what neri-play does differently (only those keys) |

| Key | Values |
|---|---|
| `preset` | `plain` (neutral) or `neri` (pixel art: whole pixels, notched corners, the Tiny5 font inside the binary) |
| `palette`, `accent` | `blood`, `ash`, `sakura`, `amber`, `venom`, `ice`, `dusk`; or any `#rrggbb`: the rest of the palette is made from it |
| `light` | `true` or `false`; absent: as the system |
| `corners`, `radius` | `notch`, `round` or `square`; the radius in pixels |
| `shadow`, `bevel` | `hard`, `soft` or `none`; a raised edge on buttons |
| `reveal` | how panels appear: `fade`, `none`, `dither`, `scan`, `noise`, `wipe`, `blocks` |
| `font` | a font family |
| `animations`, `animSpeed` | on or off; their length (0.5 fast, 2 slow) |
| `colors` | any of `bg panel surface surfaceHi codeBg border dim accent deep glow bright selection text textDim textFaint onAccent textHi ok warn` |
| `lang` | `ru`, `en`, `pt-BR`, `es`, `de`, `fr`, `uk`, `pl`; empty: as the system |

For example the controls in the pixel look and the theme's red: `{ "preset": "neri", "palette":
"blood" }`, or square and flat: `{ "preset": "plain", "corners": "square", "shadow": "none" }`.
Inside the neri desktop the shell writes `style.json` itself; `style.play.json` still wins.

## License

MIT
