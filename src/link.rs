//! 串口工作线程：独占端口，按队列执行"业务动作"，把状态变化推给 UI。

use std::io;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::Context;

use crate::mock::MockDevice;
use crate::proto::{self, cmd};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LogKind {
    Tx,
    Rx,
    Err,
    Info,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoticeKind {
    Ok,
    Bad,
    Info,
}

pub struct Notice {
    pub key: &'static str,
    pub kind: NoticeKind,
    pub vars: Vec<(&'static str, String)>,
    /// 需要翻译的变量（如 `{k}` 是"OCP"这种控件名），由 UI 按当前语言填。
    pub label: Option<&'static str>,
}

#[derive(Clone, Copy, Debug)]
pub struct Slot {
    pub id: u8,
    pub mv: u16,
    pub ma: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    Ocp,
    Offset,
    OcDis,
    AutoEn,
    CompEn,
    Bright,
    Lcd,
}

pub enum Event {
    Log(LogKind, String),
    Notice(Notice),
    Busy(bool),
    Connected { usb: String },
    Disconnected,
    Who(String),
    Version(String),
    Serial(String),
    NewOk(Option<bool>),
    Live { mv: u16, ma: u16 },
    Out { en: Option<bool>, state: u8, run: bool },
    Input { state: u8, mv: u16, pv: u16 },
    Slots { cur: Option<u8>, list: Vec<Slot> },
    CurSlot(u8),
    Flag { kind: Flag, value: Option<u8> },
    Filter(u16),
    Timer { mode: Option<u8>, on: u16, off: u16 },
    Upgrade { step: String, pct: f32, msg: String },
    UpgradeDone { ok: bool, msg: String },
}

pub enum Job {
    Connect(String),
    Disconnect,
    SetPoll(u32),
    SetInfo(u32),
    ReadAll,
    ReadSlots,
    RefreshOut,
    SetOutput(bool),
    WriteSlot { id: u8, mv: u16, ma: u16 },
    SelectSlot(u8),
    SetSwitch(Flag, bool),
    SetBrightness(u8),
    SetFilter(u16),
    SetTimer { mode: u8, on: u16, off: u16 },
    SetPd(u16),
    Save,
    Reset { factory: bool },
    Upgrade { data: Vec<u8>, name: String, direct: Option<String> },
}

// ---------------------------------------------------------------- transport

pub enum ReadOut {
    Data(usize),
    Timeout,
    Closed,
}

pub trait Transport: Send {
    fn write_all(&mut self, buf: &[u8]) -> io::Result<()>;
    fn read(&mut self, buf: &mut [u8]) -> ReadOut;
    fn close(&mut self);
}

pub struct SerialTransport {
    p: Box<dyn serialport::SerialPort>,
}

impl SerialTransport {
    pub fn open(name: &str) -> Result<Self, String> {
        serialport::new(name, 115_200)
            .data_bits(serialport::DataBits::Eight)
            .stop_bits(serialport::StopBits::One)
            .parity(serialport::Parity::None)
            .flow_control(serialport::FlowControl::None)
            .timeout(Duration::from_millis(10))
            .open()
            .map(|p| Self { p })
            .map_err(|e| e.to_string())
    }
}

impl crate::ymodem::Link for SerialTransport {
    fn write(&mut self, b: &[u8]) -> std::io::Result<()> {
        Transport::write_all(self, b)
    }
    fn read(&mut self, t: Duration) -> std::io::Result<Vec<u8>> {
        let _ = self.p.set_timeout(t.max(Duration::from_millis(5)));
        let mut buf = [0u8; 512];
        match Transport::read(self, &mut buf) {
            ReadOut::Data(n) => Ok(buf[..n].to_vec()),
            ReadOut::Timeout => Ok(Vec::new()),
            ReadOut::Closed => Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "port closed",
            )),
        }
    }
}

impl Transport for SerialTransport {
    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        use std::io::Write;
        self.p.write_all(buf)?;
        self.p.flush()
    }

    fn read(&mut self, buf: &mut [u8]) -> ReadOut {
        use std::io::Read;
        match self.p.read(buf) {
            Ok(0) => ReadOut::Closed,
            Ok(n) => ReadOut::Data(n),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => ReadOut::Timeout,
            Err(_) => ReadOut::Closed,
        }
    }

    fn close(&mut self) {}
}

// ---------------------------------------------------------------- ports

/// (端口名, 展示标签, 是否是 CH343)
pub fn list_ports() -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    if let Ok(list) = serialport::available_ports() {
        for p in list {
            let mut label = p.port_name.clone();
            let mut is_dev = false;
            if let serialport::SerialPortType::UsbPort(u) = &p.port_type {
                is_dev = u.vid == 0x1A86 && u.pid == 0xFE0C;
                if let Some(prod) = &u.product {
                    label = format!("{} — {}", p.port_name, prod);
                }
                label = format!("{} [{:04x}:{:04x}]", label, u.vid, u.pid);
            }
            out.push((p.port_name, label, is_dev));
        }
    }
    out
}

fn usb_id_for(port: &str) -> String {
    if let Ok(list) = serialport::available_ports() {
        for p in list {
            if p.port_name == port {
                if let serialport::SerialPortType::UsbPort(u) = &p.port_type {
                    return format!("{:04x}:{:04x}", u.vid, u.pid);
                }
            }
        }
    }
    String::new()
}

// ---------------------------------------------------------------- emitter

#[derive(Clone)]
pub struct Emitter {
    tx: Sender<Event>,
    ctx: Context,
}

impl Emitter {
    pub fn send(&self, e: Event) {
        let _ = self.tx.send(e);
        self.ctx.request_repaint();
    }
    fn log(&self, k: LogKind, s: String) {
        self.send(Event::Log(k, s));
    }
    fn notice(&self, key: &'static str, kind: NoticeKind, vars: Vec<(&'static str, String)>, label: Option<&'static str>) {
        self.send(Event::Notice(Notice { key, kind, vars, label }));
    }
    fn ok(&self, key: &'static str, vars: Vec<(&'static str, String)>) {
        self.notice(key, NoticeKind::Ok, vars, None);
    }
    fn bad(&self, key: &'static str, vars: Vec<(&'static str, String)>) {
        self.notice(key, NoticeKind::Bad, vars, None);
    }
    fn info(&self, key: &'static str, vars: Vec<(&'static str, String)>) {
        self.notice(key, NoticeKind::Info, vars, None);
    }
    fn upgrade(&self, step: &str, pct: f32, msg: impl Into<String>) {
        self.send(Event::Upgrade { step: step.to_string(), pct, msg: msg.into() });
    }
    fn upgrade_done(&self, ok: bool, msg: impl Into<String>) {
        self.send(Event::UpgradeDone { ok, msg: msg.into() });
    }
}

// ---------------------------------------------------------------- worker

pub struct Worker {
    tx: Sender<Job>,
    rx: Receiver<Event>,
}

impl Worker {
    pub fn spawn(ctx: Context, mock: bool) -> Self {
        let (tx, jobs) = mpsc::channel::<Job>();
        let (ev_tx, rx) = mpsc::channel::<Event>();
        let em = Emitter { tx: ev_tx, ctx };
        thread::Builder::new()
            .name("pdpm-serial".to_string())
            .spawn(move || run(jobs, em, mock))
            .ok();
        Self { tx, rx }
    }

    pub fn send(&self, job: Job) {
        let _ = self.tx.send(job);
    }

    pub fn poll(&self) -> Vec<Event> {
        let mut v = Vec::new();
        while let Ok(e) = self.rx.try_recv() {
            v.push(e);
        }
        v
    }
}

struct Link {
    t: Box<dyn Transport>,
    port: String,
    p: proto::Parser,
    closed: bool,
    usb: String,
    new_ok: bool,
    timer_mode: Option<u8>,
}

impl Link {
    fn new(t: Box<dyn Transport>, usb: String) -> Self {
        Self {
            t,
            port: String::new(),
            p: proto::Parser::new(),
            closed: false,
            usb,
            new_ok: false,
            timer_mode: None,
        }
    }

    fn write_cmd(&mut self, head: u8, payload: &[u8], em: &Emitter) -> bool {
        let f = proto::frame(head, payload);
        em.log(LogKind::Tx, format!("TX {}", proto::hex(&f)));
        if self.t.write_all(&f).is_err() {
            self.closed = true;
            return false;
        }
        true
    }

    fn request(&mut self, head: u8, payload: &[u8], timeout: Duration, em: &Emitter) -> Option<Vec<u8>> {
        let want = head | proto::READ;
        if !self.write_cmd(want, payload, em) {
            return None;
        }
        let deadline = Instant::now() + timeout;
        let mut buf = [0u8; 512];
        loop {
            while let Some(f) = self.p.next_frame() {
                em.log(
                    LogKind::Rx,
                    format!(
                        "RX {}   | {}",
                        proto::hex(&f),
                        proto::ascii(&f[1..f.len().saturating_sub(1)])
                    ),
                );
                if f[0] == want {
                    return Some(f);
                }
            }
            if self.closed {
                return None;
            }
            if Instant::now() >= deadline {
                self.p.clear();
                em.log(LogKind::Err, format!("TIMEOUT cmd 0x{:02x}", want));
                return None;
            }
            match self.t.read(&mut buf) {
                ReadOut::Data(n) => self.p.feed(&buf[..n]),
                ReadOut::Timeout => {}
                ReadOut::Closed => {
                    self.closed = true;
                    return None;
                }
            }
        }
    }
}

fn drain_input(l: &mut Link) {
    let start = Instant::now();
    let mut quiet = 0;
    let mut buf = [0u8; 256];
    while start.elapsed() < Duration::from_millis(800) {
        match l.t.read(&mut buf) {
            ReadOut::Data(_) => quiet = 0,
            ReadOut::Timeout => {
                quiet += 1;
                if quiet >= 3 {
                    break;
                }
            }
            ReadOut::Closed => {
                l.closed = true;
                break;
            }
        }
        thread::sleep(Duration::from_millis(40));
    }
    l.p.clear();
}

fn read_new_group(l: &mut Link, em: &Emitter) {
    if let Some(f) = l.request(cmd::OC_DISCHARGE, &[], Duration::from_millis(600), em) {
        em.send(Event::Flag { kind: Flag::OcDis, value: Some(proto::dec_byte(&f)) });
    }
    if let Some(f) = l.request(cmd::AUTO_EN, &[], Duration::from_millis(600), em) {
        em.send(Event::Flag { kind: Flag::AutoEn, value: Some(proto::dec_byte(&f)) });
    }
    if let Some(f) = l.request(cmd::COMP_EN, &[], Duration::from_millis(600), em) {
        em.send(Event::Flag { kind: Flag::CompEn, value: Some(proto::dec_byte(&f)) });
    }
    if let Some(f) = l.request(cmd::FILTER_WIN, &[], Duration::from_millis(600), em) {
        em.send(Event::Filter(proto::dec_byte(&f) as u16));
    }
    if let Some(f) = l.request(cmd::TIMER, &[], Duration::from_millis(700), em) {
        let (mode, on, off) = proto::dec_timer(&f);
        l.timer_mode = Some(mode);
        em.send(Event::Timer { mode: Some(mode), on, off });
    }
}

fn read_slots(l: &mut Link, em: &Emitter) {
    let to = Duration::from_millis(600);
    let mut cur = None;
    if let Some(f) = l.request(cmd::OUT_ID, &[], to, em) {
        cur = Some(proto::dec_byte(&f));
    }
    let mut list = Vec::new();
    for i in 0..proto::SLOT_N as u8 {
        if let Some(f) = l.request(cmd::OUT_DATA, &[i], to, em) {
            let (id, mv, ma) = proto::dec_out_data(&f);
            list.push(Slot { id, mv, ma });
        }
    }
    em.send(Event::Slots { cur, list });
}

fn read_all(l: &mut Link, em: &Emitter) {
    let to = Duration::from_millis(600);
    if let Some(f) = l.request(cmd::SYS_VERSION, &[], to, em) {
        em.send(Event::Version(proto::dec_text(&f)));
    }
    if let Some(f) = l.request(cmd::SYS_SERIAL, &[], to, em) {
        em.send(Event::Serial(proto::dec_text(&f)));
    }
    if let Some(f) = l.request(cmd::OUT_EN, &[], to, em) {
        let (en, st, run) = proto::dec_out_state(&f);
        em.send(Event::Out { en, state: st, run });
    }
    if let Some(f) = l.request(cmd::INPUT_STATE, &[], to, em) {
        let (state, mv, pv) = proto::dec_input(&f);
        em.send(Event::Input { state, mv, pv });
    }
    if let Some(f) = l.request(cmd::OCP_EN, &[], to, em) {
        em.send(Event::Flag { kind: Flag::Ocp, value: Some(proto::dec_byte(&f)) });
    }
    if let Some(f) = l.request(cmd::OFFSET_EN, &[], to, em) {
        em.send(Event::Flag { kind: Flag::Offset, value: Some(proto::dec_byte(&f)) });
    }
    if let Some(f) = l.request(cmd::BRIGHTNESS, &[], to, em) {
        em.send(Event::Flag { kind: Flag::Bright, value: Some(proto::dec_byte(&f)) });
    }
    if let Some(f) = l.request(cmd::LCD_TYPE, &[], to, em) {
        em.send(Event::Flag { kind: Flag::Lcd, value: Some(proto::dec_byte(&f)) });
    }
    read_slots(l, em);
    if l.new_ok {
        read_new_group(l, em);
    }
}

fn connect_flow(l: &mut Link, em: &Emitter) -> Result<(), &'static str> {
    let f = l
        .request(cmd::WHO_AM_I, &[], Duration::from_millis(800), em)
        .ok_or("tDevNoResp")?;
    let who = proto::dec_text(&f);
    let v11 = match proto::model_v11(&who) {
        Some(v) => v,
        None => {
            em.notice("tWrongDev", NoticeKind::Bad, vec![("m", who.clone())], None);
            return Err("tWrongDev");
        }
    };
    em.send(Event::Who(who));
    if let Some(f) = l.request(cmd::SYS_VERSION, &[], Duration::from_millis(600), em) {
        let v = proto::dec_text(&f);
        let ok = proto::new_settings_ok(v11, &v);
        l.new_ok = ok;
        em.send(Event::NewOk(Some(ok)));
        em.send(Event::Version(v));
    } else {
        em.send(Event::NewOk(None));
    }
    if let Some(f) = l.request(cmd::SYS_SERIAL, &[], Duration::from_millis(600), em) {
        em.send(Event::Serial(proto::dec_text(&f)));
    }
    if let Some(f) = l.request(cmd::OUT_EN, &[], Duration::from_millis(600), em) {
        let (en, st, run) = proto::dec_out_state(&f);
        em.send(Event::Out { en, state: st, run });
    }
    if let Some(f) = l.request(cmd::INPUT_STATE, &[], Duration::from_millis(600), em) {
        let (state, mv, pv) = proto::dec_input(&f);
        em.send(Event::Input { state, mv, pv });
    }
    if let Some(f) = l.request(cmd::OCP_EN, &[], Duration::from_millis(600), em) {
        em.send(Event::Flag { kind: Flag::Ocp, value: Some(proto::dec_byte(&f)) });
    }
    if let Some(f) = l.request(cmd::OFFSET_EN, &[], Duration::from_millis(600), em) {
        em.send(Event::Flag { kind: Flag::Offset, value: Some(proto::dec_byte(&f)) });
    }
    if let Some(f) = l.request(cmd::BRIGHTNESS, &[], Duration::from_millis(600), em) {
        em.send(Event::Flag { kind: Flag::Bright, value: Some(proto::dec_byte(&f)) });
    }
    if let Some(f) = l.request(cmd::LCD_TYPE, &[], Duration::from_millis(600), em) {
        em.send(Event::Flag { kind: Flag::Lcd, value: Some(proto::dec_byte(&f)) });
    }
    read_slots(l, em);
    if l.new_ok {
        read_new_group(l, em);
    }
    Ok(())
}

fn poll_once(l: &mut Link, em: &Emitter, poll_ms: u32, ticks: u64) {
    let to = Duration::from_millis(u64::from(poll_ms.max(120)));
    if let Some(f) = l.request(cmd::OUT_DISPLAY, &[], to, em) {
        let (mv, ma) = proto::dec_display(&f);
        em.send(Event::Live { mv, ma });
    }
    let per_sec = (1000 / poll_ms.max(1)).max(1) as u64;
    if ticks % per_sec == 0 {
        if let Some(f) = l.request(cmd::OUT_EN, &[], Duration::from_millis(400), em) {
            let (en, st, run) = proto::dec_out_state(&f);
            em.send(Event::Out { en, state: st, run });
        }
    }
    if ticks % (per_sec * 3) == 0 {
        if let Some(f) = l.request(cmd::INPUT_STATE, &[], Duration::from_millis(500), em) {
            let (state, mv, pv) = proto::dec_input(&f);
            em.send(Event::Input { state, mv, pv });
        }
    }
}

fn info_round(l: &mut Link, em: &Emitter) {
    let to = Duration::from_millis(500);
    if let Some(f) = l.request(cmd::INPUT_STATE, &[], to, em) {
        let (state, mv, pv) = proto::dec_input(&f);
        em.send(Event::Input { state, mv, pv });
    }
    if let Some(f) = l.request(cmd::OCP_EN, &[], to, em) {
        em.send(Event::Flag { kind: Flag::Ocp, value: Some(proto::dec_byte(&f)) });
    }
    if let Some(f) = l.request(cmd::OFFSET_EN, &[], to, em) {
        em.send(Event::Flag { kind: Flag::Offset, value: Some(proto::dec_byte(&f)) });
    }
    if let Some(f) = l.request(cmd::BRIGHTNESS, &[], to, em) {
        em.send(Event::Flag { kind: Flag::Bright, value: Some(proto::dec_byte(&f)) });
    }
    if let Some(f) = l.request(cmd::LCD_TYPE, &[], to, em) {
        em.send(Event::Flag { kind: Flag::Lcd, value: Some(proto::dec_byte(&f)) });
    }
    if l.new_ok {
        read_new_group(l, em);
    }
    read_slots(l, em);
}

fn flag_head(flag: Flag) -> u8 {
    match flag {
        Flag::Ocp => cmd::OCP_EN,
        Flag::Offset => cmd::OFFSET_EN,
        Flag::OcDis => cmd::OC_DISCHARGE,
        Flag::AutoEn => cmd::AUTO_EN,
        Flag::CompEn => cmd::COMP_EN,
        Flag::Bright => cmd::BRIGHTNESS,
        Flag::Lcd => cmd::LCD_TYPE,
    }
}

fn flag_label(flag: Flag) -> &'static str {
    match flag {
        Flag::Ocp => "ocp",
        Flag::Offset => "offsetEn",
        Flag::OcDis => "ocDis",
        Flag::AutoEn => "autoEn",
        Flag::CompEn => "compEn",
        Flag::Bright => "bright",
        Flag::Lcd => "devLcd",
    }
}

fn set_flag(l: &mut Link, em: &Emitter, flag: Flag, want: bool) {
    let head = flag_head(flag);
    l.write_cmd(head, &[want as u8], em);
    thread::sleep(Duration::from_millis(200));
    let mut got = None;
    if let Some(f) = l.request(head, &[], Duration::from_millis(700), em) {
        let v = proto::dec_byte(&f);
        got = Some(v);
        em.send(Event::Flag { kind: flag, value: Some(v) });
    }
    let ok = got == Some(want as u8);
    em.notice(
        if ok { "tProtSet" } else { "tProtFail" },
        if ok { NoticeKind::Ok } else { NoticeKind::Bad },
        Vec::new(),
        Some(flag_label(flag)),
    );
}

fn set_output(l: &mut Link, em: &Emitter, on: bool) {
    l.write_cmd(cmd::OUT_EN, &[on as u8], em);
    thread::sleep(Duration::from_millis(300));
    let mut en = None;
    if let Some(f) = l.request(cmd::OUT_EN, &[], Duration::from_millis(700), em) {
        let (e, st, run) = proto::dec_out_state(&f);
        en = e;
        em.send(Event::Out { en: e, state: st, run });
    }
    let want = on;
    let got = en == Some(want);
    if l.timer_mode == Some(1) {
        em.ok(if want { "tTimerRun" } else { "tTimerStop" }, Vec::new());
        return;
    }
    if got {
        em.ok(if want { "outOn" } else { "outOff" }, Vec::new());
    } else {
        em.bad(if want { "tOutOnFail" } else { "outOff" }, Vec::new());
    }
}

fn write_slot(l: &mut Link, em: &Emitter, id: u8, mv: u16, ma: u16) {
    let payload = [id, (mv & 0xFF) as u8, (mv >> 8) as u8, (ma & 0xFF) as u8, (ma >> 8) as u8];
    l.write_cmd(cmd::OUT_DATA, &payload, em);
    let mut ok = false;
    for _ in 0..5 {
        thread::sleep(Duration::from_millis(220));
        if l.closed {
            break;
        }
        if let Some(f) = l.request(cmd::OUT_DATA, &[id], Duration::from_millis(700), em) {
            let (fid, fmv, fma) = proto::dec_out_data(&f);
            em.send(Event::Slots {
                cur: None,
                list: vec![Slot { id: fid, mv: fmv, ma: fma }],
            });
            if fid == id && (fmv as i32 - mv as i32).abs() <= 2 && (fma as i32 - ma as i32).abs() <= 2 {
                ok = true;
                break;
            }
        }
    }
    if ok {
        em.ok(
            "tSlotWritten",
            vec![("n", id.to_string()), ("v", proto::fmt_v(mv)), ("a", proto::fmt_a(ma))],
        );
    } else {
        em.bad("tSlotWriteFail", Vec::new());
    }
}

fn select_slot(l: &mut Link, em: &Emitter, id: u8) {
    l.write_cmd(cmd::OUT_ID, &[id], em);
    thread::sleep(Duration::from_millis(250));
    let mut got = None;
    if let Some(f) = l.request(cmd::OUT_ID, &[], Duration::from_millis(700), em) {
        let cur = proto::dec_byte(&f);
        got = Some(cur);
        em.send(Event::CurSlot(cur));
    }
    if got == Some(id) {
        em.ok("tSlotSel", vec![("n", id.to_string())]);
    } else {
        em.bad("tSlotSelBusy", Vec::new());
    }
}

fn set_pd(l: &mut Link, em: &Emitter, tenth: u16) {
    l.write_cmd(cmd::PD_VOLTAGE, &[(tenth & 0xFF) as u8, (tenth >> 8) as u8], em);
    let mut ok = false;
    for _ in 0..12 {
        thread::sleep(Duration::from_millis(400));
        if l.closed {
            return;
        }
        let f = l.request(cmd::INPUT_STATE, &[], Duration::from_millis(700), em);
        let Some(f) = f else { continue };
        let (state, mv, pv) = proto::dec_input(&f);
        em.send(Event::Input { state, mv, pv });
        if (pv as i32 - tenth as i32).abs() <= 1 {
            ok = true;
            break;
        }
    }
    if ok {
        em.ok("tPdSet", vec![("v", format!("{:.1}", tenth as f64 / 10.0))]);
    } else {
        em.bad("tPdSetFail", Vec::new());
    }
}

fn set_timer(l: &mut Link, em: &Emitter, mode: u8, on: u16, off: u16) {
    let on = on.min(proto::TIMER_TIME_MAX);
    let off = off.min(proto::TIMER_TIME_MAX);
    let payload = [
        mode,
        (on & 0xFF) as u8,
        (on >> 8) as u8,
        (off & 0xFF) as u8,
        (off >> 8) as u8,
    ];
    l.write_cmd(cmd::TIMER, &payload, em);
    thread::sleep(Duration::from_millis(250));
    let mut ok = false;
    if let Some(f) = l.request(cmd::TIMER, &[], Duration::from_millis(800), em) {
        let (fmode, fon, foff) = proto::dec_timer(&f);
        l.timer_mode = Some(fmode);
        em.send(Event::Timer { mode: Some(fmode), on: fon, off: foff });
        ok = fmode == mode && fon == on && foff == off;
    }
    if !ok {
        em.notice("tProtFail", NoticeKind::Bad, Vec::new(), Some("timerMode"));
        return;
    }
    if let Some(f) = l.request(cmd::OUT_EN, &[], Duration::from_millis(700), em) {
        let (en, st, run) = proto::dec_out_state(&f);
        em.send(Event::Out { en, state: st, run });
    }
    if mode == 1 && on == 0 {
        em.bad("tTimerNoOn", Vec::new());
        return;
    }
    em.ok(
        if mode == 1 { "tTimerOn" } else { "tTimerOff" },
        vec![("on", on.to_string()), ("off", off.to_string())],
    );
}

/// 一次完整的固件升级。
///
/// `direct = Some(port)` 表示设备已停在 bootloader：直接对那个端口做 YMODEM，
/// 跳过"发指令进 bootloader"这一步（应用没跑，发也没人收）。
/// `direct = None` 表示设备在应用模式：先发 `41 A5 AA 0A` 让它复位。
fn upgrade_flow(
    link: &mut Option<Link>,
    em: &Emitter,
    data: Vec<u8>,
    name: String,
    direct: Option<String>,
) {
    // ---- 1) 确定刷写目标端口 ----
    let (target, ident) = match direct {
        Some(p) => {
            em.upgrade("wait", 0.0, "");
            let ident = crate::updater::port_usb(&p);
            (p, ident)
        }
        None => {
            let Some(mut l) = link.take() else {
                em.bad("notConnected", Vec::new());
                em.upgrade_done(false, "notConnected");
                return;
            };
            let port = l.port.clone();
            let ident = crate::updater::port_usb(&port);
            em.upgrade("enter", 0.0, "");
            if !l.write_cmd(0x41, &[0xA5, 0xAA], em) {
                l.t.close();
                em.send(Event::Disconnected);
                em.upgrade_done(false, "enterFailed");
                return;
            }
            thread::sleep(Duration::from_millis(400));
            l.t.close();
            drop(l);
            em.send(Event::Disconnected);
            em.upgrade("wait", 0.0, "");
            match &ident {
                Some((vid, pid, sn)) => {
                    match crate::updater::wait_port(
                        *vid,
                        *pid,
                        sn.as_str(),
                        Duration::from_secs(25),
                    ) {
                        Some(np) => (np, ident.clone()),
                        None => {
                            em.upgrade_done(false, "portGone");
                            return;
                        }
                    }
                }
                None => (port, None),
            }
        }
    };

    // ---- 2) YMODEM 传输 ----
    let mut t = match SerialTransport::open(&target) {
        Ok(t) => t,
        Err(e) => {
            em.upgrade_done(false, e);
            return;
        }
    };
    em.upgrade("send", 0.0, "");
    let mut last = Instant::now();
    let res = crate::ymodem::send(&mut t, &data, &name, &mut |done, total| {
        let pct = if total > 0 {
            done as f32 / total as f32
        } else {
            1.0
        };
        if last.elapsed() >= Duration::from_millis(100) || done == total {
            last = Instant::now();
            em.upgrade("send", pct, format!("{}/{}", done, total));
        }
    });
    drop(t);
    if let Err(e) = res {
        em.upgrade_done(false, e);
        return;
    }

    // ---- 3) 等应用回来并回读版本（端口可能还是旧句柄，重试几次） ----
    em.upgrade("verify", 1.0, "");
    let (vid0, pid0, sn0) = match &ident {
        Some((v, p, sn)) => (*v, *p, sn.clone()),
        None => (0u16, 0u16, String::new()),
    };
    for attempt in 0..5 {
        let candidate = if attempt == 0 {
            Some(target.clone())
        } else {
            crate::updater::wait_port(vid0, pid0, sn0.as_str(), Duration::from_secs(8))
        };
        let Some(p) = candidate else { continue };
        let Ok(t2) = SerialTransport::open(&p) else {
            continue;
        };
        let mut al = Link::new(Box::new(t2), usb_id_for(&p));
        al.port = p;
        drain_input(&mut al);
        if connect_flow(&mut al, em).is_ok() {
            let usb = al.usb.clone();
            *link = Some(al);
            em.send(Event::Connected { usb });
            em.upgrade_done(true, "");
            return;
        }
        thread::sleep(Duration::from_millis(800));
    }
    em.upgrade_done(false, "verifyFailed");
}

fn handle(
    job: Job,
    link: &mut Option<Link>,
    em: &Emitter,
    poll_ms: &mut u32,
    info_ms: &mut u32,
    next_poll: &mut Instant,
    next_info: &mut Instant,
) {
    match job {
        Job::Connect(port) => {
            em.send(Event::Busy(true));
            if let Some(mut l) = link.take() {
                l.t.close();
                em.send(Event::Disconnected);
            }
            let opened: Result<Box<dyn Transport>, String> = if port == "@mock" {
                Ok(Box::new(MockDevice::new()))
            } else {
                SerialTransport::open(&port).map(|s| Box::new(s) as Box<dyn Transport>)
            };
            match opened {
                Err(e) => {
                    em.notice(
                        "errOpen",
                        NoticeKind::Bad,
                        vec![("port", port.clone()), ("err", e)],
                        None,
                    );
                    em.info("portTip", Vec::new());
                }
                Ok(t) => {
                    let usb = if port == "@mock" { "1a86:fe0c".to_string() } else { usb_id_for(&port) };
                    let mut l = Link::new(t, usb);
                    l.port = port.clone();
                    drain_input(&mut l);
                    match connect_flow(&mut l, em) {
                        Ok(()) => {
                            *next_poll = Instant::now();
                            *next_info = Instant::now();
                            em.send(Event::Connected { usb: l.usb.clone() });
                            *link = Some(l);
                        }
                        Err(_) => {
                            l.t.close();
                            em.info("portTip", Vec::new());
                        }
                    }
                }
            }
            em.send(Event::Busy(false));
        }
        Job::Disconnect => {
            if let Some(mut l) = link.take() {
                l.t.close();
            }
            em.send(Event::Disconnected);
        }
        Job::Upgrade { data, name, direct } => {
            upgrade_flow(link, em, data, name, direct);
        }
        Job::SetPoll(ms) => {
            *poll_ms = ms.max(10);
            *next_poll = Instant::now();
        }
        Job::SetInfo(ms) => {
            *info_ms = ms;
            *next_info = Instant::now() + Duration::from_millis(u64::from(ms));
        }
        _ => {
            let Some(l) = link.as_mut() else {
                em.bad("notConnected", Vec::new());
                return;
            };
            match job {
                Job::ReadAll => {
                    read_all(l, em);
                    em.ok("tReadAll", Vec::new());
                }
                Job::ReadSlots => {
                    read_slots(l, em);
                    em.ok("tSlotRefresh", Vec::new());
                }
                Job::RefreshOut => {
                    if let Some(f) = l.request(cmd::OUT_EN, &[], Duration::from_millis(600), em) {
                        let (en, st, run) = proto::dec_out_state(&f);
                        em.send(Event::Out { en, state: st, run });
                    }
                    em.info("tOutRefresh", Vec::new());
                }
                Job::SetOutput(on) => set_output(l, em, on),
                Job::WriteSlot { id, mv, ma } => write_slot(l, em, id, mv, ma),
                Job::SelectSlot(id) => select_slot(l, em, id),
                Job::SetSwitch(flag, on) => set_flag(l, em, flag, on),
                Job::SetBrightness(v) => {
                    let v = v.clamp(1, 100);
                    l.write_cmd(cmd::BRIGHTNESS, &[v], em);
                    thread::sleep(Duration::from_millis(200));
                    if let Some(f) = l.request(cmd::BRIGHTNESS, &[], Duration::from_millis(700), em) {
                        let got = proto::dec_byte(&f);
                        em.send(Event::Flag { kind: Flag::Bright, value: Some(got) });
                        if got == v {
                            em.ok("tBrightSet", vec![("v", v.to_string())]);
                        } else {
                            em.notice("tProtFail", NoticeKind::Bad, Vec::new(), Some("bright"));
                        }
                    }
                }
                Job::SetFilter(v) => {
                    let v = v.clamp(proto::FILTER_MIN, proto::FILTER_MAX);
                    l.write_cmd(cmd::FILTER_WIN, &[v as u8], em);
                    thread::sleep(Duration::from_millis(200));
                    if let Some(f) = l.request(cmd::FILTER_WIN, &[], Duration::from_millis(700), em) {
                        let got = proto::dec_byte(&f) as u16;
                        em.send(Event::Filter(got));
                        if got == v {
                            em.ok("tFilterSet", vec![("v", v.to_string())]);
                        } else {
                            em.notice("tProtFail", NoticeKind::Bad, Vec::new(), Some("filterWin"));
                        }
                    }
                }
                Job::SetTimer { mode, on, off } => set_timer(l, em, mode, on, off),
                Job::SetPd(tenth) => set_pd(l, em, tenth),
                Job::Save => {
                    l.write_cmd(cmd::SYS_SAVE, &[], em);
                    thread::sleep(Duration::from_millis(400));
                    em.ok("tSavedCfg", Vec::new());
                }
                Job::Reset { factory } => {
                    let head = if factory { cmd::SYS_FACTORY_RESET } else { cmd::SYS_RESET };
                    l.write_cmd(head, &[], em);
                    em.ok(if factory { "tFactorySent" } else { "tResetSent" }, Vec::new());
                    thread::sleep(Duration::from_millis(600));
                    if let Some(mut l) = link.take() {
                        l.t.close();
                    }
                    em.send(Event::Disconnected);
                }
                _ => {}
            }
        }
    }
}

fn run(jobs: Receiver<Job>, em: Emitter, mock: bool) {
    let mut link: Option<Link> = None;
    let mut poll_ms: u32 = 200;
    let mut info_ms: u32 = 0;
    let mut next_poll = Instant::now();
    let mut next_info = Instant::now();
    let mut ticks: u64 = 0;
    let _ = mock;

    loop {
        let wait = if link.is_some() {
            Duration::from_millis(5)
        } else {
            Duration::from_millis(100)
        };
        match jobs.recv_timeout(wait) {
            Ok(job) => handle(job, &mut link, &em, &mut poll_ms, &mut info_ms, &mut next_poll, &mut next_info),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }

        if let Some(l) = link.as_mut() {
            let now = Instant::now();
            if now >= next_poll {
                next_poll = now + Duration::from_millis(u64::from(poll_ms.max(10)));
                ticks = ticks.wrapping_add(1);
                poll_once(l, &em, poll_ms, ticks);
            }
            if info_ms > 0 && now >= next_info {
                next_info = now + Duration::from_millis(u64::from(info_ms));
                info_round(l, &em);
            }
            if l.closed {
                let mut l = link.take().unwrap();
                l.t.close();
                em.send(Event::Disconnected);
            }
        }
    }
}
