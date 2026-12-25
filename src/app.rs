// Окно плеера: xdg-toplevel, shm-буфер XRGB в физических пикселях. mpv рисует кадр прямо в
// буфер, интерфейс ложится сверху (при HiDPI — логическим холстом с увеличением клетками).
// mpv будит цикл событий из своих нитей (calloop ping); новые кадры — по кадрам композитора.
// Пока видео идёт, экран не гаснет (idle-inhibit), курсор прячется вместе с панелями.

use crate::font::Fonts;
use crate::gfx::Canvas;
use crate::icons::Icons;
use crate::mpv::{Event, Mpv};
use crate::play::{Act, Fx, Ui, P};
use calloop::timer::{TimeoutAction, Timer};
use calloop::{EventLoop, LoopHandle};
use calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry, delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{cursor_shape::CursorShapeManager, PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        xdg::{
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
            XdgShell,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use std::time::{Duration, Instant};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
    Connection, Dispatch, QueueHandle,
};
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1};
use wayland_protocols::wp::fractional_scale::v1::client::{wp_fractional_scale_manager_v1 as frac_mgr, wp_fractional_scale_v1 as frac};
use wayland_protocols::wp::idle_inhibit::zv1::client::{zwp_idle_inhibit_manager_v1 as idle_mgr, zwp_idle_inhibitor_v1 as idle};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};

enum Drag {
    Seek(i32, i32),
    Vol(i32, i32),
}

/// a request of the screen reader: the index of the control and whether to press it (false: only focus)
struct A11yReq(usize, bool);

pub struct App {
    /// the controls of the last frame for the screen reader (neri_px::a11y_bridge)
    reader: neri_px::a11y_bridge::Reader,
    a11y_tx: calloop::channel::Sender<A11yReq>,
    conn: Connection,
    qh: QueueHandle<App>,
    handle: LoopHandle<'static, App>,
    registry: RegistryState,
    seat: SeatState,
    outputs: OutputState,
    shm: Shm,
    window: Window,
    mpv: Mpv,
    cursor_mgr: Option<CursorShapeManager>,
    cursor_dev: Option<WpCursorShapeDeviceV1>,
    cursor_now: Option<Shape>,
    cursor_hidden: bool,
    enter_serial: u32,
    idle_mgr: Option<idle_mgr::ZwpIdleInhibitManagerV1>,
    inhibitor: Option<idle::ZwpIdleInhibitorV1>,
    scale: f64,
    hidpi: Option<(frac::WpFractionalScaleV1, wp_viewport::WpViewport)>,
    scratch: Vec<u32>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    mods: Modifiers,
    drag: Option<Drag>,
    press_act: Option<Act>,
    last_click: Option<Instant>,
    pool: Option<SlotPool>,
    configured: bool,
    dirty: bool,
    /// холст интерфейса (HiDPI) весь прозрачный: чистить перед кадром не нужно
    scratch_clean: bool,
    frame_pending: bool,
    wheel_v: neri_px::wheel::Steps,
    wheel_h: neri_px::wheel::Steps,
    anim: bool,
    zones: Vec<neri_px::ui::Zone<Act>>,
    fonts: Fonts,
    icons: Icons,
    p: P,
    quit: bool,
    title: String,
    ui_was: bool,
    /// MPRIS on the session bus (None: no bus, the Player works as before)
    mpris: Option<crate::mpris::Server>,
    qio: calloop::channel::Sender<Qio>,
}

/// папка «изображения» из user-dirs.dirs: туда — сохранённые кадры
fn pictures() -> std::path::PathBuf {
    crate::paths::pictures()
}

/// the answer of a playlist dialog, which runs on its own thread so the window never waits for it
enum Qio {
    Saved(Result<std::path::PathBuf, String>),
    Opened(Result<Vec<std::path::PathBuf>, String>),
    Scanned(crate::library::Library, usize),
    Folder(std::path::PathBuf),
}

pub fn run(mut p: P) -> i32 {
    let Ok(conn) = Connection::connect_to_env() else {
        eprintln!("neri-play: no Wayland display");
        return 1;
    };
    let Ok((globals, mut queue)) = registry_queue_init::<App>(&conn) else { return 1 };
    let qh = queue.handle();
    let mut ev: EventLoop<'static, App> = EventLoop::try_new().expect("event loop");
    let handle = ev.handle();
    // mpv будит цикл из своих нитей
    let (ping, ping_src) = calloop::ping::make_ping().expect("ping");
    handle.insert_source(ping_src, |_, _, app: &mut App| app.pump()).expect("ping source");
    let (a11y_tx, a11y_rx) = calloop::channel::channel::<A11yReq>();
    handle
        .insert_source(a11y_rx, |e, _, app: &mut App| {
            if let calloop::channel::Event::Msg(A11yReq(i, true)) = e {
                // a press from the screen reader is a click on the control under the centre of that node
                let act = app.reader.node(i).and_then(|n| neri_px::a11y::zone_for(&app.zones, n)).map(|z| z.act.clone());
                if let Some(Act::Btn(b)) = act {
                    app.p.btn(b);
                    app.effects();
                    app.dirty = true;
                }
            }
        })
        .expect("a11y channel");
    // MPRIS: other programs see the Player and can pause, skip and seek it; their requests come to the loop as messages
    let (mp_tx, mp_rx) = calloop::channel::channel::<crate::mpris::Cmd>();
    handle
        .insert_source(mp_rx, |e, _, app: &mut App| {
            if let calloop::channel::Event::Msg(c) = e {
                app.mpris_cmd(c);
            }
        })
        .expect("mpris channel");
    let mpris = crate::mpris::Server::start(mp_tx);
    let (qio_tx, qio_rx) = calloop::channel::channel::<Qio>();
    handle
        .insert_source(qio_rx, |e, _, app: &mut App| {
            if let calloop::channel::Event::Msg(m) = e {
                match m {
                    Qio::Saved(Ok(path)) => app.p.toast(crate::tf!("список сохранён: {}", "playlist saved: {}", "lista salva: {}", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())),
                    Qio::Saved(Err(e)) => app.p.toast(crate::tf!("список не сохранился: {}", "the playlist was not saved: {}", "a lista não foi salva: {}", e)),
                    Qio::Opened(Ok(list)) => app.p.queue_replace(list),
                    Qio::Scanned(lib, skipped) => app.p.lib_done(lib, skipped),
                    Qio::Folder(d) => app.p.lib_add_folder(d),
                    Qio::Opened(Err(e)) => app.p.toast(crate::tf!("список не открылся: {}", "the playlist did not open: {}", "a lista não abriu: {}", e)),
                }
                app.effects();
                app.dirty = true;
            }
        })
        .expect("queue channel");
    let state = crate::paths::state_dir().join("play");
    let _ = std::fs::create_dir_all(&state);
    // позиции «продолжить с того же места» mpv не чистит сам: год не открывали — забыть
    let wl = state.join("watch_later");
    std::thread::spawn(move || crate::paths::tidy(&wl, 365, 64 << 20));
    let prefs_path = state.join("prefs");
    let prefs = std::fs::read_to_string(&prefs_path).map(|t| crate::extras::Prefs::parse(&t)).unwrap_or_default();
    p.prefs = prefs.clone();
    p.prefs_path = Some(prefs_path);
    let pics = pictures();
    let opts: Vec<(&str, String)> = vec![
        ("config", "no".into()),
        ("vo", "libmpv".into()),
        ("hwdec", "auto-copy-safe".into()),
        ("terminal", "no".into()),
        ("input-default-bindings", "no".into()),
        ("input-vo-keyboard", "no".into()),
        ("osc", "no".into()),
        ("osd-level", "0".into()),
        ("idle", "yes".into()),
        ("keep-open", "yes".into()),
        ("gapless-audio", prefs.mpv_gapless().into()),
        ("audio-client-name", "neri-play".into()),
        ("volume-max", "130".into()),
        ("sub-auto", "fuzzy".into()),
        // программный рендер: билинейный масштаб заметно дешевле lanczos, пиксельный режим — point
        ("zimg-scaler", "bilinear".into()),
        ("zimg-dither", "no".into()),
        ("sws-scaler", "bilinear".into()),
        ("save-position-on-quit", "yes".into()),
        ("resume-playback", "yes".into()),
        ("watch-later-dir", state.join("watch_later").to_string_lossy().to_string()),
        ("watch-later-options", "start,aid,sid".into()),
        ("screenshot-dir", pics.to_string_lossy().to_string()),
        ("screenshot-template", "neri-play-%F-%P".into()),
        ("screenshot-format", "png".into()),
    ];
    // свои опции mpv поверх наших: NERI_PLAY_OPTS="hwdec=no,zimg-scaler=spline36"
    let extra = std::env::var("NERI_PLAY_OPTS").unwrap_or_default();
    let mut o: Vec<(&str, &str)> = opts.iter().map(|(k, v)| (*k, v.as_str())).collect();
    o.extend(extra.split(',').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.trim(), v.trim())));
    let mpv = match Mpv::new(&o, Box::new(move || ping.ping())) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("neri-play: {e}");
            // без libmpv играть нечем: скажем, какой пакет поставить
            let msg = crate::tf!("нет {} — поставь пакет mpv (libmpv)", "no {}: install the mpv package (libmpv)", "{} ausente: instale o pacote mpv (libmpv)", e);
            let _ = std::process::Command::new("notify-send").args(["-a", "neri-play", "neri-play", &msg]).status();
            return 2;
        }
    };
    for k in [
        ("time-pos", 'd'),
        ("duration", 'd'),
        ("demuxer-cache-time", 'd'),
        ("pause", 'b'),
        ("paused-for-cache", 'b'),
        ("volume", 'd'),
        ("mute", 'b'),
        ("speed", 'd'),
        ("loop-file", 's'),
        ("loop-playlist", 's'),
        ("sub-delay", 'd'),
        ("media-title", 's'),
        ("metadata/by-key/artist", 's'),
        ("vo-configured", 'b'),
        ("dwidth", 'i'),
        ("dheight", 'i'),
        ("aid", 's'),
        ("sid", 's'),
        ("playlist-pos", 'i'),
        ("video-codec", 's'),
        ("audio-codec-name", 's'),
        ("hwdec-current", 's'),
        ("container-fps", 'd'),
        ("file-format", 's'),
        ("file-size", 'i'),
        ("track-list/count", 'i'),
        ("osd-dimensions/mt", 'd'),
        ("osd-dimensions/mb", 'd'),
        ("osd-dimensions/ml", 'd'),
        ("osd-dimensions/mr", 'd'),
    ] {
        mpv.observe(k.0, k.1);
    }
    p.speeds_path = Some(state.join("speeds.tsv"));
    p.speeds = crate::extras::Speeds::load(&state.join("speeds.tsv"));
    for f in &p.list {
        mpv.cmd(&["loadfile", &f.to_string_lossy(), "append"]);
    }
    if !p.list.is_empty() {
        mpv.cmd(&["playlist-play-index", &p.idx.to_string()]);
    } else {
        p.err = Some(crate::i18n::tr("нет файлов").to_string());
    }
    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor");
    let xdg = XdgShell::bind(&globals, &qh).expect("xdg_shell");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm");
    let surface = compositor.create_surface(&qh);
    let window = xdg.create_window(surface, WindowDecorations::RequestServer, &qh);
    window.set_app_id("neri-play");
    window.set_title(p.win_title());
    window.set_min_size(Some((420, 260)));
    window.commit();
    let hidpi = {
        let fm: Option<frac_mgr::WpFractionalScaleManagerV1> = globals.bind(&qh, 1..=1, ()).ok();
        let vpr: Option<wp_viewporter::WpViewporter> = globals.bind(&qh, 1..=1, ()).ok();
        match (fm, vpr) {
            (Some(fm), Some(vpr)) => Some((fm.get_fractional_scale(window.wl_surface(), &qh, ()), vpr.get_viewport(window.wl_surface(), &qh, ()))),
            _ => None,
        }
    };
    let font = p.look.font("view").to_string();
    let mut app = App {
        conn: conn.clone(),
        qh: qh.clone(),
        handle: handle.clone(),
        registry: RegistryState::new(&globals),
        seat: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        shm,
        window,
        mpv,
        cursor_mgr: CursorShapeManager::bind(&globals, &qh).ok(),
        cursor_dev: None,
        cursor_now: None,
        cursor_hidden: false,
        enter_serial: 0,
        idle_mgr: globals.bind(&qh, 1..=1, ()).ok(),
        inhibitor: None,
        scale: 1.0,
        hidpi,
        scratch: vec![],
        pointer: None,
        keyboard: None,
        mods: Modifiers::default(),
        drag: None,
        press_act: None,
        reader: Default::default(),
        a11y_tx,
        last_click: None,
        pool: None,
        configured: false,
        dirty: true,
        frame_pending: false,
        wheel_v: Default::default(),
        wheel_h: Default::default(),
        scratch_clean: false,
        anim: false,
        zones: vec![],
        fonts: Fonts::with(&font),
        icons: Icons::new(""),
        p,
        quit: false,
        title: String::new(),
        ui_was: true,
        mpris,
        qio: qio_tx,
    };
    handle
        .insert_source(Timer::from_duration(Duration::from_millis(100)), |_, _, app: &mut App| {
            app.tick();
            // прятать нечего — раз в секунду (кадры и время идут событиями mpv, не от тика)
            TimeoutAction::ToDuration(Duration::from_millis(if app.p.animating() { 40 } else if app.p.hide_soon() { 250 } else { 1000 }))
        })
        .expect("timer");
    let _ = queue.roundtrip(&mut app);
    WaylandSource::new(conn.clone(), queue).insert(handle.clone()).expect("wayland source");
    while !app.quit {
        if ev.dispatch(Some(Duration::from_secs(1)), &mut app).is_err() {
            break;
        }
        app.flush();
        app.mpris_sync();
    }
    0
}

impl App {
    /// a request from another program over MPRIS, done the way the same button would be
    fn mpris_cmd(&mut self, c: crate::mpris::Cmd) {
        use crate::mpris::Cmd;
        match c {
            Cmd::Play if self.p.paused => self.p.btn("play"),
            Cmd::Pause if !self.p.paused => self.p.btn("play"),
            Cmd::PlayPause => self.p.btn("play"),
            Cmd::Stop => {
                if !self.p.paused {
                    self.p.btn("play");
                }
                self.p.btn("start");
            }
            Cmd::Next => self.p.btn("next"),
            Cmd::Prev => self.p.btn("prev"),
            Cmd::SeekRel(s) => self.p.seek_rel(s),
            Cmd::SeekAbs(t) if self.p.dur > 0.0 => self.p.seek_frac(t / self.p.dur, true),
            Cmd::Volume(v) => self.p.set_volume(v * 100.0),
            Cmd::Rate(r) => self.p.set_speed_to(r),
            Cmd::Loop(m) => {
                let (f, l) = m.mpv_values();
                self.p.looping = f == "inf";
                self.p.loop_pl = l == "inf";
                self.p.fx.push(Fx::Set("loop-file", f.into()));
                self.p.fx.push(Fx::Set("loop-playlist", l.into()));
            }
            Cmd::Quit => self.quit = true,
            _ => {}
        }
        self.effects();
        self.dirty = true;
    }

    /// tell the bus what plays now (the bus thread only reads this snapshot)
    fn mpris_sync(&mut self) {
        let Some(m) = self.mpris.as_mut() else { return };
        let art_url = self.p.cover().map(|c| crate::mpris::url_of(&c.to_string_lossy())).unwrap_or_default();
        let p = &self.p;
        let has_file = p.loaded && p.err.is_none();
        let snap = crate::mpris::Snap {
            has_file,
            paused: p.paused,
            title: if p.title.is_empty() { p.name() } else { p.title.clone() },
            artist: p.artist.clone(),
            url: p.path().map(|f| crate::mpris::url_of(&f.to_string_lossy())).unwrap_or_default(),
            length_s: p.dur,
            volume: p.volume / 100.0,
            can_next: p.list.len() > 1 && p.idx + 1 < p.list.len(),
            can_prev: p.list.len() > 1 && p.idx > 0,
            rate: p.speed,
            art_url,
            loop_mode: crate::mpris::LoopMode::from_flags(p.looping, p.loop_pl),
        };
        m.publish(snap, p.pos);
    }

    /// события mpv и новые кадры
    fn pump(&mut self) {
        while let Some(e) = self.mpv.event() {
            match e {
                Event::Prop(k, v) => {
                    let was_paused = self.p.paused;
                    self.p.prop(&k, v);
                    if k == "time-pos" && !self.p.ui_visible() {
                        // время на спрятанных панелях не рисуем
                        continue;
                    }
                    if k == "pause" && was_paused != self.p.paused {
                        self.p.active_at = Instant::now();
                    }
                    self.dirty = true;
                }
                Event::FileLoaded => {
                    self.p.loaded = true;
                    self.p.err = None;
                    self.p.file_loaded();
                    self.read_chapters();
                    self.dirty = true;
                }
                Event::VideoReconfig => self.dirty = true,
                Event::EndFile(err) => {
                    if let Some(e) = err {
                        self.p.toast(e.clone());
                        self.p.err = Some(e);
                    }
                    self.dirty = true;
                }
                Event::Shutdown => self.quit = true,
            }
        }
        if self.mpv.frame_ready() {
            self.dirty = true;
        }
        self.inhibit();
        self.effects();
    }

    /// the chapters of the open file (empty when it has none)
    fn read_chapters(&mut self) {
        let n: usize = self.mpv.get("chapter-list/count").and_then(|s| s.trim().parse().ok()).unwrap_or(0);
        self.p.chapters = (0..n.min(2000))
            .filter_map(|i| {
                let t: f64 = self.mpv.get(&format!("chapter-list/{i}/time"))?.trim().parse().ok()?;
                let title = self.mpv.get(&format!("chapter-list/{i}/title")).unwrap_or_default();
                Some(crate::extras::Chapter { t, title })
            })
            .collect();
        if self.p.chapters.is_empty() {
            self.p.chap_panel = false;
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        self.p.sleep_tick(now);
        if self.p.sleep.active() && self.p.ui_visible() {
            self.dirty = true;
        }
        self.effects();
        if self.p.look.stale() {
            let font = self.p.look.font("view").to_string();
            self.p.look = crate::look::Look::load("play");
            neri_px::motion::set_enabled(self.p.look.motion.enabled);
            if self.p.look.font("view") != font {
                self.fonts = Fonts::with(self.p.look.font("view"));
            }
            crate::i18n::set(&self.p.look.lang);
            self.dirty = true;
        }
        let vis = self.p.ui_visible();
        if vis != self.ui_was || self.p.animating() {
            self.dirty = true;
        }
        self.ui_was = vis;
        // курсор прячется вместе с панелями
        if !vis && !self.cursor_hidden && self.p.ptr.is_some() {
            if let Some(ptr) = &self.pointer {
                ptr.set_cursor(self.enter_serial, None, 0, 0);
                self.cursor_hidden = true;
                self.cursor_now = None;
            }
        }
        self.flush();
    }

    /// экран не гаснет, пока идёт видео
    fn inhibit(&mut self) {
        let want = self.p.video && !self.p.paused && self.p.loaded;
        if want == self.inhibitor.is_some() {
            return;
        }
        match (&self.idle_mgr, want) {
            (Some(m), true) => self.inhibitor = Some(m.create_inhibitor(self.window.wl_surface(), &self.qh, ())),
            _ => {
                if let Some(i) = self.inhibitor.take() {
                    i.destroy();
                }
            }
        }
    }

    fn effects(&mut self) {
        for f in std::mem::take(&mut self.p.fx) {
            match f {
                Fx::Close => self.quit = true,
                Fx::Fullscreen(on) => {
                    if on {
                        self.window.set_fullscreen(None);
                    } else {
                        self.window.unset_fullscreen();
                    }
                }
                Fx::Cmd(a) => {
                    let a: Vec<&str> = a.iter().map(|s| s.as_str()).collect();
                    self.mpv.cmd(&a);
                }
                Fx::Set(k, v) => self.mpv.set(k, &v),
                Fx::QueueSave => {
                    let (tx, list) = (self.qio.clone(), self.p.list.clone());
                    std::thread::spawn(move || {
                        if let Some(path) = crate::queue::pick(true, &crate::queue::start_dir()) {
                            let _ = tx.send(Qio::Saved(crate::queue::save(&path, &list).map(|_| path)));
                        }
                    });
                }
                Fx::LibScan(dirs) => {
                    let tx = self.qio.clone();
                    std::thread::spawn(move || {
                        let (tracks, skipped) = crate::library::scan(&dirs);
                        let _ = tx.send(Qio::Scanned(crate::library::Library::build(tracks), skipped));
                    });
                }
                Fx::LibAdd => {
                    let tx = self.qio.clone();
                    std::thread::spawn(move || {
                        if let Some(d) = crate::queue::pick_dir(&crate::queue::start_dir()) {
                            let _ = tx.send(Qio::Folder(d));
                        }
                    });
                }
                Fx::OpenMedia => {
                    let tx = self.qio.clone();
                    std::thread::spawn(move || {
                        let o = std::process::Command::new("neri-files").args(["--pick", "open", "--multiple", "--filter", "Media|video/*;audio/*", "--folder"]).arg(crate::queue::start_dir()).output();
                        let l: Vec<std::path::PathBuf> = o.ok().map(|o| String::from_utf8_lossy(&o.stdout).lines().filter(|l| !l.is_empty()).map(std::path::PathBuf::from).collect()).unwrap_or_default();
                        if !l.is_empty() {
                            let _ = tx.send(Qio::Opened(Ok(l)));
                        }
                    });
                }
                Fx::QueueOpen => {
                    let tx = self.qio.clone();
                    std::thread::spawn(move || {
                        if let Some(path) = crate::queue::pick(false, &crate::queue::start_dir()) {
                            let _ = tx.send(Qio::Opened(crate::queue::load(&path)));
                        }
                    });
                }
            }
        }
        let t = self.p.win_title();
        if t != self.title {
            self.window.set_title(t.clone());
            self.title = t;
        }
        self.dirty = true;
    }

    fn flush(&mut self) {
        if self.dirty && self.configured && !self.frame_pending {
            self.draw();
        }
        let _ = self.conn.flush();
    }

    fn draw(&mut self) {
        self.dirty = false;
        let (w, h) = (self.p.w, self.p.h);
        let (pw, ph) = if self.hidpi.is_none() || self.scale == 1.0 { (w, h) } else { neri_px::gfx::phys(w, h, self.scale) };
        // Orbit draws its interface straight into the physical buffer (Canvas::scaled): text in the screen's own resolution, sharp at 1.25, 1.5, 2
        let direct = (pw, ph) != (w, h) && neri_px::orbit::on();
        let up = (pw, ph) != (w, h) && !direct;
        let need = (pw * ph * 4) as usize;
        if self.pool.as_ref().map(|p| p.len() < need).unwrap_or(true) {
            self.pool = SlotPool::new(need * 2, &self.shm).ok();
        }
        let Some(pool) = self.pool.as_mut() else { return };
        let Ok((buffer, bytes)) = pool.create_buffer(pw, ph, pw * 4, wl_shm::Format::Xrgb8888) else { return };
        let (out_ptr, out_len) = (bytes.as_mut_ptr() as *mut u32, bytes.len() / 4);
        // SAFETY: буфер пула живёт до attach ниже, других ссылок на него нет
        let out = unsafe { std::slice::from_raw_parts_mut(out_ptr, out_len) };
        let video = self.p.video && self.p.err.is_none();
        if video {
            self.mpv.render(out, pw, ph);
            // поля вокруг кадра — цветом темы (mpv в программном режиме льёт чёрный); в светлой
            // теме — её самым тёмным тоном: светлые поля вокруг кино слепят
            let [mt, mb, ml, mr] = self.p.margins.map(|m| m.max(0.0) as i32);
            let t = &self.p.look.theme;
            let c = if t.light { t.text.0 } else { t.bg.0 } | 0xff00_0000;
            let mut cv = Canvas::new(out, pw, ph);
            for r in [neri_px::gfx::R::new(0, 0, pw, mt), neri_px::gfx::R::new(0, ph - mb, pw, mb), neri_px::gfx::R::new(0, mt, ml, ph - mt - mb), neri_px::gfx::R::new(pw - mr, mt, mr, ph - mt - mb)] {
                if !r.empty() {
                    cv.set(r, neri_px::gfx::C(c));
                }
            }
        }
        let mut scratch = std::mem::take(&mut self.scratch);
        let drew;
        {
            let buf: &mut [u32] = if up {
                // холст интерфейса остался пустым с прошлого кадра (панели спрятаны): не чистить его
                // заново на каждом кадре видео
                if !self.scratch_clean || scratch.len() != (w * h) as usize {
                    scratch.clear();
                    scratch.resize((w * h) as usize, 0);
                }
                &mut scratch
            } else {
                out
            };
            let mut ui = Ui { cv: if direct { Canvas::scaled(buf, w, h, self.scale as f32) } else { Canvas::new(buf, w, h) }, f: &mut self.fonts, ic: &mut self.icons, t: self.p.look.theme, zones: vec![], ptr: self.p.ptr, down: self.press_act.is_some(), anim: false, blink: true, tr: crate::i18n::tr };
            self.reader.begin();
            drew = crate::play::draw(&mut ui, &self.p, w, h, !video);
            self.zones = std::mem::take(&mut ui.zones);
            self.anim = ui.anim;
        }
        {
            let tx = self.a11y_tx.clone();
            let title = self.p.win_title();
            self.reader.end("", &title, move || {
                Box::new(move |i, press| {
                    let _ = tx.send(A11yReq(i, press));
                })
            });
        }
        if up {
            // SAFETY: тот же буфер пула; прошлая ссылка `out` больше не используется
            let out = unsafe { std::slice::from_raw_parts_mut(out_ptr, out_len) };
            if !video {
                neri_px::gfx::upscale(&scratch, w, h, out, pw, ph);
            } else if drew {
                neri_px::gfx::overlay_up(&scratch, w, h, out, pw, ph);
            }
            // поверх видео пусто — кадр mpv уже в буфере, проходить по нему незачем
            self.scratch_clean = !drew;
        }
        self.scratch = scratch;
        let surf = self.window.wl_surface().clone();
        if let Some((_, vp)) = &self.hidpi {
            vp.set_destination(w, h);
        }
        surf.damage_buffer(0, 0, pw, ph);
        // кадры композитора задают темп, пока идёт видео или анимация
        if self.anim || (video && !self.p.paused) {
            surf.frame(&self.qh, surf.clone());
            self.frame_pending = true;
        }
        let _ = buffer.attach_to(&surf);
        surf.commit();
    }

    fn zone_at(&self, x: f64, y: f64) -> Option<neri_px::ui::Zone<Act>> {
        self.zones.iter().rev().find(|z| z.r.contains(x, y)).cloned()
    }

    fn set_cursor(&mut self, c: Shape) {
        if self.cursor_now == Some(c) && !self.cursor_hidden {
            return;
        }
        self.cursor_now = Some(c);
        self.cursor_hidden = false;
        if let Some(d) = &self.cursor_dev {
            d.set_shape(self.enter_serial, c);
        }
    }

    fn key(&mut self, e: &KeyEvent) {
        let (c, s) = (self.mods.ctrl, self.mods.shift);
        let p = &mut self.p;
        p.active_at = Instant::now();
        let step = if s { 1.0 } else if c { 30.0 } else { 5.0 };
        // the danger card owns the keyboard while it is open
        if let Some((_, cf)) = p.confirm.as_mut() {
            use neri_px::states::{Key, Verdict};
            let k = match e.keysym {
                Keysym::Escape => Some(Key::Esc),
                Keysym::Return | Keysym::KP_Enter => Some(Key::Enter),
                Keysym::Tab | Keysym::ISO_Left_Tab => Some(Key::Tab),
                Keysym::Left => Some(Key::Left),
                Keysym::Right => Some(Key::Right),
                _ => None,
            };
            match k.map(|k| cf.key(k)) {
                Some(Verdict::Cancel) => p.btn("rm_no"),
                Some(Verdict::Accept) => p.btn("rm_yes"),
                _ => {}
            }
            self.effects();
            self.dirty = true;
            return;
        }
        match e.keysym {
            Keysym::Escape => {
                if p.panel_open() {
                    p.close_panels();
                } else if p.info {
                    p.info = false;
                } else if p.full {
                    p.btn("full");
                } else {
                    p.btn("close");
                }
            }
            Keysym::space | Keysym::XF86_AudioPlay | Keysym::XF86_AudioPause => p.btn("play"),
            Keysym::Left => p.seek_rel(-step),
            Keysym::Right => p.seek_rel(step),
            Keysym::Up => p.set_volume(p.volume + 5.0),
            Keysym::Down => p.set_volume(p.volume - 5.0),
            Keysym::Page_Up | Keysym::XF86_AudioPrev => p.go(-1),
            Keysym::Page_Down | Keysym::XF86_AudioNext => p.go(1),
            Keysym::Home => p.btn("start"),
            Keysym::Return | Keysym::KP_Enter | Keysym::F11 => p.btn("full"),
            Keysym::BackSpace => p.btn("speed"),
            Keysym::XF86_AudioMute => p.btn("mute"),
            _ => match e.raw_code {
                // по физическим клавишам — и в русской раскладке
                16 if c => p.btn("close"), // ctrl+q
                16 => p.btn("close"),      // q
                37 => p.btn("play"),       // k
                36 => p.seek_rel(-10.0),   // j
                38 => p.btn("loop"),       // l
                33 => p.btn("full"),       // f
                50 => p.btn("mute"),       // m
                49 if s => p.chapter_step(1),  // shift+n
                25 if s => p.chapter_step(-1), // shift+p
                49 => p.go(1),             // n
                25 => p.go(-1),            // p
                20 => p.btn("sleep"),      // t
                48 => p.btn("ab"),         // b
                35 => p.btn("chapters"),   // h
                22 => p.btn("queue"),      // u
                34 => p.btn("sound"),      // g
                24 => p.btn("library"),    // o
                44 if c => p.sub_delay_step(0.0), // ctrl+z
                44 if s => p.sub_delay_step(0.1), // shift+z
                44 => p.sub_delay_step(-0.1),     // z
                30 => p.btn("audio"),      // a
                31 => p.btn("subs"),       // s
                45 => p.btn("pixel"),      // x
                46 => p.btn("shot"),       // c
                23 => p.btn("info"),       // i
                18 => p.btn("folder"),     // e
                26 => p.btn("slower"),     // [
                27 => p.btn("faster"),     // ]
                51 => p.btn("frameback"),  // ,
                52 => p.btn("frame"),      // .
                // 1…9 и 0 — к 10 %…90 % и в начало
                2..=10 => p.seek_frac((e.raw_code - 1) as f64 / 10.0, true),
                11 => p.seek_frac(0.0, true),
                _ => {}
            },
        }
        self.effects();
    }

    /// доля по горизонтали внутри зоны (у шкалы — без полей по 4 px)
    fn frac_in(x: f64, x0: i32, x1: i32) -> f64 {
        ((x - x0 as f64) / (x1 - x0).max(1) as f64).clamp(0.0, 1.0)
    }

    fn on_pointer(&mut self, e: &PointerEvent) {
        let (x, y) = e.position;
        match e.kind {
            PointerEventKind::Enter { serial } => {
                self.enter_serial = serial;
                self.cursor_now = None;
                self.p.ptr = Some((x, y));
                self.p.active_at = Instant::now();
                self.set_cursor(Shape::Default);
                self.dirty = true;
            }
            PointerEventKind::Leave { .. } => {
                self.p.ptr = None;
                self.p.over_ui = false;
                self.dirty = true;
            }
            PointerEventKind::Motion { .. } => {
                let moved = self.p.ptr.map(|(px, py)| (px - x).abs() + (py - y).abs() > 0.5).unwrap_or(true);
                self.p.ptr = Some((x, y));
                if moved {
                    self.p.active_at = Instant::now();
                }
                let z = self.zone_at(x, y);
                self.p.over_ui = matches!(z.as_ref().map(|z| &z.act), Some(Act::Btn(_) | Act::Chap(_) | Act::Q(..) | Act::Eq(_) | Act::Lib(..) | Act::Block | Act::Seek | Act::Vol));
                match self.drag {
                    Some(Drag::Seek(x0, x1)) => {
                        let k = Self::frac_in(x, x0, x1);
                        self.p.seek_drag = Some(k);
                        self.p.seek_frac(k, false);
                        self.effects();
                    }
                    Some(Drag::Vol(x0, x1)) => {
                        let k = Self::frac_in(x, x0, x1);
                        self.p.set_volume((k * 100.0 / 10.0).ceil() * 10.0);
                        self.effects();
                    }
                    None => {
                        let shape = match z.map(|z| z.act) {
                            Some(Act::Btn(_) | Act::Chap(_) | Act::Q(..) | Act::Eq(_) | Act::Lib(..) | Act::Seek | Act::Vol) => Shape::Pointer,
                            _ => Shape::Default,
                        };
                        if moved || !self.cursor_hidden {
                            self.set_cursor(shape);
                        }
                    }
                }
                self.dirty = true;
            }
            PointerEventKind::Press { button, .. } => {
                let z = self.zone_at(x, y);
                match button {
                    0x113 => self.p.go(-1),
                    0x114 => self.p.go(1),
                    0x112 => self.p.btn("mute"),
                    0x111 => self.p.btn("play"),
                    0x110 => match z.as_ref().map(|z| (z.act.clone(), z.r)) {
                        Some((Act::Bg, _)) => {
                            let dbl = self.last_click.map(|t| t.elapsed() < Duration::from_millis(350)).unwrap_or(false);
                            self.last_click = Some(Instant::now());
                            if dbl {
                                // второй щелчок вернул паузу как была и развернул окно
                                self.p.btn("play");
                                self.p.btn("full");
                                self.last_click = None;
                            } else if self.p.loaded {
                                self.p.btn("play");
                            }
                        }
                        Some((Act::Seek, r)) => {
                            let (x0, x1) = (r.x + 4, r.right() - 4);
                            let k = Self::frac_in(x, x0, x1);
                            self.p.seek_drag = Some(k);
                            self.p.seek_frac(k, false);
                            self.drag = Some(Drag::Seek(x0, x1));
                        }
                        Some((Act::Vol, r)) => {
                            let (x0, x1) = (r.x + 4, r.right() - 4);
                            self.p.set_volume((Self::frac_in(x, x0, x1) * 10.0).ceil() * 10.0);
                            self.drag = Some(Drag::Vol(x0, x1));
                        }
                        Some((a, _)) => self.press_act = Some(a),
                        None => {}
                    },
                    _ => {}
                }
                self.effects();
            }
            PointerEventKind::Release { button, .. } => {
                if button == 0x110 {
                    // отпустили шкалу — точная перемотка туда
                    if let (Some(Drag::Seek(..)), Some(k)) = (&self.drag, self.p.seek_drag) {
                        self.p.seek_frac(k, true);
                    }
                    self.p.seek_drag = None;
                    self.drag = None;
                    if let Some(a) = self.press_act.take() {
                        if self.zone_at(x, y).map(|z| z.act == a).unwrap_or(false) {
                            match a {
                                Act::Btn(b) => self.p.btn(b),
                                Act::Chap(i) => self.p.chapter_goto(i),
                                Act::Q(i, "go") => self.p.queue_play(i),
                                Act::Q(i, "up") => self.p.queue_move(i, -1),
                                Act::Q(i, "down") => self.p.queue_move(i, 1),
                                Act::Q(i, "del") => self.p.queue_remove(i),
                                Act::Lib(i, k @ ("album" | "artist")) => self.p.lib_play(k, i),
                                Act::Lib(i, "remove") => self.p.confirm = Some((i, neri_px::states::Confirm::default())),
                                Act::Eq(i) => {
                                    if let Some(e) = crate::extras::Eq::ALL.get(i) {
                                        self.p.set_eq(*e);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                self.effects();
            }
            PointerEventKind::Axis { vertical, horizontal, .. } => {
                // щелчок колеса — шаг; тачпад копится в целые шаги, а не меняет громкость и перематывает на каждый свой сдвиг
                let step = |a: &smithay_client_toolkit::seat::pointer::AxisScroll, acc: &mut neri_px::wheel::Steps| match neri_px::wheel::scroll_of(a.discrete, a.value120, a.absolute) {
                    Some(s) => acc.feed(s) as f64,
                    None => 0.0,
                };
                let (dv, dh) = (step(&vertical, &mut self.wheel_v), step(&horizontal, &mut self.wheel_h));
                self.p.active_at = Instant::now();
                if self.p.lib_panel && dv.abs() >= 0.5 {
                    // the library list scrolls with the wheel
                    let total = crate::play::lib_len(&self.p);
                    let max = total.saturating_sub(crate::play::lib_rows(self.p.h));
                    self.p.lib_scroll = if dv > 0.0 { (self.p.lib_scroll + 3).min(max) } else { self.p.lib_scroll.saturating_sub(3) };
                    self.dirty = true;
                    self.effects();
                    return;
                }
                let over_seek = matches!(self.zone_at(x, y).map(|z| z.act), Some(Act::Seek));
                if dh.abs() >= 0.5 || over_seek && dv.abs() >= 0.5 {
                    // вбок или над шкалой — перемотка
                    let k = if dh.abs() >= 0.5 { dh } else { dv };
                    self.p.seek_rel(if k > 0.0 { 5.0 } else { -5.0 });
                } else if dv.abs() >= 0.5 {
                    // колесо — громкость
                    self.p.set_volume(self.p.volume - dv.signum() * 5.0);
                }
                self.effects();
            }
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.frame_pending = false;
        if self.anim {
            self.dirty = true;
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.quit = true;
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window, c: WindowConfigure, _: u32) {
        if let (Some(w), Some(h)) = c.new_size {
            self.p.w = w.get() as i32;
            self.p.h = h.get() as i32;
        }
        self.p.full = c.is_fullscreen();
        self.configured = true;
        self.dirty = true;
        self.frame_pending = false;
        self.draw();
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            let h = self.handle.clone();
            self.keyboard = self.seat.get_keyboard_with_repeat(qh, &seat, None, h, Box::new(|app: &mut App, _, e| app.key(&e))).ok();
        }
        if cap == Capability::Pointer && self.pointer.is_none() {
            if let Ok(p) = self.seat.get_pointer(qh, &seat) {
                if let Some(m) = &self.cursor_mgr {
                    self.cursor_dev = Some(m.get_shape_device(&p, qh));
                }
                self.pointer = Some(p);
            }
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Keyboard {
            if let Some(k) = self.keyboard.take() {
                k.release();
            }
        }
        if cap == Capability::Pointer {
            if let Some(p) = self.pointer.take() {
                p.release();
            }
            self.cursor_dev = None;
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, e: KeyEvent) {
        self.key(&e);
    }
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, e: KeyEvent) {
        self.key(&e);
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, m: Modifiers, _: RawModifiers, _: u32) {
        self.mods = m;
    }
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for e in events {
            self.on_pointer(e);
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

impl Dispatch<frac_mgr::WpFractionalScaleManagerV1, ()> for App {
    fn event(_: &mut Self, _: &frac_mgr::WpFractionalScaleManagerV1, _: frac_mgr::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wp_viewporter::WpViewporter, ()> for App {
    fn event(_: &mut Self, _: &wp_viewporter::WpViewporter, _: wp_viewporter::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wp_viewport::WpViewport, ()> for App {
    fn event(_: &mut Self, _: &wp_viewport::WpViewport, _: wp_viewport::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<frac::WpFractionalScaleV1, ()> for App {
    fn event(app: &mut Self, _: &frac::WpFractionalScaleV1, e: frac::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let frac::Event::PreferredScale { scale } = e {
            let v = scale as f64 / 120.0;
            if v != app.scale {
                app.scale = v;
                app.dirty = true;
            }
        }
    }
}
impl Dispatch<idle_mgr::ZwpIdleInhibitManagerV1, ()> for App {
    fn event(_: &mut Self, _: &idle_mgr::ZwpIdleInhibitManagerV1, _: idle_mgr::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<idle::ZwpIdleInhibitorV1, ()> for App {
    fn event(_: &mut Self, _: &idle::ZwpIdleInhibitorV1, _: idle::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_xdg_shell!(App);
delegate_xdg_window!(App);
delegate_registry!(App);
