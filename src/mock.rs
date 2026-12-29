//! 模拟设备：没有硬件时也能把整条链路（连接握手、轮询、写入回读）跑通。

use std::collections::VecDeque;

use crate::link::{ReadOut, Transport};
use crate::proto::{self, cmd};

pub struct MockDevice {
    out: VecDeque<u8>,
    who: String,
    version: String,
    serial: String,
    slots: Vec<(u16, u16)>,
    cur: u8,
    out_en: bool,
    out_state: u8,
    timer_mode: u8,
    timer_on: u16,
    timer_off: u16,
    timer_run: bool,
    input_state: u8,
    input_mv: u16,
    pd_tenth: u16,
    ocp: u8,
    offset: u8,
    bright: u8,
    lcd: u8,
    oc_dis: u8,
    auto_en: u8,
    comp_en: u8,
    filter: u16,
    tick: u32,
}

impl Default for MockDevice {
    fn default() -> Self {
        Self::new()
    }
}

impl MockDevice {
    pub fn new() -> Self {
        Self {
            out: VecDeque::new(),
            who: "WeAct Studio PD Power Mini V1.1 BUCK".to_string(),
            version: "V1.0.2.0_42407c72".to_string(),
            serial: "PDPM-MOCK-0001".to_string(),
            slots: vec![(12_000, 1_500), (9_000, 2_000), (5_000, 3_000), (15_000, 1_500), (20_000, 1_000)],
            cur: 0,
            out_en: true,
            out_state: 0,
            timer_mode: 0,
            timer_on: 10,
            timer_off: 10,
            timer_run: false,
            input_state: 5,
            input_mv: 20_000,
            pd_tenth: 200,
            ocp: 1,
            offset: 0,
            bright: 80,
            lcd: 1,
            oc_dis: 0,
            auto_en: 1,
            comp_en: 0,
            filter: 50,
            tick: 0,
        }
    }

    fn live(&mut self) -> (u16, u16) {
        self.tick = self.tick.wrapping_add(1);
        let t = self.tick as f64 * 0.35;
        let (mv, ma) = self.slots[self.cur as usize];
        if !self.out_en {
            return (0, 0);
        }
        let load = 0.55 + 0.28 * (t * 0.9).sin() + 0.06 * (t * 7.0).sin();
        let i = (ma as f64 * load) as u16;
        let v = mv.saturating_sub((i as u32 * 18 / 1000) as u16);
        self.out_state = if i as u32 >= ma as u32 * 98 / 100 { 1 } else { 0 };
        (v, i)
    }

    fn push_frame(&mut self, head: u8, payload: &[u8]) {
        self.out.push_back(head);
        self.out.extend(payload.iter().copied());
        self.out.push_back(proto::FRAME_END);
    }

    fn push_text(&mut self, head: u8, s: &str) {
        self.out.push_back(head);
        self.out.extend(s.bytes());
        self.out.push_back(proto::FRAME_END);
    }

    fn on_write(&mut self, frame: &[u8]) {
        if frame.len() < 2 {
            return;
        }
        let head = frame[0];
        let body = &frame[1..frame.len() - 1];
        match head {
            cmd::OUT_EN => {
                if let Some(&v) = body.first() {
                    if self.timer_mode == 1 {
                        self.timer_run = v != 0;
                        self.out_en = self.timer_run;
                    } else {
                        self.out_en = v != 0;
                    }
                }
            }
            cmd::OUT_ID => {
                if let Some(&id) = body.first() {
                    if (id as usize) < self.slots.len() {
                        self.cur = id;
                    }
                }
            }
            cmd::OUT_DATA => {
                if body.len() >= 5 {
                    let id = body[0] as usize;
                    let mv = body[1] as u16 | ((body[2] as u16) << 8);
                    let ma = body[3] as u16 | ((body[4] as u16) << 8);
                    if id < self.slots.len() {
                        self.slots[id] = (mv, ma);
                    }
                }
            }
            cmd::OCP_EN
            | cmd::OFFSET_EN
            | cmd::BRIGHTNESS
            | cmd::OC_DISCHARGE
            | cmd::AUTO_EN
            | cmd::COMP_EN
            | cmd::FILTER_WIN => {
                if let Some(&v) = body.first() {
                    match head {
                        cmd::OCP_EN => self.ocp = v,
                        cmd::OFFSET_EN => self.offset = v,
                        cmd::BRIGHTNESS => self.bright = v,
                        cmd::OC_DISCHARGE => self.oc_dis = v,
                        cmd::AUTO_EN => self.auto_en = v,
                        cmd::COMP_EN => self.comp_en = v,
                        _ => self.filter = v as u16,
                    }
                }
            }
            cmd::PD_VOLTAGE => {
                if body.len() >= 2 {
                    self.pd_tenth = body[0] as u16 | ((body[1] as u16) << 8);
                }
            }
            cmd::TIMER => {
                if body.len() >= 5 {
                    self.timer_mode = body[0];
                    self.timer_on = body[1] as u16 | ((body[2] as u16) << 8);
                    self.timer_off = body[3] as u16 | ((body[4] as u16) << 8);
                    self.timer_run = false;
                    self.out_en = false;
                }
            }
            cmd::SYS_FACTORY_RESET => {
                let fresh = MockDevice::new();
                let out = std::mem::take(&mut self.out);
                *self = fresh;
                self.out = out;
            }
            _ => {}
        }
    }

    fn on_read(&mut self, head: u8, body: &[u8]) {
        match head {
            0x81 => {
                let s = self.who.clone();
                self.push_text(0x81, &s);
            }
            0xC2 => {
                let s = self.version.clone();
                self.push_text(0xC2, &s);
            }
            0xC3 => {
                let s = self.serial.clone();
                self.push_text(0xC3, &s);
            }
            0x82 => {
                let mut bits = 0u8;
                if self.out_en {
                    bits |= 1;
                }
                bits |= (self.out_state & 0x03) << 1;
                if self.timer_run {
                    bits |= 0x08;
                }
                self.push_frame(0x82, &[bits]);
            }
            0x83 => self.push_frame(0x83, &[self.cur]),
            0x84 => {
                let id = body.first().copied().unwrap_or(0) as usize;
                let (mv, ma) = self.slots.get(id).copied().unwrap_or((0, 0));
                let mut p = Vec::with_capacity(5);
                p.push(id as u8);
                p.extend_from_slice(&mv.to_le_bytes());
                p.extend_from_slice(&ma.to_le_bytes());
                self.push_frame(0x84, &p);
            }
            0x85 => {
                let (mv, ma) = self.live();
                let mut p = Vec::with_capacity(4);
                p.extend_from_slice(&mv.to_le_bytes());
                p.extend_from_slice(&ma.to_le_bytes());
                self.push_frame(0x85, &p);
            }
            0x86 => self.push_frame(0x86, &[self.ocp]),
            0x87 => self.push_frame(0x87, &[self.offset]),
            0x88 => self.push_frame(0x88, &[self.bright]),
            0x8A => {
                let mut p = Vec::with_capacity(5);
                p.push(self.input_state);
                p.extend_from_slice(&self.input_mv.to_le_bytes());
                p.extend_from_slice(&self.pd_tenth.to_le_bytes());
                self.push_frame(0x8A, &p);
            }
            0x8B => self.push_frame(0x8B, &[self.oc_dis]),
            0x8C => self.push_frame(0x8C, &[self.auto_en]),
            0x8D => self.push_frame(0x8D, &[self.filter as u8]),
            0x8E => self.push_frame(0x8E, &[self.comp_en]),
            0x8F => {
                let mut p = Vec::with_capacity(5);
                p.push(self.timer_mode);
                p.extend_from_slice(&self.timer_on.to_le_bytes());
                p.extend_from_slice(&self.timer_off.to_le_bytes());
                self.push_frame(0x8F, &p);
            }
            0xC6 => self.push_frame(0xC6, &[self.lcd]),
            0xC7 => {
                let p = vec![0u8; 64];
                self.push_frame(0xC7, &p);
            }
            _ => {}
        }
    }
}

impl Transport for MockDevice {
    fn write_all(&mut self, buf: &[u8]) -> std::io::Result<()> {
        let mut start = 0usize;
        for (i, &b) in buf.iter().enumerate() {
            if b == proto::FRAME_END {
                let frame = &buf[start..=i];
                start = i + 1;
                if frame.len() < 2 {
                    continue;
                }
                let head = frame[0];
                if head & proto::READ != 0 {
                    let body = &frame[1..frame.len() - 1];
                    self.on_read(head, body);
                } else {
                    self.on_write(frame);
                }
            }
        }
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8]) -> ReadOut {
        if self.out.is_empty() {
            return ReadOut::Timeout;
        }
        let n = buf.len().min(self.out.len());
        for slot in buf.iter_mut().take(n) {
            *slot = self.out.pop_front().unwrap_or(0);
        }
        ReadOut::Data(n)
    }

    fn close(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_reading_does_not_overflow_u16() {
        let mut dev = MockDevice::new();
        for _ in 0..500 {
            let (v, i) = dev.live();
            assert!(v > 0);
            assert!(i > 0);
        }
    }
}
