//! 界面与状态：七张卡片、趋势图、提示与对话框。

use std::collections::VecDeque;
use std::time::Instant;

use eframe::egui::{self, Color32, RichText, Stroke};

use crate::i18n;
use crate::link::{self, Event, Flag, Job, LogKind, NoticeKind, Slot, Worker};
use crate::proto;
use crate::store::{self, Settings};

const POLL_MS: [u32; 6] = [50, 100, 200, 500, 1000, 2000];
const INFO_MS: [u32; 5] = [0, 1000, 2000, 5000, 10000];
const MAX_LOG: usize = 400;
/// 三条曲线与实时数据读数条共用的颜色
const C_VOLT: egui::Color32 = egui::Color32::from_rgb(0x2f, 0xb8, 0x6e);
const C_CURR: egui::Color32 = egui::Color32::from_rgb(0xe0, 0x5a, 0x6c);
const C_PWR: egui::Color32 = egui::Color32::from_rgb(0x2f, 0x7f, 0xe0);
/// 曲线卡里除画布以外的部分（标题、工具栏、滚动条、边距）
const CHART_CHROME: f32 = 168.0;
/// 上游 0.31 起趋势缓冲区上限可调（默认 4000，范围 200–100000）。
const PTS_PRESETS: [usize; 7] = [1000, 2000, 4000, 10000, 20000, 50000, 100000];

fn clamp_pts_input(text: &str, current: usize) -> usize {
    match text.trim().parse::<i64>() {
        Ok(v) => v.clamp(store::MAX_PTS_MIN as i64, store::MAX_PTS_MAX as i64) as usize,
        Err(_) => current,
    }
}

/// 上游策略：每像素列平均超过 6 个可见样本时才按列取 min/max 抽稀。
fn should_decimate(n: usize, cols: usize) -> bool {
    n > cols.saturating_mul(6)
}

/// 把 n 个可见样本均分到 cols 个像素列，返回第 c 列覆盖的半开区间 [a, b)。
fn column_range(c: usize, cols: usize, n: usize) -> (usize, usize) {
    let cols = cols.max(1);
    let c = c.min(cols);
    ((c * n) / cols, ((c + 1) * n) / cols)
}

fn trim_to_cap<T>(q: &mut VecDeque<T>, dropped: &mut u64, cap: usize) {
    while q.len() > cap {
        q.pop_front();
        *dropped += 1;
    }
}

fn frozen_expired(end: Option<u64>, dropped: u64) -> bool {
    end.is_some_and(|e| e <= dropped)
}

fn remembered_model(last: &str) -> Option<String> {
    let lm = last.trim();
    if !lm.is_empty() && crate::updater::expected_user_string(lm).is_some() {
        Some(lm.to_string())
    } else {
        None
    }
}

/// 自动选端口：
/// - 之前保存的端口仍在且就是 CH343 设备 → 用它；
/// - 保存的端口仍在但不是设备，而当前恰好有一个 CH343 → 改用设备；
/// - 保存的端口已不存在（比如从 COM28 变成 COM10）→ 重新自动检测；
/// - 有多个设备/多个未知端口无法唯一确定 → None（由界面弹列表）。
fn choose_connect_port(saved: &str, ports: &[(String, String, bool)]) -> Option<String> {
    if ports.is_empty() {
        return None;
    }
    let saved = if saved == "@mock" { "" } else { saved };
    let devs: Vec<_> = ports.iter().filter(|p| p.2).collect();
    if let Some(p) = ports.iter().find(|p| p.0 == saved) {
        if p.2 {
            return Some(p.0.clone());
        }
        if devs.len() == 1 {
            return Some(devs[0].0.clone());
        }
        if ports.len() == 1 {
            return Some(p.0.clone());
        }
        return None;
    }
    if devs.len() == 1 {
        Some(devs[0].0.clone())
    } else if ports.len() == 1 {
        Some(ports[0].0.clone())
    } else {
        None
    }
}

fn is_fpk_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("fpk"))
}

fn clean_path_input(text: &str) -> String {
    text.trim().trim_matches('"').trim_matches('\'').trim().to_string()
}

fn dialog_available_from(portal: bool, zenity: bool) -> bool {
    portal || zenity
}

#[cfg(target_os = "linux")]
fn file_dialog_available() -> bool {
    let portal = ["/usr/libexec/xdg-desktop-portal", "/usr/lib/xdg-desktop-portal"]
        .iter()
        .any(|p| std::path::Path::new(p).is_file());
    let zenity = std::process::Command::new("zenity")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    dialog_available_from(portal, zenity)
}

#[cfg(not(target_os = "linux"))]
fn file_dialog_available() -> bool {
    true
}

fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

fn default_export_dir() -> std::path::PathBuf {
    if let Some(d) = std::env::var_os("XDG_DOCUMENTS_DIR") {
        let p = std::path::PathBuf::from(d);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    if let Some(home) = home_dir() {
        return home.join("Documents");
    }
    std::path::PathBuf::from(".")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
    Ru,
    De,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Zh => "zh",
            Lang::En => "en",
            Lang::Ru => "ru",
            Lang::De => "de",
        }
    }
    pub fn from_code(s: &str) -> Self {
        match s {
            "en" => Lang::En,
            "ru" => Lang::Ru,
            "de" => Lang::De,
            _ => Lang::Zh,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pts_input_is_clamped_to_upstream_range() {
        assert_eq!(clamp_pts_input("4000", 4000), 4000);
        assert_eq!(clamp_pts_input(" 250 ", 4000), 250);
        assert_eq!(clamp_pts_input("1", 4000), 200);
        assert_eq!(clamp_pts_input("999999", 4000), 100000);
        assert_eq!(clamp_pts_input("-5", 4000), 200);
        assert_eq!(clamp_pts_input("abc", 4000), 4000);
        assert_eq!(clamp_pts_input("", 4000), 4000);
    }

    #[test]
    fn decimation_only_beyond_six_points_per_pixel_column() {
        assert!(!should_decimate(600, 100));
        assert!(should_decimate(601, 100));
        assert!(!should_decimate(0, 100));
    }

    #[test]
    fn column_ranges_cover_every_visible_sample() {
        let n = 601;
        let cols = 100;
        let mut next = 0;
        for c in 0..cols {
            let (a, b) = column_range(c, cols, n);
            assert_eq!(a, next);
            assert!(b > a);
            next = b;
        }
        assert_eq!(next, n);
    }

    #[test]
    fn trimming_drops_oldest_and_counts_dropped() {
        let mut q: VecDeque<u8> = (0..10).collect();
        let mut dropped = 5;
        trim_to_cap(&mut q, &mut dropped, 4);
        assert_eq!(q.len(), 4);
        assert_eq!(q.front().copied(), Some(6));
        assert_eq!(dropped, 11);
    }

    #[test]
    fn frozen_window_expires_when_dropped_reaches_end() {
        assert!(frozen_expired(Some(10), 10));
        assert!(!frozen_expired(Some(11), 10));
        assert!(!frozen_expired(None, 10));
    }

    #[test]
    fn remembered_model_only_accepts_supported_models() {
        assert_eq!(
            remembered_model("WeAct Studio PD Power Mini V1 BUCK").as_deref(),
            Some("WeAct Studio PD Power Mini V1 BUCK")
        );
        assert_eq!(remembered_model(""), None);
        assert_eq!(remembered_model("garbage"), None);
    }

    fn test_port(name: &str, is_dev: bool) -> (String, String, bool) {
        (name.to_string(), name.to_string(), is_dev)
    }

    #[test]
    fn connect_port_falls_back_when_saved_port_is_missing() {
        assert_eq!(
            choose_connect_port("COM28", &[test_port("COM10", true)]).as_deref(),
            Some("COM10")
        );
        assert_eq!(
            choose_connect_port("COM28", &[test_port("COM10", true), test_port("COM3", false)])
                .as_deref(),
            Some("COM10")
        );
        assert_eq!(
            choose_connect_port("COM10", &[test_port("COM10", true)]).as_deref(),
            Some("COM10")
        );
        assert_eq!(
            choose_connect_port("COM3", &[test_port("COM10", true), test_port("COM3", false)])
                .as_deref(),
            Some("COM10")
        );
        assert_eq!(
            choose_connect_port("COM3", &[test_port("COM3", false)]).as_deref(),
            Some("COM3")
        );
    }

    #[test]
    fn connect_port_lists_when_ambiguous_and_prefers_single_device() {
        assert_eq!(choose_connect_port("", &[]), None);
        assert_eq!(
            choose_connect_port("", &[test_port("COM10", true), test_port("COM3", false)])
                .as_deref(),
            Some("COM10")
        );
        assert_eq!(
            choose_connect_port("", &[test_port("COM10", true), test_port("COM11", true)]),
            None
        );
        assert_eq!(
            choose_connect_port("", &[test_port("COM3", false), test_port("COM4", false)]),
            None
        );
        assert_eq!(
            choose_connect_port("", &[test_port("COM4", false)]).as_deref(),
            Some("COM4")
        );
    }

    #[test]
    fn detects_fpk_paths_and_cleans_typed_paths() {
        assert!(is_fpk_path(std::path::Path::new("/tmp/a.fpk")));
        assert!(is_fpk_path(std::path::Path::new("C:\\fw\\A.FPK")));
        assert!(!is_fpk_path(std::path::Path::new("/tmp/a.txt")));
        assert!(!is_fpk_path(std::path::Path::new("/tmp/fpk")));
        assert_eq!(clean_path_input("  \"/home/u/a.fpk\"  "), "/home/u/a.fpk");
        assert_eq!(clean_path_input("  'C:\\fw\\a.fpk' "), "C:\\fw\\a.fpk");
    }

    #[test]
    fn file_dialog_fallback_requires_portal_or_zenity() {
        assert!(!dialog_available_from(false, false));
        assert!(dialog_available_from(true, false));
        assert!(dialog_available_from(false, true));
        assert!(dialog_available_from(true, true));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
    Auto,
}

impl Theme {
    fn code(self) -> &'static str {
        match self {
            Theme::Dark => "dark",
            Theme::Light => "light",
            Theme::Auto => "auto",
        }
    }
    fn from_code(s: &str) -> Self {
        match s {
            "light" => Theme::Light,
            "auto" => Theme::Auto,
            _ => Theme::Dark,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub panel2: Color32,
    pub panel3: Color32,
    pub line: Color32,
    pub fg: Color32,
    pub fg2: Color32,
    pub fg3: Color32,
    pub cy: Color32,
    pub am: Color32,
    pub gr: Color32,
    pub rd: Color32,
    pub bl: Color32,
    pub pu: Color32,
    pub chartbg: Color32,
    pub grid: Color32,
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: Color32::from_rgb(0x0d, 0x11, 0x17),
            panel: Color32::from_rgb(0x15, 0x1b, 0x23),
            panel2: Color32::from_rgb(0x1b, 0x23, 0x2d),
            panel3: Color32::from_rgb(0x23, 0x2e, 0x3a),
            line: Color32::from_rgb(0x26, 0x31, 0x3d),
            fg: Color32::from_rgb(0xe6, 0xed, 0xf3),
            fg2: Color32::from_rgb(0x9a, 0xa8, 0xb6),
            fg3: Color32::from_rgb(0x6b, 0x7a, 0x89),
            cy: Color32::from_rgb(0x22, 0xd3, 0xee),
            am: Color32::from_rgb(0xf5, 0xa5, 0x24),
            gr: Color32::from_rgb(0x3d, 0xdc, 0x84),
            rd: Color32::from_rgb(0xff, 0x5c, 0x5c),
            bl: Color32::from_rgb(0x5b, 0x9d, 0xff),
            pu: Color32::from_rgb(0xb9, 0x8b, 0xff),
            chartbg: Color32::from_rgb(0x0a, 0x0e, 0x13),
            grid: Color32::from_rgb(0x1b, 0x23, 0x2d),
        }
    } else {
        Palette {
            bg: Color32::from_rgb(0xee, 0xf1, 0xf6),
            panel: Color32::from_rgb(0xff, 0xff, 0xff),
            panel2: Color32::from_rgb(0xf2, 0xf5, 0xf9),
            panel3: Color32::from_rgb(0xe2, 0xe8, 0xf0),
            line: Color32::from_rgb(0xd3, 0xdb, 0xe5),
            fg: Color32::from_rgb(0x0f, 0x16, 0x20),
            fg2: Color32::from_rgb(0x44, 0x53, 0x6a),
            fg3: Color32::from_rgb(0x78, 0x87, 0x9b),
            cy: Color32::from_rgb(0x0e, 0x74, 0x90),
            am: Color32::from_rgb(0xa1, 0x57, 0x0a),
            gr: Color32::from_rgb(0x0d, 0x8a, 0x4e),
            rd: Color32::from_rgb(0xcf, 0x2a, 0x20),
            bl: Color32::from_rgb(0x1d, 0x4e, 0xd8),
            pu: Color32::from_rgb(0x6d, 0x28, 0xd9),
            chartbg: Color32::from_rgb(0xfb, 0xfc, 0xfe),
            grid: Color32::from_rgb(0xdd, 0xe5, 0xee),
        }
    }
}

#[derive(Clone, Copy)]
struct Sample {
    t: f64,
    v: f32,
    i: f32,
    p: f32,
}

struct Toast {
    text: String,
    kind: NoticeKind,
    until: f64,
}

#[derive(PartialEq, Clone, Copy)]
enum Page {
    Main,
    Upgrade,
}

pub struct App {
    lang: Lang,
    theme: Theme,
    poll_ms: u32,
    info_ms: u32,
    slot_dyn: bool,
    port: String,
    mock: bool,

    worker: Worker,
    connected: bool,
    connecting: bool,
    usb: String,

    who: String,
    version: String,
    serial: String,
    v11: bool,
    new_ok: Option<bool>,

    live: (u16, u16),
    out_en: Option<bool>,
    out_state: u8,
    out_run: bool,
    in_state: u8,
    in_mv: u16,
    in_pv: u16,

    slots: [Slot; proto::SLOT_N],
    cur_slot: u8,
    editing: i8,

    ocp: Option<u8>,
    offset: Option<u8>,
    bright: Option<u8>,
    lcd: Option<u8>,
    oc_dis: Option<u8>,
    auto_en: Option<u8>,
    comp_en: Option<u8>,
    filter_win: Option<u16>,
    timer_mode: Option<u8>,
    timer_on: u16,
    timer_off: u16,

    edit_mv: u16,
    edit_ma: u16,
    edit_dirty: bool,
    pd_tenth: u16,
    pd_dirty: bool,
    slot_busy: bool,
    bright_edit: Option<u8>,
    page: Page,
    upg_src_local: bool,
    upg_pkg: Option<crate::fpk::Fpk>,
    upg_err: Vec<String>,
    upg_online: Vec<crate::catalog::CatDev>,
    upg_online_err: String,
    upg_busy: bool,
    upg_checked: bool,
    upg_running: bool,
    upg_step: String,
    upg_pct: f32,
    upg_msg: String,
    upg_done: Option<(bool, String)>,
    upg_rx: Option<std::sync::mpsc::Receiver<crate::catalog::Msg>>,
    upg_model_manual: Option<String>,
    upg_path_open: bool,
    upg_path_input: String,
    port_for_upgrade: bool,
    card_row_h: f32,

    max_pts: usize,
    pts_input: String,
    pts_editing: bool,
    pts_focus: bool,

    samples: VecDeque<Sample>,
    t0: Option<Instant>,
    dropped: u64,
    zoom: f64,
    follow: bool,
    frozen: Option<u64>,
    drag_active: bool,

    log: VecDeque<(LogKind, String)>,
    show_log: bool,
    toasts: VecDeque<Toast>,

    confirm_factory: bool,
    port_open: bool,
    ports: Vec<(String, String, bool)>,

    now: f64,
    first_frame: bool,
    effective_dark: bool,
    dyn_pending: Option<f64>,
    logo: Option<egui::TextureHandle>,
    saved: Settings,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, mock: bool) -> Self {
        install_fonts(&cc.egui_ctx);
        let logo = load_logo(&cc.egui_ctx);
        let st = store::load();
        let lang = Lang::from_code(&st.lang);
        let theme = Theme::from_code(&st.theme);
        let worker = Worker::spawn(cc.egui_ctx.clone(), mock);
        let port = if mock { "@mock".to_string() } else { st.port.clone() };
        let max_pts = st.max_pts;
        let manual_model = remembered_model(&st.last_model);
        let mut app = App {
            lang,
            theme,
            poll_ms: st.poll_ms,
            info_ms: st.info_ms,
            slot_dyn: st.slot_dyn,
            port: port.clone(),
            mock,
            worker,
            connected: false,
            connecting: false,
            usb: String::new(),
            who: String::new(),
            version: String::new(),
            serial: String::new(),
            v11: false,
            new_ok: None,
            live: (0, 0),
            out_en: None,
            out_state: 0,
            out_run: false,
            in_state: 0,
            in_mv: 0,
            in_pv: 0,
            slots: [Slot { id: 0, mv: 500, ma: 1000 }; proto::SLOT_N],
            cur_slot: 0,
            editing: -1,
            ocp: None,
            offset: None,
            bright: None,
            lcd: None,
            oc_dis: None,
            auto_en: None,
            comp_en: None,
            filter_win: None,
            timer_mode: None,
            timer_on: 0,
            timer_off: 0,
            edit_mv: 5000,
            edit_ma: 1000,
            edit_dirty: false,
            pd_tenth: 120,
            pd_dirty: false,
            slot_busy: false,
            bright_edit: None,
            page: Page::Main,
            upg_src_local: true,
            upg_pkg: None,
            upg_err: Vec::new(),
            upg_online: Vec::new(),
            upg_online_err: String::new(),
            upg_busy: false,
            upg_checked: false,
            upg_running: false,
            upg_step: String::new(),
            upg_pct: 0.0,
            upg_msg: String::new(),
            upg_done: None,
            upg_rx: None,
            upg_model_manual: manual_model,
            upg_path_open: false,
            upg_path_input: String::new(),
            port_for_upgrade: false,
            card_row_h: 300.0,
            max_pts,
            pts_input: max_pts.to_string(),
            pts_editing: !PTS_PRESETS.contains(&max_pts),
            pts_focus: false,
            samples: VecDeque::new(),
            t0: None,
            dropped: 0,
            zoom: 1.0,
            follow: true,
            frozen: None,
            drag_active: false,
            log: VecDeque::new(),
            show_log: true,
            toasts: VecDeque::new(),
            confirm_factory: false,
            port_open: false,
            ports: Vec::new(),
            now: 0.0,
            first_frame: true,
            effective_dark: true,
            dyn_pending: None,
            logo,
            saved: st,
        };
        if mock {
            app.worker.send(Job::Connect("@mock".to_string()));
        }
        app
    }

    /// 启动即连接指定串口（`--port` 参数用）。
    pub fn auto_connect(&mut self, port: String) {
        self.port = port.clone();
        self.worker.send(Job::Connect(port));
    }

    fn tr(&self, key: &str) -> String {
        i18n::t(self.lang.code(), key)
    }

    fn trf(&self, key: &str, vars: &[(&str, String)]) -> String {
        i18n::tf(self.lang.code(), key, vars)
    }

    fn poll_label(&self) -> String {
        format!("{} ms", self.poll_ms)
    }

    fn info_label(&self) -> String {
        if self.info_ms == 0 {
            self.tr("optOff")
        } else if self.info_ms < 1000 {
            format!("{} ms", self.info_ms)
        } else {
            format!("{} s", self.info_ms / 1000)
        }
    }

    fn push_toast(&mut self, text: String, kind: NoticeKind) {
        let dur = if kind == NoticeKind::Bad { 6.0 } else { 3.2 };
        self.toasts.push_back(Toast { text, kind, until: self.now + dur });
        while self.toasts.len() > 4 {
            self.toasts.pop_front();
        }
    }

    fn persist(&mut self) {
        self.saved.lang = self.lang.code().to_string();
        self.saved.theme = self.theme.code().to_string();
        self.saved.poll_ms = self.poll_ms;
        self.saved.info_ms = self.info_ms;
        self.saved.slot_dyn = self.slot_dyn;
        self.saved.port = self.port.clone();
        self.saved.max_pts = self.max_pts;
        store::save(&self.saved);
    }

    // ------------------------------------------------------------ events

    fn pump_events(&mut self) {
        for e in self.worker.poll() {
            self.on_event(e);
        }
    }

    fn on_event(&mut self, e: Event) {
        match e {
            Event::Log(k, s) => {
                self.log.push_back((k, s));
                while self.log.len() > MAX_LOG {
                    self.log.pop_front();
                }
            }
            Event::Notice(n) => {
                let mut vars = n.vars.clone();
                if let Some(lk) = n.label {
                    vars.push(("k", self.tr(lk)));
                }
                let text = self.trf(n.key, &vars);
                self.push_toast(text, n.kind);
            }
            Event::Busy(b) => self.connecting = b,
            Event::Connected { usb } => {
                self.connected = true;
                self.connecting = false;
                self.usb = usb;
                self.samples.clear();
                self.dropped = 0;
                self.zoom = 1.0;
                self.follow = true;
                self.frozen = None;
                self.t0 = Some(Instant::now());
                self.port_open = false;
            }
            Event::Disconnected => {
                self.connected = false;
                self.connecting = false;
                self.out_en = None;
                self.slot_busy = false;
            }
            Event::Who(s) => {
                self.v11 = proto::model_v11(&s) == Some(true);
                let remember = !self.mock && self.saved.last_model != s;
                self.who = s;
                if remember {
                    self.saved.last_model = self.who.clone();
                    self.persist();
                }
            }
            Event::Version(s) => self.version = s,
            Event::Serial(s) => self.serial = s,
            Event::NewOk(b) => self.new_ok = b,
            Event::Live { mv, ma } => {
                self.live = (mv, ma);
                let t = self.t0.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
                let mw = mv as f64 * ma as f64 / 1000.0;
                self.samples.push_back(Sample {
                    t,
                    v: mv as f32 / 1000.0,
                    i: ma as f32 / 1000.0,
                    p: (mw / 1000.0) as f32,
                });
                trim_to_cap(&mut self.samples, &mut self.dropped, self.max_pts);
                if frozen_expired(self.frozen, self.dropped) {
                    self.follow = true;
                    self.frozen = None;
                    let msg = self.tr("tFrozenExpired");
                    self.push_toast(msg, NoticeKind::Info);
                }
            }
            Event::Out { en, state, run } => {
                self.out_en = en;
                self.out_state = state;
                self.out_run = run;
            }
            Event::Input { state, mv, pv } => {
                self.in_state = state;
                self.in_mv = mv;
                self.in_pv = pv;
                if !self.pd_dirty && pv > 0 {
                    self.pd_tenth = pv;
                }
            }
            Event::Slots { cur, list } => {
                if let Some(c) = cur {
                    self.cur_slot = c;
                }
                for s in list {
                    if (s.id as usize) < proto::SLOT_N {
                        self.slots[s.id as usize] = s;
                    }
                }
                if self.editing >= 0 && !self.edit_dirty {
                    let s = self.slots[self.editing as usize];
                    self.edit_mv = s.mv;
                    self.edit_ma = s.ma;
                }
            }
            Event::CurSlot(c) => self.cur_slot = c,
            Event::Flag { kind, value } => match kind {
                Flag::Ocp => self.ocp = value,
                Flag::Offset => self.offset = value,
                Flag::Bright => {
                    if self.bright_edit.is_none() {
                        self.bright = value;
                    }
                }
                Flag::Lcd => self.lcd = value,
                Flag::OcDis => self.oc_dis = value,
                Flag::AutoEn => self.auto_en = value,
                Flag::CompEn => self.comp_en = value,
            },
            Event::Filter(v) => self.filter_win = Some(v),
            Event::Upgrade { step, pct, msg } => {
                self.upg_step = step;
                self.upg_pct = pct;
                self.upg_msg = msg;
            }
            Event::UpgradeDone { ok, msg } => {
                self.upg_running = false;
                if ok {
                    self.upg_step = "done".to_string();
                }
                let mut ok2 = ok;
                let mut msg2 = msg;
                if ok2 {
                    if let Some(f) = &self.upg_pkg {
                        if !self.version.is_empty() && self.version != f.version {
                            ok2 = false;
                            msg2 = format!("{} != {}", self.version, f.version);
                        }
                    }
                }
                self.upg_done = Some((ok2, msg2));
            }
            Event::Timer { mode, on, off } => {
                self.timer_mode = mode;
                self.timer_on = on;
                self.timer_off = off;
            }
        }
    }

    // ------------------------------------------------------------ helpers

    fn ceil_mv(&self) -> u16 {
        proto::slot_ceil_mv(self.v11, self.in_mv)
    }

    fn pd_max(&self) -> u16 {
        proto::pd_max_tenth(self.v11)
    }

    fn in_state_key(&self) -> &'static str {
        match self.in_state {
            0 => "stWait",
            1 => "stWaitPd",
            2 => "stWaitQc",
            3 => "stErr",
            4 => "stQc",
            5 => "stPd",
            6 => "stDc",
            _ => "stWait",
        }
    }

    fn out_state_key(&self) -> &'static str {
        match self.out_state {
            1 => "stCc",
            2 => "stOc",
            _ => "stNormal",
        }
    }

    fn in_color(&self) -> Color32 {
        let p = self.pal();
        match self.in_state {
            5 => p.bl,
            4 => p.pu,
            6 => p.gr,
            3 => p.rd,
            _ => p.fg3,
        }
    }

    fn pal(&self) -> Palette {
        palette(self.effective_dark)
    }

    fn connect_or_disconnect(&mut self) {
        if self.connected || self.connecting {
            self.worker.send(Job::Disconnect);
            return;
        }
        self.ports = link::list_ports();
        if self.ports.is_empty() {
            let msg = self.tr("errNoPort");
            self.push_toast(msg, NoticeKind::Bad);
            self.port_open = true;
            return;
        }
        match choose_connect_port(&self.port, &self.ports) {
            Some(p) => {
                if self.port != p {
                    self.port = p.clone();
                    self.persist();
                }
                self.worker.send(Job::Connect(p));
            }
            None => self.port_open = true,
        }
    }
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // 各平台的中文字体候选：Windows / macOS / Linux(WSL) 都覆盖
    let mut candidates: Vec<String> = [
        "C:/Windows/Fonts/msyh.ttc",
        "C:/Windows/Fonts/msyh.ttf",
        "C:/Windows/Fonts/simhei.ttf",
        "C:/Windows/Fonts/simsun.ttc",
        "/System/Library/Fonts/PingFang.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        "/usr/share/fonts/truetype/arphic/uming.ttc",
        "/usr/share/fonts/truetype/arphic/ukai.ttc",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    // Linux 发行版字体路径差异很大：再问 fontconfig 要一个中文字体作为兜底。
    #[cfg(target_os = "linux")]
    if let Ok(out) = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", "sans-serif:lang=zh"])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                candidates.push(p);
            }
        }
    }
    for path in candidates {
        if let Ok(bytes) = std::fs::read(&path) {
            fonts
                .font_data
                .insert("cjk".to_owned(), egui::FontData::from_owned(bytes).into());
            if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                f.push("cjk".to_owned());
            }
            if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                f.push("cjk".to_owned());
            }
            ctx.set_fonts(fonts);
            return;
        }
    }
}

// ==================================================================== 渲染

/// 顶栏左上角的 logo：与 exe 图标同一张图。
fn load_logo(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let bytes: &[u8] = include_bytes!("../assets/icon.png");
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let (w, h) = img.dimensions();
    let color = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
    Some(ctx.load_texture("app-logo", color, egui::TextureOptions::LINEAR))
}

/// 把卡片内容补白到指定高度（用于多卡等高）。
/// 每张卡补白前的自然高度（pad_to 写、row_cards 读），整行按最高那张对齐
static NATURAL_H: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn pad_to(ui: &mut egui::Ui, target_h: f32) {
    let used = ui.min_rect().height();
    NATURAL_H.store(used.to_bits(), std::sync::atomic::Ordering::Relaxed);
    if target_h <= 0.0 {
        return;
    }
    let target = (target_h - 20.0).max(0.0);
    if used < target {
        ui.add_space(target - used);
    }
}

/// 一整条彩色读数：左上角小标签，中间大数字，右侧单位。
/// 主按钮：蓝底白字。
fn primary_button(ui: &mut egui::Ui, text: &str, p: Palette, enabled: bool) -> egui::Response {
    let b = egui::Button::new(RichText::new(text).color(Color32::WHITE).strong().size(12.5))
        .fill(if enabled { p.bl } else { p.panel3 })
        .stroke(Stroke::NONE)
        .corner_radius(egui::CornerRadius::same(7))
        .min_size(egui::vec2(0.0, 26.0));
    ui.add_enabled(enabled, b)
}

/// 次要按钮：浅底 + 细边框。
fn ghost_button(ui: &mut egui::Ui, text: &str, p: Palette, enabled: bool) -> egui::Response {
    let b = egui::Button::new(
        RichText::new(text)
            .color(if enabled { p.fg } else { p.fg3 })
            .size(12.0),
    )
    .fill(if enabled { p.panel2 } else { p.panel })
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(egui::CornerRadius::same(7))
        .min_size(egui::vec2(0.0, 24.0));
    ui.add_enabled(enabled, b)
}

/// 小号 "?"，鼠标悬停显示说明（对应网页版的 q* 提示点）。
fn help(ui: &mut egui::Ui, text: &str) {
    let r = ui.add(
        egui::Label::new(
            RichText::new("?")
                .size(9.0)
                .color(Color32::from_rgb(0x7a, 0x88, 0x99)),
        )
        .sense(egui::Sense::hover()),
    );
    r.on_hover_text(text);
}

/// 渲染带 <b> 的文案（egui 不解析 HTML）。
fn rich_text(ui: &mut egui::Ui, text: &str, size: f32, color: Color32) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (seg, bold) in i18n::rich(text) {
            let mut rt = RichText::new(seg).size(size).color(color);
            if bold {
                rt = rt.strong();
            }
            ui.label(rt);
        }
    });
}

fn metric_bar(
    ui: &mut egui::Ui,
    label: &str,
    value: &str,
    unit: &str,
    color: Color32,
    h: f32,
    series: &[f32],
) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    painter.rect_filled(rect, egui::CornerRadius::same(6), color);
    let pad = 10.0;
    painter.text(
        egui::pos2(rect.left() + pad, rect.top() + 5.0),
        egui::Align2::LEFT_TOP,
        label,
        egui::FontId::proportional(10.5),
        Color32::from_rgba_unmultiplied(255, 255, 255, 200),
    );
    let val_size = (h * 0.5).clamp(20.0, 46.0);
    painter.text(
        egui::pos2(rect.left() + pad, rect.center().y + 4.0),
        egui::Align2::LEFT_CENTER,
        value,
        egui::FontId::monospace(val_size),
        Color32::WHITE,
    );
    painter.text(
        egui::pos2(rect.right() - pad, rect.center().y + 4.0),
        egui::Align2::RIGHT_CENTER,
        unit,
        egui::FontId::proportional(14.0),
        Color32::from_rgba_unmultiplied(255, 255, 255, 225),
    );
    // 迷你折线：最近一段的走势，画在数值右侧、单位左侧
    if series.len() >= 2 {
        let area = egui::Rect::from_min_max(
            egui::pos2(rect.left() + rect.width() * 0.52, rect.top() + h * 0.22),
            egui::pos2(rect.right() - 44.0, rect.bottom() - h * 0.22),
        );
        if area.width() > 20.0 && area.height() > 8.0 {
            let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
            for &v in series {
                lo = lo.min(v);
                hi = hi.max(v);
            }
            if hi - lo < 1e-6 {
                hi = lo + 1.0;
            }
            let n = series.len();
            let pts: Vec<egui::Pos2> = series
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    egui::pos2(
                        area.left() + area.width() * (i as f32 / (n - 1) as f32),
                        area.bottom() - area.height() * ((v - lo) / (hi - lo)),
                    )
                })
                .collect();
            painter.add(egui::Shape::line(
                pts,
                Stroke::new(1.5, Color32::from_white_alpha(150)),
            ));
        }
    }
}

fn card(
    ui: &mut egui::Ui,
    p: Palette,
    title: &str,
    tag: Option<&str>,
    tip: Option<&str>,
    add: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    egui::Frame::group(ui.style())
        .fill(p.panel)
        .stroke(Stroke::new(1.0, p.line))
        .inner_margin(egui::Margin::same(10))
        .corner_radius(egui::CornerRadius::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).size(11.0).strong().color(p.fg3));
                if let Some(t) = tip {
                    help(ui, t);
                }
                if let Some(t) = tag {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(t).size(10.5).color(p.fg3));
                    });
                }
            });
            ui.add_space(5.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            add(ui);
        })
        .response
}

fn pill(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, fg))
        .corner_radius(egui::CornerRadius::same(9))
        .inner_margin(egui::Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(fg).size(11.5).strong());
        });
}

fn metric(ui: &mut egui::Ui, p: Palette, label: &str, value: &str, unit: &str, color: Color32) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).size(11.0).color(p.fg3));
        ui.horizontal(|ui| {
            ui.label(RichText::new(value).size(21.0).strong().color(color).monospace());
            ui.label(RichText::new(unit).size(12.5).color(p.fg2));
        });
    });
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.now = ctx.input(|i| i.time);
        // 跨平台直投固件：把 .fpk 拖进窗口即可进入升级页并加载。
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !self.upg_running {
            for path in dropped {
                if is_fpk_path(&path) {
                    self.page = Page::Upgrade;
                    self.load_local(path);
                    break;
                }
            }
        }
        self.pump_events();
        self.poll_upg();
        // 设计文档 6.3/6.5：整个升级过程中都拦截关窗，并给出提示
        if self.upg_running && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            let msg = self.tr("upgCloseBlocked");
            self.push_toast(msg, NoticeKind::Bad);
        }
        self.apply_theme(ctx);
        self.clamp_window(ctx);
        self.handle_window_resize(ctx);

        if let Some(at) = self.dyn_pending {
            if self.now >= at {
                self.dyn_pending = None;
                if self.slot_dyn && self.connected && self.editing >= 0 {
                    self.edit_dirty = false;
                    self.worker.send(Job::WriteSlot {
                        id: self.editing as u8,
                        mv: self.edit_mv,
                        ma: self.edit_ma,
                    });
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(40));
            }
        }

        egui::TopBottomPanel::top("hdr")
            .frame(egui::Frame::new().fill(self.pal().panel).inner_margin(egui::Margin::symmetric(12, 8)))
            .show(ctx, |ui| self.header(ui));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(self.pal().bg).inner_margin(egui::Margin::same(10)))
            .show(ctx, |ui| {
                if self.page == Page::Upgrade {
                    self.upgrade_page(ui);
                    return;
                }
                // 不用 ScrollArea：滚动本来就禁用，包一层只会白白缩掉宽度、留出右侧空白
                self.body(ui);
            });

        self.render_toasts(ctx);
        self.render_dialogs(ctx);

        if self.connected || self.connecting {
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
        }
    }
}

impl App {
    fn apply_theme(&mut self, ctx: &egui::Context) {
        match self.theme {
            Theme::Dark => ctx.set_theme(egui::ThemePreference::Dark),
            Theme::Light => ctx.set_theme(egui::ThemePreference::Light),
            Theme::Auto => ctx.set_theme(egui::ThemePreference::System),
        }
        let dark = ctx.style().visuals.dark_mode;
        self.effective_dark = dark;
        let p = palette(dark);
        ctx.style_mut(|s| {
            s.visuals.panel_fill = p.bg;
            s.visuals.window_fill = p.panel;
            s.visuals.window_stroke = Stroke::new(1.0, p.line);
            s.visuals.extreme_bg_color = p.chartbg;
            s.visuals.override_text_color = Some(p.fg);
            s.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
            s.visuals.widgets.inactive.bg_fill = p.panel2;
            s.visuals.widgets.inactive.weak_bg_fill = p.panel2;
            s.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, p.line);
            s.visuals.widgets.hovered.bg_fill = p.panel3;
            s.visuals.widgets.hovered.weak_bg_fill = p.panel3;
            s.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, p.fg3);
            s.visuals.widgets.active.bg_fill = p.panel3;
            s.visuals.widgets.active.weak_bg_fill = p.panel3;
            s.visuals.selection.bg_fill = p.panel3;
            s.visuals.selection.stroke = Stroke::new(1.0, p.fg2);
            s.spacing.item_spacing = egui::vec2(6.0, 5.0);
            s.spacing.button_padding = egui::vec2(8.0, 4.0);
        });
    }

    fn clamp_window(&mut self, ctx: &egui::Context) {
        if !self.first_frame {
            return;
        }
        self.first_frame = false;
        if let Some(m) = ctx.input(|i| i.viewport().monitor_size) {
            let target = egui::vec2((m.x * 0.92).min(1360.0), (m.y * 0.92).min(880.0));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(target));
        }
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let p = self.pal();
        let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));

        // 无边框窗口的拖动区：整条顶栏先铺一层，后画的控件盖在上面（按钮/下拉照样能点）。
        let mut drag_rect = ui.max_rect();
        drag_rect.max.y = drag_rect.min.y + 40.0;
        let drag = ui.interact(
            drag_rect,
            egui::Id::new("hdr_drag"),
            egui::Sense::click_and_drag(),
        );
        if drag.drag_started() {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }

        ui.horizontal(|ui| {
            // 左：logo + 标题（拖动由上面的整条顶栏背景处理）
            let _left = ui
                .scope(|ui| {
                    if let Some(logo) = &self.logo {
                        ui.add(
                            egui::Image::new(egui::load::SizedTexture::from_handle(logo))
                                .fit_to_exact_size(egui::vec2(20.0, 20.0)),
                        );
                        ui.add_space(2.0);
                    }
                    ui.label(
                        RichText::new("WeAct Studio PD Power Mini")
                            .strong()
                            .size(15.0)
                            .color(p.fg),
                    );
                    ui.label(RichText::new(self.tr("subTitle")).size(12.5).color(p.fg3));
                })
                .response;

            ui.add_space(8.0);
            if self.connecting {
                ui.spinner();
                ui.label(RichText::new(self.tr("statusConnecting")).size(12.5).color(p.am));
            } else {
                let (c, k) = if self.connected {
                    (p.gr, "statusConnected")
                } else {
                    (p.fg3, "statusDisconnected")
                };
                ui.label(RichText::new("●").size(11.0).color(c));
                ui.label(RichText::new(self.tr(k)).size(12.5).color(p.fg2));
            }
            if self.mock {
                let t = self.tr("mockBadge");
                pill(ui, &t, p.pu, p.panel);
            }
            if !self.usb.is_empty() {
                ui.label(RichText::new(&self.usb).size(11.5).monospace().color(p.fg3));
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // 窗口按钮（无边框窗口的替代品）
                let close = egui::Button::new(RichText::new("×").size(15.0).color(p.fg2))
                    .frame(false)
                    .min_size(egui::vec2(34.0, 26.0));
                if ui.add(close).clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
                let max_glyph = if maximized { "❐" } else { "□" };
                let maxb = egui::Button::new(RichText::new(max_glyph).size(12.0).color(p.fg2))
                    .frame(false)
                    .min_size(egui::vec2(34.0, 26.0));
                if ui.add(maxb).clicked() {
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                }
                let minb = egui::Button::new(RichText::new("—").size(12.0).color(p.fg2))
                    .frame(false)
                    .min_size(egui::vec2(34.0, 26.0));
                if ui.add(minb).clicked() {
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);

                let label = if self.connected || self.connecting {
                    self.tr("btnDisconnect")
                } else {
                    self.tr("btnConnect")
                };
                let btn = egui::Button::new(RichText::new(label).color(Color32::WHITE).strong())
                    .fill(p.bl)
                    .min_size(egui::vec2(86.0, 26.0));
                if ui.add_enabled(!self.connecting, btn).clicked() {
                    self.connect_or_disconnect();
                }
                if ghost_button(ui, &self.tr("btnUpgrade"), p, !self.upg_running).clicked() {
                    self.page = Page::Upgrade;
                }
                ui.horizontal(|ui| {
                    self.combo_theme(ui);
                    ui.label(RichText::new(self.tr("themeLabel")).size(12.0).color(p.fg3));
                });
                ui.horizontal(|ui| {
                    self.combo_lang(ui);
                    ui.label(RichText::new(self.tr("langLabel")).size(12.0).color(p.fg3));
                });
                ui.horizontal(|ui| {
                    self.combo_info(ui);
                    let q = self.tr("infoQ");
                    help(ui, &q);
                    ui.label(RichText::new(self.tr("infoLabel")).size(12.0).color(p.fg3));
                });
                ui.horizontal(|ui| {
                    self.combo_poll(ui);
                    let q = self.tr("pollQ");
                    help(ui, &q);
                    ui.label(RichText::new(self.tr("pollLabel")).size(12.0).color(p.fg3));
                });
            });
        });
    }

    /// 无边框窗口的八向拖拽缩放（系统边框没了，自己补上）。
    #[allow(clippy::collapsible_if)]
    fn handle_window_resize(&self, ctx: &egui::Context) {
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if maximized {
            return;
        }
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
            return;
        };
        let r = ctx.screen_rect();
        let m = 6.0;
        let near_l = pos.x - r.left() <= m;
        let near_r = r.right() - pos.x <= m;
        let near_t = pos.y - r.top() <= m;
        let near_b = r.bottom() - pos.y <= m;

        let dir = match (near_t, near_b, near_l, near_r) {
            (true, _, true, _) => Some((egui::ResizeDirection::NorthWest, egui::CursorIcon::ResizeNwSe)),
            (true, _, _, true) => Some((egui::ResizeDirection::NorthEast, egui::CursorIcon::ResizeNeSw)),
            (_, true, true, _) => Some((egui::ResizeDirection::SouthWest, egui::CursorIcon::ResizeNeSw)),
            (_, true, _, true) => Some((egui::ResizeDirection::SouthEast, egui::CursorIcon::ResizeNwSe)),
            (true, _, _, _) => Some((egui::ResizeDirection::North, egui::CursorIcon::ResizeVertical)),
            (_, true, _, _) => Some((egui::ResizeDirection::South, egui::CursorIcon::ResizeVertical)),
            (_, _, true, _) => Some((egui::ResizeDirection::West, egui::CursorIcon::ResizeHorizontal)),
            (_, _, _, true) => Some((egui::ResizeDirection::East, egui::CursorIcon::ResizeHorizontal)),
            _ => None,
        };
        if let Some((d, icon)) = dir {
            ctx.set_cursor_icon(icon);
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(d));
            }
        }
    }

    fn combo_poll(&mut self, ui: &mut egui::Ui) {
        let cur = self.poll_ms;
        let text = self.tr(&format!("opt{}", cur));
        egui::ComboBox::from_id_salt("poll")
            .width(74.0)
            .selected_text(text)
            .show_ui(ui, |ui| {
                for v in POLL_MS {
                    if ui.selectable_label(cur == v, format!("{} ms", v)).clicked() {
                        self.poll_ms = v;
                        self.worker.send(Job::SetPoll(v));
                        self.persist();
                        let m = self.trf("tPollChg", &[("v", format!("{} ms", v))]);
                        self.push_toast(m, NoticeKind::Ok);
                    }
                }
            });
    }

    fn combo_info(&mut self, ui: &mut egui::Ui) {
        let cur = self.info_ms;
        let key = if cur == 0 {
            "optOff".to_string()
        } else if cur < 1000 {
            format!("opt{}", cur)
        } else {
            format!("opt{}s", cur / 1000)
        };
        let text = self.tr(&key);
        egui::ComboBox::from_id_salt("info")
            .width(74.0)
            .selected_text(text)
            .show_ui(ui, |ui| {
                for v in INFO_MS {
                    let k = if v == 0 {
                        "optOff".to_string()
                    } else if v < 1000 {
                        format!("opt{}", v)
                    } else {
                        format!("opt{}s", v / 1000)
                    };
                    if ui.selectable_label(cur == v, self.tr(&k)).clicked() {
                        self.info_ms = v;
                        self.worker.send(Job::SetInfo(v));
                        self.persist();
                        let label = if v == 0 {
                            self.tr("optOff")
                        } else if v < 1000 {
                            format!("{} ms", v)
                        } else {
                            format!("{} s", v / 1000)
                        };
                        let m = self.trf("tInfoChg", &[("v", label)]);
                        self.push_toast(m, NoticeKind::Ok);
                    }
                }
            });
    }

    fn combo_lang(&mut self, ui: &mut egui::Ui) {
        let cur = self.lang.code();
        let text = i18n::LANGS
            .iter()
            .find(|l| l.0 == cur)
            .map(|l| l.1)
            .unwrap_or("中文");
        egui::ComboBox::from_id_salt("lang")
            .width(84.0)
            .selected_text(text)
            .show_ui(ui, |ui| {
                for (code, name) in i18n::LANGS {
                    if ui.selectable_label(cur == code, name).clicked() {
                        self.lang = Lang::from_code(code);
                        self.persist();
                    }
                }
            });
    }

    fn combo_theme(&mut self, ui: &mut egui::Ui) {
        let cur = self.theme.code();
        let text = self.tr(match cur {
            "light" => "themeLight",
            "auto" => "themeAuto",
            _ => "themeDark",
        });
        egui::ComboBox::from_id_salt("theme")
            .width(78.0)
            .selected_text(text)
            .show_ui(ui, |ui| {
                for (code, key) in [("dark", "themeDark"), ("light", "themeLight"), ("auto", "themeAuto")] {
                    if ui.selectable_label(cur == code, self.tr(key)).clicked() {
                        self.theme = Theme::from_code(code);
                        self.persist();
                    }
                }
            });
    }


    fn apply_max_pts(&mut self, v: usize) {
        let next = store::clamp_max_pts(v);
        let changed = next != self.max_pts;
        self.max_pts = next;
        self.pts_input = next.to_string();
        self.pts_editing = !PTS_PRESETS.contains(&next);
        if changed {
            self.persist();
        }
        trim_to_cap(&mut self.samples, &mut self.dropped, self.max_pts);
        if frozen_expired(self.frozen, self.dropped) {
            self.follow = true;
            self.frozen = None;
            let msg = self.tr("tFrozenExpired");
            self.push_toast(msg, NoticeKind::Info);
        }
    }

    fn load_local(&mut self, path: std::path::PathBuf) {
        match std::fs::read(&path) {
            Ok(bytes) => match crate::fpk::parse(bytes) {
                Ok(f) => {
                    self.upg_pkg = Some(f);
                    self.upg_err.clear();
                }
                Err(e) => {
                    self.upg_pkg = None;
                    self.upg_err = e;
                }
            },
            Err(e) => {
                self.upg_pkg = None;
                self.upg_err = vec![e.to_string()];
            }
        }
        self.upg_done = None;
    }

    fn fetch_catalog(&mut self) {
        self.upg_busy = true;
        self.upg_online_err.clear();
        self.upg_rx = Some(crate::catalog::fetch_async());
    }

    fn poll_upg(&mut self) {
        let Some(rx) = self.upg_rx.take() else { return };
        match rx.try_recv() {
            Ok(crate::catalog::Msg::Catalog(Ok(list))) => {
                self.upg_online = crate::catalog::keep_supported(list);
                self.upg_busy = false;
            }
            Ok(crate::catalog::Msg::Catalog(Err(e))) => {
                self.upg_online_err = e;
                self.upg_busy = false;
            }
            Ok(crate::catalog::Msg::Package(Ok(bytes))) => {
                match crate::fpk::parse(bytes) {
                    Ok(f) => {
                        self.upg_pkg = Some(f);
                        self.upg_err.clear();
                    }
                    Err(e) => {
                        self.upg_pkg = None;
                        self.upg_err = e;
                    }
                }
                self.upg_busy = false;
                self.upg_done = None;
            }
            Ok(crate::catalog::Msg::Package(Err(e))) => {
                self.upg_online_err = e;
                self.upg_busy = false;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.upg_rx = Some(rx);
            }
            Err(_) => self.upg_busy = false,
        }
    }

    /// 包与设备是否匹配：None = 信息不足。
    fn upg_verdict(&self) -> Option<bool> {
        let pkg = self.upg_pkg.as_ref()?;
        let who = if self.who.is_empty() {
            self.upg_model_manual.clone().unwrap_or_default()
        } else {
            self.who.clone()
        };
        let exp = crate::updater::expected_user_string_with_catalog(&who, &self.upg_online)?;
        Some(pkg.user_string == exp)
    }

    fn upgrade_page(&mut self, ui: &mut egui::Ui) {
        let p = self.pal();
        ui.horizontal(|ui| {
            ui.label(RichText::new(self.tr("upgTitle")).size(16.0).strong().color(p.fg));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ghost_button(ui, &self.tr("upgBack"), p, !self.upg_running).clicked() {
                    self.page = Page::Main;
                }
            });
        });
        ui.add_space(6.0);
        let who = if self.who.is_empty() { "--".to_string() } else { self.who.clone() };
        let ver = if self.version.is_empty() { "--".to_string() } else { self.version.clone() };
        ui.label(
            RichText::new(format!(
                "{}: {}    {}: {}",
                self.tr("upgDev"),
                who,
                self.tr("upgCurVer"),
                ver
            ))
            .size(12.5)
            .color(p.fg2),
        );
        if self.who.is_empty() {
            if remembered_model(&self.saved.last_model).is_some() {
                let mut sel = self.upg_model_manual.clone().unwrap_or_default();
                ui.horizontal(|ui| {
                    ui.label(RichText::new(self.tr("upgModel")).size(12.0).color(p.fg2));
                    let shown = if sel.is_empty() { self.tr("upgNoDev") } else { sel.clone() };
                    egui::ComboBox::from_id_salt("upg_model")
                        .width(280.0)
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            for m in [
                                "WeAct Studio PD Power Mini V1 BUCK",
                                "WeAct Studio PD Power Mini V1.1 BUCK",
                            ] {
                                if ui.selectable_label(sel == m, m).clicked() {
                                    self.upg_model_manual = Some(m.to_string());
                                }
                            }
                        });
                });
            } else {
                ui.label(RichText::new(self.tr("upgNoHistory")).size(12.0).color(p.am));
            }
        }
        if self.mock {
            ui.label(RichText::new(self.tr("upgMock")).size(11.5).color(p.am));
        }
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            if ghost_button(ui, &self.tr("upgPick"), p, !self.upg_running).clicked() {
                if file_dialog_available() {
                    if let Some(path) = rfd::FileDialog::new().add_filter("fpk", &["fpk"]).pick_file() {
                        self.load_local(path);
                    }
                } else {
                    self.upg_path_input.clear();
                    self.upg_path_open = true;
                }
            }
            if ghost_button(ui, &self.tr("upgCheck"), p, !self.upg_running && !self.upg_busy).clicked() {
                self.fetch_catalog();
            }
            if self.upg_busy {
                ui.spinner();
            }
        });
        if !self.upg_online_err.is_empty() {
            ui.label(RichText::new(self.upg_online_err.clone()).size(11.0).color(p.rd));
        }
        let devs = self.upg_online.clone();
        for d in &devs {
            let mine = !self.who.is_empty() && d.model == self.who;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&d.model)
                        .size(12.0)
                        .color(if mine { p.gr } else { p.fg3 }),
                );
                for f in &d.firmware {
                    let label = format!("{} ({:.1} KB)", f.version, f.size as f64 / 1024.0);
                    let b = egui::Button::new(RichText::new(label).size(11.0)).frame(false);
                    if ui.add_enabled(!self.upg_busy && !self.upg_running, b).clicked() {
                        self.upg_busy = true;
                        self.upg_rx = Some(crate::catalog::download_async(f.file.clone()));
                    }
                }
            });
        }

        ui.add_space(8.0);
        if let Some(f) = self.upg_pkg.clone() {
            ui.label(
                RichText::new(format!(
                    "{}: {}   {}: {:.1} KB   {}: {}",
                    self.tr("upgVer"),
                    f.version,
                    self.tr("upgSize"),
                    f.file_len() as f64 / 1024.0,
                    self.tr("upgUser"),
                    f.user_string
                ))
                .size(12.0)
                .color(p.fg2),
            );
        }
        for e in &self.upg_err {
            let key = format!("upgErr_{}", e);
            let tr = self.tr(&key);
            let shown = if tr == key { e.clone() } else { tr };
            ui.label(RichText::new(shown).size(11.0).color(p.rd));
        }
        match self.upg_verdict() {
            Some(true) => {
                ui.label(RichText::new(self.tr("upgMatch")).size(12.0).color(p.gr));
            }
            Some(false) => {
                ui.label(RichText::new(self.tr("upgMismatch")).size(12.0).color(p.rd));
            }
            None => {
                ui.label(RichText::new(self.tr("upgNoDev")).size(12.0).color(p.am));
            }
        }

        ui.add_space(6.0);
        let confirm_label = self.tr("upgConfirm");
        ui.checkbox(&mut self.upg_checked, confirm_label);
        ui.add_space(4.0);
        let can = self.upg_pkg.is_some()
            && self.upg_verdict() == Some(true)
            && self.upg_checked
            && (self.connected || !self.who.is_empty() || self.upg_model_manual.is_some())
            && !self.mock
            && !self.upg_running;
        if primary_button(ui, &self.tr("upgStart"), p, can).clicked() {
            if self.upg_pkg.is_some() {
                if self.connected {
                    if let Some(f) = self.upg_pkg.clone() {
                        self.upg_running = true;
                        self.upg_done = None;
                        self.upg_pct = 0.0;
                        self.upg_step = "enter".to_string();
                        self.upg_msg.clear();
                        self.worker.send(Job::Upgrade {
                            data: f.data.clone(),
                            name: "firmware.fpk".to_string(),
                            direct: None,
                        });
                    }
                } else {
                    // 设备在 bootloader：选一个端口直连刷写
                    self.ports = crate::link::list_ports();
                    self.port_for_upgrade = true;
                    self.port_open = true;
                }
            }
        }

        if self.upg_running || self.upg_done.is_some() {
            ui.add_space(8.0);
            let step_key = format!("upgStep_{}", self.upg_step);
            let text = self.tr(&step_key);
            ui.add(egui::ProgressBar::new(self.upg_pct).show_percentage().text(text));
            if !self.upg_msg.is_empty() {
                ui.label(RichText::new(self.upg_msg.clone()).size(11.0).color(p.fg3));
            }
            if let Some((ok, msg)) = self.upg_done.clone() {
                let (t, c) = if ok {
                    (self.tr("upgDone"), p.gr)
                } else {
                    let key = format!("upgErr_{}", msg);
                    let shown = self.tr(&key);
                    (format!("{} {}", self.tr("upgFail"), shown), p.rd)
                };
                ui.label(RichText::new(t).size(12.5).color(c));
            }
        }
    }

    fn body(&mut self, ui: &mut egui::Ui) {
        let body_top = ui.cursor().min.y;
        let screen_bottom = ui.ctx().screen_rect().bottom();
        let avail = ui.available_width();
        let gap = 10.0;

        // 中间一行 5 张等高卡片；趋势卡吃掉剩下的高度（全部按常量算，不做实测）
        // 曲线卡 58%，中间 5 卡吃掉剩下全部高度 —— 这样卡片下沿正好贴住背景面板底部
        let avail_h = (screen_bottom - body_top - 10.0).max(320.0);
        let chart_h = (avail_h * 0.58).max(240.0);
        self.card_row_h = (avail_h - chart_h - gap).max(180.0);

        if avail >= 1180.0 {
            self.row_top(ui, 0.62, chart_h);
            self.card_row_h = (screen_bottom - ui.cursor().min.y - 10.0).max(180.0);
            self.row_cards(ui, &[0, 1, 2, 3, 4], gap);
        } else if avail >= 820.0 {
            self.row_top(ui, 0.58, chart_h);
            self.card_row_h = ((screen_bottom - ui.cursor().min.y - 10.0) * 0.5 - gap).max(160.0);
            self.row_cards(ui, &[0, 1, 2], gap);
            self.row_cards(ui, &[3, 4], gap);
        } else {
            self.row_top(ui, 1.0, chart_h);
            self.card_row_h = (screen_bottom - ui.cursor().min.y - 10.0).max(160.0);
            for i in [0, 1, 2, 3, 4] {
                self.row_cards(ui, &[i], gap);
            }
        }
    }

    fn row_top(&mut self, ui: &mut egui::Ui, ratio: f32, chart_h: f32) {
        let avail = ui.available_width();
        let gap = 10.0;
        if ratio >= 0.99 {
            let h = self.chart_card(ui, chart_h);
            ui.add_space(gap);
            self.live_card(ui, h);
            ui.add_space(gap);
            return;
        }
        let content = avail - gap;
        let w1 = (content * ratio).floor();
        let w2 = content - w1;
        let mut chart_h_measured = 0.0f32;
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(w1, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(w1);
                    chart_h_measured = self.chart_card(ui, chart_h);
                },
            );
            ui.add_space(gap);
            ui.allocate_ui_with_layout(
                egui::vec2(w2, chart_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(w2);
                    self.live_card(ui, chart_h_measured);
                },
            );
        });
        ui.add_space(gap);
    }

    fn row_cards(&mut self, ui: &mut egui::Ui, which: &[usize], gap: f32) {
        if which.is_empty() {
            return;
        }
        // 用 egui::columns：它按剩余宽度精确等分，不用自己算边框/间距，右沿必贴窗口
        let target = if which.len() >= 4 { self.card_row_h } else { 0.0 };
        ui.spacing_mut().item_spacing.x = gap;
        let n = which.len();
        ui.columns(n, |cols| {
            for (j, &i) in which.iter().enumerate() {
                let ui = &mut cols[j];
                match i {
                    0 => { self.in_card(ui, target); }
                    1 => { self.slots_card(ui, target); }
                    2 => { self.prot_card(ui, target); }
                    3 => { self.dev_card(ui, target); }
                    _ => { self.log_card(ui, target); }
                };
            }
        });
        ui.add_space(gap);
    }

    // ---------------------------------------------------------- 卡片

    fn live_card(&mut self, ui: &mut egui::Ui, min_h: f32) {
        let p = self.pal();
        let title = self.tr("liveTitle");
        let live_tag = if matches!(self.in_state, 4 | 5 | 6) {
            Some(self.tr(self.in_state_key()))
        } else {
            None
        };
        card(ui, p, &title, live_tag.as_deref(), None, |ui| {
            let placeholder = self.out_en.is_none() && self.samples.is_empty();
            let (v, i, w) = if placeholder {
                ("--".to_string(), "--".to_string(), "--".to_string())
            } else {
                let mw = self.live.0 as f64 * self.live.1 as f64 / 1000.0;
                (
                    proto::fmt_v(self.live.0),
                    proto::fmt_a(self.live.1),
                    proto::fmt_w(mw),
                )
            };
            // 三块彩色读数条铺满卡片剩余高度（功率计那味）
            let inner = if min_h > 0.0 { (min_h - 20.0).max(170.0) } else { 320.0 };
            let controls_h = 112.0;
            let bars_h = (inner - 24.0 - controls_h).max(96.0);
            let per = ((bars_h - 8.0) / 3.0).max(30.0);
            let tail = |pick: fn(&Sample) -> f32| -> Vec<f32> {
                self.samples
                    .iter()
                    .rev()
                    .take(40)
                    .rev()
                    .map(pick)
                    .collect()
            };
            metric_bar(ui, &self.tr("volt"), &v, "V", C_VOLT, per, &tail(|s| s.v));
            ui.add_space(4.0);
            metric_bar(ui, &self.tr("curr"), &i, "A", C_CURR, per, &tail(|s| s.i));
            ui.add_space(4.0);
            metric_bar(ui, &self.tr("power"), &w, "W", C_PWR, per, &tail(|s| s.p));
            ui.add_space(6.0);
            ui.separator();
            ui.horizontal(|ui| {
                let lb = if self.timer_mode == Some(1) {
                    self.tr("timerSeq")
                } else {
                    self.tr("outSwitch")
                };
                ui.label(RichText::new(lb).size(12.5).color(p.fg2));
                let (txt, fill) = if self.timer_mode == Some(1) {
                    if self.out_run {
                        (self.tr("timerStop"), p.gr)
                    } else {
                        (self.tr("timerStart"), p.panel3)
                    }
                } else if let Some(on) = self.out_en {
                    if on {
                        (self.tr("outOn"), p.gr)
                    } else {
                        (self.tr("outOff"), p.panel3)
                    }
                } else {
                    (self.tr("outUnknown"), p.panel3)
                };
                let fg = if fill == p.panel3 { p.fg } else { Color32::BLACK };
                let btn = egui::Button::new(RichText::new(txt).color(fg).strong()).fill(fill);
                if ui.add_enabled(self.connected && self.out_en.is_some(), btn).clicked() {
                    let want = if self.timer_mode == Some(1) {
                        !self.out_run
                    } else {
                        self.out_en != Some(true)
                    };
                    self.worker.send(Job::SetOutput(want));
                }
                if ui.add_enabled(self.connected, egui::Button::new("\u{21bb}")).clicked() {
                    self.worker.send(Job::RefreshOut);
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new(self.tr("outState")).size(12.5).color(p.fg2));
                let (k, c) = match self.out_state {
                    1 => ("stCc", p.am),
                    2 => ("stOc", p.rd),
                    _ => ("stNormal", p.gr),
                };
                let t = self.tr(k);
                pill(ui, &t, c, p.panel);
            });
            let hint = format!(
                "{}  {}",
                self.tr("liveHint"),
                self.trf("liveIv", &[("p", self.poll_label()), ("i", self.info_label())])
            );
            rich_text(ui, &hint, 10.0, p.fg3);
        });
    }

    fn in_card(&mut self, ui: &mut egui::Ui, min_h: f32) -> f32 {
        let p = self.pal();
        let title = self.tr("inTitle");
        let frame = card(ui, p, &title, None, None, |ui| {
            ui.horizontal(|ui| {
                let t = self.tr(self.in_state_key());
                let c = self.in_color();
                pill(ui, &t, c, p.panel);
                ui.label(RichText::new(self.tr("inType")).size(11.0).color(p.fg3));
            });
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                let vin = if self.in_mv > 0 { proto::fmt_v(self.in_mv) } else { "--".into() };
                metric(ui, p, &self.tr("inVolt"), &vin, "V", p.fg);
                let pv = if self.in_pv > 0 {
                    format!("{:.1}", self.in_pv as f64 / 10.0)
                } else {
                    "--".into()
                };
                metric(ui, p, &self.tr("pdTargetLabel"), &pv, "V", p.bl);
            });
            ui.separator();
            let can_pd = self.connected && self.out_en == Some(false) && self.live.0 < 5000;
            ui.horizontal(|ui| {
                ui.label(RichText::new(self.tr("pdSet")).size(12.5).color(p.fg2));
                let mut tenth = self.pd_tenth;
                let r = ui.add_enabled(
                    can_pd,
                    egui::DragValue::new(&mut tenth)
                        .range(proto::PD_MIN_TENTH..=self.pd_max())
                        .speed(1.0)
                        .suffix(" ×0.1V"),
                );
                if r.changed() {
                    self.pd_tenth = tenth;
                    self.pd_dirty = true;
                }
            });
            let mut tenth = self.pd_tenth;
            let s = ui.add_enabled(
                can_pd,
                egui::Slider::new(&mut tenth, proto::PD_MIN_TENTH..=self.pd_max()).show_value(false),
            );
            if s.changed() {
                self.pd_tenth = tenth;
                self.pd_dirty = true;
            }
            if primary_button(ui, &self.tr("btnPdApply"), p, can_pd).clicked() {
                self.pd_dirty = false;
                self.worker.send(Job::SetPd(self.pd_tenth));
            }
            if self.in_state == 3 {
                let e = self.tr("stErrTip");
                ui.label(RichText::new(e).size(10.5).color(p.rd));
            }
            let max = format!("{:.1}", self.pd_max() as f64 / 10.0);
            let hint = format!("{}  {}", self.trf("inHint", &[("max", max)]), self.tr("portTip"));
            let base = if can_pd { p.fg3 } else { p.am };
            rich_text(ui, &hint, 10.5, base);
            pad_to(ui, min_h);
        });
        frame.rect.height()
    }

    fn slots_card(&mut self, ui: &mut egui::Ui, min_h: f32) -> f32 {
        let p = self.pal();
        let title = self.tr("slotTitle");
        let tag = self.trf("slotTag", &[("n", proto::SLOT_N.to_string())]);
        let frame = card(ui, p, &title, Some(&tag), None, |ui| {
            let hdr = format!(
                "{}   {:>7}   {:>7}   {}",
                self.tr("thIdx"),
                self.tr("thVolt"),
                self.tr("thCurr"),
                self.tr("thState")
            );
            ui.label(RichText::new(hdr).monospace().size(10.5).color(p.fg3));
            for i in 0..proto::SLOT_N {
                let s = self.slots[i];
                let sel = self.editing == i as i8;
                let cur = self.cur_slot == i as u8;
                let over = s.mv > self.ceil_mv();
                let state = if cur { self.tr("slotCur") } else { String::new() };
                let t = format!(
                    "{}   {:>7}   {:>7}   {}",
                    i,
                    proto::fmt_v(s.mv),
                    proto::fmt_a(s.ma),
                    state
                );
                let color = if over { p.am } else { p.fg };
                let r = ui.selectable_label(sel, RichText::new(t).monospace().size(12.0).color(color));
                if r.clicked() && !sel {
                    self.editing = i as i8;
                    self.edit_mv = s.mv;
                    self.edit_ma = s.ma;
                    self.edit_dirty = false;
                }
            }
            if self.editing >= 0 {
                let idx = self.editing as usize;
                ui.separator();
                ui.label(
                    RichText::new(format!("{}  #{}", self.tr("slotEdit"), idx))
                        .size(12.0)
                        .color(p.fg2),
                );
                let ceil = self.ceil_mv();
                ui.horizontal(|ui| {
                    ui.label(RichText::new(self.tr("slotV")).size(12.0).color(p.fg2));
                    let mut mv = self.edit_mv;
                    let r = ui.add_enabled(
                        self.connected,
                        egui::DragValue::new(&mut mv).range(proto::SLOT_MIN_V..=ceil).speed(10.0).suffix(" mV"),
                    );
                    if r.changed() {
                        self.edit_mv = mv;
                        self.edit_dirty = true;
                        if self.slot_dyn {
                            self.dyn_pending = Some(self.now + 0.1);
                        }
                    }
                });
                let mut mv = self.edit_mv;
                let s = ui.add_enabled(
                    self.connected,
                    egui::Slider::new(&mut mv, proto::SLOT_MIN_V..=ceil).show_value(false),
                );
                if s.changed() {
                    self.edit_mv = mv;
                    self.edit_dirty = true;
                    if self.slot_dyn {
                        self.dyn_pending = Some(self.now + 0.1);
                    }
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new(self.tr("slotI")).size(12.0).color(p.fg2));
                    let mut ma = self.edit_ma;
                    let r = ui.add_enabled(
                        self.connected,
                        egui::DragValue::new(&mut ma)
                            .range(proto::SLOT_MIN_I..=proto::SLOT_MAX_I)
                            .speed(5.0)
                            .suffix(" mA"),
                    );
                    if r.changed() {
                        self.edit_ma = ma;
                        self.edit_dirty = true;
                        if self.slot_dyn {
                            self.dyn_pending = Some(self.now + 0.1);
                        }
                    }
                });
                let mut ma = self.edit_ma;
                let s = ui.add_enabled(
                    self.connected,
                    egui::Slider::new(&mut ma, proto::SLOT_MIN_I..=proto::SLOT_MAX_I).show_value(false),
                );
                if s.changed() {
                    self.edit_ma = ma;
                    self.edit_dirty = true;
                    if self.slot_dyn {
                        self.dyn_pending = Some(self.now + 0.1);
                    }
                }
                ui.horizontal(|ui| {
                    let can_sel = self.connected && self.out_en == Some(false);
                    if ghost_button(ui, &self.tr("btnSlotSelect"), p, can_sel).clicked() {
                        self.worker.send(Job::SelectSlot(idx as u8));
                    }
                    if primary_button(ui, &self.tr("btnSlotWrite"), p, self.connected).clicked() {
                        self.edit_dirty = false;
                        self.worker.send(Job::WriteSlot {
                            id: idx as u8,
                            mv: self.edit_mv,
                            ma: self.edit_ma,
                        });
                    }
                });
                let mut dyn_on = self.slot_dyn;
                if ui.checkbox(&mut dyn_on, self.tr("slotDyn")).changed() {
                    self.slot_dyn = dyn_on;
                    self.persist();
                }
                let q = self.tr("slotDynQ");
                help(ui, &q);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ghost_button(ui, &self.tr("btnSaveCfg"), p, self.connected).clicked() {
                    self.worker.send(Job::Save);
                }
                if ui.add_enabled(self.connected, egui::Button::new("↻")).clicked() {
                    self.worker.send(Job::ReadSlots);
                }
            });
            let hint = self.trf(
                "slotHint",
                &[
                    ("vmin", proto::fmt_v(proto::SLOT_MIN_V)),
                    ("vmax", proto::fmt_v(self.ceil_mv())),
                    ("imin", proto::fmt_a(proto::SLOT_MIN_I)),
                    ("imax", proto::fmt_a(proto::SLOT_MAX_I)),
                ],
            );
            rich_text(ui, &hint, 10.0, p.fg3);
            pad_to(ui, min_h);
        });
        frame.rect.height()
    }

    fn prot_card(&mut self, ui: &mut egui::Ui, min_h: f32) -> f32 {
        let p = self.pal();
        let title = self.tr("protTitle");
        let tag = self.tr("protTag");
        let tip = format!("{}\n\n{}", self.tr("protHint"), self.tr("timerHint"));
        let mut bright_edit = self.bright_edit;
        let mut bright_commit: Option<u8> = None;
        let frame = card(ui, p, &title, Some(&tag), Some(&tip), |ui| {
            let sw = |ui: &mut egui::Ui, label: String, val: Option<u8>, flag: Flag, tip: String| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(label).size(12.0).color(p.fg2));
                    help(ui, &tip);
                    let (txt, fill) = match val {
                        Some(1) => (self.tr("on"), p.gr),
                        Some(0) => (self.tr("off"), p.panel3),
                        _ => (self.tr("outUnknown"), p.panel3),
                    };
                    let fg = if fill == p.panel3 { p.fg } else { Color32::BLACK };
                    let btn = egui::Button::new(RichText::new(txt).color(fg)).fill(fill);
                    if ui.add_enabled(self.connected, btn).clicked() {
                        self.worker.send(Job::SetSwitch(flag, val != Some(1)));
                    }
                });
            };
            let ocp = self.ocp;
            sw(ui, self.tr("ocp"), ocp, Flag::Ocp, self.tr("ocpQ"));
            let off = self.offset;
            sw(ui, self.tr("offsetEn"), off, Flag::Offset, self.tr("offsetEnQ"));
            let b = self.bright.unwrap_or(10);
            ui.horizontal(|ui| {
                ui.label(RichText::new(self.tr("bright")).size(12.0).color(p.fg2));
                let q = self.tr("brightQ");
                help(ui, &q);
                let mut v = self.bright_edit.unwrap_or(b);
                if ui.add_enabled(self.connected, egui::DragValue::new(&mut v).range(1..=100)).changed() {
                    self.worker.send(Job::SetBrightness(v));
                }
            });
            {
                // 滑动条：拖动中只记本地值，松手才写设备（一次写入要 200 ms + 回读）
                let mut v = bright_edit.unwrap_or(b);
                let r = ui.add_enabled(
                    self.connected,
                    egui::Slider::new(&mut v, 1..=100).show_value(false),
                );
                if r.dragged() {
                    bright_edit = Some(v);
                }
                if r.drag_stopped() {
                    bright_edit = None;
                    bright_commit = Some(v);
                } else if r.changed() && !r.dragged() {
                    bright_edit = None;
                    bright_commit = Some(v);
                }
            }

            if self.new_ok == Some(true) {
                ui.separator();
                let ocd = self.oc_dis;
                sw(ui, self.tr("ocDis"), ocd, Flag::OcDis, self.tr("ocDisQ"));
                let ae = self.auto_en;
                sw(ui, self.tr("autoEn"), ae, Flag::AutoEn, self.tr("autoEnQ"));
                let ce = self.comp_en;
                sw(ui, self.tr("compEn"), ce, Flag::CompEn, self.tr("compEnQ"));
                let f = self.filter_win.unwrap_or(50);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(self.tr("filterWin")).size(12.0).color(p.fg2));
                    let q = self.tr("filterWinQ");
                    help(ui, &q);
                    let mut v = f;
                    if ui
                        .add_enabled(self.connected, egui::DragValue::new(&mut v).range(proto::FILTER_MIN..=proto::FILTER_MAX))
                        .changed()
                    {
                        self.worker.send(Job::SetFilter(v));
                    }
                });
                let tm = self.timer_mode;
                let tq = self.tr("timerModeQ");
                let mut sw2 = |ui: &mut egui::Ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(self.tr("timerMode")).size(12.0).color(p.fg2));
                        help(ui, &tq);
                        let (txt, fill) = match tm {
                            Some(1) => (self.tr("on"), p.gr),
                            Some(0) => (self.tr("off"), p.panel3),
                            _ => (self.tr("outUnknown"), p.panel3),
                        };
                        let fg = if fill == p.panel3 { p.fg } else { Color32::BLACK };
                        let btn = egui::Button::new(RichText::new(txt).color(fg)).fill(fill);
                        if ui.add_enabled(self.connected, btn).clicked() {
                            let next = if tm == Some(1) { 0 } else { 1 };
                            self.worker.send(Job::SetTimer {
                                mode: next,
                                on: self.timer_on,
                                off: self.timer_off,
                            });
                        }
                    });
                };
                sw2(ui);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(self.tr("timerOnTime")).size(12.0).color(p.fg2));
                    let mut v = self.timer_on;
                    if ui
                        .add_enabled(self.connected, egui::DragValue::new(&mut v).range(0..=proto::TIMER_TIME_MAX).suffix(" s"))
                        .changed()
                    {
                        self.worker.send(Job::SetTimer {
                            mode: self.timer_mode.unwrap_or(0),
                            on: v,
                            off: self.timer_off,
                        });
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new(self.tr("timerOffTime")).size(12.0).color(p.fg2));
                    let mut v = self.timer_off;
                    if ui
                        .add_enabled(self.connected, egui::DragValue::new(&mut v).range(0..=proto::TIMER_TIME_MAX).suffix(" s"))
                        .changed()
                    {
                        self.worker.send(Job::SetTimer {
                            mode: self.timer_mode.unwrap_or(0),
                            on: self.timer_on,
                            off: v,
                        });
                    }
                });
            } else if self.new_ok == Some(false) {
                ui.label(RichText::new(self.tr("newNeedsFw")).size(11.0).color(p.am));
            }
            ui.separator();
            if primary_button(ui, &self.tr("btnSaveCfg"), p, self.connected).clicked() {
                self.worker.send(Job::Save);
            }
            pad_to(ui, min_h);
        });
        self.bright_edit = bright_edit;
        if let Some(v) = bright_commit {
            self.worker.send(Job::SetBrightness(v));
        }
        frame.rect.height()
    }

    fn dev_card(&mut self, ui: &mut egui::Ui, min_h: f32) -> f32 {
        let p = self.pal();
        let title = self.tr("devTitle");
        let frame = card(ui, p, &title, None, None, |ui| {
            let lcd = match self.lcd {
                Some(0) => self.tr("lcdHan"),
                Some(1) => self.tr("lcdBoe"),
                Some(v) => self.trf("lcdUnknown", &[("v", v.to_string())]),
                None => "--".to_string(),
            };
            // 详细的 CC/CV/OC 状态在「实时数据」卡里，这里只留开关摘要，避免两处重复
            let out = match self.out_en {
                Some(on) => self.tr(if on { "outOn" } else { "outOff" }),
                None => "--".to_string(),
            };
            let rows = [
                (self.tr("devModel"), if self.who.is_empty() { "--".to_string() } else { self.who.clone() }),
                (self.tr("devVer"), if self.version.is_empty() { "--".to_string() } else { self.version.clone() }),
                (self.tr("devSn"), if self.serial.is_empty() { "--".to_string() } else { self.serial.clone() }),
                (self.tr("devUsb"), if self.usb.is_empty() { "--".to_string() } else { self.usb.clone() }),
                (self.tr("devLcd"), lcd),
                (self.tr("devState"), out),
            ];
            for (k, v) in rows {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(k).size(11.5).color(p.fg3));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(v).size(11.5).monospace().color(p.fg))
                                .truncate(),
                        );
                    });
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ghost_button(ui, &self.tr("btnReadAll"), p, self.connected).clicked() {
                    self.worker.send(Job::ReadAll);
                }
            });
            ui.horizontal(|ui| {
                if ghost_button(ui, &self.tr("btnSoftReset"), p, self.connected).clicked() {
                    self.worker.send(Job::Reset { factory: false });
                }
                if ghost_button(ui, &self.tr("btnFactory"), p, self.connected).clicked() {
                    self.confirm_factory = true;
                }
            });
            let sh = self.tr("sysHint");
            rich_text(ui, &sh, 10.0, p.fg3);
            pad_to(ui, min_h);
        });
        frame.rect.height()
    }

    fn log_card(&mut self, ui: &mut egui::Ui, height: f32) {
        let p = self.pal();
        let title = self.tr("logTitle");
        // 进 Frame 之前取宽度：此时 ui 就是 row 分配给本卡的那一列
        let card_w = ui.available_width();
        ui.set_max_width(card_w);
        card(ui, p, &title, Some("2026.12.16 · c1c9a784"), None, |ui| {
            ui.horizontal(|ui| {
                let mut show = self.show_log;
                if ui.checkbox(&mut show, self.tr("logShow")).changed() {
                    self.show_log = show;
                }
                if ghost_button(ui, &self.tr("btnClearLog"), p, true).clicked() {
                    self.log.clear();
                }
            });
            if !self.show_log {
                pad_to(ui, height);
                return;
            }
            let lines: Vec<(Color32, String)> = self
                .log
                .iter()
                .map(|(k, s)| {
                    let c = match k {
                        LogKind::Tx => p.bl,
                        LogKind::Rx => p.gr,
                        LogKind::Err => p.rd,
                        LogKind::Info => p.fg3,
                    };
                    (c, s.clone())
                })
                .collect();
            let list_h = (height - 96.0).max(40.0);
            // 必须显式限宽：否则 ScrollArea 会撑到行尾的剩余宽度，日志卡比同排宽一倍
            let inner_w = (card_w - 20.0).max(80.0);
            egui::ScrollArea::vertical()
                .max_width(inner_w)
                .max_height(list_h)
                .min_scrolled_height(list_h)
                .stick_to_bottom(true)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (c, s) in lines {
                        // "TX 85 0a | ." 这种行：十六进制用主色，ASCII 预览用弱色
                        match s.split_once(" | ") {
                            Some((hex, tail)) => {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.label(RichText::new(hex).monospace().size(10.5).color(c));
                                    ui.label(
                                        RichText::new(tail).monospace().size(10.0).color(p.fg3),
                                    );
                                });
                            }
                            None => {
                                ui.label(RichText::new(&s).monospace().size(10.5).color(c));
                            }
                        }
                    }
                });
            pad_to(ui, height);
        });
    }

    // ---------------------------------------------------------- 趋势

    fn chart_card(&mut self, ui: &mut egui::Ui, total_h: f32) -> f32 {
        let p = self.pal();
        let title = self.tr("chartTitle");
        let frame = card(ui, p, &title, None, None, |ui| {
            ui.horizontal(|ui| {
                if ghost_button(ui, "−", p, self.zoom > 1.0).clicked() {
                    self.zoom = (self.zoom / 1.5).max(1.0);
                }
                if ghost_button(ui, "+", p, self.zoom < 60.0).clicked() {
                    self.zoom = (self.zoom * 1.5).min(60.0);
                }
                if ghost_button(ui, &self.tr("btnZoomReset"), p, true).clicked() {
                    self.zoom = 1.0;
                    self.follow = true;
                    self.frozen = None;
                }
                let n = self.samples.len() as f64;
                let vis = ((n / self.zoom.clamp(1.0, 60.0)).max(8.0).min(n)) as u64;
                let zi = if let Some(end) = self.frozen {
                    let start = end.saturating_sub(vis);
                    let mut t = self.trf(
                        "zoomInfoFrozen",
                        &[("n", vis.to_string()), ("c", self.samples.len().to_string())],
                    );
                    if start < self.dropped {
                        t.push_str(&self.tr("frozenStale"));
                    }
                    t
                } else if self.zoom <= 1.0001 {
                    self.trf("zoomInfoAll", &[("n", self.samples.len().to_string())])
                } else {
                    String::new()
                };
                if !zi.is_empty() {
                    ui.label(RichText::new(zi).size(10.5).color(p.fg3));
                }
                let mut follow = self.follow;
                if ui.checkbox(&mut follow, self.tr("followLabel")).changed() {
                    self.follow = follow;
                    if follow {
                        self.frozen = None;
                    } else {
                        self.frozen = Some(self.dropped + self.samples.len() as u64);
                    }
                }
                let q = self.tr("followQ");
                help(ui, &q);
                ui.separator();
                ui.label(RichText::new(self.tr("ptsLabel")).size(11.5).color(p.fg3));
                let pts_q = self.tr("ptsQ");
                help(ui, &pts_q);
                let sel_text = if self.pts_editing {
                    self.tr("ptsCustom")
                } else {
                    self.max_pts.to_string()
                };
                let mut chosen: Option<usize> = None;
                let mut pick_custom = false;
                egui::ComboBox::from_id_salt("pts_sel")
                    .width(86.0)
                    .selected_text(RichText::new(sel_text).monospace().size(11.5))
                    .show_ui(ui, |ui| {
                        for v in PTS_PRESETS {
                            if ui
                                .selectable_label(!self.pts_editing && self.max_pts == v, v.to_string())
                                .clicked()
                            {
                                chosen = Some(v);
                            }
                        }
                        if ui
                            .selectable_label(self.pts_editing, self.tr("ptsCustom"))
                            .clicked()
                        {
                            pick_custom = true;
                        }
                    });
                if let Some(v) = chosen {
                    self.apply_max_pts(v);
                } else if pick_custom {
                    self.pts_editing = true;
                    self.pts_input = self.max_pts.to_string();
                    self.pts_focus = true;
                }
                if self.pts_editing {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.pts_input)
                            .desired_width(76.0)
                            .font(egui::FontId::monospace(11.5)),
                    );
                    if self.pts_focus {
                        resp.request_focus();
                        self.pts_focus = false;
                    }
                    let entered =
                        resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if resp.lost_focus() || entered {
                        let v = clamp_pts_input(&self.pts_input, self.max_pts);
                        self.apply_max_pts(v);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ghost_button(ui, &self.tr("btnClearChart"), p, !self.samples.is_empty()).clicked()
                    {
                        self.samples.clear();
                        self.dropped = 0;
                        self.frozen = None;
                        self.zoom = 1.0;
                        self.follow = true;
                        let m = self.tr("tCleared");
                        self.push_toast(m, NoticeKind::Ok);
                    }
                    if ghost_button(ui, &self.tr("btnExport"), p, !self.samples.is_empty()).clicked()
                    {
                        self.export_csv();
                    }
                });
            });
            let avail_h = ui.available_height();
            let canvas_h = if avail_h.is_finite() && avail_h > 220.0 {
                (avail_h - 52.0).max(160.0)
            } else {
                (total_h - CHART_CHROME).max(160.0)
            };
            self.draw_chart(ui, canvas_h);
            self.draw_scrollbar(ui);
            let hint = format!(
                "{}{}",
                self.tr("chartHint"),
                self.trf("chartMaxPts", &[("n", self.max_pts.to_string())])
            );
            rich_text(ui, &hint, 10.0, p.fg3);
        });
        frame.rect.height()
    }

    fn draw_chart(&mut self, ui: &mut egui::Ui, height: f32) {
        let p = self.pal();
        let w = ui.available_width().max(120.0);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, height), egui::Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, egui::CornerRadius::same(6), p.chartbg);

        if self.samples.is_empty() {
            for g in 1..4 {
                let yy = rect.top() + rect.height() * g as f32 / 4.0;
                painter.line_segment(
                    [egui::pos2(rect.left(), yy), egui::pos2(rect.right(), yy)],
                    Stroke::new(1.0, p.grid),
                );
            }
            for g in 1..6 {
                let xx = rect.left() + rect.width() * g as f32 / 6.0;
                painter.line_segment(
                    [egui::pos2(xx, rect.top()), egui::pos2(xx, rect.bottom())],
                    Stroke::new(1.0, p.grid),
                );
            }
            let t = self.tr("chartEmpty");
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                t,
                egui::FontId::proportional(12.0),
                p.fg3,
            );
            return;
        }

        // 交互：滚轮右端锚定缩放 / 拖拽平移 / 双击全览
        if resp.hovered() {
            let dy = ui.input(|i| i.raw_scroll_delta.y);
            if dy.abs() > 0.5 {
                let f = (dy as f64 * 0.0015).exp();
                self.zoom = (self.zoom * f).clamp(1.0, 60.0);
            }
        }
        if resp.double_clicked() {
            self.zoom = 1.0;
            self.follow = true;
            self.frozen = None;
        }
        if resp.dragged() {
            let dx = ui.input(|i| i.pointer.delta().x);
            if dx.abs() > 0.3 {
                if !self.drag_active {
                    self.drag_active = true;
                    if self.follow {
                        self.follow = false;
                        self.frozen = Some(self.dropped + self.samples.len() as u64);
                        let m = self.tr("tFollowOff");
                        self.push_toast(m, NoticeKind::Info);
                    }
                }
                let n = self.samples.len() as f64;
                let width = (n / self.zoom.clamp(1.0, 60.0)).max(8.0);
                let shift = dx as f64 / w as f64 * width;
                let total = (self.dropped + self.samples.len() as u64) as f64;
                let cur = self.frozen.unwrap_or(total as u64) as f64;
                self.frozen = Some((cur - shift).clamp(width, total) as u64);
            }
        } else {
            self.drag_active = false;
        }

        let n = self.samples.len();
        let total = self.dropped + n as u64;
        let zoom = self.zoom.clamp(1.0, 60.0);
        let width = (n as f64 / zoom).max(8.0);
        let end = if self.follow {
            total as f64
        } else {
            self.frozen.unwrap_or(total).min(total) as f64
        };
        let start = (end - width).max(0.0);

        let mut inner = rect.shrink2(egui::vec2(10.0, 8.0));
        inner.max.y -= 12.0; // 底部留给时间标签
        let gap = 8.0;
        let lane_h = ((inner.height() - gap * 2.0) / 3.0).max(30.0);
        let lanes = [(C_VOLT, "V"), (C_CURR, "A"), (C_PWR, "W")];

        let i0 = (start.floor() as u64).max(self.dropped);
        // total 是「已丢弃 + 缓冲内」的下一位置，合法样本下标是 dropped..total-1
        let i1 = (end.ceil() as u64)
            .min(total.saturating_sub(1))
            .max(i0);

        for (k, (color, unit)) in lanes.iter().enumerate() {
            let lane = egui::Rect::from_min_size(
                egui::pos2(inner.left(), inner.top() + k as f32 * (lane_h + gap)),
                egui::vec2(inner.width(), lane_h),
            );
            let mut vmin = f32::MAX;
            let mut vmax = f32::MIN;
            let n_vis = (i1.saturating_sub(i0) + 1) as usize;
            let cols = (lane.width().floor() as usize).max(1);
            let decim = should_decimate(n_vis, cols);
            let value_at = |li: u64| -> f32 {
                let idx = (li - self.dropped) as usize;
                let s = &self.samples[idx];
                match k {
                    0 => s.v,
                    1 => s.i,
                    _ => s.p,
                }
            };
            let mut lo: Vec<f32> = Vec::new();
            let mut hi: Vec<f32> = Vec::new();
            if decim {
                lo.resize(cols, f32::INFINITY);
                hi.resize(cols, f32::NEG_INFINITY);
                for c in 0..cols {
                    let (a, b) = column_range(c, cols, n_vis);
                    let mut cl = f32::INFINITY;
                    let mut ch = f32::NEG_INFINITY;
                    for off in a..b {
                        let v = value_at(i0 + off as u64);
                        if v < cl {
                            cl = v;
                        }
                        if v > ch {
                            ch = v;
                        }
                    }
                    lo[c] = cl;
                    hi[c] = ch;
                    vmin = vmin.min(cl);
                    vmax = vmax.max(ch);
                }
            } else {
                for li in i0..=i1 {
                    let v = value_at(li);
                    vmin = vmin.min(v);
                    vmax = vmax.max(v);
                }
            }
            if !vmin.is_finite() || !vmax.is_finite() {
                continue;
            }
            if (vmax - vmin) < 1e-6 {
                vmax = vmin + 1.0;
            }
            let span = (vmax - vmin) as f64;
            let y = |v: f32| lane.bottom() - ((v - vmin) as f64 / span) as f32 * lane.height();
            let x = |li: u64| lane.left() + (((li as f64 - start) / width) as f32) * lane.width();

            for g in 0..3 {
                let yy = lane.top() + lane.height() * (g as f32 + 0.5) / 3.0;
                painter.line_segment(
                    [egui::pos2(lane.left(), yy), egui::pos2(lane.right(), yy)],
                    Stroke::new(1.0, p.grid),
                );
            }

            if decim {
                // 上游策略：超过每像素列 6 个样本时只画列 min/max 竖线包络，
                // x 对齐像素中心；不足 1 px 的恒定轨道补成 1 px 避免消失。
                let mut shapes: Vec<egui::Shape> = Vec::with_capacity(cols);
                let stroke = Stroke::new(1.0, *color);
                for c in 0..cols {
                    let xcol = lane.left() + c as f32 + 0.5;
                    let yh = y(hi[c]);
                    let yl = y(lo[c]);
                    let seg = if yl - yh < 1.0 {
                        [egui::pos2(xcol, yh - 0.5), egui::pos2(xcol, yh + 0.5)]
                    } else {
                        [egui::pos2(xcol, yh), egui::pos2(xcol, yl)]
                    };
                    shapes.push(egui::Shape::line_segment(seg, stroke));
                }
                painter.extend(shapes);
            } else {
                let mut pts: Vec<egui::Pos2> = Vec::with_capacity(n_vis);
                for li in i0..=i1 {
                    pts.push(egui::pos2(x(li), y(value_at(li))));
                }
                if pts.len() >= 2 {
                    painter.add(egui::Shape::line(pts, Stroke::new(1.5, *color)));
                }
            }

            painter.text(
                egui::pos2(lane.left() + 2.0, lane.top()),
                egui::Align2::LEFT_TOP,
                *unit,
                egui::FontId::monospace(10.0),
                *color,
            );
            // 刻度值先铺一层跟卡片同色的底衬，避免被曲线穿过
            let chip = |pos: egui::Pos2, align: egui::Align2, txt: String| {
                let g = painter.layout_no_wrap(txt, egui::FontId::monospace(9.5), *color);
                let r = align.anchor_size(pos, g.size());
                painter.rect_filled(
                    r.expand2(egui::vec2(3.0, 1.5)),
                    egui::CornerRadius::same(3),
                    p.chartbg,
                );
                painter.galley(r.min, g, *color);
            };
            chip(
                egui::pos2(lane.right() - 2.0, lane.top()),
                egui::Align2::RIGHT_TOP,
                format!("{:.3} {}", vmax, unit),
            );
            chip(
                egui::pos2(lane.right() - 2.0, lane.bottom()),
                egui::Align2::RIGHT_BOTTOM,
                format!("{:.3} {}", vmin, unit),
            );
        }

        // X 轴：距最新点的时间
        let newest_t = self.samples[n - 1].t;
        let first_idx = ((i0.saturating_sub(self.dropped)) as usize).min(n - 1);
        let first_t = self.samples[first_idx].t;
        let ago = (newest_t - first_t).max(0.0);
        painter.text(
            egui::pos2(inner.left(), rect.bottom() - 2.0),
            egui::Align2::LEFT_BOTTOM,
            format!("-{:.1} s", ago),
            egui::FontId::monospace(9.5),
            p.fg2,
        );
        painter.text(
            egui::pos2(inner.right(), rect.bottom() - 2.0),
            egui::Align2::RIGHT_BOTTOM,
            self.tr("nowLabel"),
            egui::FontId::monospace(9.5),
            p.fg2,
        );
    }

    fn draw_scrollbar(&mut self, ui: &mut egui::Ui) {
        let n = self.samples.len();
        if n == 0 {
            return;
        }
        let total = self.dropped + n as u64;
        let width = (n as f64 / self.zoom.clamp(1.0, 60.0)).max(8.0);
        let max_pos = (total as f64 - width).max(0.0);
        let mut pos = if self.follow {
            max_pos
        } else {
            (self.frozen.unwrap_or(total) as f64 - width).clamp(0.0, max_pos)
        };
        let r = ui.add(egui::Slider::new(&mut pos, 0.0..=max_pos).show_value(false));
        if r.changed() {
            self.follow = false;
            self.frozen = Some((pos + width).round() as u64);
        }
    }

    fn export_csv(&mut self) {
        if self.samples.is_empty() {
            let m = self.tr("tExportEmpty");
            self.push_toast(m, NoticeKind::Bad);
            return;
        }
        // 与上游 2026-12-16 的 CSV 快照一致：先冻结一份，保证行数与时间列稳定。
        let snap: Vec<Sample> = self.samples.iter().copied().collect();
        let mut csv = String::from("\u{feff}time_s,voltage_V,current_A,power_W\n");
        for s in &snap {
            csv.push_str(&format!("{:.3},{:.3},{:.4},{:.3}\n", s.t, s.v, s.i, s.p));
        }
        let stamp = chrono::Local::now().format("%Y-%m-%dT%H-%M-%S").to_string();
        let sn = if self.serial.is_empty() { "log" } else { self.serial.as_str() };
        let name = format!("pdpowermini_{}_{}.csv", sn, stamp);
        let title = self.tr("tCsvDialog");
        let pick = if file_dialog_available() {
            rfd::FileDialog::new()
                .set_title(title)
                .set_file_name(name.clone())
                .add_filter("CSV", &["csv"])
                .save_file()
        } else {
            let dir = default_export_dir().join("PDPowerMini");
            match std::fs::create_dir_all(&dir) {
                Ok(_) => Some(dir.join(&name)),
                Err(e) => {
                    let m = self.trf("tCsvFail", &[("err", e.to_string())]);
                    self.push_toast(m, NoticeKind::Bad);
                    return;
                }
            }
        };
        if let Some(path) = pick {
            match std::fs::write(&path, csv) {
                Ok(_) => {
                    let m = self.trf("tCsvSaved", &[("path", path.display().to_string())]);
                    self.push_toast(m, NoticeKind::Ok);
                }
                Err(e) => {
                    let m = self.trf("tCsvFail", &[("err", e.to_string())]);
                    self.push_toast(m, NoticeKind::Bad);
                }
            }
        }
    }

    // ---------------------------------------------------------- 浮层

    fn render_toasts(&mut self, ctx: &egui::Context) {
        let now = self.now;
        self.toasts.retain(|t| t.until > now);
        if self.toasts.is_empty() {
            return;
        }
        let p = self.pal();
        let items: Vec<(String, Color32)> = self
            .toasts
            .iter()
            .map(|t| {
                let c = match t.kind {
                    NoticeKind::Ok => p.gr,
                    NoticeKind::Bad => p.rd,
                    NoticeKind::Info => p.bl,
                };
                (t.text.clone(), c)
            })
            .collect();
        egui::Area::new(egui::Id::new("toasts"))
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -14.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                for (text, c) in items {
                    egui::Frame::new()
                        .fill(p.panel2)
                        .stroke(Stroke::new(1.0, p.line))
                        .corner_radius(egui::CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_max_width(560.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("●").color(c));
                                ui.label(RichText::new(text).size(13.0).color(p.fg));
                            });
                        });
                    ui.add_space(4.0);
                }
            });
    }

    fn render_dialogs(&mut self, ctx: &egui::Context) {
        if self.confirm_factory {
            let title = self.tr("tFactoryTitle");
            let body = self.tr("tFactoryConfirm");
            let ok = self.tr("btnOk");
            let cancel = self.tr("btnCancel");
            let mut do_it = false;
            let mut close = false;
            egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_max_width(360.0);
                    ui.label(RichText::new(body).size(13.0));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(ok).clicked() {
                            do_it = true;
                            close = true;
                        }
                        if ui.button(cancel).clicked() {
                            close = true;
                        }
                    });
                });
            if do_it {
                self.worker.send(Job::Reset { factory: true });
            }
            if close {
                self.confirm_factory = false;
            }
        }

        if self.port_open {
            let title = self.tr("tPortList");
            let cancel = self.tr("btnCancel");
            let mut pick: Option<String> = None;
            let mut close = false;
            let ports = self.ports.clone();
            egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_min_width(320.0);
                    for (name, label, _is_dev) in &ports {
                        if ui.button(label).clicked() {
                            pick = Some(name.clone());
                            close = true;
                        }
                    }
                    if ui.button(cancel).clicked() {
                        close = true;
                    }
                });
            if let Some(p) = pick {
                if self.port_for_upgrade {
                    self.port_for_upgrade = false;
                    if let Some(f) = self.upg_pkg.clone() {
                        self.upg_running = true;
                        self.upg_done = None;
                        self.upg_pct = 0.0;
                        self.upg_step = "wait".to_string();
                        self.upg_msg.clear();
                        self.worker.send(Job::Upgrade {
                            data: f.data.clone(),
                            name: "firmware.fpk".to_string(),
                            direct: Some(p),
                        });
                    }
                } else {
                    self.port = p.clone();
                    self.persist();
                    self.worker.send(Job::Connect(p));
                }
            }
            if close {
                self.port_open = false;
            }
        }

        if self.upg_path_open {
            let title = self.tr("upgPick");
            let hint = self.tr("upgPathHint");
            let ok = self.tr("btnOk");
            let cancel = self.tr("btnCancel");
            let mut pick: Option<String> = None;
            let mut close = false;
            egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_min_width(460.0);
                    ui.label(RichText::new(hint).size(12.5));
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.upg_path_input)
                            .desired_width(420.0)
                            .hint_text(".fpk"),
                    );
                    let enter = resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.horizontal(|ui| {
                        if ui.button(ok).clicked() || enter {
                            pick = Some(self.upg_path_input.clone());
                            close = true;
                        }
                        if ui.button(cancel).clicked() {
                            close = true;
                        }
                    });
                });
            if let Some(raw) = pick {
                let s = clean_path_input(&raw);
                if !s.is_empty() {
                    self.load_local(std::path::PathBuf::from(s));
                }
            }
            if close {
                self.upg_path_open = false;
            }
        }
    }
}
