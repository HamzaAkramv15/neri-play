// neri-play — видео и музыка в пиксельном стиле шелла neri. Своё окно и интерфейс, а всё, что
// касается форматов, — у libmpv (загружается при запуске): любые контейнеры и кодеки, что знает
// ffmpeg, аппаратное декодирование, субтитры, дорожки, потоки по ссылке. Помнит, где остановился.
//
//   neri-play [ФАЙЛ|ПАПКА|URL…]
//   neri-play shot [-o ПАПКА] [--lang en]    снимки окна в PNG без Wayland и без mpv

mod setup;
mod app;
mod extras;
mod i18n;
mod mpris;
mod library;
mod mpv;
mod queue;
mod play;

pub use neri_px::{font, gfx, icons, look, paths, theme, ui};

use std::path::PathBuf;

fn main() {
    neri_px::paths::migrate_legacy();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(c) = neri_px::install::dispatch(&setup::SPEC, &args) {
        std::process::exit(c);
    }
    match args.first().map(|s| s.as_str()) {
        Some("--version") => {
            println!("neri-play {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Some("-h") | Some("--help") => {
            println!("neri-play [FILE|DIR|URL…] | install | uninstall | deps | shot [-o DIR] [--lang en]\n\nkeys: space pause · ←/→ 5 s (shift 1 s, ctrl 30 s) · ↑/↓ volume · f fullscreen · m mute\n      n/p next/previous · [ ] speed · t sleep timer · b A-B loop · h chapters · o library · u queue · g equalizer · z/Z subtitle delay · a audio · s subtitles · l repeat · x pixel scaling\n      c save frame · , . frame step · 1…9 jump to 10…90 % · i details · q quit");
            return;
        }
        Some("shot") => std::process::exit(shot(&args[1..])),
        _ => {}
    }
    // через 15 с старт позади и окно открыто: код старта — из памяти (neri_px::shed_code)
    neri_px::shed_code_later(15);
    let look = look::Look::load("play");
    neri_px::motion::set_enabled(look.motion.enabled);
    i18n::set(&look.lang);
    let items: Vec<String> = args.into_iter().filter(|a| !a.starts_with('-') || a == "-").collect();
    // ссылки (http, rtsp…) — как есть; file:// и пути — файлами
    let urls: Vec<PathBuf> = items.iter().filter(|a| a.contains("://") && !a.starts_with("file://")).map(PathBuf::from).collect();
    let paths: Vec<PathBuf> = items.iter().filter(|a| !a.contains("://") || a.starts_with("file://")).map(|a| icons::uri_path(a).unwrap_or_else(|| PathBuf::from(a))).map(|p| if p.is_relative() { std::env::current_dir().unwrap_or_default().join(p) } else { p }).collect();
    // один файл — вся его папка по порядку; папка — её видео и музыка; несколько — как дали
    // a playlist file (.m3u): its entries are the queue
    let playlist = if paths.len() == 1 && urls.is_empty() && queue::is_playlist(&paths[0]) { Some(queue::load(&paths[0])) } else { None };
    let (list, idx) = if let Some(pl) = playlist {
        match pl {
            Ok(l) => (l, 0),
            Err(e) => {
                eprintln!("neri-play: {e}");
                (vec![], 0)
            }
        }
    } else if !urls.is_empty() {
        let mut l = urls;
        l.extend(paths);
        (l, 0)
    } else {
        match paths.len() {
            0 => (vec![], 0),
            1 if paths[0].is_dir() => (play::siblings(&paths[0]), 0),
            1 => {
                let l = play::siblings(&paths[0]);
                match l.iter().position(|x| x == &paths[0]) {
                    Some(i) => (l, i),
                    None => (vec![paths[0].clone()], 0),
                }
            }
            _ => (paths, 0),
        }
    };
    std::process::exit(app::run(play::P::new(look, list, idx)));
}

/// offscreen-снимки: кадр-заглушка, панели, сведения, музыка без обложки
fn shot(args: &[String]) -> i32 {
    let mut out = PathBuf::from("shots");
    let mut lang = String::new();
    let mut mode: Option<bool> = None;
    let mut scale = 1.0f32;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-o" => out = it.next().map(PathBuf::from).unwrap_or(out),
            "--lang" => lang = it.next().cloned().unwrap_or_default(),
            "--theme" => mode = it.next().map(|m| m == "light"),
            "--scale" => scale = it.next().and_then(|v| v.parse().ok()).unwrap_or(1.0),
            _ => {}
        }
    }
    let mut look = look::Look::load_mode("play", mode);
    look.animations = false;
    look.motion = neri_px::motion::Motion::off();
    neri_px::motion::set_enabled(false);
    if !lang.is_empty() {
        look.lang = lang.clone();
    }
    i18n::set(&look.lang);
    // русская надпись без перевода — ошибка на любом языке, кроме русского; `--fit`: надписи, которым тесно
    let audit = !matches!(neri_px::i18n::normalize(&lang), "ru" | "");
    i18n::audit(audit);
    neri_px::gfx::watch_text(args.iter().any(|a| a == "--fit"));
    let _ = std::fs::create_dir_all(&out);
    let mut fonts = font::Fonts::with(look.font("view"));
    let mut ic = icons::Icons::new("");
    let mut bad = 0;
    let t = look.theme;
    for target in ["video", "paused", "info", "music", "error", "chapters", "queue", "sound", "library", "no-files", "denied", "offline", "output", "loading", "confirm"] {
        let list = vec![PathBuf::from("/home/me/Videos/Pixel Days — 02.mkv"), PathBuf::from("/home/me/Videos/Pixel Days — 03.mkv")];
        let mut p = play::P::new(look.clone(), list, 0);
        p.born = std::time::Instant::now() - std::time::Duration::from_secs(5);
        p.w = 1000;
        p.h = 600;
        p.loaded = true;
        p.video = !matches!(target, "music" | "error" | "no-files" | "denied" | "offline" | "output" | "loading" | "confirm");
        p.dur = 1504.0;
        p.pos = 612.0;
        p.cache = 40.0;
        p.vw = 1920;
        p.vh = 1080;
        p.vcodec = "hevc".into();
        p.acodec = "opus".into();
        p.hwdec = "nvdec-copy".into();
        p.fps = 23.976;
        p.format = "mkv".into();
        p.size = 734_003_200;
        p.tracks = (4, 0);
        p.sid = "1".into();
        p.ptr = Some((420.0, 553.0));
        match target {
            "paused" => p.paused = true,
            "info" => p.info = true,
            "music" => {
                p.title = "Night Drive".into();
                p.artist = "neri".into();
                p.vcodec.clear();
            }
            "error" => p.err = Some("unrecognized file format".into()),
            "no-files" => {
                p.list.clear();
                p.err = Some("нет файлов".into());
            }
            "denied" => p.err = Some("Permission denied".into()),
            "offline" => p.err = Some("HTTP error 503 Service Unavailable".into()),
            "output" => p.err = Some("audio/video output initialization failed".into()),
            "loading" => p.loaded = false,
            "confirm" => {
                p.prefs.library = vec![PathBuf::from("/home/me/Music"), PathBuf::from("/mnt/disk/Albums")];
                p.lib_tab = 2;
                p.lib_panel = true;
                p.confirm = Some((0, neri_px::states::Confirm::default()));
            }
            "queue" => {
                p.list = ["Night Drive.flac", "Slow Tide.flac", "Glass Rooms.mp3", "https://radio.example/stream", "Last Train Home.ogg"].iter().map(|n| PathBuf::from(format!("/home/me/Music/{n}"))).collect();
                p.list[3] = PathBuf::from("https://radio.example/stream");
                p.idx = 1;
                p.queue_panel = true;
            }
            "library" => {
                let t = |a: &str, al: &str, n: u32| library::Track { path: PathBuf::from(format!("/home/me/Music/{a}/{al}/{n}.flac")), title: n.to_string(), artist: a.into(), album: al.into(), track: n, disc: 1, ..Default::default() };
                let mut v = vec![];
                for (a, al, c) in [("Aurora Vale", "Glass Rooms", 9), ("Aurora Vale", "Slow Tide", 11), ("Night Drive", "Neon Roads", 8), ("Night Drive", "After Hours", 7), ("Paper Moons", "Small Hours", 10), ("", "Mixtape", 6)] {
                    for n in 1..=c {
                        v.push(t(a, al, n));
                    }
                }
                p.lib = library::Library::build(v);
                p.lib_scanned = true;
                p.prefs.library = vec![PathBuf::from("/home/me/Music")];
                p.lib_panel = true;
            }
            "sound" => {
                p.eq = extras::Eq::Bass;
                p.sound_panel = true;
            }
            "chapters" => {
                p.chapters = [(0.0, "Opening"), (95.0, ""), (310.0, "The long way round"), (612.0, "Interview"), (980.0, "Credits")].iter().map(|(t, s)| extras::Chapter { t: *t, title: s.to_string() }).collect();
                p.chap_panel = true;
                p.ab = extras::AbLoop::Both(540.0, 700.0);
                p.sleep.press(std::time::Instant::now());
                p.speed = 1.5;
            }
            _ => {}
        }
        let (w, h) = (p.w, p.h);
        let (pw, ph) = neri_px::gfx::phys(w, h, scale as f64);
        let mut buf = vec![0u32; (pw * ph) as usize];
        // «кадр»: закат из полос палитры
        if p.video {
            for y in 0..h {
                let k = y as f32 / h as f32;
                let c = t.bg.lerp(t.red, k * 0.8).lerp(t.ember, (k - 0.6).max(0.0));
                buf[(y * w) as usize..((y + 1) * w) as usize].fill(c.0 | 0xff00_0000);
            }
        }
        {
            let mut ui = play::Ui { cv: gfx::Canvas::scaled(&mut buf, w, h, scale), f: &mut fonts, ic: &mut ic, t, zones: vec![], ptr: p.ptr, down: false, anim: false, blink: true, tr: i18n::tr };
            play::draw(&mut ui, &p, w, h, !p.video);
        }
        let mut rgba = Vec::with_capacity(buf.len() * 4);
        for px in &buf {
            rgba.extend_from_slice(&[(px >> 16) as u8, (px >> 8) as u8, *px as u8, 255]);
        }
        let path = out.join(format!("{target}.png"));
        let _ = image::save_buffer(&path, &rgba, pw as u32, ph as u32, image::ColorType::Rgba8);
        println!("{}", path.display());
        for p in neri_px::gfx::fit_report() {
            println!("  layout [{target}]: {p}");
            bad = 1;
        }
        if audit {
            for m in i18n::take_missed() {
                println!("  untranslated [{target}]: {m}");
                bad = 1;
            }
        }
    }
    bad
}
