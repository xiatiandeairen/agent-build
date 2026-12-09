//! The run-path entries (`LC_RPATH`) in a Mach-O file's load commands, which of them point into
//! the slot's products and where they point instead, which files run on this Mac, and how a file
//! is signed, so it can be signed again the same way (D10). Bytes in, strings out: `sys`
//! reads the heads of the files and runs the tools.

const MH_MAGIC_64: u32 = 0xfeed_facf;
const FAT_MAGIC: u32 = 0xcafe_babe;
const FAT_MAGIC_64: u32 = 0xcafe_babf;
const LC_RPATH: u32 = 0x8000_001c;
const LC_BUILD_VERSION: u32 = 0x32;
/// `PLATFORM_IOS`, `PLATFORM_TVOS`, `PLATFORM_WATCHOS`, `PLATFORM_VISIONOS`: devices, not this Mac.
const DEVICE_PLATFORMS: [u32; 4] = [2, 3, 4, 11];
const HEADER_64: usize = 32;
/// Java class files share the fat magic; their next word is a version far above any arch count.
const MAX_FAT_ARCHS: u32 = 32;

/// How much of a file to read to know what it is: the fat header with its arch list, or the
/// 64-bit header. A thin file's load commands may need more (`Head::Thin`).
pub const PROBE: usize = 4096;

#[derive(Debug, PartialEq, Eq)]
pub enum Head {
    NotMachO,
    /// A fat (universal) file: where each slice starts. Each slice is a thin file read from there.
    Fat(Vec<u64>),
    /// A 64-bit Mach-O whose load commands end this many bytes from its start.
    Thin {
        commands_end: usize,
    },
}

/// What the first bytes (at least `PROBE` of them, or the whole file) say the file is.
/// 32-bit thin files are not looked at: nothing agb builds for an arm64 simulator is one.
pub fn head(bytes: &[u8]) -> Head {
    match be32(bytes, 0) {
        Some(m @ (FAT_MAGIC | FAT_MAGIC_64)) => fat(bytes, m == FAT_MAGIC_64),
        _ if le32(bytes, 0) == Some(MH_MAGIC_64) => match le32(bytes, 20) {
            Some(size) => Head::Thin { commands_end: HEADER_64 + size as usize },
            None => Head::NotMachO,
        },
        _ => Head::NotMachO,
    }
}

fn fat(bytes: &[u8], wide: bool) -> Head {
    let Some(n) = be32(bytes, 4).filter(|n| (1..=MAX_FAT_ARCHS).contains(n)) else { return Head::NotMachO };
    let (step, offset_at) = if wide { (32, 8) } else { (20, 8) };
    let offsets: Option<Vec<u64>> = (0..n as usize)
        .map(|i| {
            let at = 8 + i * step + offset_at;
            if wide { be64(bytes, at) } else { be32(bytes, at).map(u64::from) }
        })
        .collect();
    offsets.map_or(Head::NotMachO, Head::Fat)
}

/// The `LC_RPATH` paths of a thin 64-bit file, from bytes starting at its header and reaching at
/// least to the end of its load commands. Anything malformed ends the walk: what was read so far
/// is returned, never a panic.
pub fn rpaths(bytes: &[u8]) -> Vec<String> {
    commands(bytes).filter(|(cmd, _)| *cmd == LC_RPATH).filter_map(|(_, c)| le32(c, 8).and_then(|o| c_str(c, o as usize))).collect()
}

/// The platform a thin 64-bit file was built for (`LC_BUILD_VERSION`, `PLATFORM_*` in
/// `<mach-o/loader.h>`); `None` when it does not say, as files built before that command don't.
pub fn platform(bytes: &[u8]) -> Option<u32> {
    commands(bytes).find(|(cmd, _)| *cmd == LC_BUILD_VERSION).and_then(|(_, c)| le32(c, 8))
}

/// Every slice of a file was built for a device (iOS, tvOS, watchOS, visionOS): it never runs on
/// this Mac, where a run path into the slot could load something; on the device that path does
/// not exist and dyld goes on to the next. A slice that names no platform may run here.
pub fn device_only(platforms: &[Option<u32>]) -> bool {
    !platforms.is_empty() && platforms.iter().all(|p| p.is_some_and(|p| DEVICE_PLATFORMS.contains(&p)))
}

/// The load commands of a thin 64-bit file as (command, its bytes), up to the first malformed one.
fn commands(bytes: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    let (ncmds, end) = match (le32(bytes, 16), le32(bytes, 20)) {
        (Some(n), Some(size)) => (n, (HEADER_64 + size as usize).min(bytes.len())),
        _ => (0, 0),
    };
    let mut at = HEADER_64;
    (0..ncmds).map_while(move |_| {
        let (cmd, len) = (le32(bytes, at)?, le32(bytes, at + 4)? as usize);
        if len < 8 || at + len > end {
            return None;
        }
        let c = &bytes[at..at + len];
        at += len;
        Some((cmd, c))
    })
}

/// `rpath` with the slot's products directory `from` replaced by `to`, when it is that directory
/// or inside it (`…/Products2` is not); `None` otherwise.
pub fn relinked(rpath: &str, from: &str, to: &str) -> Option<String> {
    let rest = rpath.strip_prefix(from)?;
    (rest.is_empty() || rest.starts_with('/')).then(|| format!("{to}{rest}"))
}

/// How a file is signed, as `codesign -dvv` describes it.
#[derive(Debug, PartialEq, Eq)]
pub enum Signature {
    /// Ad hoc: a simulator build, or a local one without a team. agb signs it again with `-`.
    AdHoc,
    /// Not signed: nothing to keep valid, and nothing agb changes.
    Unsigned,
    /// A certificate: the name of the one that signed it (the first `Authority`), empty when not
    /// shown. agb signs it again with the same certificate (D10).
    Identity(String),
}

pub fn signature(codesign_display: &str) -> Signature {
    let lines: Vec<&str> = codesign_display.lines().map(str::trim).collect();
    if lines.contains(&"Signature=adhoc") {
        return Signature::AdHoc;
    }
    if lines.iter().any(|l| l.ends_with("code object is not signed at all")) {
        return Signature::Unsigned;
    }
    Signature::Identity(lines.iter().find_map(|l| l.strip_prefix("Authority=")).unwrap_or_default().to_string())
}

/// The SHA-1 of a certificate, in capitals as `security find-identity` and `codesign --sign` take
/// it: the one name of a signing identity that two certificates with the same name don't share.
pub fn fingerprint(certificate: &[u8]) -> String {
    sha1(certificate).iter().map(|b| format!("{b:02X}")).collect()
}

/// FIPS 180-4 SHA-1; only to name a certificate, which is what the tools name it by.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend((data.len() as u64 * 8).to_be_bytes());
    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5a82_7999),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, x) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

fn c_str(command: &[u8], offset: usize) -> Option<String> {
    let tail = command.get(offset..)?;
    let len = tail.iter().position(|b| *b == 0).unwrap_or(tail.len());
    String::from_utf8(tail[..len].to_vec()).ok().filter(|s| !s.is_empty())
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn be64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

#[cfg(test)]
#[path = "macho_tests.rs"]
mod tests;
