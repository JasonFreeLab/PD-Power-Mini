//! YMODEM-1K 发送端（CRC16-XMODEM）。
//!
//! 对齐官方 `WeActStudio_Upgrade_Tool`（Qt 版 ymodem.cpp）的行为：
//! 帧 0 是"文件名 + 大小"，不等 `'C'` 直接发；之后每帧 STX(1024)；
//! 末帧用 0xFF 补齐；EOT 发两次（第一次 NAK、第二次 ACK），最后再发一个
//! 空的 SOH#0 收尾。

use std::time::{Duration, Instant};

pub const SOH: u8 = 0x01;
pub const STX: u8 = 0x02;
pub const EOT: u8 = 0x04;
pub const ACK: u8 = 0x06;
pub const NAK: u8 = 0x15;
pub const CAN: u8 = 0x18;
pub const C: u8 = 0x43;
pub const FILL: u8 = 0xFF;

const RETRY: usize = 5;
const STEP_TIMEOUT: Duration = Duration::from_secs(6);
const PHASE_TIMEOUT: Duration = Duration::from_secs(15);

/// CRC16-XMODEM：poly 0x1021，init 0，不反射。
pub fn crc16(data: &[u8]) -> u16 {
    let mut c: u16 = 0;
    for &b in data {
        c ^= (b as u16) << 8;
        for _ in 0..8 {
            c = if c & 0x8000 != 0 {
                (c << 1) ^ 0x1021
            } else {
                c << 1
            };
        }
    }
    c
}

/// 一帧：头 3 字节 + 数据 + CRC16(2)。**CRC 只覆盖数据段**。
pub fn frame(header: u8, num: u8, data: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(3 + data.len() + 2);
    f.push(header);
    f.push(num);
    f.push(!num);
    f.extend_from_slice(data);
    let c = crc16(data);
    f.push((c >> 8) as u8);
    f.push((c & 0xFF) as u8);
    f
}

/// 帧 0 的 128 字节信息块：文件名字符串 + NUL + 十进制大小。
pub fn info_block(name: &str, size: usize) -> [u8; 128] {
    let mut b = [0u8; 128];
    let keep: String = name
        .chars()
        .map(|c| if (' '..='~').contains(&c) { c } else { '_' })
        .collect();
    let size_str = size.to_string();
    let max_name = 128usize.saturating_sub(size_str.len() + 2);
    let nm: String = keep.chars().take(max_name).collect();
    let nb = nm.as_bytes();
    b[..nb.len()].copy_from_slice(nb);
    let off = nb.len() + 1;
    let sb = size_str.as_bytes();
    b[off..off + sb.len()].copy_from_slice(sb);
    b
}

/// 升级用的底层链路：写字节、按超时读字节。
pub trait Link {
    fn write(&mut self, b: &[u8]) -> std::io::Result<()>;
    /// 读一批字节；超时返回空（不报错）。
    fn read(&mut self, timeout: Duration) -> std::io::Result<Vec<u8>>;
}

/// 等一个控制字节（忽略其它字节，含周期性到来的 `'C'`）。
fn wait_ctrl<L: Link>(l: &mut L, want: &[u8], timeout: Duration) -> Option<u8> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        let slice = left.min(Duration::from_millis(200));
        match l.read(slice) {
            Ok(bytes) => {
                for b in bytes {
                    if b == CAN {
                        return Some(CAN);
                    }
                    if want.contains(&b) {
                        return Some(b);
                    }
                }
            }
            Err(_) => {}
        }
    }
    None
}

/// 发送整包数据（`data` 是完整 .fpk 文件内容）。
///
/// `prog(已发, 总数)` 用于进度回调（按帧计）。
pub fn send<L: Link>(
    l: &mut L,
    data: &[u8],
    name: &str,
    prog: &mut dyn FnMut(usize, usize),
) -> Result<(), String> {
    // ---- 帧 0：文件信息 ----
    let info = info_block(name, data.len());
    let f0 = frame(SOH, 0, &info);
    let mut acked = false;
    for _ in 0..RETRY {
        l.write(&f0).map_err(|e| e.to_string())?;
        match wait_ctrl(l, &[ACK], STEP_TIMEOUT) {
            Some(ACK) => {
                acked = true;
                break;
            }
            Some(CAN) => return Err("cancelled-by-device".into()),
            _ => continue,
        }
    }
    if !acked {
        return Err("no-ack-info".into());
    }
    // 设备此刻在准备新一轮握手；收到 'C' 或直接超时都继续
    let _ = wait_ctrl(l, &[C], PHASE_TIMEOUT);

    // ---- 数据帧 ----
    let n = (data.len() + 1023) / 1024;
    for i in 0..n {
        let start = i * 1024;
        let end = (start + 1024).min(data.len());
        let mut buf = data[start..end].to_vec();
        buf.resize(1024, FILL);
        let num = (i + 1) as u8;
        let f = frame(STX, num, &buf);
        let mut ok = false;
        for _ in 0..RETRY {
            l.write(&f).map_err(|e| e.to_string())?;
            match wait_ctrl(l, &[ACK, NAK], STEP_TIMEOUT) {
                Some(ACK) => {
                    ok = true;
                    break;
                }
                Some(NAK) => continue,
                _ => continue,
            }
        }
        if !ok {
            return Err(format!("packet-{}-failed", num));
        }
        prog(i + 1, n);
    }

    // ---- EOT 两次 ----
    l.write(&[EOT]).map_err(|e| e.to_string())?;
    let _ = wait_ctrl(l, &[NAK, ACK], STEP_TIMEOUT);
    l.write(&[EOT]).map_err(|e| e.to_string())?;
    if wait_ctrl(l, &[ACK], PHASE_TIMEOUT) != Some(ACK) {
        return Err("no-ack-eot".into());
    }

    // ---- 收尾空包 ----
    let _ = wait_ctrl(l, &[C], PHASE_TIMEOUT);
    l.write(&frame(SOH, 0, &[0u8; 128]))
        .map_err(|e| e.to_string())?;
    if wait_ctrl(l, &[ACK], PHASE_TIMEOUT) != Some(ACK) {
        return Err("no-ack-fin".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[test]
    fn crc16_known_value() {
        assert_eq!(crc16(b"123456789"), 0x31C3);
    }

    #[test]
    fn frame_layout() {
        let data = vec![0x5Au8; 16];
        let f = frame(STX, 3, &data);
        assert_eq!(f.len(), 3 + 16 + 2);
        assert_eq!(f[0], STX);
        assert_eq!(f[1], 3);
        assert_eq!(f[2], !3u8);
        let c = crc16(&data);
        assert_eq!(f[f.len() - 2], (c >> 8) as u8);
        assert_eq!(f[f.len() - 1], (c & 0xFF) as u8);
    }

    #[test]
    fn info_block_has_name_and_size() {
        let b = info_block("fw.fpk", 12345);
        let end = b.iter().position(|&c| c == 0).unwrap();
        assert_eq!(&b[..end], b"fw.fpk");
        let size = std::str::from_utf8(&b[end + 1..]).unwrap();
        assert_eq!(&size[..5], "12345");
    }

    /// 会按脚本回 ACK/NAK 的假链路，同时记录收到的帧。
    struct MockLink {
        replies: VecDeque<Vec<u8>>,
        pub written: Vec<Vec<u8>>,
    }
    impl MockLink {
        fn new(replies: Vec<Vec<u8>>) -> Self {
            Self {
                replies: replies.into_iter().collect(),
                written: Vec::new(),
            }
        }
    }
    impl Link for MockLink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<()> {
            self.written.push(b.to_vec());
            Ok(())
        }
        fn read(&mut self, _t: Duration) -> std::io::Result<Vec<u8>> {
            Ok(self.replies.pop_front().unwrap_or_default())
        }
    }

    #[test]
    fn send_small_package() {
        let data = vec![0x11u8; 100];
        // info ACK, 'C', 数据帧 ACK, EOT1 NAK, EOT2 ACK, 'C', 收尾 ACK
        let mut r = vec![vec![ACK], vec![C], vec![ACK], vec![NAK], vec![ACK], vec![C], vec![ACK]];
        let mut l = MockLink::new(std::mem::take(&mut r));
        let mut last = (0usize, 0usize);
        send(&mut l, &data, "x.fpk", &mut |a, b| last = (a, b)).expect("send ok");
        assert_eq!(last, (1, 1));
        // 帧 0 + 1 数据帧 + EOT + EOT + 收尾空包
        assert_eq!(l.written.len(), 5);
        assert_eq!(l.written[0][0], SOH);
        assert_eq!(l.written[1][0], STX);
        assert_eq!(l.written[1].len(), 3 + 1024 + 2);
        // 末包补 0xFF
        assert_eq!(l.written[1][3 + 100], FILL);
        assert_eq!(l.written[2], vec![EOT]);
        assert_eq!(l.written[4][0], SOH);
        assert_eq!(l.written[4].len(), 3 + 128 + 2);
    }

    #[test]
    fn retries_on_nak() {
        let data = vec![0x22u8; 10];
        // info ACK, 'C', 第一包 NAK, 重发 ACK, EOT1 NAK, EOT2 ACK, 'C', 收尾 ACK
        let r = vec![
            vec![ACK],
            vec![C],
            vec![NAK],
            vec![ACK],
            vec![NAK],
            vec![ACK],
            vec![C],
            vec![ACK],
        ];
        let mut l = MockLink::new(r);
        send(&mut l, &data, "x.fpk", &mut |_, _| {}).expect("send ok with retry");
        // 数据帧发了两次
        let stx: Vec<_> = l.written.iter().filter(|f| f[0] == STX).collect();
        assert_eq!(stx.len(), 2);
    }

    #[test]
    fn sends_multiple_packets() {
        // 2500 字节 = 3 个 STX 包
        let data = vec![0x33u8; 2500];
        let r = vec![vec![ACK], vec![C], vec![ACK], vec![ACK], vec![ACK], vec![NAK], vec![ACK], vec![C], vec![ACK]];
        let mut l = MockLink::new(r);
        let mut last = (0usize, 0usize);
        send(&mut l, &data, "m.fpk", &mut |a, b| last = (a, b)).expect("multi ok");
        assert_eq!(last, (3, 3));
        let stx: Vec<_> = l.written.iter().filter(|f| f[0] == STX).collect();
        assert_eq!(stx.len(), 3);
        // 末包按 0xFF 补齐
        assert_eq!(stx[2][3 + (2500 - 2048)], FILL);
    }

    #[test]
    fn aborts_on_can() {
        let data = vec![0x44u8; 8];
        let r = vec![vec![ACK], vec![C], vec![CAN]];
        let mut l = MockLink::new(r);
        let e = send(&mut l, &data, "c.fpk", &mut |_, _| {}).unwrap_err();
        assert!(e.contains("cancel") || e.contains("packet"), "got {e}");
    }

    #[test]
    fn fails_when_no_ack() {
        let data = vec![0x55u8; 8];
        // 帧 0 永远等不到 ACK
        let mut l = MockLink::new(Vec::new());
        let e = send(&mut l, &data, "t.fpk", &mut |_, _| {}).unwrap_err();
        assert_eq!(e, "no-ack-info");
    }
}
