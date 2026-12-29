//! `.fpk` 固件包解析与校验。
//!
//! 与网页版 FirmwareUpdater 的 `parseFpk` 逐项对齐：包头 96 字节（小端），
//! 实际头长度 = 文件长度 − pkgSize，必须是 96/128/256/512/1024/2048 之一。

/// 包头结构体长度。
pub const HEAD_STRUCT: usize = 96;
const HEAD_SIZES: [usize; 6] = [96, 128, 256, 512, 1024, 2048];
/// 设计文档 6.3 的安全门：固件文件与 raw_size 都不得超过 512 KB。
const MAX_FPK_SIZE: usize = 512 * 1024;

/// CRC32（IEEE 802.3，与 zlib / STM32 硬件 CRC 的反射算法一致）。
pub fn crc32(data: &[u8]) -> u32 {
    let mut c: u32 = 0xFFFF_FFFF;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xEDB8_8320
            } else {
                c >> 1
            };
        }
    }
    c ^ 0xFFFF_FFFF
}

fn u32le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

/// 版本串：`V1.0.3.0_57ac5249`（前 4 字节是版本号，后 4 字节是 pkg_crc32）。
pub fn version_str(b: &[u8], off: usize) -> String {
    format!(
        "V{}.{}.{}.{}_{:08x}",
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
        u32le(b, off + 4)
    )
}

#[derive(Debug, Clone)]
pub struct Fpk {
    pub version: String,
    pub old_version: String,
    pub user_string: String,
    pub part_name: String,
    pub raw_size: u32,
    pub pkg_size: u32,
    pub pkg_crc32: u32,
    pub head_size: usize,
    /// 原始文件内容（YMODEM 要整包传过去）。
    pub data: Vec<u8>,
}

impl Fpk {
    pub fn file_len(&self) -> usize {
        self.data.len()
    }
}

/// 解析并校验；失败时返回错误码列表（`bad-magic` 等，与网页版同名）。
pub fn parse(data: Vec<u8>) -> Result<Fpk, Vec<String>> {
    let mut errors: Vec<String> = Vec::new();
    if data.len() < HEAD_STRUCT + 1 {
        return Err(vec!["too-small".to_string()]);
    }

    let head_name = cstr(&data[0..4]);
    let config1 = data[5];
    let old_version = version_str(&data, 8);
    let version = version_str(&data, 24);
    let user_string = cstr(&data[40..56]);
    let part_name = cstr(&data[56..72]);
    let raw_size = u32le(&data, 72);
    let pkg_size = u32le(&data, 76);
    let pkg_crc32 = u32le(&data, 88);
    let head_crc32 = u32le(&data, 92);

    if data.len() > MAX_FPK_SIZE || raw_size as usize > MAX_FPK_SIZE {
        errors.push("too-large".into());
    }
    if head_name != "fpk" {
        errors.push("bad-magic".into());
    }
    // 固件端只认 0x01（加密包）
    if config1 != 0x01 {
        errors.push("not-encrypted".into());
    }

    let head_size = data.len().saturating_sub(pkg_size as usize);
    if !HEAD_SIZES.contains(&head_size) {
        errors.push("bad-head-size".into());
    }
    if pkg_size == 0 || pkg_size as usize > data.len() {
        errors.push("bad-pkg-size".into());
    }
    if raw_size > pkg_size {
        errors.push("raw-gt-pkg".into());
    }
    if head_crc32 != crc32(&data[0..92]) {
        errors.push("head-crc".into());
    }
    if pkg_size > 0
        && (pkg_size as usize) <= data.len()
        && head_size + pkg_size as usize <= data.len()
        && crc32(&data[head_size..head_size + pkg_size as usize]) != pkg_crc32
    {
        errors.push("body-crc".into());
    }

    if errors.is_empty() {
        Ok(Fpk {
            version,
            old_version,
            user_string,
            part_name,
            raw_size,
            pkg_size,
            pkg_crc32,
            head_size,
            data,
        })
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 按官方布局造一个合法包：头 1024 字节 + 包体。
    fn make_fpk(ver: [u8; 4], user: &str, body: &[u8]) -> Vec<u8> {
        let head_size = 1024usize;
        let mut v = vec![0u8; head_size + body.len()];
        v[..3].copy_from_slice(b"fpk");
        v[4] = 0x01;
        v[5] = 0x01;
        v[8..12].copy_from_slice(&[0, 0, 0, 0]);
        v[12..16].copy_from_slice(&0u32.to_le_bytes());
        v[24..28].copy_from_slice(&ver);
        let pkg_crc = crc32(body);
        v[28..32].copy_from_slice(&pkg_crc.to_le_bytes());
        let u = user.as_bytes();
        v[40..40 + u.len()].copy_from_slice(u);
        v[56..59].copy_from_slice(b"app");
        v[72..76].copy_from_slice(&(body.len() as u32).to_le_bytes());
        v[76..80].copy_from_slice(&(body.len() as u32).to_le_bytes());
        v[88..92].copy_from_slice(&pkg_crc.to_le_bytes());
        let head_crc = crc32(&v[0..92]);
        v[92..96].copy_from_slice(&head_crc.to_le_bytes());
        v[head_size..].copy_from_slice(body);
        v
    }

    #[test]
    fn parses_valid_package() {
        let body = vec![0xAAu8; 4096];
        let raw = make_fpk([1, 0, 3, 0], "PDPOWERMINIV1", &body);
        let p = parse(raw).expect("should parse");
        assert_eq!(p.user_string, "PDPOWERMINIV1");
        assert_eq!(p.part_name, "app");
        assert_eq!(p.raw_size, 4096);
        assert_eq!(p.pkg_size, 4096);
        assert_eq!(p.head_size, 1024);
        assert!(p.version.starts_with("V1.0.3.0_"));
        assert_eq!(p.version, format!("V1.0.3.0_{:08x}", p.pkg_crc32));
    }

    #[test]
    fn rejects_bad_magic() {
        let mut raw = make_fpk([1, 0, 0, 0], "PDPOWERMINIV1", &[1u8; 64]);
        raw[0] = b'x';
        // 包头 CRC 也会一起坏，但必须先报 bad-magic
        let e = parse(raw).unwrap_err();
        assert!(e.contains(&"bad-magic".to_string()));
    }

    #[test]
    fn rejects_not_encrypted() {
        let mut raw = make_fpk([1, 0, 0, 0], "PDPOWERMINIV1", &[1u8; 64]);
        raw[5] = 0x00;
        let head_crc = crc32(&raw[0..92]);
        raw[92..96].copy_from_slice(&head_crc.to_le_bytes());
        let e = parse(raw).unwrap_err();
        assert!(e.contains(&"not-encrypted".to_string()));
    }

    #[test]
    fn rejects_truncated_body() {
        let raw = make_fpk([1, 0, 0, 0], "PDPOWERMINIV1", &[1u8; 4096]);
        let cut = raw[..raw.len() - 100].to_vec();
        let e = parse(cut).unwrap_err();
        // pkgSize 仍然写着 4096，但文件短了 → headSize 落不进合法集合 or 包体 CRC 不符
        assert!(e.iter().any(|c| c == "bad-head-size" || c == "body-crc"));
    }

    #[test]
    fn rejects_bad_head_crc() {
        let mut raw = make_fpk([1, 0, 0, 0], "PDPOWERMINIV1", &[7u8; 128]);
        raw[93] ^= 0xFF;
        let e = parse(raw).unwrap_err();
        assert!(e.contains(&"head-crc".to_string()));
    }

    #[test]
    fn rejects_bad_body_crc() {
        let mut raw = make_fpk([1, 0, 0, 0], "PDPOWERMINIV1", &[7u8; 128]);
        let n = raw.len();
        raw[n - 1] ^= 0xFF;
        let e = parse(raw).unwrap_err();
        assert!(e.contains(&"body-crc".to_string()));
    }

    #[test]
    fn rejects_raw_gt_pkg() {
        let mut raw = make_fpk([1, 0, 0, 0], "PDPOWERMINIV1", &[7u8; 128]);
        raw[72..76].copy_from_slice(&9999u32.to_le_bytes());
        let head_crc = crc32(&raw[0..92]);
        raw[92..96].copy_from_slice(&head_crc.to_le_bytes());
        let e = parse(raw).unwrap_err();
        assert!(e.contains(&"raw-gt-pkg".to_string()));
    }

    #[test]
    fn official_package_parses() {
        // 仓库 tests/fixtures 里保留的官方包（存在时才跑）
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/WeAct-PDPowerMiniV1_V1.0.3.0.fpk");
        let Ok(data) = std::fs::read(&path) else {
            return;
        };
        let p = parse(data).expect("official fpk should parse");
        assert_eq!(p.user_string, "PDPOWERMINIV1");
        assert!(p.version.starts_with("V1.0.3.0_"), "got {}", p.version);
        assert_eq!(p.head_size, 1024);
    }

    #[test]
    fn rejects_package_over_size_limit() {
        let body = vec![0xAAu8; 512 * 1024];
        let raw = make_fpk([1, 0, 3, 0], "PDPOWERMINIV1", &body);
        let e = parse(raw).unwrap_err();
        assert!(e.contains(&"too-large".to_string()), "got {:?}", e);
    }

    #[test]
    fn rejects_raw_size_over_limit() {
        let mut raw = make_fpk([1, 0, 3, 0], "PDPOWERMINIV1", &[7u8; 128]);
        raw[72..76].copy_from_slice(&(512 * 1024 + 1u32).to_le_bytes());
        let head_crc = crc32(&raw[0..92]);
        raw[92..96].copy_from_slice(&head_crc.to_le_bytes());
        let e = parse(raw).unwrap_err();
        assert!(e.contains(&"too-large".to_string()), "got {:?}", e);
    }

    #[test]
    fn accepts_package_at_size_limit() {
        let body = vec![0x55u8; 512 * 1024 - 1024];
        let raw = make_fpk([1, 0, 3, 0], "PDPOWERMINIV1", &body);
        assert_eq!(raw.len(), 512 * 1024);
        assert!(parse(raw).is_ok());
    }
}
