//! The run-path entries (`LC_RPATH`) in a Mach-O file's load commands, and which of them point
//! into the slot's products and where they point instead (D10). Bytes in, strings out: `sys`
//! reads the heads of the files and runs the tools.

const MH_MAGIC_64: u32 = 0xfeed_facf;
const FAT_MAGIC: u32 = 0xcafe_babe;
const FAT_MAGIC_64: u32 = 0xcafe_babf;
const LC_RPATH: u32 = 0x8000_001c;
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
    let mut found = Vec::new();
    let (Some(ncmds), Some(size)) = (le32(bytes, 16), le32(bytes, 20)) else { return found };
    let end = (HEADER_64 + size as usize).min(bytes.len());
    let mut at = HEADER_64;
    for _ in 0..ncmds {
        let (Some(cmd), Some(len)) = (le32(bytes, at), le32(bytes, at + 4)) else { break };
        let len = len as usize;
        if len < 8 || at + len > end {
            break;
        }
        if cmd == LC_RPATH {
            if let Some(path) = le32(bytes, at + 8).and_then(|o| c_str(&bytes[at..at + len], o as usize)) {
                found.push(path);
            }
        }
        at += len;
    }
    found
}

/// `rpath` with the slot's products directory `from` replaced by `to`, when it is that directory
/// or inside it (`…/Products2` is not); `None` otherwise.
pub fn relinked(rpath: &str, from: &str, to: &str) -> Option<String> {
    let rest = rpath.strip_prefix(from)?;
    (rest.is_empty() || rest.starts_with('/')).then(|| format!("{to}{rest}"))
}

/// `codesign -dv` says the signature is ad hoc: a simulator or local Debug build, which agb may
/// sign again. Anything else (a real identity, unsigned) is left alone.
pub fn ad_hoc(codesign_display: &str) -> bool {
    codesign_display.lines().any(|l| l.trim() == "Signature=adhoc")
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
