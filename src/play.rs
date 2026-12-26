// Состояние плеера и его интерфейс. mpv (app.rs) сообщает свойства сюда, ввод превращается в
// команды mpv (`Fx::Cmd`). Рисуется поверх кадра: верхняя полоса с названием, внизу — шкала
// времени из клеток, кнопки, громкость; всё прячется, пока видео идёт и мышь не двигается.

use crate::font::PX;
use crate::gfx::{BoxStyle, R};
use crate::ui::{Cur, Tone};
use neri_px::orbit;
use neri_px::states::{self, Ask, Confirm, Size, State};
use std::path::{Path, PathBuf};
use crate::extras::{self, AbLoop, Chapter, Eq, Prefs, Sleep, Speeds};
use std::time::Instant;

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Block,
    Bg,
    Seek,
    Vol,
    Btn(&'static str),
    /// a row of the chapter list
    Chap(usize),
    /// a button inside a queue row: the entry and what it does ("go", "up", "down", "del")
    Q(usize, &'static str),
    /// a sound preset of the sound panel
    Eq(usize),
    /// a row of the music library: what it is ("album", "artist", "folder", "remove") and which
    Lib(usize, &'static str),
}

impl neri_px::ui::Action for Act {
    fn block() -> Self {
        Act::Block
    }
}
pub type Ui<'a, 'b> = neri_px::ui::Ui<'a, 'b, Act>;

#[derive(Clone, Debug, PartialEq)]
pub enum Fx {
    Close,
    Fullscreen(bool),
    Cmd(Vec<String>),
    Set(&'static str, String),
    /// ask for a playlist file and save the queue there / read one
    QueueSave,
    QueueOpen,
    /// ask for video or music files to open (the empty screen's button)
    OpenMedia,
    /// scan these folders for music
    LibScan(Vec<PathBuf>),
    /// ask for a music folder
    LibAdd,
}

/// что открывается: видео и музыка
pub const EXT: &[&str] = &[
    "mkv", "mp4", "m4v", "webm", "avi", "mov", "wmv", "flv", "mpg", "mpeg", "m2ts", "mts", "ts", "3gp", "3g2", "ogv", "vob", "divx", "rm", "rmvb", "asf", "f4v", "y4m", "mxf", "hevc", "h264", "av1", "ivf",
    "mp3", "flac", "ogg", "oga", "opus", "m4a", "m4b", "aac", "wav", "wma", "alac", "ape", "wv", "mka", "aiff", "aif", "dsf", "dff", "tta", "mpc", "spx", "ac3", "dts", "amr", "mid", "midi", "mod", "xm", "it", "s3m",
];

pub fn is_media(p: &Path) -> bool {
    p.extension().map(|e| EXT.contains(&e.to_string_lossy().to_lowercase().as_str())).unwrap_or(false)
}

/// видео и музыка той же папки, по имени (с числами по порядку: 2 < 10)
pub fn siblings(p: &Path) -> Vec<PathBuf> {
    let dir = if p.is_dir() { p.to_path_buf() } else { p.parent().map(|d| d.to_path_buf()).unwrap_or_default() };
    let mut v: Vec<PathBuf> = std::fs::read_dir(&dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && is_media(p)).collect()).unwrap_or_default();
    v.sort_by(|a, b| neri_px::paths::natural(&a.to_string_lossy(), &b.to_string_lossy()));
    v
}

const SPEEDS: &[f64] = &[0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0, 4.0];

pub struct P {
    pub look: crate::look::Look,
    pub list: Vec<PathBuf>,
    pub idx: usize,
    pub title: String,
    pub artist: String,
    pub pos: f64,
    pub dur: f64,
    pub cache: f64,
    pub paused: bool,
    pub buffering: bool,
    pub volume: f64,
    pub mute: bool,
    pub speed: f64,
    pub looping: bool,
    /// repeat the whole playlist (mpv loop-playlist)
    pub loop_pl: bool,
    pub sleep: Sleep,
    pub ab: AbLoop,
    pub speeds: Speeds,
    pub speeds_path: Option<PathBuf>,
    /// the folder whose remembered speed was applied last
    pub speed_dir: Option<PathBuf>,
    pub chapters: Vec<Chapter>,
    pub chap_panel: bool,
    pub sub_delay: f64,
    pub queue_panel: bool,
    pub lib_panel: bool,
    /// the danger card before a music folder leaves the library: which folder, and the focus
    pub confirm: Option<(usize, Confirm)>,
    pub cover_cache: Option<(PathBuf, Option<PathBuf>)>,
    pub lib: crate::library::Library,
    /// 0 albums, 1 artists, 2 folders
    pub lib_tab: u8,
    pub lib_scroll: usize,
    pub lib_scanned: bool,
    pub lib_scanning: bool,
    pub lib_skipped: usize,
    pub sound_panel: bool,
    pub eq: Eq,
    pub prefs: Prefs,
    pub prefs_path: Option<PathBuf>,
    pub pixel: bool,
    /// у файла есть картинка (видео или обложка)
    pub video: bool,
    pub loaded: bool,
    pub vw: i64,
    pub vh: i64,
    pub aid: String,
    pub sid: String,
    pub tracks: (i64, i64),
    /// поля вокруг кадра в пикселях буфера: сверху, снизу, слева, справа
    pub margins: [f64; 4],
    pub vcodec: String,
    pub acodec: String,
    pub hwdec: String,
    pub fps: f64,
    pub format: String,
    pub size: i64,
    pub err: Option<String>,
    pub info: bool,
    pub full: bool,
    pub toast: Option<(String, Instant)>,
    pub active_at: Instant,
    pub born: Instant,
    pub w: i32,
    pub h: i32,
    pub ptr: Option<(f64, f64)>,
    pub over_ui: bool,
    /// тянем шкалу времени: доля
    pub seek_drag: Option<f64>,
    pub fx: Vec<Fx>,
}

impl P {
    pub fn new(look: crate::look::Look, list: Vec<PathBuf>, idx: usize) -> P {
        let now = Instant::now();
        P {
            look,
            list,
            idx,
            title: String::new(),
            artist: String::new(),
            pos: 0.0,
            dur: 0.0,
            cache: 0.0,
            paused: false,
            buffering: false,
            volume: 100.0,
            mute: false,
            speed: 1.0,
            looping: false,
            loop_pl: false,
            sleep: Sleep::default(),
            ab: AbLoop::Off,
            speeds: Speeds::default(),
            speeds_path: None,
            speed_dir: None,
            chapters: vec![],
            chap_panel: false,
            sub_delay: 0.0,
            queue_panel: false,
            lib_panel: false,
            confirm: None,
            cover_cache: None,
            lib: Default::default(),
            lib_tab: 0,
            lib_scroll: 0,
            lib_scanned: false,
            lib_scanning: false,
            lib_skipped: 0,
            sound_panel: false,
            eq: Eq::Flat,
            prefs: Prefs::default(),
            prefs_path: None,
            pixel: false,
            video: false,
            loaded: false,
            vw: 0,
            vh: 0,
            aid: String::new(),
            sid: String::new(),
            tracks: (0, 0),
            margins: [0.0; 4],
            vcodec: String::new(),
            acodec: String::new(),
            hwdec: String::new(),
            fps: 0.0,
            format: String::new(),
            size: 0,
            err: None,
            info: false,
            full: false,
            toast: None,
            active_at: now,
            born: now,
            w: 960,
            h: 600,
            ptr: None,
            over_ui: false,
            seek_drag: None,
            fx: vec![],
        }
    }

    pub fn path(&self) -> Option<&PathBuf> {
        self.list.get(self.idx)
    }

    pub fn name(&self) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        self.path().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "neri-play".into())
    }

    pub fn win_title(&self) -> String {
        format!("{} — neri-play", self.name())
    }

    pub fn toast(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), Instant::now()));
    }

    fn cmd(&mut self, a: &[&str]) {
        self.fx.push(Fx::Cmd(a.iter().map(|s| s.to_string()).collect()));
    }

    /// панели видны: пауза, мышь недавно двигалась, курсор над ними, нет картинки
    pub fn ui_visible(&self) -> bool {
        self.ui_held() || self.ui_recent()
    }

    /// панели держит не время: пауза, музыка, мышь над ними, перемотка, ошибка
    fn ui_held(&self) -> bool {
        self.paused || !self.video || self.over_ui || self.seek_drag.is_some() || self.err.is_some()
    }

    fn ui_recent(&self) -> bool {
        self.active_at.elapsed().as_millis() < 2200
    }

    /// панели видны, но вот-вот спрячутся сами: тику надо успеть (иначе он раз в секунду)
    pub fn hide_soon(&self) -> bool {
        !self.ui_held() && self.ui_recent()
    }

    pub fn seek_rel(&mut self, s: f64) {
        self.cmd(&["seek", &format!("{s}"), "relative"]);
        self.active_at = Instant::now();
    }

    pub fn seek_frac(&mut self, k: f64, exact: bool) {
        if self.dur > 0.0 {
            let t = (k.clamp(0.0, 1.0) * self.dur).min(self.dur - 0.1).max(0.0);
            self.cmd(&["seek", &format!("{t:.3}"), if exact { "absolute+exact" } else { "absolute+keyframes" }]);
            self.pos = t;
        }
    }

    pub fn set_volume(&mut self, v: f64) {
        let v = v.clamp(0.0, 130.0).round();
        self.volume = v;
        self.fx.push(Fx::Set("volume", format!("{v}")));
        if self.mute && v > 0.0 {
            self.fx.push(Fx::Set("mute", "no".into()));
        }
        self.toast(crate::tf!("громкость {}%", "volume {}%", "volume {}%", v));
    }

    pub fn go(&mut self, d: i32) {
        if self.list.len() > 1 {
            self.cmd(&[if d > 0 { "playlist-next" } else { "playlist-prev" }, "force"]);
        }
    }

    fn set_speed(&mut self, d: i32) {
        let i = SPEEDS.iter().position(|s| (*s - self.speed).abs() < 0.01).unwrap_or(3) as i32;
        let n = if d == 0 { 3 } else { (i + d).clamp(0, SPEEDS.len() as i32 - 1) };
        self.set_speed_to(SPEEDS[n as usize]);
    }

    /// a speed the user chose (a key, a button or a controller over MPRIS): applied, shown and remembered for this folder
    pub fn set_speed_to(&mut self, s: f64) {
        let s = if s.is_finite() { s.clamp(extras::SPEED_MIN, extras::SPEED_MAX) } else { 1.0 };
        self.speed = s;
        self.fx.push(Fx::Set("speed", format!("{s}")));
        self.toast(crate::tf!("скорость ×{}", "speed ×{}", "velocidade ×{}", s));
        if let (Some(dir), Some(path)) = (self.speed_dir.clone(), self.speeds_path.clone()) {
            self.speeds.set(&dir, s);
            if let Err(e) = self.speeds.save(&path) {
                eprintln!("neri-play: the speed of the folder was not saved: {e}");
                self.toast(crate::tf!("скорость папки не сохранилась: {}", "the folder's speed was not saved: {}", "a velocidade da pasta não foi salva: {}", e));
            }
        }
    }

    /// a file is open: a new loop is not carried over, and a folder with its own speed plays at it
    pub fn file_loaded(&mut self) {
        self.ab = AbLoop::Off;
        self.chap_panel = false;
        let dir = self.path().and_then(|f| extras::speed_dir(f));
        if dir.is_some() && dir != self.speed_dir {
            let want = dir.as_ref().and_then(|d| self.speeds.get(d)).unwrap_or(1.0);
            self.speed_dir = dir;
            if (want - self.speed).abs() > 0.001 {
                self.speed = want;
                self.fx.push(Fx::Set("speed", format!("{want}")));
                self.toast(crate::tf!("скорость ×{}", "speed ×{}", "velocidade ×{}", want));
            }
        }
    }

    pub fn sleep_press(&mut self) {
        let m = self.sleep.press(Instant::now());
        self.toast(if m == 0 { crate::i18n::tr("таймер сна выключен").to_string() } else { crate::tf!("остановлю через {} мин", "will stop in {} min", "vai parar em {} min", m) });
    }

    /// called about once a second: when the time is up, playback stops
    pub fn sleep_tick(&mut self, now: Instant) {
        if self.sleep.fire(now) {
            if !self.paused {
                self.fx.push(Fx::Set("pause", "yes".into()));
            }
            self.toast(crate::i18n::tr("таймер сна: остановлено"));
            self.active_at = now;
        }
    }

    pub fn ab_press(&mut self) {
        match self.ab.press(self.pos) {
            Some(n) => {
                self.ab = n;
                let (a, b) = n.mpv_values();
                self.fx.push(Fx::Set("ab-loop-a", a));
                self.fx.push(Fx::Set("ab-loop-b", b));
                self.toast(match n {
                    AbLoop::A(t) => crate::tf!("начало отрезка {}", "loop start {}", "início do trecho {}", neri_px::clock(t)),
                    AbLoop::Both(a, b) => crate::tf!("повтор {} — {}", "repeating {} to {}", "repetindo {} a {}", neri_px::clock(a), neri_px::clock(b)),
                    AbLoop::Off => crate::i18n::tr("повтор отрезка выключен").to_string(),
                });
            }
            None => self.toast(crate::i18n::tr("конец отрезка должен быть позже начала")),
        }
    }

    /// next (1) or previous (-1) chapter
    pub fn chapter_step(&mut self, d: i32) {
        if self.chapters.is_empty() {
            self.toast(crate::i18n::tr("в файле нет глав"));
            return;
        }
        let to = if d > 0 { extras::next_chapter(&self.chapters, self.pos) } else { extras::prev_chapter(&self.chapters, self.pos) };
        if let Some(t) = to {
            self.cmd(&["seek", &format!("{t:.3}"), "absolute+exact"]);
            if let Some(i) = extras::chapter_at(&self.chapters, t) {
                let name = self.chapter_name(i);
                self.toast(name);
            }
        }
    }

    pub fn chapter_goto(&mut self, i: usize) {
        if let Some(c) = self.chapters.get(i) {
            let t = c.t;
            self.cmd(&["seek", &format!("{t:.3}"), "absolute+exact"]);
        }
    }

    pub fn chapter_name(&self, i: usize) -> String {
        match self.chapters.get(i) {
            Some(c) if !c.title.trim().is_empty() => c.title.clone(),
            _ => crate::tf!("глава {}", "chapter {}", "capítulo {}", i + 1),
        }
    }

    /// one panel at a time: opening one closes the others, opening the open one closes it
    pub fn open_panel(&mut self, which: &str) {
        let was = match which {
            "chapters" => self.chap_panel,
            "queue" => self.queue_panel,
            "library" => self.lib_panel,
            _ => self.sound_panel,
        };
        self.close_panels();
        match which {
            "chapters" => self.chap_panel = !was,
            "queue" => self.queue_panel = !was,
            "library" => {
                self.lib_panel = !was;
                // the first time it opens, the folders are read
                if self.lib_panel && !self.lib_scanned && !self.lib_scanning && !self.prefs.library.is_empty() {
                    self.lib_scan();
                }
            }
            _ => self.sound_panel = !was,
        }
    }

    pub fn lib_scan(&mut self) {
        self.lib_scanning = true;
        self.fx.push(Fx::LibScan(self.prefs.library.clone()));
    }

    /// the scan finished
    pub fn lib_done(&mut self, lib: crate::library::Library, skipped: usize) {
        self.lib = lib;
        self.lib_scanning = false;
        self.lib_scanned = true;
        self.lib_skipped = skipped;
        self.lib_scroll = 0;
    }

    fn save_prefs(&mut self) {
        if let Some(path) = self.prefs_path.clone() {
            let saved = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| neri_px::paths::write_atomic(&path, &self.prefs.render()));
            if let Err(e) = saved {
                let e = format!("{}: {e}", path.display());
                eprintln!("neri-play: preferences not saved: {e}");
                self.toast(crate::tf!("настройка не сохранилась: {}", "the setting was not saved: {}", "a configuração não foi salva: {}", e));
            }
        }
    }

    /// a folder was chosen: it joins the library (once) and the library is read again
    pub fn lib_add_folder(&mut self, dir: PathBuf) {
        if !dir.is_absolute() || self.prefs.library.contains(&dir) {
            return;
        }
        self.prefs.library.push(dir);
        self.save_prefs();
        self.lib_scan();
    }

    pub fn lib_remove_folder(&mut self, i: usize) {
        if i < self.prefs.library.len() {
            self.prefs.library.remove(i);
            self.save_prefs();
            self.lib_scan();
        }
    }

    /// click on a row of the library: an album or an artist replaces the queue and plays
    pub fn lib_play(&mut self, kind: &str, i: usize) {
        let files = if kind == "album" { self.lib.album_files(i) } else { self.lib.artist_files(i) };
        if files.is_empty() {
            return;
        }
        self.toast(crate::tf!("в очереди {} треков", "{} tracks queued", "{} faixas na fila", files.len()));
        self.queue_replace(files);
        self.lib_panel = false;
    }

    /// the cover beside the playing file (for MPRIS)
    pub fn cover(&mut self) -> Option<PathBuf> {
        let f = self.path()?.clone();
        if let Some((k, c)) = &self.cover_cache {
            if *k == f {
                return c.clone();
            }
        }
        let c = if f.to_string_lossy().contains("://") { None } else { f.parent().and_then(crate::library::cover_in) };
        self.cover_cache = Some((f, c.clone()));
        c
    }

    pub fn panel_open(&self) -> bool {
        self.chap_panel || self.queue_panel || self.sound_panel || self.lib_panel
    }

    pub fn close_panels(&mut self) {
        self.lib_panel = false;
        self.chap_panel = false;
        self.queue_panel = false;
        self.sound_panel = false;
    }

    /// move queue entry `i` one place up (-1) or down (1), in our list and in mpv's
    pub fn queue_move(&mut self, i: usize, d: i32) {
        let to = if d < 0 { i.checked_sub(1) } else { Some(i + 1) };
        let Some(to) = to else { return };
        if crate::queue::move_item(&mut self.list, &mut self.idx, i, to) {
            let (a, b) = crate::queue::mpv_move(i, to);
            self.cmd(&["playlist-move", &a.to_string(), &b.to_string()]);
        }
    }

    pub fn queue_remove(&mut self, i: usize) {
        if crate::queue::remove_item(&mut self.list, &mut self.idx, i) {
            self.cmd(&["playlist-remove", &i.to_string()]);
        } else if i == self.idx {
            self.toast(crate::i18n::tr("играющее убрать нельзя"));
        }
    }

    pub fn queue_play(&mut self, i: usize) {
        if i < self.list.len() && i != self.idx {
            self.cmd(&["playlist-play-index", &i.to_string()]);
        }
    }

    /// a playlist was read: it replaces the queue and plays from its first entry
    pub fn queue_replace(&mut self, list: Vec<PathBuf>) {
        if list.is_empty() {
            return;
        }
        self.cmd(&["loadfile", &list[0].to_string_lossy(), "replace"]);
        for f in &list[1..] {
            self.cmd(&["loadfile", &f.to_string_lossy(), "append"]);
        }
        self.list = list;
        self.idx = 0;
        self.loaded = false;
        self.err = None;
        self.chapters.clear();
    }

    pub fn set_eq(&mut self, e: Eq) {
        self.eq = e;
        self.fx.push(Fx::Set("af", e.mpv_af().to_string()));
        self.toast(crate::tf!("звук: {}", "sound: {}", "som: {}", crate::i18n::tr(e.label())));
    }

    pub fn toggle_gapless(&mut self) {
        self.prefs.gapless = !self.prefs.gapless;
        self.fx.push(Fx::Set("gapless-audio", self.prefs.mpv_gapless().into()));
        if let Some(path) = self.prefs_path.clone() {
            let saved = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| neri_px::paths::write_atomic(&path, &self.prefs.render()));
            if let Err(e) = saved {
                let e = format!("{}: {e}", path.display());
                eprintln!("neri-play: preferences not saved: {e}");
                self.toast(crate::tf!("настройка не сохранилась: {}", "the setting was not saved: {}", "a configuração não foi salva: {}", e));
                return;
            }
        }
        self.toast(if self.prefs.gapless { crate::i18n::tr("треки идут без пауз") } else { crate::i18n::tr("между треками есть пауза") });
    }

    pub fn sub_delay_step(&mut self, d: f64) {
        let n = if d == 0.0 { 0.0 } else { extras::step_delay(self.sub_delay, d) };
        self.sub_delay = n;
        self.fx.push(Fx::Set("sub-delay", format!("{n}")));
        self.toast(crate::tf!("субтитры: сдвиг {} с", "subtitle delay {} s", "atraso das legendas {} s", extras::delay_text(n)));
    }

    pub fn btn(&mut self, a: &str) {
        self.active_at = Instant::now();
        match a {
            "close" => self.fx.push(Fx::Close),
            "open" => self.fx.push(Fx::OpenMedia),
            // the error screen: play this file again
            "retry" => {
                self.err = None;
                self.loaded = false;
                self.cmd(&["playlist-play-index", &self.idx.to_string()]);
            }
            "rm_yes" => {
                if let Some((i, _)) = self.confirm.take() {
                    self.lib_remove_folder(i);
                }
            }
            "rm_no" => self.confirm = None,
            "play" => self.cmd(&["cycle", "pause"]),
            "prev" => self.go(-1),
            "next" => self.go(1),
            "back" => self.seek_rel(-5.0),
            "fwd" => self.seek_rel(5.0),
            "mute" => self.fx.push(Fx::Set("mute", if self.mute { "no" } else { "yes" }.into())),
            "vol+" => self.set_volume(self.volume + 5.0),
            "vol-" => self.set_volume(self.volume - 5.0),
            "faster" => self.set_speed(1),
            "slower" => self.set_speed(-1),
            "speed" => self.set_speed(if (self.speed - 1.0).abs() < 0.01 { 1 } else { 0 }),
            "audio" => {
                self.cmd(&["cycle", "aid"]);
                self.toast(crate::i18n::tr("следующая дорожка звука"));
            }
            "subs" => {
                self.cmd(&["cycle", "sid"]);
                self.toast(crate::i18n::tr("следующие субтитры"));
            }
            "loop" => {
                self.fx.push(Fx::Set("loop-file", if self.looping { "no" } else { "inf" }.into()));
                self.toast(if self.looping { crate::i18n::tr("повтор выключен") } else { crate::i18n::tr("повтор файла") });
            }
            "pixel" => {
                self.pixel = !self.pixel;
                let s = if self.pixel { "point" } else { "bilinear" };
                self.fx.push(Fx::Set("zimg-scaler", s.into()));
                self.fx.push(Fx::Set("sws-scaler", s.into()));
                self.toast(if self.pixel { crate::i18n::tr("пиксели: честные клетки") } else { crate::i18n::tr("пиксели: сглаженно") });
            }
            "shot" => {
                self.cmd(&["screenshot", "video"]);
                self.toast(crate::i18n::tr("кадр сохранён в «изображения»"));
            }
            "frame" => self.cmd(&["frame-step"]),
            "frameback" => self.cmd(&["frame-back-step"]),
            "info" => self.info = !self.info,
            "full" => self.fx.push(Fx::Fullscreen(!self.full)),
            "folder" => {
                if let Some(p) = self.path().cloned() {
                    spawn(&["neri-files".into(), p.to_string_lossy().to_string()]);
                }
            }
            "start" => self.seek_frac(0.0, true),
            "sleep" => self.sleep_press(),
            "ab" => self.ab_press(),
            "chapters" => {
                if self.chapters.is_empty() {
                    self.toast(crate::i18n::tr("в файле нет глав"));
                } else {
                    self.open_panel("chapters");
                }
            }
            "queue" => self.open_panel("queue"),
            "sound" => self.open_panel("sound"),
            "qsave" => self.fx.push(Fx::QueueSave),
            "qopen" => self.fx.push(Fx::QueueOpen),
            "library" => self.open_panel("library"),
            "libalbums" => self.lib_tab = 0,
            "libartists" => self.lib_tab = 1,
            "libfolders" => self.lib_tab = 2,
            "libadd" => self.fx.push(Fx::LibAdd),
            "gapless" => self.toggle_gapless(),
            "chprev" => self.chapter_step(-1),
            "chnext" => self.chapter_step(1),
            _ => {}
        }
    }

    /// свойство mpv изменилось
    pub fn prop(&mut self, k: &str, v: crate::mpv::Val) {
        use crate::mpv::Val;
        let num = |v: &Val| if let Val::Num(x) = v { *x } else { 0.0 };
        let int = |v: &Val| if let Val::Int(x) = v { *x } else { 0 };
        let flag = |v: &Val| matches!(v, Val::Flag(true));
        let s = |v: &Val| if let Val::Str(x) = v { x.clone() } else { String::new() };
        match k {
            "time-pos" => self.pos = num(&v),
            "duration" => self.dur = num(&v),
            "demuxer-cache-time" => self.cache = num(&v),
            "pause" => self.paused = flag(&v),
            "paused-for-cache" => self.buffering = flag(&v),
            "volume" => self.volume = num(&v),
            "mute" => self.mute = flag(&v),
            "speed" => self.speed = num(&v),
            "loop-file" => self.looping = !matches!(s(&v).as_str(), "" | "no"),
            "loop-playlist" => self.loop_pl = !matches!(s(&v).as_str(), "" | "no"),
            "sub-delay" => self.sub_delay = num(&v),
            "media-title" => self.title = s(&v),
            "metadata/by-key/artist" => self.artist = s(&v),
            "vo-configured" => self.video = flag(&v),
            "dwidth" => self.vw = int(&v),
            "dheight" => self.vh = int(&v),
            "aid" => self.aid = s(&v),
            "sid" => self.sid = s(&v),
            "playlist-pos" => {
                let i = int(&v);
                if i >= 0 && (i as usize) < self.list.len() && i as usize != self.idx {
                    self.idx = i as usize;
                    self.err = None;
                }
            }
            "video-codec" => self.vcodec = s(&v),
            "audio-codec-name" => self.acodec = s(&v),
            "hwdec-current" => self.hwdec = s(&v),
            "container-fps" => self.fps = num(&v),
            "file-format" => self.format = s(&v),
            "file-size" => self.size = int(&v),
            "track-list/count" => self.tracks.0 = int(&v),
            "osd-dimensions/mt" => self.margins[0] = num(&v),
            "osd-dimensions/mb" => self.margins[1] = num(&v),
            "osd-dimensions/ml" => self.margins[2] = num(&v),
            "osd-dimensions/mr" => self.margins[3] = num(&v),
            _ => {}
        }
    }

    pub fn animating(&self) -> bool {
        self.toast.as_ref().map(|t| t.1.elapsed().as_millis() < 2600).unwrap_or(false) || self.born.elapsed().as_millis() < 400 || self.buffering
    }
}

pub fn spawn(argv: &[String]) {
    let _ = std::process::Command::new("setsid").arg("-f").args(argv).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
}

fn human(b: i64) -> String {
    let b = b.max(0) as f64;
    let u = ["Б", "КБ", "МБ", "ГБ", "ТБ"]; // i18n-ok: английские — ниже
    let ue = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b;
    let mut i = 0;
    while v >= 1024.0 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    let unit = if crate::i18n::translated() { ue[i] } else { u[i] };
    if i == 0 {
        format!("{v:.0} {unit}")
    } else {
        format!("{v:.1} {unit}")
    }
}

/// a floating plate (bars, panels, hints): glass at the dense popup tier in the Orbit look; `old` is the box of the other looks
fn panel(ui: &mut Ui, r: R, pill: bool, old: &BoxStyle) {
    if orbit::on() {
        let k = orbit::tok(ui);
        let fill = k.glass.popup_solid;
        let fill = fill.alpha((fill.a() as f32 / 255.0).max(0.9));
        let rad = if pill { neri_px::tokens::pill(r.h) } else { k.radii.lg.min(r.h / 2) };
        ui.cv.glass(r, rad, fill, k.border.glass, k.border.highlight, 6);
    } else {
        ui.cv.pxbox(r, old);
    }
}

/// the marker before a panel title: a small accent dot in the Orbit look, the pixel square otherwise
fn marker(ui: &mut Ui, x: i32, y: i32) {
    if orbit::on() {
        let c = orbit::tok(ui).roles.accent;
        ui.cv.rounded(R::new(x, y, 6, 6), 3, c);
    } else {
        let c = ui.t.red;
        ui.cv.fill(R::new(x, y, 6, 6), c);
    }
}

/// a row of a list: the current one is the tinted pill with the accent bar, a hovered one the quiet tint
fn row_on(ui: &mut Ui, line: R) {
    if orbit::on() {
        orbit::select(ui, line, true);
    } else {
        let t = ui.t;
        ui.cv.fill(line, t.surface_hi);
    }
}

fn row_off(ui: &mut Ui, line: R) {
    if orbit::on() {
        orbit::hover(ui, line);
    } else {
        let t = ui.t;
        ui.cv.fill(line, t.surface);
    }
}

/// an icon-only button of the bars: round, line glyph; the play button is the accent disc
fn ibtn(ui: &mut Ui, r: R, icon: &str, tone: Tone, sel: bool, on: bool, act: Act) {
    if !orbit::on() {
        return {
            ui.button(r, "", icon, tone, sel, on, act);
        };
    }
    if tone == Tone::Primary {
        let k = orbit::tok(ui);
        let hov = on && ui.hover(r);
        let (pr, run) = neri_px::motion::follow((r.x, r.y + 1_000_000), if hov && ui.down { 1.0 } else { 0.0 });
        ui.anim |= run;
        let d = r.inset((pr * 2.0).round() as i32);
        let fill = if !on { k.roles.accent.alpha(0.4) } else if hov { k.roles.accent.lerp(neri_px::theme::WHITE, 0.18) } else { k.roles.accent };
        ui.cv.rounded(d, d.h / 2, fill);
        orbit::glyph_fill(ui, orbit::menu_icon(icon), d, 16, k.on_accent);
        if on {
            ui.zone(r, act, Cur::Pointer);
        }
    } else {
        orbit::icon_btn(ui, r, icon, sel, on, act);
    }
}

/// a text chip of the bars
fn chip(ui: &mut Ui, r: R, label: &str, sel: bool, on: bool, act: Act) {
    if orbit::on() {
        orbit::button(ui, r, label, PX, orbit::Kind::Ghost, sel, on, 0, act);
    } else {
        ui.button(r, label, "", Tone::Ghost, sel, on, act);
    }
}

fn ease(born: Instant, ms: f32, p: &P) -> f32 {
    let d = p.look.dur(ms);
    if d <= 0.0 {
        return 1.0;
    }
    let t = (born.elapsed().as_secs_f32() * 1000.0 / d).min(1.0);
    1.0 - (1.0 - t).powi(3)
}

/// ответ mpv при ошибке словами: что случилось и что с этим делать (сырую строку mpv видно только в подробностях `i`)
pub fn explain_error(raw: &str) -> String {
    let l = raw.to_lowercase();
    let any = |ks: &[&str]| ks.iter().any(|k| l.contains(k));
    if any(&["unrecognized file format"]) {
        crate::tf!("формат не распознан: это не медиафайл или не хватает кодека (проверь, что ffmpeg установлен полностью)", "the format was not recognised: it is not a media file, or a codec is missing (check that ffmpeg is fully installed)", "formato não reconhecido: não é um arquivo de mídia ou falta um codec (verifique a instalação do ffmpeg)")
    } else if any(&["no such file", "loading failed", "failed to open", "file not found"]) {
        crate::tf!("файл не открылся: его нет, его переместили или нет прав на чтение", "the file did not open: it is missing, was moved, or cannot be read", "o arquivo não abriu: não existe, foi movido ou não pode ser lido")
    } else if any(&["permission denied"]) {
        crate::tf!("нет прав на чтение файла", "no permission to read the file", "sem permissão para ler o arquivo")
    } else if any(&["http error", "connection", "network", "timed out", "could not resolve", "protocol not found"]) {
        crate::tf!("нет связи с адресом: проверь сеть и ссылку", "no connection to the address: check the network and the link", "sem conexão com o endereço: verifique a rede e o link")
    } else if any(&["audio/video output", "output initialization", "init failed", "vo/gpu", "ao/"]) {
        crate::tf!("не удалось вывести картинку или звук: проверь драйвер видео и звуковой сервер", "picture or sound output failed: check the video driver and the sound server", "falha na saída de imagem ou som: verifique o driver de vídeo e o servidor de som")
    } else {
        raw.to_string()
    }
}

/// the screen of a file that does not play: what happened, why, and the one next step (never a bare line)
fn problem(ui: &mut Ui, p: &P, raw: &str, area: R) {
    let size = if area.h < 360 { Size::Compact } else { Size::Full };
    let more = p.idx + 1 < p.list.len();
    let l = raw.to_lowercase();
    let any = |ks: &[&str]| ks.iter().any(|k| l.contains(k));
    let why = explain_error(raw);
    let next = || if more { ("следующий файл", Act::Btn("next")) } else { ("открыть другой файл", Act::Btn("open")) };
    let s = if p.list.is_empty() {
        State::empty("play", "нет файлов", "открой видео, музыку или список").action("открыть файл", Act::Btn("open"))
    } else if any(&["permission denied"]) {
        let (lb, a) = next();
        State::unavailable("lock", "нет доступа к файлу", &why).action(lb, a)
    } else if any(&["http error", "connection", "network", "timed out", "could not resolve", "protocol not found"]) {
        State::offline("нет связи", &why).action("повторить", Act::Btn("retry"))
    } else if any(&["audio/video output", "output initialization", "init failed", "vo/gpu", "ao/"]) {
        State::error("нет вывода картинки или звука", &why).action("повторить", Act::Btn("retry"))
    } else {
        let (lb, a) = next();
        State::error("не открывается", &why).action(lb, a)
    };
    states::show(ui, area, s.size(size));
}

/// интерфейс поверх кадра. `bg` — кадра нет (музыка без обложки, загрузка, ошибка): фон темы
/// true — на холсте что-то нарисовано (false: панели спрятаны, поверх кадра видео пусто)
pub fn draw(ui: &mut Ui, p: &P, w: i32, h: i32, bg: bool) -> bool {
    let t = ui.t;
    let open = orbit::frame(&p.look.motion, neri_px::motion::Reveal::Window, neri_px::motion::Group::Window, p.born, true);
    if orbit::on() {
        ui.cv.opacity = open.0.alpha;
    }
    let mut drew = bg;
    if bg {
        ui.cv.clear(t.bg.alpha(t.glass.max(0.92)));
        let area = R::new(0, 0, w, h);
        match &p.err {
            Some(e) => problem(ui, p, e, area),
            None if !p.loaded => states::loading_state(ui, R::new(0, (h / 2 - 130).max(50), w, 260), "открываю…"),
            None => {
                let cell = (h / 60).clamp(4, 10);
                if orbit::on() {
                    // a 48 px note in its 64 box, standing on the same baseline as the title block below it (the pixel look draws a bigger one)
                    orbit::glyph(ui, "music", R::new(w / 2 - 32, h / 2 - 76, 64, 64), 48, orbit::tok(ui).roles.accent);
                } else {
                    ui.cv.icon("music", w / 2 - 7 * cell / 2, h / 2 - 7 * cell - 24, cell, t.border.lerp(t.red, 0.5));
                }
                ui.cv.text_center(ui.f, PX, R::new(0, h / 2 + 4, w, 22), &p.name(), t.text);
                ui.cv.text_center(ui.f, PX, R::new(0, h / 2 + 30, w, 20), &p.artist, t.text_faint);
            }
        }
    }
    ui.zone(R::new(0, 0, w, h), Act::Bg, Cur::Default);
    if p.ui_visible() {
        top(ui, p, w);
        // при ошибке нечего перематывать: панель со старым временем и кнопкой «пауза» только путает
        if p.err.is_none() {
            bottom(ui, p, w, h);
        }
        drew = true;
    } else if p.buffering {
        bottom_line(ui, p, w, h);
        drew = true;
    }
    if p.paused && p.video && p.err.is_none() {
        drew = true;
        let r = R::new(w / 2 - 34, h / 2 - 34, 68, 68);
        panel(ui, r, orbit::on(), &BoxStyle::new(t.panel.alpha(0.85), t.border.lerp(t.red, 0.5)).shadow(3));
        if orbit::on() {
            orbit::glyph(ui, "play", r, 32, orbit::tok(ui).roles.accent);
        } else {
            ui.cv.icon("play", r.x + 17, r.y + 17, 5, t.red);
        }
    }
    if p.info {
        info(ui, p, w);
        drew = true;
    }
    if p.chap_panel && !p.chapters.is_empty() {
        chapters(ui, p, w, h);
        drew = true;
    }
    if p.queue_panel {
        queue(ui, p, w, h);
        drew = true;
    }
    if p.sound_panel {
        sound(ui, p, w);
        drew = true;
    }
    if p.lib_panel {
        library(ui, p, w, h);
        drew = true;
    }
    if let Some((s, born)) = &p.toast {
        if born.elapsed().as_millis() < 2600 {
            drew = true;
            let tw = ui.w(PX, s).min(w - 60) + 36;
            let r = R::new((w - tw) / 2, 54, tw, 32);
            panel(ui, r, true, &BoxStyle::new(t.panel.alpha(0.95), t.red).shadow(3));
            if orbit::on() {
                orbit::glyph(ui, "info", R::new(r.x + 10, r.y, 18, r.h), 14, orbit::tok(ui).roles.accent);
            } else {
                ui.cv.fill(R::new(r.x + 12, r.cy() - 3, 6, 6), t.red);
            }
            ui.cv.text_in(ui.f, PX, R::new(r.x + 26, r.y, r.w - 32, r.h), s, t.text);
            ui.anim = true;
        }
    }
    if let Some((i, c)) = &p.confirm {
        let name = p.prefs.library.get(*i).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        let line = crate::tf!("«{}» уйдёт из библиотеки; сами файлы останутся на месте", "“{}” leaves the library; the files stay where they are", "“{}” sai da biblioteca; os arquivos continuam onde estão", name);
        let ask = Ask { icon: "folder", title: "убрать папку из библиотеки?", consequence: &line, danger: "убрать", safe: "оставить" };
        states::confirm_overlay(ui, R::new(0, 0, w, h), &ask, c.focus, Act::Btn("rm_yes"), Act::Btn("rm_no"));
        drew = true;
    }
    if orbit::on() {
        // the shared Window reveal: fade in and grow from 0.92 about the centre
        let (fr, running) = open;
        ui.cv.opacity = 1.0;
        if running {
            ui.anim = true;
            ui.cv.zoom_about(w as f32 / 2.0, h as f32 / 2.0, fr.scale);
        }
        return drew;
    }
    let k = ease(p.born, 260.0, p);
    if k < 1.0 {
        ui.cv.dissolve(k, 2);
        ui.anim = true;
    }
    drew
}

fn top(ui: &mut Ui, p: &P, w: i32) {
    let t = ui.t;
    let ob = orbit::on();
    let r = if ob { R::new(8, 6, w - 16, 36) } else { R::new(0, 0, w, 34) };
    if ob {
        panel(ui, r, true, &BoxStyle::new(t.panel, t.border));
    } else {
        ui.cv.fill(r, t.panel.alpha(0.88));
        ui.cv.fill(R::new(0, r.bottom() - 1, w, 1), t.border);
    }
    ui.zone(r, Act::Block, Cur::Default);
    let (ox, oy) = if ob { (r.x + 8, r.y + 1) } else { (0, 0) };
    if ob {
        orbit::glyph(ui, if p.video { "screen" } else { "music" }, R::new(ox + 4, r.y, 20, r.h), 16, orbit::tok(ui).roles.accent);
    } else {
        ui.cv.icon(if p.video { "screen" } else { "music" }, 10, 10, 2, t.red);
    }
    let mut name = p.name();
    if !p.artist.is_empty() && !p.video {
        name = format!("{} — {}", p.artist, name);
    }
    let tx = if ob { ox + 30 } else { 32 };
    let nw = ui.cv.text_in(ui.f, PX, R::new(tx, oy - 1, w * 2 / 3, r.h), &name, t.text);
    if p.list.len() > 1 {
        ui.cv.text_in(ui.f, PX, R::new(tx + nw + 12, oy - 1, 120, r.h), &format!("{} / {}", p.idx + 1, p.list.len()), t.text_faint);
    }
    let bs = if ob { 28 } else { 26 };
    ibtn(ui, if ob { R::new(r.right() - bs - 4, r.y + (r.h - bs) / 2, bs, bs) } else { R::new(w - bs - 6, 4, bs, bs) }, "close", Tone::Ghost, false, true, Act::Btn("close"));
    if p.vw > 0 && p.video {
        ui.cv.text_right(ui.f, PX, R::new(0, oy - 1, w - bs - if ob { 32 } else { 18 }, r.h), &format!("{} × {}", p.vw, p.vh), t.text_dim);
    }
}

/// шкала времени, кнопки, громкость
fn bottom(ui: &mut Ui, p: &P, w: i32, h: i32) {
    let t = ui.t;
    let r = R::new(12, h - 84, w - 24, 72);
    panel(ui, r, false, &BoxStyle::new(t.panel.alpha(0.94), t.border.lerp(t.red, 0.5)).shadow(4));
    ui.zone(r, Act::Block, Cur::Default);
    // шкала: сыграно — акцент, в буфере — светлее, курсор — ember
    let sr = R::new(r.x + 14, r.y + 10, r.w - 28, 12);
    let track = R::new(sr.x, sr.y + 3, sr.w, 6);
    let ob = orbit::on();
    if ob {
        ui.cv.rounded(track, 3, t.surface_hi);
    } else {
        ui.cv.fill(track, t.surface.lerp(t.border, 0.4));
    }
    let k = match p.seek_drag {
        Some(k) => k,
        None if p.dur > 0.0 => (p.pos / p.dur).clamp(0.0, 1.0),
        None => 0.0,
    };
    if p.dur > 0.0 && p.cache > 0.0 {
        let c = ((p.pos + p.cache) / p.dur).clamp(0.0, 1.0);
        let cw = (track.w as f64 * c) as i32;
        if ob {
            ui.cv.rounded(R::new(track.x, track.y, cw.max(6), track.h), 3, t.text_faint.alpha(0.35));
        } else {
            ui.cv.fill(R::new(track.x, track.y, cw, track.h), t.surface_hi);
        }
    }
    let px = (track.w as f64 * k) as i32;
    if ob {
        if px > 0 {
            ui.cv.rounded(R::new(track.x, track.y, px.max(6), track.h), 3, orbit::tok(ui).roles.accent);
        }
    } else {
        ui.cv.fill(R::new(track.x, track.y, px, track.h), t.red);
        // клетки поверх: шкала из сегментов, как остальные в шелле
        let mut x = track.x + 8;
        while x < track.right() {
            ui.cv.fill(R::new(x, track.y, 1, track.h), t.panel.alpha(0.6));
            x += 8;
        }
    }
    if p.dur > 0.0 {
        // chapters: a thin mark each; the loop: its two ends
        for c in p.chapters.iter().filter(|c| c.t > 0.5 && c.t < p.dur) {
            ui.cv.fill(R::new(track.x + (track.w as f64 * c.t / p.dur) as i32, sr.y, 1, sr.h), t.text_faint);
        }
        let ends: &[f64] = match p.ab {
            AbLoop::Off => &[],
            AbLoop::A(a) => &[a],
            AbLoop::Both(a, b) => &[a, b],
        };
        for e in ends {
            ui.cv.fill(R::new(track.x + (track.w as f64 * (e / p.dur).clamp(0.0, 1.0)) as i32 - 1, sr.y - 3, 3, sr.h + 6), t.warn);
        }
        if ob {
            // the knob: 14 px (18 while dragged), centred on the track
            let kn = if p.seek_drag.is_some() { 18 } else { 14 };
            let kr = R::new(track.x + px - kn / 2, track.y + (track.h - kn) / 2, kn, kn);
            ui.cv.rounded(kr, kn / 2, orbit::tok(ui).roles.text);
        } else {
            ui.cv.fill(R::new(track.x + px - 2, sr.y, 4, sr.h), t.ember);
        }
    }
    ui.zone(sr.inset(-4), Act::Seek, Cur::Pointer);
    // время под курсором
    if let Some((mx, my)) = p.ptr {
        if p.dur > 0.0 && (sr.inset(-4).contains(mx, my) || p.seek_drag.is_some()) {
            let kk = p.seek_drag.unwrap_or(((mx - track.x as f64) / track.w as f64).clamp(0.0, 1.0));
            let s = neri_px::clock(kk * p.dur);
            let tw = ui.f.width(PX, &s) + 16;
            let tx = (track.x + (track.w as f64 * kk) as i32 - tw / 2).clamp(4, w - tw - 4);
            let tr = R::new(tx, r.y - 28, tw, 22);
            panel(ui, tr, true, &BoxStyle::new(t.panel, t.red));
            ui.cv.text_center(ui.f, PX, tr, &s, t.text);
        }
    }
    // кнопки
    let bs = 30;
    let y = r.y + 32;
    let mut x = r.x + 8;
    let many = p.list.len() > 1;
    for (icon, a, on) in [("prev", "prev", many), (if p.paused { "play" } else { "pause" }, "play", p.loaded), ("next", "next", many)] {
        ibtn(ui, R::new(x, y, bs, bs), icon, if a == "play" { Tone::Primary } else { Tone::Ghost }, false, on, Act::Btn(a));
        x += bs + 2;
    }
    x += 8;
    let tm = if p.dur > 0.0 { format!("{} / {}", neri_px::clock(p.seek_drag.map(|k| k * p.dur).unwrap_or(p.pos)), neri_px::clock(p.dur)) } else { neri_px::clock(p.pos) };
    let tw = ui.cv.text_in(ui.f, PX, R::new(x, y, 160, bs), &tm, t.text_dim);
    let left_end = x + tw + 12;
    // справа налево: весь экран, сведения, кадр, пиксели, повтор, субтитры, звук, скорость
    let mut rx = r.right() - 8;
    let right: [(&str, &str, bool, bool); 7] = [
        ("full", "full", p.full, true),
        ("about", "info", p.info, true),
        ("camera", "shot", false, p.video),
        ("grid", "pixel", p.pixel, p.video),
        ("redo", "loop", p.looping, p.loaded),
        ("text", "subs", p.sid != "no" && !p.sid.is_empty(), p.loaded),
        ("music", "audio", false, p.loaded),
    ];
    for (icon, a, sel, on) in right {
        rx -= bs;
        if rx < left_end + 200 && !matches!(a, "full" | "info") {
            rx += bs;
            continue;
        }
        ibtn(ui, R::new(rx, y, bs, bs), icon, Tone::Ghost, sel, on, Act::Btn(a));
        rx -= 2;
    }
    // скорость — надписью
    let sp = if (p.speed - 1.0).abs() < 0.01 { "×1".to_string() } else { format!("×{}", p.speed) };
    let sw = ui.f.width(PX, &sp) + 16;
    rx -= sw;
    if rx > left_end + 130 {
        chip(ui, R::new(rx, y, sw, bs), &sp, (p.speed - 1.0).abs() > 0.01, p.loaded, Act::Btn("speed"));
        rx -= 8;
    } else {
        rx += sw;
    }
    // таймер сна, повтор отрезка A-B, главы: надписями, они первыми уступают место узкому окну
    let mut extra: Vec<(String, &'static str, bool, bool)> = vec![];
    extra.push((
        match p.sleep.remaining(Instant::now()) {
            Some(d) => crate::tf!("сон {} мин", "sleep {} min", "sono {} min", extras::minutes_left(d)),
            None => crate::i18n::tr("сон").to_string(),
        },
        "sleep",
        p.sleep.active(),
        p.loaded,
    ));
    extra.push((
        match p.ab {
            AbLoop::Off => "A-B".to_string(),
            AbLoop::A(_) => "A-".to_string(),
            AbLoop::Both(..) => "A-B".to_string(),
        },
        "ab",
        p.ab != AbLoop::Off,
        p.loaded,
    ));
    if !p.chapters.is_empty() {
        extra.push((crate::tf!("главы {}", "chapters {}", "capítulos {}", p.chapters.len()), "chapters", p.chap_panel, true));
    }
    if p.list.len() > 1 {
        extra.push((crate::tf!("очередь {}", "queue {}", "fila {}", p.list.len()), "queue", p.queue_panel, true));
    }
    extra.push((crate::i18n::tr("библиотека").to_string(), "library", p.lib_panel, true));
    extra.push((crate::i18n::tr("эквалайзер").to_string(), "sound", p.sound_panel || p.eq != Eq::Flat, p.loaded));
    for (label, a, sel, on) in extra {
        let bw = ui.f.width(PX, &label) + 16;
        if rx - bw > left_end + 130 {
            rx -= bw;
            chip(ui, R::new(rx, y, bw, bs), &label, sel, on, Act::Btn(a));
            rx -= 8;
        }
    }
    // громкость: значок и 10 клеток
    let vw = 10 * 8;
    let vx = rx - vw - 4;
    if vx > left_end + 30 {
        let vr = R::new(vx, y + 9, vw, 12);
        let k = if p.mute { 0.0 } else { (p.volume / 100.0).clamp(0.0, 1.0) as f32 };
        if ob {
            let tr = R::new(vr.x, vr.y + (vr.h - 6) / 2, vr.w, 6);
            ui.cv.rounded(tr, 3, t.surface_hi);
            let fw = (tr.w as f32 * k).round() as i32;
            if fw > 0 {
                ui.cv.rounded(R::new(tr.x, tr.y, fw.max(6), tr.h), 3, if p.volume > 100.0 { t.warn } else { orbit::tok(ui).roles.accent });
            }
        } else {
            ui.cv.gauge(vr, 10, k, if p.volume > 100.0 { t.warn } else { t.red }, t.surface.lerp(t.border, 0.4), 2);
        }
        ui.zone(vr.inset(-4), Act::Vol, Cur::Pointer);
        ibtn(ui, R::new(vx - bs - 2, y, bs, bs), if p.mute || p.volume < 1.0 { "mute" } else { "speaker" }, Tone::Ghost, p.mute, true, Act::Btn("mute"));
    }
    // подсказка над кнопкой
    if let Some((mx, my)) = p.ptr {
        let hit = ui.zones.iter().rev().find(|z| z.r.contains(mx, my)).and_then(|z| if let Act::Btn(a) = &z.act { Some(*a) } else { None });
        if let Some(a) = hit {
            let s = tip(a);
            if !s.is_empty() {
                let s = crate::i18n::tr(s);
                let sw = ui.f.width(PX, s) + 18;
                let tr = R::new(((mx as i32) - sw / 2).clamp(4, w - sw - 4), r.y - 28, sw, 22);
                panel(ui, tr, true, &BoxStyle::new(t.panel, t.red));
                ui.cv.text_center(ui.f, PX, tr, s, t.text);
            }
        }
    }
}

/// пока панели спрятаны, а поток догружается — тонкая полоса снизу
fn bottom_line(ui: &mut Ui, p: &P, w: i32, h: i32) {
    let t = ui.t;
    let ph = (p.born.elapsed().as_millis() / 60) as i32;
    let mut x = -(ph % 16);
    while x < w {
        ui.cv.fill(R::new(x, h - 3, 8, 3), t.red);
        x += 16;
    }
    ui.anim = true;
}

fn tip(a: &str) -> &'static str {
    match a {
        "prev" => "предыдущий · p",
        "next" => "следующий · n",
        "play" => "пауза · пробел",
        "mute" => "без звука · m",
        "speed" => "скорость · [ ]",
        "audio" => "дорожка звука · a",
        "subs" => "субтитры · s",
        "loop" => "повтор · l",
        "pixel" => "пиксельный масштаб · x",
        "shot" => "сохранить кадр · c",
        "info" => "сведения · i",
        "full" => "во весь экран · f",
        "sleep" => "таймер сна · t",
        "ab" => "повтор отрезка A-B · b",
        "chapters" => "главы · h",
        "queue" => "очередь · u",
        "sound" => "эквалайзер · g",
        "library" => "библиотека · o",
        _ => "",
    }
}

/// the chapter list: a panel at the left under the title bar; the one that plays is marked, a click goes there
fn chapters(ui: &mut Ui, p: &P, w: i32, h: i32) {
    let t = ui.t;
    let row = 24;
    // room: below the title bar, above the control panel
    let fit = (((h - 46 - 100 - 40) / row).max(3) as usize).min(p.chapters.len());
    let cur = extras::chapter_at(&p.chapters, p.pos).unwrap_or(0);
    // the window of rows follows the current chapter
    let first = cur.saturating_sub(fit / 2).min(p.chapters.len() - fit);
    let pw = (w / 2).clamp(240, 380).min(w - 24);
    let r = R::new(12, 46, pw, 40 + fit as i32 * row);
    panel(ui, r, false, &BoxStyle::new(t.panel.alpha(0.96), t.border).shadow(4));
    ui.zone(r, Act::Block, Cur::Default);
    marker(ui, r.x + 12, r.y + 15);
    let head = crate::tf!("глава {} из {}", "chapter {} of {}", "capítulo {} de {}", cur + 1, p.chapters.len());
    ui.cv.text_in(ui.f, PX, R::new(r.x + 24, r.y + 6, r.w - 30, 24), &head, t.text);
    let mut y = r.y + 36;
    for i in first..first + fit {
        let line = R::new(r.x + 6, y, r.w - 12, row - 2);
        if i == cur {
            row_on(ui, line);
        }
        ui.zone(line, Act::Chap(i), Cur::Pointer);
        let hover = p.ptr.is_some_and(|(x, y)| line.contains(x, y));
        if hover && i != cur {
            row_off(ui, line);
        }
        let time = neri_px::clock(p.chapters[i].t);
        let tw = ui.f.width(PX, &time) + 8;
        ui.cv.text_in(ui.f, PX, R::new(line.x + 10, y, line.w - tw - 14, row - 2), &p.chapter_name(i), if i == cur { t.text } else { t.text_dim });
        ui.cv.text_right(ui.f, PX, R::new(line.x, y, line.w - 6, row - 2), &time, t.text_faint);
        y += row;
    }
}

/// the name of a queue entry: the file name without its folder and extension, a link as it is
fn entry_name(f: &Path) -> String {
    let s = f.to_string_lossy();
    if s.contains("://") {
        return s.to_string();
    }
    f.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| s.to_string())
}

/// the play queue: a row per entry (click to play it), buttons to move it up or down and to take it out; save and open a playlist below
fn queue(ui: &mut Ui, p: &P, w: i32, h: i32) {
    let t = ui.t;
    let row = 26;
    let fit = (((h - 46 - 100 - 80) / row).max(3) as usize).min(p.list.len().max(1));
    let first = p.idx.saturating_sub(fit / 2).min(p.list.len().saturating_sub(fit));
    let pw = (w * 3 / 5).clamp(300, 460).min(w - 24);
    let r = R::new(12, 46, pw, 80 + fit as i32 * row);
    panel(ui, r, false, &BoxStyle::new(t.panel.alpha(0.96), t.border).shadow(4));
    ui.zone(r, Act::Block, Cur::Default);
    marker(ui, r.x + 12, r.y + 15);
    let head = crate::tf!("очередь: {} из {}", "queue: {} of {}", "fila: {} de {}", p.idx + 1, p.list.len());
    ui.cv.text_in(ui.f, PX, R::new(r.x + 24, r.y + 6, r.w - 30, 24), &head, t.text);
    let mut y = r.y + 36;
    let bs = 22;
    for i in first..(first + fit).min(p.list.len()) {
        let line = R::new(r.x + 6, y, r.w - 12, row - 2);
        let cur = i == p.idx;
        if cur {
            row_on(ui, line);
        }
        let btns = 3 * (bs + 2);
        let name = R::new(line.x, y, line.w - btns - 4, row - 2);
        ui.zone(name, Act::Q(i, "go"), Cur::Pointer);
        if !cur && p.ptr.is_some_and(|(x, yy)| name.contains(x, yy)) {
            row_off(ui, line);
        }
        ui.cv.text_in(ui.f, PX, R::new(name.x + 10, y, name.w - 10, row - 2), &format!("{}. {}", i + 1, entry_name(&p.list[i])), if cur { t.text } else { t.text_dim });
        let mut bx = line.right() - btns;
        for (icon, kind, on) in [("up", "up", i > 0), ("down", "down", i + 1 < p.list.len()), ("close", "del", !cur && p.list.len() > 1)] {
            ibtn(ui, R::new(bx, y, bs, row - 2), icon, Tone::Ghost, false, on, Act::Q(i, kind));
            bx += bs + 2;
        }
        y += row;
    }
    let by = r.bottom() - 36;
    let sw = ui.w(PX, &crate::i18n::tr("сохранить")) + 36;
    chip(ui, R::new(r.x + 10, by, sw, 28), &crate::i18n::tr("сохранить"), false, true, Act::Btn("qsave"));
    let ow = ui.w(PX, &crate::i18n::tr("открыть список")) + 36;
    chip(ui, R::new(r.x + 18 + sw, by, ow, 28), &crate::i18n::tr("открыть список"), false, true, Act::Btn("qopen"));
}

/// the equalizer presets as a plain list, and the gapless switch
fn sound(ui: &mut Ui, p: &P, w: i32) {
    let t = ui.t;
    let row = 26;
    let pw = (w / 2).clamp(260, 360).min(w - 24);
    let r = R::new(12, 46, pw, 80 + Eq::ALL.len() as i32 * row);
    panel(ui, r, false, &BoxStyle::new(t.panel.alpha(0.96), t.border).shadow(4));
    ui.zone(r, Act::Block, Cur::Default);
    marker(ui, r.x + 12, r.y + 15);
    ui.cv.text_in(ui.f, PX, R::new(r.x + 24, r.y + 6, r.w - 30, 24), &crate::i18n::tr("эквалайзер"), t.text);
    let mut y = r.y + 36;
    for (i, e) in Eq::ALL.iter().enumerate() {
        let line = R::new(r.x + 6, y, r.w - 12, row - 2);
        let cur = *e == p.eq;
        if cur {
            row_on(ui, line);
        }
        ui.zone(line, Act::Eq(i), Cur::Pointer);
        if !cur && p.ptr.is_some_and(|(x, yy)| line.contains(x, yy)) {
            row_off(ui, line);
        }
        ui.cv.text_in(ui.f, PX, R::new(line.x + 10, y, line.w - 10, row - 2), &crate::i18n::tr(e.label()), if cur { t.text } else { t.text_dim });
        y += row;
    }
    let label = if p.prefs.gapless { crate::i18n::tr("без пауз между треками: да") } else { crate::i18n::tr("без пауз между треками: нет") };
    let gw = (ui.w(PX, &label) + 24).min(r.w - 20);
    chip(ui, R::new(r.x + 10, r.bottom() - 36, gw, 28), &label, p.prefs.gapless, true, Act::Btn("gapless"));
}

/// rows the library list shows at this height
pub fn lib_rows(h: i32) -> usize {
    (((h - 46 - 100 - 120) / 26).max(3)) as usize
}

/// how many rows the open tab has
pub fn lib_len(p: &P) -> usize {
    match p.lib_tab {
        0 => p.lib.albums.len(),
        1 => p.lib.artists.len(),
        _ => p.prefs.library.len(),
    }
}

/// the music library: tabs albums / artists / folders, a scrolling list, a click plays
fn library(ui: &mut Ui, p: &P, w: i32, h: i32) {
    let t = ui.t;
    let row = 26;
    let fit = lib_rows(h);
    let pw = (w * 3 / 5).clamp(320, 520).min(w - 24);
    let r = R::new(12, 46, pw, 96 + fit as i32 * row);
    panel(ui, r, false, &BoxStyle::new(t.panel.alpha(0.96), t.border).shadow(4));
    ui.zone(r, Act::Block, Cur::Default);
    // tabs
    let mut x = r.x + 10;
    for (i, (label, a)) in [("альбомы", "libalbums"), ("исполнители", "libartists"), ("папки", "libfolders")].iter().enumerate() {
        let l = crate::i18n::tr(label);
        let bw = ui.w(PX, l) + 22;
        chip(ui, R::new(x, r.y + 8, bw, 28), l, p.lib_tab as usize == i, true, Act::Btn(a));
        x += bw + 4;
    }
    let total = lib_len(p);
    let first = p.lib_scroll.min(total.saturating_sub(fit));
    let top = r.y + 46;
    let bs = 22;
    let empty_msg = if p.prefs.library.is_empty() {
        Some(crate::i18n::tr("добавь папку с музыкой на вкладке «папки»").to_string())
    } else if p.lib_scanning {
        Some(crate::i18n::tr("ищу музыку…").to_string())
    } else if total == 0 && p.lib_tab < 2 {
        Some(crate::i18n::tr("музыки в этих папках не нашлось").to_string())
    } else {
        None
    };
    if let (Some(m), true) = (&empty_msg, p.lib_tab < 2) {
        for (k, line) in ui.f.wrap(PX, m, r.w - 28, 3).iter().enumerate() {
            ui.cv.text_in(ui.f, PX, R::new(r.x + 14, top + 4 + 22 * k as i32, r.w - 28, 22), line, t.text_faint);
        }
    } else {
        let playing = p.path();
        for (n, i) in (first..(first + fit).min(total)).enumerate() {
            let y = top + n as i32 * row;
            let line = R::new(r.x + 6, y, r.w - 12, row - 2);
            let (label, act, cur) = match p.lib_tab {
                0 => {
                    let a = &p.lib.albums[i];
                    let who = if a.artist.is_empty() { crate::i18n::tr("неизвестный исполнитель").to_string() } else { a.artist.clone() };
                    let name = if a.name.is_empty() { crate::i18n::tr("без альбома").to_string() } else { a.name.clone() };
                    (format!("{who} — {name} ({})", a.tracks.len()), Act::Lib(i, "album"), a.tracks.iter().any(|t| Some(&p.lib.tracks[*t].path) == playing))
                }
                1 => {
                    let a = &p.lib.artists[i];
                    let who = if a.name.is_empty() { crate::i18n::tr("неизвестный исполнитель").to_string() } else { a.name.clone() };
                    (crate::tf!("{} ({} альб.)", "{} ({} albums)", "{} ({} álbuns)", who, a.albums.len()), Act::Lib(i, "artist"), false)
                }
                _ => (p.prefs.library[i].to_string_lossy().into_owned(), Act::Lib(i, "folder"), false),
            };
            if cur {
                row_on(ui, line);
            }
            let name = R::new(line.x, y, if p.lib_tab == 2 { line.w - bs - 6 } else { line.w }, row - 2);
            ui.zone(name, act, Cur::Pointer);
            if !cur && p.ptr.is_some_and(|(mx, my)| name.contains(mx, my)) {
                row_off(ui, line);
            }
            ui.cv.text_in(ui.f, PX, R::new(name.x + 10, y, name.w - 14, row - 2), &label, if cur { t.text } else { t.text_dim });
            if p.lib_tab == 2 {
                ibtn(ui, R::new(line.right() - bs - 2, y, bs, row - 2), "close", Tone::Ghost, false, true, Act::Lib(i, "remove"));
            }
        }
        if total > fit {
            // a thin scroll bar at the right edge
            let tr = R::new(r.right() - 5, top, 3, fit as i32 * row);
            ui.cv.fill(tr, t.surface);
            let kh = (tr.h * fit as i32 / total as i32).max(10);
            let ky = tr.y + (tr.h - kh) * first as i32 / (total - fit).max(1) as i32;
            ui.cv.fill(R::new(tr.x, ky, 3, kh), t.text_faint);
        }
    }
    if p.lib_tab == 2 {
        let by = r.bottom() - 38;
        let l = crate::i18n::tr("добавить папку");
        let bw = ui.w(PX, l) + 36;
        chip(ui, R::new(r.x + 10, by, bw, 28), l, false, true, Act::Btn("libadd"));
    } else if p.lib_skipped > 0 {
        let s = crate::tf!("не прочитано папок: {}", "folders that could not be read: {}", "pastas ilegíveis: {}", p.lib_skipped);
        ui.cv.text_in(ui.f, PX, R::new(r.x + 14, r.bottom() - 30, r.w - 28, 22), &s, t.warn);
    }
}

fn info(ui: &mut Ui, p: &P, w: i32) {
    let t = ui.t;
    let dir = p.path().and_then(|x| x.parent()).map(|d| d.to_string_lossy().replace(&crate::paths::home().to_string_lossy().to_string(), "~")).unwrap_or_default();
    let mut rows: Vec<(&str, String)> = vec![("формат", p.format.clone())];
    if p.video {
        let fps = if p.fps > 0.0 { format!(" · {:.3} fps", p.fps).replace(".000", "") } else { String::new() };
        rows.push(("видео", format!("{} · {} × {}{fps}", p.vcodec, p.vw, p.vh)));
    }
    if !p.acodec.is_empty() {
        rows.push(("звук", p.acodec.clone()));
    }
    let hw = if p.hwdec.is_empty() || p.hwdec == "no" { crate::i18n::tr("процессор").to_string() } else { p.hwdec.clone() };
    if p.video {
        rows.push(("декодер", hw));
    }
    if p.size > 0 {
        rows.push(("файл", human(p.size)));
    }
    rows.push(("дорожек", p.tracks.0.to_string()));
    rows.push(("папка", dir));
    // колонки — по самой длинной подписи на языке интерфейса и по самому длинному значению
    let kw = rows.iter().map(|(k, _)| ui.w(PX, k)).max().unwrap_or(0).max(88) + 12;
    let vw = rows.iter().map(|(_, v)| ui.f.width(PX, v)).max().unwrap_or(0);
    let iw = (14 + kw + vw + 12).clamp(320, 460).min(w - 24);
    let r = R::new(w - iw - 12, 46, iw, 40 + rows.len() as i32 * 24);
    panel(ui, r, false, &BoxStyle::new(t.panel.alpha(0.96), t.border).shadow(4));
    ui.zone(r, Act::Block, Cur::Default);
    marker(ui, r.x + 12, r.y + 15);
    ui.text_in(PX, R::new(r.x + 24, r.y + 6, r.w - 30, 24), "сведения", t.text);
    let mut y = r.y + 36;
    for (k, val) in rows {
        ui.text_in(PX, R::new(r.x + 14, y, kw - 12, 20), k, t.text_faint);
        ui.cv.text_in(ui.f, PX, R::new(r.x + 14 + kw, y, r.w - 26 - kw, 20), &val, t.text_dim);
        y += 24;
    }
}

#[cfg(test)]
mod t {
    #[test]
    fn natural_order() {
        let mut v = vec!["ep10.mkv", "ep2.mkv", "ep1.mkv"];
        v.sort_by(|a, b| neri_px::paths::natural(a, b));
        assert_eq!(v, ["ep1.mkv", "ep2.mkv", "ep10.mkv"]);
        assert_eq!(neri_px::clock(3725.0), "1:02:05");
    }
}

#[cfg(test)]
mod error_tests {
    #[test]
    fn mpv_errors_are_told_in_plain_words() {
        use super::explain_error;
        for raw in ["unrecognized file format", "loading failed", "No such file or directory", "Permission denied", "HTTP error 404 Not Found", "Audio/Video output initialization failed"] {
            let t = explain_error(raw);
            assert!(t != raw && !t.is_empty(), "{raw} -> {t}");
        }
        assert_ne!(explain_error("unrecognized file format"), explain_error("loading failed"));
        assert_eq!(explain_error("something new"), "something new", "an unknown answer is shown as it is");
    }
}

#[cfg(test)]
mod playlist_tests {
    use super::*;

    fn folder(name: &str, files: &[&str]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("neri-play-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for f in files {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        d
    }

    // AP-2: a folder is a playlist in natural order; only media is in it; a file opens its whole folder
    #[test]
    fn a_folder_becomes_a_playlist_in_natural_order_with_only_media() {
        let d = folder("list", &["ep10.mkv", "ep2.mkv", "ep1.MKV", "notes.txt", "cover.jpg", "song.flac"]);
        std::fs::create_dir(d.join("sub.mp4")).unwrap(); // a folder named like a video is not a file
        let names = |v: Vec<PathBuf>| v.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        let by_dir = names(siblings(&d));
        assert_eq!(by_dir, ["ep1.MKV", "ep2.mkv", "ep10.mkv", "song.flac"]);
        assert_eq!(names(siblings(&d.join("ep2.mkv"))), by_dir, "opening one file gives the same folder list");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_missing_folder_or_an_empty_one_is_an_empty_list_not_a_crash() {
        assert!(siblings(Path::new("/nonexistent/neri-play-test/a.mkv")).is_empty());
        let d = folder("empty", &[]);
        assert!(siblings(&d).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn media_is_told_by_extension_in_any_case_and_a_name_without_one_is_not_media() {
        assert!(is_media(Path::new("a/B.MP4")) && is_media(Path::new("x.Flac")) && is_media(Path::new("x.opus")));
        assert!(!is_media(Path::new("README")) && !is_media(Path::new("a.txt")), "no extension, or not a media one");
        assert!(!is_media(Path::new(".mkv")), "a hidden file named like an extension has no extension");
        for e in EXT {
            assert_eq!(*e, e.to_lowercase(), "the list is lower case: {e}");
        }
        let mut s = EXT.to_vec();
        s.sort();
        s.dedup();
        assert_eq!(s.len(), EXT.len(), "no extension twice");
    }

    #[test]
    fn sizes_read_in_steps_and_a_negative_size_is_zero() {
        assert!(human(-5).starts_with("0 "));
        assert!(human(1536).starts_with("1.5 "));
        assert!(human(5 * 1024 * 1024 * 1024).starts_with("5.0 "));
        assert!(human(i64::MAX).contains('.'), "the biggest number still reads");
    }
}

#[cfg(test)]
mod feature_tests {
    use super::*;
    use std::time::Duration;

    fn player(list: &[&str]) -> P {
        P::new(crate::look::Look::load_mode("play", Some(false)), list.iter().map(PathBuf::from).collect(), 0)
    }

    fn sets(p: &P, key: &str) -> Vec<String> {
        p.fx.iter().filter_map(|f| if let Fx::Set(k, v) = f { (*k == key).then(|| v.clone()) } else { None }).collect()
    }

    #[test]
    fn when_the_sleep_time_is_up_playback_pauses_once() {
        let mut p = player(&["/v/a.mkv"]);
        let t0 = Instant::now();
        p.sleep.press(t0); // 15 minutes
        p.sleep_tick(t0 + Duration::from_secs(14 * 60));
        assert!(sets(&p, "pause").is_empty(), "not yet");
        p.sleep_tick(t0 + Duration::from_secs(15 * 60));
        assert_eq!(sets(&p, "pause"), ["yes"]);
        p.sleep_tick(t0 + Duration::from_secs(16 * 60));
        assert_eq!(sets(&p, "pause").len(), 1, "it does not fire twice");
        // already paused: no second pause command
        let mut q = player(&["/v/a.mkv"]);
        q.paused = true;
        q.sleep.press(t0);
        q.sleep_tick(t0 + Duration::from_secs(16 * 60));
        assert!(sets(&q, "pause").is_empty());
        assert!(!q.sleep.active(), "but the timer is used up");
    }

    #[test]
    fn the_ab_loop_button_tells_mpv_each_end_and_a_file_change_forgets_it() {
        let mut p = player(&["/v/a.mkv"]);
        p.pos = 12.0;
        p.ab_press();
        assert_eq!((sets(&p, "ab-loop-a"), sets(&p, "ab-loop-b")), (vec!["12.000".to_string()], vec!["no".to_string()]));
        p.pos = 40.0;
        p.ab_press();
        assert_eq!(sets(&p, "ab-loop-b").last().map(|s| s.as_str()), Some("40.000"));
        p.pos = 20.0;
        p.fx.clear();
        p.file_loaded();
        assert_eq!(p.ab, AbLoop::Off, "a new file starts without a loop");
        p.pos = 5.0;
        p.ab_press();
        p.pos = 5.1;
        p.fx.clear();
        p.ab_press();
        assert!(p.fx.is_empty(), "a B that is not later than A changes nothing");
    }

    #[test]
    fn a_folder_remembers_its_speed_and_another_folder_does_not_inherit_it() {
        let d = std::env::temp_dir().join(format!("neri-play-speed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let file = d.join("speeds.tsv");
        let mut p = player(&["/lectures/a.mkv", "/films/b.mkv"]);
        p.speeds_path = Some(file.clone());
        p.file_loaded();
        assert!(sets(&p, "speed").is_empty(), "nothing remembered: normal speed, nothing sent");
        p.set_speed_to(1.5);
        assert_eq!(Speeds::load(&file).get(Path::new("/lectures")), Some(1.5), "saved at once");
        // the next run
        let mut q = player(&["/lectures/a.mkv"]);
        q.speeds = Speeds::load(&file);
        q.file_loaded();
        assert_eq!(sets(&q, "speed"), ["1.5"]);
        assert!((q.speed - 1.5).abs() < 1e-9);
        // a list that moves to another folder returns to normal there
        q.list = vec![PathBuf::from("/lectures/a.mkv"), PathBuf::from("/films/b.mkv")];
        q.idx = 1;
        q.fx.clear();
        q.file_loaded();
        assert_eq!(sets(&q, "speed"), ["1"]);
        // a bad place for the file: the speed still applies and the user is told
        let mut r = player(&["/x/a.mkv"]);
        r.speeds_path = Some(file.join("no/way"));
        r.file_loaded();
        r.set_speed_to(2.0);
        assert!(r.toast.as_ref().is_some_and(|t| t.0.contains("no/way") || t.0.contains("speeds.tsv")), "{:?}", r.toast);
        assert_eq!(sets(&r, "speed"), ["2"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_speed_from_a_controller_is_kept_in_range() {
        let mut p = player(&["https://x.org/a.mp4"]);
        p.set_speed_to(99.0);
        assert_eq!(sets(&p, "speed"), ["4"]);
        p.set_speed_to(f64::NAN);
        assert_eq!(sets(&p, "speed").last().map(|s| s.as_str()), Some("1"));
    }

    #[test]
    fn chapter_keys_do_nothing_without_chapters_and_seek_with_them() {
        let mut p = player(&["/v/a.mkv"]);
        p.chapter_step(1);
        assert!(p.fx.is_empty() && p.toast.is_some(), "no chapters: told, nothing sent");
        p.chapters = vec![Chapter { t: 0.0, title: "One".into() }, Chapter { t: 90.0, title: String::new() }];
        p.pos = 10.0;
        p.chapter_step(1);
        assert_eq!(p.fx, vec![Fx::Cmd(vec!["seek".into(), "90.000".into(), "absolute+exact".into()])]);
        assert_eq!(p.chapter_name(0), "One");
        assert!(p.chapter_name(1).contains('2'), "an untitled chapter is numbered: {}", p.chapter_name(1));
        p.fx.clear();
        p.pos = 95.0;
        p.chapter_step(1);
        assert!(p.fx.is_empty(), "at the last chapter, next stays");
    }

    #[test]
    fn the_subtitle_delay_is_sent_as_an_absolute_value() {
        let mut p = player(&["/v/a.mkv"]);
        p.sub_delay_step(0.1);
        p.sub_delay_step(0.1);
        p.sub_delay_step(0.1);
        assert_eq!(sets(&p, "sub-delay"), ["0.1", "0.2", "0.3"]);
        p.sub_delay_step(0.0);
        assert_eq!(sets(&p, "sub-delay").last().map(|s| s.as_str()), Some("0"), "ctrl+z resets");
    }

    fn cmds(p: &P) -> Vec<Vec<String>> {
        p.fx.iter().filter_map(|f| if let Fx::Cmd(a) = f { Some(a.clone()) } else { None }).collect()
    }

    #[test]
    fn the_queue_buttons_change_our_list_and_tell_mpv_the_same() {
        let mut p = player(&["/m/a.mp3", "/m/b.mp3", "/m/c.mp3", "/m/d.mp3"]);
        p.idx = 1;
        p.queue_move(2, 1);
        assert_eq!(p.list[3], PathBuf::from("/m/c.mp3"));
        assert_eq!(cmds(&p), vec![vec!["playlist-move", "2", "4"]], "mpv puts it before entry 4, the end");
        p.fx.clear();
        p.queue_move(0, -1);
        p.queue_move(3, 1);
        assert!(p.fx.is_empty(), "the top cannot go up and the bottom cannot go down");
        p.queue_move(1, -1);
        assert_eq!(p.idx, 0, "the playing entry moved with its file");
        assert_eq!(p.list[0], PathBuf::from("/m/b.mp3"));
        p.fx.clear();
        p.queue_remove(0);
        assert!(p.fx.is_empty() && p.toast.is_some(), "what plays is not removed, and the person is told");
        p.queue_remove(2);
        assert_eq!(cmds(&p), vec![vec!["playlist-remove", "2"]]);
        assert_eq!(p.list.len(), 3);
        p.fx.clear();
        p.queue_play(2);
        assert_eq!(cmds(&p), vec![vec!["playlist-play-index", "2"]]);
        p.fx.clear();
        p.queue_play(0);
        p.queue_play(99);
        assert!(p.fx.is_empty());
    }

    #[test]
    fn a_loaded_playlist_replaces_the_queue_and_starts_at_its_first_entry() {
        let mut p = player(&["/m/old.mp3"]);
        p.loaded = true;
        p.queue_replace(vec![PathBuf::from("/m/1.mp3"), PathBuf::from("/m/2.mp3")]);
        assert_eq!(cmds(&p), vec![vec!["loadfile", "/m/1.mp3", "replace"], vec!["loadfile", "/m/2.mp3", "append"]]);
        assert_eq!((p.list.len(), p.idx, p.loaded), (2, 0, false));
        p.fx.clear();
        p.queue_replace(vec![]);
        assert!(p.fx.is_empty() && p.list.len() == 2, "an empty list changes nothing");
    }

    #[test]
    fn one_panel_at_a_time() {
        let mut p = player(&["/m/a.mp3"]);
        p.open_panel("queue");
        assert!(p.queue_panel && !p.sound_panel);
        p.open_panel("sound");
        assert!(p.sound_panel && !p.queue_panel, "opening one closes the other");
        p.open_panel("sound");
        assert!(!p.panel_open(), "the same key again closes it");
    }

    #[test]
    fn a_sound_preset_sets_mpvs_filter_and_flat_clears_it() {
        let mut p = player(&["/m/a.mp3"]);
        p.set_eq(Eq::Bass);
        assert_eq!(sets(&p, "af"), [Eq::Bass.mpv_af()]);
        p.set_eq(Eq::Flat);
        assert_eq!(sets(&p, "af").last().map(|s| s.as_str()), Some(""));
        assert_eq!(p.eq, Eq::Flat);
    }

    #[test]
    fn the_gapless_switch_is_applied_and_kept_and_a_bad_place_is_told() {
        let d = std::env::temp_dir().join(format!("neri-play-prefs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let f = d.join("prefs");
        let mut p = player(&["/m/a.mp3"]);
        p.prefs_path = Some(f.clone());
        p.toggle_gapless();
        assert_eq!(sets(&p, "gapless-audio"), ["no"]);
        assert!(!Prefs::parse(&std::fs::read_to_string(&f).unwrap()).gapless);
        p.toggle_gapless();
        assert!(Prefs::parse(&std::fs::read_to_string(&f).unwrap()).gapless);
        let mut q = player(&["/m/a.mp3"]);
        q.prefs_path = Some(f.join("no/way"));
        q.toggle_gapless();
        assert_eq!(sets(&q, "gapless-audio"), ["no"], "it still applies for this run");
        assert!(q.toast.as_ref().is_some_and(|t| t.0.contains("prefs")), "{:?}", q.toast);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn music_folders_are_remembered_once_scanned_again_and_removed() {
        let d = std::env::temp_dir().join(format!("neri-play-libprefs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let f = d.join("prefs");
        let mut p = player(&["/m/a.mp3"]);
        p.prefs_path = Some(f.clone());
        p.lib_add_folder(PathBuf::from("/music/one"));
        p.lib_add_folder(PathBuf::from("/music/one"));
        p.lib_add_folder(PathBuf::from("relative/dir"));
        p.lib_add_folder(PathBuf::from("/music/two"));
        assert_eq!(p.prefs.library, [PathBuf::from("/music/one"), PathBuf::from("/music/two")], "twice is once, a relative path is no folder");
        assert_eq!(Prefs::parse(&std::fs::read_to_string(&f).unwrap()).library, p.prefs.library, "kept on disk");
        assert!(p.fx.iter().any(|x| matches!(x, Fx::LibScan(v) if v.len() == 2)), "adding scans the folders");
        p.lib_remove_folder(0);
        assert_eq!(Prefs::parse(&std::fs::read_to_string(&f).unwrap()).library, [PathBuf::from("/music/two")]);
        p.lib_remove_folder(9);
        assert_eq!(p.prefs.library.len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_library_opens_empty_without_folders_and_scans_once_with_them() {
        let mut p = player(&["/m/a.mp3"]);
        p.open_panel("library");
        assert!(p.lib_panel && p.fx.is_empty(), "no folders: nothing to scan");
        p.open_panel("library");
        p.prefs.library = vec![PathBuf::from("/music")];
        p.open_panel("library");
        assert_eq!(p.fx.iter().filter(|x| matches!(x, Fx::LibScan(_))).count(), 1);
        assert!(p.lib_scanning);
        p.open_panel("library");
        p.open_panel("library");
        assert_eq!(p.fx.iter().filter(|x| matches!(x, Fx::LibScan(_))).count(), 1, "still scanning: not twice");
        p.lib_done(Default::default(), 2);
        assert!(!p.lib_scanning && p.lib_scanned && p.lib_skipped == 2);
    }

    #[test]
    fn a_click_on_an_album_or_artist_replaces_the_queue_with_its_files() {
        use crate::library::{Library, Track};
        let t = |a: &str, al: &str, n: u32| Track { path: PathBuf::from(format!("/m/{a}/{al}/{n}.mp3")), title: n.to_string(), artist: a.into(), album: al.into(), track: n, disc: 1, ..Default::default() };
        let mut p = player(&["/old.mp3"]);
        p.lib_done(Library::build(vec![t("B", "X", 2), t("B", "X", 1), t("B", "Y", 1)]), 0);
        p.lib_panel = true;
        p.lib_play("album", 0);
        assert_eq!(p.list, [PathBuf::from("/m/B/X/1.mp3"), PathBuf::from("/m/B/X/2.mp3")]);
        assert!(!p.lib_panel);
        p.lib_play("artist", 0);
        assert_eq!(p.list.len(), 3, "all the artist's albums");
        let before = p.list.clone();
        p.lib_play("album", 99);
        assert_eq!(p.list, before, "a row that is not there changes nothing");
    }

    #[test]
    fn the_cover_beside_the_track_is_found_and_remembered() {
        let d = std::env::temp_dir().join(format!("neri-play-cover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("cover.jpg"), b"x").unwrap();
        let mut p = player(&[d.join("a.mp3").to_str().unwrap()]);
        assert_eq!(p.cover(), Some(d.join("cover.jpg")));
        std::fs::remove_file(d.join("cover.jpg")).unwrap();
        assert_eq!(p.cover(), Some(d.join("cover.jpg")), "asked again for the same file, it is not looked up again");
        let mut link = player(&["https://x.org/a.mp3"]);
        assert_eq!(link.cover(), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
