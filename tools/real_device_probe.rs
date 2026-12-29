//! 真机只读探针（不写设备）：复用 src/proto.rs 的协议编解码，直接读 COM 口。
//!
//! 用法：
//!   cargo run --example real_device_probe -- info COM10
//!   cargo run --example real_device_probe -- monitor COM10 200 10
//!   cargo run --example real_device_probe -- write-tests COM10
//!   cargo run --example real_device_probe -- flash COM10 firmware.fpk
//!
//! `write-tests` 会短暂开关输出并临时修改设置（结束后自动恢复，要求开始时输出关闭）；
//! `flash` 会重启进 bootloader 并写固件，只在明确确认设备和固件包时使用。

#[path = "../src/proto.rs"]
mod proto;
#[path = "../src/fpk.rs"]
mod fpk;
#[path = "../src/catalog.rs"]
mod catalog;
#[path = "../src/ymodem.rs"]
mod ymodem;
#[path = "../src/updater.rs"]
mod updater;

use proto::cmd;
use std::io::{Read, Write};
use std::time::{Duration, Instant};

struct Port {
    t: Box<dyn serialport::SerialPort>,
    p: proto::Parser,
}

impl Port {
    fn open(name: &str) -> Result<Self, String> {
        let t = serialport::new(name, 115_200)
            .timeout(Duration::from_millis(10))
            .open()
            .map_err(|e| format!("open {name}: {e}"))?;
        let mut port = Port { t, p: proto::Parser::new() };
        port.drain();
        Ok(port)
    }

    fn drain(&mut self) {
        let start = Instant::now();
        let mut quiet = 0;
        let mut buf = [0u8; 256];
        while start.elapsed() < Duration::from_millis(800) {
            match self.t.read(&mut buf) {
                Ok(n) if n > 0 => quiet = 0,
                _ => {
                    quiet += 1;
                    if quiet >= 3 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
        self.p.clear();
    }

    fn request(&mut self, head: u8, payload: &[u8], timeout: Duration) -> Result<Vec<u8>, String> {
        let want = head | proto::READ;
        let f = proto::frame(want, payload);
        self.t.write_all(&f).map_err(|e| format!("write: {e}"))?;
        self.t.flush().ok();
        let deadline = Instant::now() + timeout;
        let mut buf = [0u8; 512];
        loop {
            while let Some(f) = self.p.next_frame() {
                if f[0] == want {
                    return Ok(f);
                }
            }
            if Instant::now() >= deadline {
                self.p.clear();
                return Err(format!("timeout cmd 0x{:02x}", want));
            }
            match self.t.read(&mut buf) {
                Ok(0) => {}
                Ok(n) => self.p.feed(&buf[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(e) => return Err(format!("read: {e}")),
            }
        }
    }
}

fn info(port: &str) -> Result<(), String> {
    let mut p = Port::open(port)?;
    let who = proto::dec_text(&p.request(cmd::WHO_AM_I, &[], Duration::from_millis(800))?);
    let ver = proto::dec_text(&p.request(cmd::SYS_VERSION, &[], Duration::from_millis(800))?);
    let serial = proto::dec_text(&p.request(cmd::SYS_SERIAL, &[], Duration::from_millis(800))?);
    let v11 = proto::model_v11(&who).ok_or_else(|| format!("unknown model: {who}"))?;
    let out = p.request(cmd::OUT_EN, &[], Duration::from_millis(800))?;
    let (en, st, run) = proto::dec_out_state(&out);
    let inp = p.request(cmd::INPUT_STATE, &[], Duration::from_millis(800))?;
    let (istate, imv, pv) = proto::dec_input(&inp);
    let cur = proto::dec_byte(&p.request(cmd::OUT_ID, &[], Duration::from_millis(800))?);
    let live = proto::dec_display(&p.request(cmd::OUT_DISPLAY, &[], Duration::from_millis(800))?);
    let ocp = proto::dec_byte(&p.request(cmd::OCP_EN, &[], Duration::from_millis(800))?);
    let offset = proto::dec_byte(&p.request(cmd::OFFSET_EN, &[], Duration::from_millis(800))?);
    let bright = proto::dec_byte(&p.request(cmd::BRIGHTNESS, &[], Duration::from_millis(800))?);
    let lcd = proto::dec_byte(&p.request(cmd::LCD_TYPE, &[], Duration::from_millis(800))?);
    println!("model: {who}");
    println!("version: {ver}");
    println!("serial: {serial}");
    println!("V1.1: {v11}");
    println!("output: enabled={en:?} state={st} timer_run={run}");
    println!("input: state={istate} voltage_mv={imv} pd_target_tenth_v={pv}");
    println!("live: voltage_mv={} current_ma={}", live.0, live.1);
    println!("current_slot: {cur}");
    for id in 0..proto::SLOT_N as u8 {
        let f = p.request(cmd::OUT_DATA, &[id], Duration::from_millis(800))?;
        let (sid, mv, ma) = proto::dec_out_data(&f);
        println!("slot {sid}: {} mV / {} mA", mv, ma);
    }
    println!("ocp={ocp} offset={offset} brightness={bright} lcd={lcd}");
    if proto::new_settings_ok(v11, &ver) {
        let oc_dis = proto::dec_byte(&p.request(cmd::OC_DISCHARGE, &[], Duration::from_millis(800))?);
        let auto_en = proto::dec_byte(&p.request(cmd::AUTO_EN, &[], Duration::from_millis(800))?);
        let filter = proto::dec_byte(&p.request(cmd::FILTER_WIN, &[], Duration::from_millis(800))?);
        let comp = proto::dec_byte(&p.request(cmd::COMP_EN, &[], Duration::from_millis(800))?);
        let timer = p.request(cmd::TIMER, &[], Duration::from_millis(800))?;
        let (mode, on, off) = proto::dec_timer(&timer);
        println!("oc_discharge={oc_dis} auto_en={auto_en} filter_win={filter} comp_en={comp}");
        println!("timer: mode={mode} on_s={on} off_s={off}");
    } else {
        println!("new_settings: not supported by this firmware");
    }
    Ok(())
}

fn monitor(port: &str, interval_ms: u64, count: u32) -> Result<(), String> {
    let mut p = Port::open(port)?;
    for i in 0..count {
        let start = Instant::now();
        let f = p.request(cmd::OUT_DISPLAY, &[], Duration::from_millis(800))?;
        let (mv, ma) = proto::dec_display(&f);
        println!("sample {i}: voltage_mv={mv} current_ma={ma}");
        let spent = start.elapsed();
        let wait = Duration::from_millis(interval_ms).saturating_sub(spent);
        std::thread::sleep(wait);
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
struct Snap {
    out_en: bool,
    out_state: u8,
    timer_run: bool,
    current_slot: u8,
    slots: Vec<(u8, u16, u16)>,
    ocp: u8,
    offset: u8,
    brightness: u8,
    lcd: u8,
    oc_discharge: u8,
    auto_en: u8,
    filter_win: u16,
    comp_en: u8,
    timer_mode: u8,
    timer_on: u16,
    timer_off: u16,
}

fn read_snap(p: &mut Port) -> Result<Snap, String> {
    let (out_en, out_state, timer_run) =
        proto::dec_out_state(&p.request(cmd::OUT_EN, &[], Duration::from_millis(800))?);
    let current_slot = proto::dec_byte(&p.request(cmd::OUT_ID, &[], Duration::from_millis(800))?);
    let mut slots = Vec::new();
    for id in 0..proto::SLOT_N as u8 {
        let f = p.request(cmd::OUT_DATA, &[id], Duration::from_millis(800))?;
        let (sid, mv, ma) = proto::dec_out_data(&f);
        slots.push((sid, mv, ma));
    }
    let ocp = proto::dec_byte(&p.request(cmd::OCP_EN, &[], Duration::from_millis(800))?);
    let offset = proto::dec_byte(&p.request(cmd::OFFSET_EN, &[], Duration::from_millis(800))?);
    let brightness =
        proto::dec_byte(&p.request(cmd::BRIGHTNESS, &[], Duration::from_millis(800))?);
    let lcd = proto::dec_byte(&p.request(cmd::LCD_TYPE, &[], Duration::from_millis(800))?);
    let oc_discharge =
        proto::dec_byte(&p.request(cmd::OC_DISCHARGE, &[], Duration::from_millis(800))?);
    let auto_en = proto::dec_byte(&p.request(cmd::AUTO_EN, &[], Duration::from_millis(800))?);
    let filter_win = proto::dec_byte(&p.request(cmd::FILTER_WIN, &[], Duration::from_millis(800))?)
        as u16;
    let comp_en = proto::dec_byte(&p.request(cmd::COMP_EN, &[], Duration::from_millis(800))?);
    let timer = p.request(cmd::TIMER, &[], Duration::from_millis(800))?;
    let (timer_mode, timer_on, timer_off) = proto::dec_timer(&timer);
    Ok(Snap {
        out_en: out_en.unwrap_or(false),
        out_state,
        timer_run,
        current_slot,
        slots,
        ocp,
        offset,
        brightness,
        lcd,
        oc_discharge,
        auto_en,
        filter_win,
        comp_en,
        timer_mode,
        timer_on,
        timer_off,
    })
}

fn ensure(cond: bool, msg: impl Into<String>) -> Result<(), String> {
    if cond {
        Ok(())
    } else {
        Err(msg.into())
    }
}

fn write_cmd(p: &mut Port, head: u8, payload: &[u8]) -> Result<(), String> {
    let f = proto::frame(head, payload);
    p.t.write_all(&f).map_err(|e| format!("write: {e}"))?;
    p.t.flush().map_err(|e| format!("flush: {e}"))
}

fn read_out(p: &mut Port) -> Result<(Option<bool>, u8, bool), String> {
    let f = p.request(cmd::OUT_EN, &[], Duration::from_millis(800))?;
    Ok(proto::dec_out_state(&f))
}

fn read_cur_slot(p: &mut Port) -> Result<u8, String> {
    Ok(proto::dec_byte(&p.request(cmd::OUT_ID, &[], Duration::from_millis(800))?))
}

fn read_slot(p: &mut Port, id: u8) -> Result<(u16, u16), String> {
    let f = p.request(cmd::OUT_DATA, &[id], Duration::from_millis(800))?;
    let (sid, mv, ma) = proto::dec_out_data(&f);
    ensure(sid == id, format!("slot read id mismatch: wanted {id}, got {sid}"))?;
    Ok((mv, ma))
}

fn wait_live(
    p: &mut Port,
    timeout: Duration,
    mut ok: impl FnMut(u16, u16) -> bool,
    label: &str,
) -> Result<(u16, u16), String> {
    let deadline = Instant::now() + timeout;
    let mut last = (0u16, 0u16);
    loop {
        let f = p.request(cmd::OUT_DISPLAY, &[], Duration::from_millis(800))?;
        last = proto::dec_display(&f);
        if ok(last.0, last.1) {
            return Ok(last);
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "{label} did not settle in {:?}: last {} mV / {} mA",
                timeout, last.0, last.1
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn set_output(p: &mut Port, on: bool) -> Result<(), String> {
    write_cmd(p, cmd::OUT_EN, &[on as u8])?;
    std::thread::sleep(Duration::from_millis(350));
    let (en, st, run) = read_out(p)?;
    ensure(
        en == Some(on),
        format!("set output {on} failed: enabled={en:?} state={st} run={run}"),
    )
}

fn write_slot(p: &mut Port, id: u8, mv: u16, ma: u16) -> Result<(), String> {
    let payload = [
        id,
        (mv & 0xFF) as u8,
        (mv >> 8) as u8,
        (ma & 0xFF) as u8,
        (ma >> 8) as u8,
    ];
    write_cmd(p, cmd::OUT_DATA, &payload)?;
    std::thread::sleep(Duration::from_millis(260));
    let (gmv, gma) = read_slot(p, id)?;
    ensure(
        gmv.abs_diff(mv) <= 2 && gma.abs_diff(ma) <= 2,
        format!("slot {id} readback mismatch: wrote {mv}/{ma}, read {gmv}/{gma}"),
    )
}

fn write_flag(p: &mut Port, head: u8, value: u8, name: &str) -> Result<(), String> {
    write_cmd(p, head, &[value])?;
    std::thread::sleep(Duration::from_millis(220));
    let got = proto::dec_byte(&p.request(head, &[], Duration::from_millis(800))?);
    ensure(
        got == value,
        format!("{name} readback mismatch: wrote {value}, read {got}"),
    )
}

fn write_filter(p: &mut Port, value: u16) -> Result<(), String> {
    write_cmd(p, cmd::FILTER_WIN, &[value as u8])?;
    std::thread::sleep(Duration::from_millis(220));
    let got = proto::dec_byte(&p.request(cmd::FILTER_WIN, &[], Duration::from_millis(800))?);
    ensure(
        got as u16 == value,
        format!("filter readback mismatch: wrote {value}, read {got}"),
    )
}

fn write_timer(p: &mut Port, mode: u8, on: u16, off: u16) -> Result<(), String> {
    let payload = [
        mode,
        (on & 0xFF) as u8,
        (on >> 8) as u8,
        (off & 0xFF) as u8,
        (off >> 8) as u8,
    ];
    write_cmd(p, cmd::TIMER, &payload)?;
    std::thread::sleep(Duration::from_millis(300));
    let f = p.request(cmd::TIMER, &[], Duration::from_millis(800))?;
    let (gm, gon, goff) = proto::dec_timer(&f);
    ensure(
        gm == mode && gon == on && goff == off,
        format!("timer readback mismatch: wrote {mode}/{on}/{off}, read {gm}/{gon}/{goff}"),
    )
}

fn run_write_tests(p: &mut Port, baseline: &Snap) -> Result<(), String> {
    // 1) 输出开关 + 空载实时值
    set_output(p, true)?;
    let target_mv = baseline
        .slots
        .get(baseline.current_slot as usize)
        .map(|s| s.1)
        .unwrap_or(12_000);
    let threshold = target_mv.saturating_sub(500).max(300);
    let (mv, ma) = wait_live(
        p,
        Duration::from_secs(5),
        |mv, _| mv >= threshold,
        "output ON rise",
    )?;
    println!("TEST output ON: live {} mV / {} mA", mv, ma);
    set_output(p, false)?;
    let (mv, ma) = wait_live(
        p,
        Duration::from_secs(5),
        |mv, _| mv <= 200,
        "output OFF discharge",
    )?;
    println!("TEST output OFF: live {} mV / {} mA", mv, ma);

    // 2) 切档（输出关闭时）0 -> 1 -> 0
    write_cmd(p, cmd::OUT_ID, &[1])?;
    std::thread::sleep(Duration::from_millis(300));
    let cur = read_cur_slot(p)?;
    ensure(cur == 1, format!("select slot 1 failed: cur={cur}"))?;
    println!("TEST select slot -> 1");
    write_cmd(p, cmd::OUT_ID, &[0])?;
    std::thread::sleep(Duration::from_millis(300));
    let cur = read_cur_slot(p)?;
    ensure(cur == 0, format!("select slot 0 failed: cur={cur}"))?;
    println!("TEST select slot -> 0");

    // 3) 写非活动档位 4 再恢复
    let (_, bmv, bma) = baseline.slots[4];
    let (tmv, tma) = if bmv == 12_100 { (11_900, 2_950) } else { (12_100, 3_050) };
    write_slot(p, 4, tmv, tma)?;
    println!("TEST write slot 4 -> {tmv} mV / {tma} mA");
    write_slot(p, 4, bmv, bma)?;
    println!("TEST restore slot 4 -> {bmv} mV / {bma} mA");

    // 4) 亮度
    let b = baseline.brightness;
    let t = if b < 100 { b + 1 } else { b - 1 };
    write_flag(p, cmd::BRIGHTNESS, t, "brightness")?;
    println!("TEST brightness {b} -> {t}");
    write_flag(p, cmd::BRIGHTNESS, b, "brightness")?;

    // 5) OCP
    let b = baseline.ocp;
    let t = if b == 0 { 1 } else { 0 };
    write_flag(p, cmd::OCP_EN, t, "ocp")?;
    println!("TEST ocp {b} -> {t}");
    write_flag(p, cmd::OCP_EN, b, "ocp")?;

    // 6) 电流滤波窗口
    let b = baseline.filter_win;
    let t = if b == 50 { 60 } else { 50 };
    write_filter(p, t)?;
    println!("TEST filter win {b} -> {t}");
    write_filter(p, b)?;

    // 7) 过流放电
    let b = baseline.oc_discharge;
    let t = if b == 0 { 1 } else { 0 };
    write_flag(p, cmd::OC_DISCHARGE, t, "oc_discharge")?;
    println!("TEST oc_discharge {b} -> {t}");
    write_flag(p, cmd::OC_DISCHARGE, b, "oc_discharge")?;

    // 8) 输出补偿
    let b = baseline.comp_en;
    let t = if b == 0 { 1 } else { 0 };
    write_flag(p, cmd::COMP_EN, t, "comp_en")?;
    println!("TEST comp_en {b} -> {t}");
    write_flag(p, cmd::COMP_EN, b, "comp_en")?;

    // 9) 定时参数（保持 mode=0，不会触发序列）
    write_timer(p, 0, 5, 10)?;
    println!("TEST timer params -> mode 0 / on 5 / off 10");
    write_timer(p, baseline.timer_mode, baseline.timer_on, baseline.timer_off)?;
    println!(
        "TEST restore timer -> mode {} / on {} / off {}",
        baseline.timer_mode, baseline.timer_on, baseline.timer_off
    );
    Ok(())
}

fn restore_all(p: &mut Port, snap: &Snap) -> Result<(), String> {
    // 先确保输出关闭，再逐项恢复并回读。
    set_output(p, false)?;
    write_cmd(p, cmd::OUT_ID, &[snap.current_slot])?;
    std::thread::sleep(Duration::from_millis(300));
    let cur = read_cur_slot(p)?;
    ensure(
        cur == snap.current_slot,
        format!("restore slot id mismatch: wanted {}, read {cur}", snap.current_slot),
    )?;
    for (id, mv, ma) in &snap.slots {
        write_slot(p, *id, *mv, *ma)?;
    }
    write_flag(p, cmd::BRIGHTNESS, snap.brightness, "brightness")?;
    write_flag(p, cmd::OCP_EN, snap.ocp, "ocp")?;
    write_flag(p, cmd::OFFSET_EN, snap.offset, "offset")?;
    write_flag(p, cmd::OC_DISCHARGE, snap.oc_discharge, "oc_discharge")?;
    write_flag(p, cmd::AUTO_EN, snap.auto_en, "auto_en")?;
    write_filter(p, snap.filter_win)?;
    write_flag(p, cmd::COMP_EN, snap.comp_en, "comp_en")?;
    write_timer(p, snap.timer_mode, snap.timer_on, snap.timer_off)?;
    set_output(p, snap.out_en)?;
    Ok(())
}

fn write_tests(port: &str) -> Result<(), String> {
    let mut p = Port::open(port)?;
    let baseline = read_snap(&mut p)?;
    println!("BASELINE {:?}", baseline);
    ensure(
        !baseline.out_en,
        "output is currently ON; refusing write tests until output is safely OFF",
    )?;
    let test_res = run_write_tests(&mut p, &baseline);
    let restore_res = restore_all(&mut p, &baseline);
    let final_snap = read_snap(&mut p)?;
    println!("FINAL {:?}", final_snap);
    if let Err(e) = restore_res {
        return Err(format!("RESTORE FAILED: {e}"));
    }
    if final_snap != baseline {
        return Err(format!("FINAL STATE MISMATCH\nbaseline={baseline:?}\nfinal={final_snap:?}"));
    }
    if let Err(e) = test_res {
        return Err(format!("WRITE TEST FAILED: {e}"));
    }
    let (mv, ma) = proto::dec_display(&p.request(cmd::OUT_DISPLAY, &[], Duration::from_millis(800))?);
    println!("FINAL LIVE: {} mV / {} mA", mv, ma);
    println!("WRITE TESTS PASS; state restored to baseline");
    Ok(())
}

struct YmodemSerial {
    p: Box<dyn serialport::SerialPort>,
}

impl YmodemSerial {
    fn open(name: &str) -> Result<Self, String> {
        let p = serialport::new(name, 115_200)
            .data_bits(serialport::DataBits::Eight)
            .stop_bits(serialport::StopBits::One)
            .parity(serialport::Parity::None)
            .flow_control(serialport::FlowControl::None)
            .timeout(Duration::from_millis(10))
            .open()
            .map_err(|e| format!("open {name} for ymodem: {e}"))?;
        Ok(Self { p })
    }
}

impl ymodem::Link for YmodemSerial {
    fn write(&mut self, b: &[u8]) -> std::io::Result<()> {
        self.p.write_all(b)?;
        self.p.flush()
    }

    fn read(&mut self, t: Duration) -> std::io::Result<Vec<u8>> {
        self.p.set_timeout(t.max(Duration::from_millis(5)))?;
        let mut buf = [0u8; 512];
        match self.p.read(&mut buf) {
            Ok(0) => Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "port closed")),
            Ok(n) => Ok(buf[..n].to_vec()),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }
}

fn flash(port: &str, fpk_path: &str) -> Result<(), String> {
    let data = std::fs::read(fpk_path).map_err(|e| format!("read {fpk_path}: {e}"))?;
    let pkg = fpk::parse(data).map_err(|e| format!("fpk parse failed: {e:?}"))?;
    println!(
        "PACKAGE version={} user_string={} size={} bytes head={} pkg_crc={:08x}",
        pkg.version,
        pkg.user_string,
        pkg.data.len(),
        pkg.head_size,
        pkg.pkg_crc32
    );
    let mut p = Port::open(port)?;
    let who = proto::dec_text(&p.request(cmd::WHO_AM_I, &[], Duration::from_millis(800))?);
    let before = proto::dec_text(&p.request(cmd::SYS_VERSION, &[], Duration::from_millis(800))?);
    println!("BEFORE FLASH model={who:?} version={before:?}");
    let expected = updater::expected_user_string(&who)
        .ok_or_else(|| format!("unsupported device model: {who}"))?;
    if pkg.user_string != expected {
        return Err(format!(
            "model mismatch: package user_string={} expected={}",
            pkg.user_string, expected
        ));
    }
    let (vid, pid, sn) = updater::port_usb(port)
        .ok_or_else(|| format!("cannot read USB identity for {port}"))?;
    println!("USB identity: {vid:04x}:{pid:04x} serial={sn}");

    // 进 bootloader：41 A5 AA 0A
    write_cmd(&mut p, 0x41, &[0xA5, 0xAA])?;
    std::thread::sleep(Duration::from_millis(400));
    drop(p);
    println!("sent enter-bootloader, waiting for re-enumeration...");
    std::thread::sleep(Duration::from_millis(800));
    let boot_port = updater::wait_port(vid, pid, &sn, Duration::from_secs(25))
        .ok_or_else(|| "device did not re-enumerate after enter-bootloader".to_string())?;
    println!("bootloader enumerated at {boot_port}");

    let mut ys = YmodemSerial::open(&boot_port)?;
    let mut last_report = Instant::now();
    let res = ymodem::send(&mut ys, &pkg.data, "firmware.fpk", &mut |done, total| {
        if done == total || last_report.elapsed() >= Duration::from_millis(500) {
            last_report = Instant::now();
            println!("YMODEM progress {done}/{total} frames");
        }
    });
    drop(ys);
    if let Err(e) = res {
        return Err(format!("ymodem failed: {e}"));
    }
    println!("YMODEM transfer complete; waiting for application and verifying version...");
    let mut last_err = String::new();
    for attempt in 0..8 {
        let candidate = if attempt == 0 {
            Some(boot_port.clone())
        } else {
            updater::wait_port(vid, pid, &sn, Duration::from_secs(8))
        };
        let Some(name) = candidate else {
            last_err = "port not re-enumerated".to_string();
            continue;
        };
        match Port::open(&name) {
            Ok(mut vp) => match vp.request(cmd::SYS_VERSION, &[], Duration::from_millis(800)) {
                Ok(f) => {
                    let ver = proto::dec_text(&f);
                    let who2 = vp
                        .request(cmd::WHO_AM_I, &[], Duration::from_millis(800))
                        .map(|f| proto::dec_text(&f))
                        .unwrap_or_default();
                    println!("AFTER FLASH attempt {attempt}: port={name} model={who2:?} version={ver:?}");
                    if ver == pkg.version {
                        println!("FLASH VERIFY OK: version {ver} matches package");
                        return Ok(());
                    }
                    last_err = format!("version mismatch: {ver} != {}", pkg.version);
                }
                Err(e) => last_err = e,
            },
            Err(e) => last_err = e,
        }
        std::thread::sleep(Duration::from_millis(800));
    }
    Err(format!("flash verify failed: {last_err}"))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let result = match args.get(1).map(String::as_str) {
        Some("info") => info(args.get(2).map(String::as_str).unwrap_or("COM10")),
        Some("monitor") => monitor(
            args.get(2).map(String::as_str).unwrap_or("COM10"),
            args.get(3).and_then(|s| s.parse().ok()).unwrap_or(200),
            args.get(4).and_then(|s| s.parse().ok()).unwrap_or(10),
        ),
        Some("write-tests") => write_tests(args.get(2).map(String::as_str).unwrap_or("COM10")),
        Some("flash") => match args.get(3) {
            Some(path) => flash(args.get(2).map(String::as_str).unwrap_or("COM10"), path),
            None => Err("missing fpk path".to_string()),
        },
        _ => Err("usage: info [COM] | monitor [COM] [interval_ms] [count] | write-tests [COM] | flash [COM] <fpk>".to_string()),
    };
    if let Err(e) = result {
        eprintln!("ERROR: {e}");
        std::process::exit(1);
    }
}
