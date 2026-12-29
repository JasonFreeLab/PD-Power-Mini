//! 固件串口协议：帧切分、编解码、数值边界。
//!
//! 帧格式：主机 `[头][数据…][0x0A]`，设备 `[头|0x80][数据…][0x0A]`。
//! `0x0A` 是唯一分帧标志；定长帧的**最后一个字节**必须是 `0x0A`，净荷里出现 `0x0A` 合法
//! （例：5130 mV = 0x140A），所以不能"在帧里找 0x0A"。

pub const READ: u8 = 0x80;
pub const FRAME_END: u8 = 0x0A;
pub const MAX_STR_FRAME: usize = 64;

pub mod cmd {
    pub const WHO_AM_I: u8 = 0x01;
    pub const OUT_EN: u8 = 0x02;
    pub const OUT_ID: u8 = 0x03;
    pub const OUT_DATA: u8 = 0x04;
    pub const OUT_DISPLAY: u8 = 0x05;
    pub const OCP_EN: u8 = 0x06;
    pub const OFFSET_EN: u8 = 0x07;
    pub const BRIGHTNESS: u8 = 0x08;
    /// 读 = 输入电源状态（0x8A）；写 = 请求 PD 目标电压。
    pub const INPUT_STATE: u8 = 0x0A;
    pub const PD_VOLTAGE: u8 = 0x0A;
    pub const OC_DISCHARGE: u8 = 0x0B;
    pub const AUTO_EN: u8 = 0x0C;
    pub const FILTER_WIN: u8 = 0x0D;
    pub const COMP_EN: u8 = 0x0E;
    pub const TIMER: u8 = 0x0F;
    pub const SYS_RESET: u8 = 0x40;
    pub const SYS_VERSION: u8 = 0x42;
    pub const SYS_SERIAL: u8 = 0x43;
    pub const SYS_SAVE: u8 = 0x44;
    pub const SYS_FACTORY_RESET: u8 = 0x45;
    pub const LCD_TYPE: u8 = 0x46;
}

pub const SLOT_N: usize = 5;
pub const SLOT_MIN_V: u16 = 500;
pub const SLOT_MAX_V: u16 = 20_000;
pub const SLOT_MAX_V_V11: u16 = 24_000;
pub const SLOT_MIN_I: u16 = 5;
pub const SLOT_MAX_I: u16 = 3_100;
pub const MAX_V_DELTA: i32 = 2_000;
pub const MAX_V_DELTA_LOW: i32 = 1_000;
pub const LOW_INPUT_V: u16 = 6_500;
pub const PD_MIN_TENTH: u16 = 80;
pub const PD_MAX_TENTH: u16 = 240;
pub const PD_MAX_TENTH_V11: u16 = 280;
pub const FILTER_MIN: u16 = 1;
pub const FILTER_MAX: u16 = 200;
pub const TIMER_TIME_MAX: u16 = 59_999;

/// `Some(0)` = 变长字符串帧，`None` = 不认识的头。
pub fn fixed_len(head: u8) -> Option<usize> {
    Some(match head {
        0x81 | 0xC2 | 0xC3 => 0,
        0x82 | 0x83 | 0x86 | 0x87 | 0x88 | 0x8B | 0x8C | 0x8D | 0x8E | 0xC6 => 3,
        0x84 | 0x8A | 0x8F => 7,
        0x85 => 6,
        0xC7 => 66,
        _ => return None,
    })
}

#[derive(Default)]
pub struct Parser {
    buf: Vec<u8>,
}

impl Parser {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn clear(&mut self) {
        self.buf.clear();
    }

    pub fn feed(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// 取出下一整帧；不够一帧返回 `None`。错位时丢 1 字节重同步。
    pub fn next_frame(&mut self) -> Option<Vec<u8>> {
        let mut guard = 0;
        loop {
            guard += 1;
            if guard > 4096 || self.buf.is_empty() {
                return None;
            }
            let head = self.buf[0];
            let len = match fixed_len(head) {
                None => {
                    self.buf.remove(0);
                    continue;
                }
                Some(0) => {
                    let limit = self.buf.len().min(MAX_STR_FRAME);
                    let mut found = None;
                    for i in 1..limit {
                        if self.buf[i] == FRAME_END {
                            found = Some(i + 1);
                            break;
                        }
                    }
                    match found {
                        Some(n) => n,
                        None => {
                            if self.buf.len() >= MAX_STR_FRAME {
                                self.buf.remove(0);
                                continue;
                            }
                            return None;
                        }
                    }
                }
                Some(n) => n,
            };
            if self.buf.len() < len {
                return None;
            }
            if self.buf[len - 1] != FRAME_END {
                self.buf.remove(0);
                continue;
            }
            return Some(self.buf.drain(..len).collect());
        }
    }
}

pub fn frame(head: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(payload.len() + 2);
    v.push(head);
    v.extend_from_slice(payload);
    v.push(FRAME_END);
    v
}

fn u16_at(f: &[u8], o: usize) -> u16 {
    let lo = f.get(o).copied().unwrap_or(0) as u16;
    let hi = f.get(o + 1).copied().unwrap_or(0) as u16;
    lo | (hi << 8)
}

fn u8_at(f: &[u8], o: usize) -> u8 {
    f.get(o).copied().unwrap_or(0)
}

/// 0x82：返回 (输出使能, 输出状态 0 正常/1 CC/2 OC, 定时序列运行)
pub fn dec_out_state(f: &[u8]) -> (Option<bool>, u8, bool) {
    let x = u8_at(f, 1) & 0x0F;
    (Some(x & 1 != 0), (x >> 1) & 0x03, x & 0x08 != 0)
}

/// 0x84：(id, mV, mA)
pub fn dec_out_data(f: &[u8]) -> (u8, u16, u16) {
    (u8_at(f, 1), u16_at(f, 2), u16_at(f, 4))
}

/// 0x85：(mV, mA)
pub fn dec_display(f: &[u8]) -> (u16, u16) {
    (u16_at(f, 1), u16_at(f, 3))
}

/// 0x8A：(状态, 输入 mV, PD 目标 0.1V)
pub fn dec_input(f: &[u8]) -> (u8, u16, u16) {
    (u8_at(f, 1), u16_at(f, 2), u16_at(f, 4))
}

/// 0x8F：(模式, 开启秒, 关闭秒)
pub fn dec_timer(f: &[u8]) -> (u8, u16, u16) {
    (u8_at(f, 1), u16_at(f, 2), u16_at(f, 4))
}

pub fn dec_byte(f: &[u8]) -> u8 {
    u8_at(f, 1)
}

pub fn dec_text(f: &[u8]) -> String {
    let mut s = String::new();
    for &b in f.iter().skip(1) {
        if b == FRAME_END {
            break;
        }
        if (32..127).contains(&b) {
            s.push(b as char);
        }
    }
    s.trim().to_string()
}

pub fn hex(a: &[u8]) -> String {
    a.iter().map(|b| format!("{:02x}", b)).collect::<Vec<_>>().join(" ")
}

pub fn ascii(a: &[u8]) -> String {
    a.iter()
        .map(|&b| if (32..127).contains(&b) { b as char } else { '.' })
        .collect()
}

/// 型号串校验：`WeAct Studio PD Power Mini V1[.1] BUCK` → `Some(是否 V1.1)`
pub fn model_v11(who: &str) -> Option<bool> {
    let s = who.trim();
    let rest = s.strip_prefix("WeAct Studio PD Power Mini V1")?;
    let rest = rest.trim();
    let rest = rest.strip_suffix("BUCK")?;
    match rest.trim() {
        "" => Some(false),
        ".1" => Some(true),
        _ => None,
    }
}

/// 0x0B–0x0F 这批设置项的版本门槛：V1 ≥ 1.0.3.0，V1.1 ≥ 1.0.2.0。
pub fn new_settings_ok(v11: bool, version: &str) -> bool {
    let s = version.trim();
    let rest = match s.strip_prefix('V') {
        Some(r) => r,
        None => return false,
    };
    let core = rest.split('_').next().unwrap_or(rest);
    let mut v = [0u32; 4];
    let mut n = 0;
    for part in core.split('.') {
        if n >= 4 {
            break;
        }
        match part.parse::<u32>() {
            Ok(x) => {
                v[n] = x;
                n += 1;
            }
            Err(_) => return false,
        }
    }
    if n < 4 || v[0] == 255 {
        return false;
    }
    let need = if v11 { [1, 0, 2, 0] } else { [1, 0, 3, 0] };
    for i in 0..4 {
        if v[i] != need[i] {
            return v[i] > need[i];
        }
    }
    true
}

/// 当前输入下允许的输出电压上限（mV），照固件 `_gui_get_max_output_voltage`。
pub fn slot_ceil_mv(v11: bool, in_mv: u16) -> u16 {
    let cap = if v11 { SLOT_MAX_V_V11 } else { SLOT_MAX_V } as i32;
    if in_mv == 0 {
        return cap as u16;
    }
    let rounded = ((in_mv as f64 / 1000.0).round() as i32) * 1000;
    let delta = if in_mv > LOW_INPUT_V { MAX_V_DELTA } else { MAX_V_DELTA_LOW };
    (rounded - delta).clamp(SLOT_MIN_V as i32, cap) as u16
}

pub fn pd_max_tenth(v11: bool) -> u16 {
    if v11 {
        PD_MAX_TENTH_V11
    } else {
        PD_MAX_TENTH
    }
}

pub fn fmt_v(mv: u16) -> String {
    format!("{:.3}", mv as f64 / 1000.0)
}
pub fn fmt_a(ma: u16) -> String {
    format!("{:.3}", ma as f64 / 1000.0)
}
pub fn fmt_w(mw: f64) -> String {
    format!("{:.3}", mw / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parser_fixed_frame() {
        let mut p = Parser::new();
        p.feed(&[0x82, 0x01, 0x0A]);
        let f = p.next_frame().unwrap();
        assert_eq!(f, vec![0x82, 0x01, 0x0A]);
        assert!(p.next_frame().is_none());
    }

    #[test]
    fn parser_payload_contains_lf() {
        // 0x84 id=0 mv=5130 (0x140A) ma=1000
        let mut p = Parser::new();
        p.feed(&[0x84, 0x00, 0x0A, 0x14, 0xE8, 0x03, 0x0A]);
        let f = p.next_frame().unwrap();
        assert_eq!(f, vec![0x84, 0x00, 0x0A, 0x14, 0xE8, 0x03, 0x0A]);
        assert_eq!(dec_out_data(&f), (0, 5130, 1000));
    }

    #[test]
    fn parser_resync_on_garbage() {
        let mut p = Parser::new();
        p.feed(&[0x00, 0xFF, 0x82, 0x01, 0x0A]);
        let f = p.next_frame().unwrap();
        assert_eq!(f[0], 0x82);
    }

    #[test]
    fn parser_string_frame() {
        let mut p = Parser::new();
        p.feed(b"\x81WeAct Studio PD Power Mini V1 BUCK\n");
        let f = p.next_frame().unwrap();
        assert_eq!(dec_text(&f), "WeAct Studio PD Power Mini V1 BUCK");
    }

    #[test]
    fn parser_partial() {
        let mut p = Parser::new();
        p.feed(&[0x84, 0x00, 0x0A]);
        assert!(p.next_frame().is_none());
        p.feed(&[0x14, 0xE8, 0x03, 0x0A]);
        assert!(p.next_frame().is_some());
    }

    #[test]
    fn model_matches() {
        assert_eq!(model_v11("WeAct Studio PD Power Mini V1 BUCK"), Some(false));
        assert_eq!(model_v11("WeAct Studio PD Power Mini V1.1 BUCK"), Some(true));
        assert_eq!(model_v11("WeAct Studio PD Trigger Monitor"), None);
    }

    #[test]
    fn version_gate() {
        assert!(!new_settings_ok(false, "V1.0.2.9_42407c72"));
        assert!(new_settings_ok(false, "V1.0.3.0_42407c72"));
        assert!(new_settings_ok(false, "V1.1.0.0_x"));
        assert!(!new_settings_ok(true, "V1.0.1.9_x"));
        assert!(new_settings_ok(true, "V1.0.2.0_x"));
        assert!(!new_settings_ok(false, "\u{ff}..."));
    }

    #[test]
    fn ceil_matches_firmware() {
        assert_eq!(slot_ceil_mv(false, 5000), 4000);
        assert_eq!(slot_ceil_mv(false, 6500), 6000); // 6.5→7 V 取整，减 1 V
        assert_eq!(slot_ceil_mv(false, 6600), 5000); // 7−2
        assert_eq!(slot_ceil_mv(false, 12_000), 10_000);
        assert_eq!(slot_ceil_mv(false, 20_000), 18_000);
        assert_eq!(slot_ceil_mv(false, 24_000), 20_000); // 夹机型上限
        assert_eq!(slot_ceil_mv(true, 30_000), 24_000);
        assert_eq!(slot_ceil_mv(false, 0), 20_000);
    }

    #[test]
    fn read_frame_has_or_bit() {
        assert_eq!(frame(cmd::OUT_EN | READ, &[1]), vec![0x82, 0x01, 0x0A]);
        assert_eq!(frame(cmd::OUT_DATA, &[2]), vec![0x04, 0x02, 0x0A]);
        assert_eq!(frame(cmd::OUT_DATA | READ, &[2]), vec![0x84, 0x02, 0x0A]);
    }
}
