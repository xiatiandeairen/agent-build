//! Mach-O heads built byte by byte, laid out as ld64 writes them.
use super::*;

const SLOT: &str = "/Users/me/.cache/agent-build/slots/app-1a2b3c4d/DerivedData/App-5e6f7a8b/Build/Products";
const LINK: &str = "/Users/me/.cache/agent-build/slots/app-1a2b3c4d/out/0badf00d";

fn command(cmd: u32, payload: &[u8]) -> Vec<u8> {
    let len = (8 + payload.len()).div_ceil(8) * 8;
    let mut c = Vec::with_capacity(len);
    c.extend(cmd.to_le_bytes());
    c.extend((len as u32).to_le_bytes());
    c.extend(payload);
    c.resize(len, 0);
    c
}

fn rpath(path: &str) -> Vec<u8> {
    let mut p = 12u32.to_le_bytes().to_vec();
    p.extend(path.as_bytes());
    p.push(0);
    command(LC_RPATH, &p)
}

/// A thin arm64 file: its header, the given load commands, then some padding and code.
fn thin(commands: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = commands.concat();
    let mut f = Vec::new();
    for word in [MH_MAGIC_64, 0x0100_000c, 0, 6, commands.len() as u32, body.len() as u32, 0, 0] {
        f.extend(word.to_le_bytes());
    }
    f.extend(body);
    f.extend([0u8; 32]);
    f.extend(b"code");
    f
}

fn fat(slices: &[Vec<u8>], wide: bool) -> Vec<u8> {
    let entry = if wide { 32 } else { 20 };
    let mut at = (8 + entry * slices.len()).next_multiple_of(16);
    let mut f = Vec::new();
    f.extend((if wide { FAT_MAGIC_64 } else { FAT_MAGIC }).to_be_bytes());
    f.extend((slices.len() as u32).to_be_bytes());
    let mut starts = Vec::new();
    for s in slices {
        f.extend([0u8; 8]); // cputype, cpusubtype
        if wide {
            f.extend((at as u64).to_be_bytes());
            f.extend((s.len() as u64).to_be_bytes());
            f.extend([0u8; 8]); // align, reserved
        } else {
            f.extend((at as u32).to_be_bytes());
            f.extend((s.len() as u32).to_be_bytes());
            f.extend([0u8; 4]); // align
        }
        starts.push(at);
        at = (at + s.len()).next_multiple_of(16);
    }
    for (s, start) in slices.iter().zip(starts) {
        f.resize(start, 0);
        f.extend(s);
    }
    f
}

fn thin_rpaths(file: &[u8]) -> Vec<String> {
    match head(file) {
        Head::Thin { commands_end } => rpaths(&file[..commands_end]),
        other => panic!("not thin: {other:?}"),
    }
}

// A29.1
#[test]
fn reads_every_rpath_of_a_thin_file_between_other_commands() {
    let slot = format!("{SLOT}/Debug-iphonesimulator/PackageFrameworks");
    let file = thin(&[command(0x19, &[0; 64]), rpath("@executable_path/Frameworks"), command(0xc, &[1; 20]), rpath(&slot)]);
    assert_eq!(thin_rpaths(&file), vec!["@executable_path/Frameworks".to_string(), slot]);
    assert_eq!(thin_rpaths(&thin(&[command(0x19, &[0; 64])])), Vec::<String>::new());
}

// A29.1
#[test]
fn reads_each_slice_of_a_fat_file() {
    let (a, b) = (thin(&[rpath("/a")]), thin(&[rpath("/b"), rpath("/c")]));
    for wide in [false, true] {
        let file = fat(&[a.clone(), b.clone()], wide);
        let Head::Fat(starts) = head(&file) else { panic!("not fat (wide {wide})") };
        let found: Vec<Vec<String>> = starts.iter().map(|s| thin_rpaths(&file[*s as usize..])).collect();
        assert_eq!(found, vec![vec!["/a".to_string()], vec!["/b".to_string(), "/c".to_string()]], "wide {wide}");
    }
}

// A29.1
#[test]
fn malformed_or_foreign_files_have_no_rpaths_and_never_panic() {
    assert_eq!(head(b""), Head::NotMachO);
    assert_eq!(head(b"#!/bin/sh\necho hi\n"), Head::NotMachO);
    let class = [0xca, 0xfe, 0xba, 0xbe, 0x00, 0x00, 0x00, 0x34]; // a Java class file, version 52
    assert_eq!(head(&class), Head::NotMachO);
    let file = thin(&[rpath("/a"), rpath("/b")]);
    for cut in 0..file.len() {
        let _ = head(&file[..cut]);
        let _ = rpaths(&file[..cut]);
    }
    let mut oversized = thin(&[rpath("/a")]);
    oversized[36..40].copy_from_slice(&4096u32.to_le_bytes()); // cmdsize past the load commands
    assert_eq!(thin_rpaths(&oversized), Vec::<String>::new());
    let mut zero = thin(&[rpath("/a")]);
    zero[36..40].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(thin_rpaths(&zero), Vec::<String>::new());
    let mut bad_offset = thin(&[rpath("/a")]);
    bad_offset[40..44].copy_from_slice(&999u32.to_le_bytes());
    assert_eq!(thin_rpaths(&bad_offset), Vec::<String>::new());
}

// A29.1
#[test]
fn only_paths_in_the_slot_products_are_relinked() {
    let frameworks = format!("{SLOT}/Debug-iphonesimulator/PackageFrameworks");
    assert_eq!(relinked(&frameworks, SLOT, LINK), Some(format!("{LINK}/Debug-iphonesimulator/PackageFrameworks")));
    assert_eq!(relinked(SLOT, SLOT, LINK), Some(LINK.to_string()));
    assert_eq!(relinked(&format!("{SLOT}2/Debug"), SLOT, LINK), None);
    assert_eq!(relinked("@executable_path/Frameworks", SLOT, LINK), None);
    assert_eq!(relinked("/usr/lib/swift", SLOT, LINK), None);
}

/// `LC_BUILD_VERSION` for `platform`, with no tools listed.
fn build_version(platform: u32) -> Vec<u8> {
    let mut p = platform.to_le_bytes().to_vec();
    p.extend([0u8; 12]); // minos, sdk, ntools
    command(LC_BUILD_VERSION, &p)
}

// A29.1
#[test]
fn reads_the_platform_and_skips_only_files_built_for_a_device() {
    let file = |p| thin(&[command(0x19, &[0; 64]), build_version(p), rpath("/a")]);
    assert_eq!(thin_platform(&file(7)), Some(7));
    assert_eq!(thin_platform(&thin(&[rpath("/a")])), None, "no LC_BUILD_VERSION");
    let mut cut = file(2);
    cut[20..24].copy_from_slice(&64u32.to_le_bytes()); // the commands end before it
    assert_eq!(thin_platform(&cut), None);
    // macOS, Mac Catalyst, the simulators: run here; iOS, tvOS, watchOS, visionOS: devices
    for p in [1, 6, 7, 8, 9, 12] {
        assert!(!device_only(&[Some(p)]), "platform {p}");
    }
    for p in [2, 3, 4, 11] {
        assert!(device_only(&[Some(p)]), "platform {p}");
    }
    assert!(device_only(&[Some(2), Some(2)]));
    assert!(!device_only(&[Some(2), Some(7)]), "a slice runs here");
    assert!(!device_only(&[Some(2), None]), "a slice that does not say may run here");
    assert!(!device_only(&[]), "not a Mach-O file, or no slice read");
}

fn thin_platform(file: &[u8]) -> Option<u32> {
    match head(file) {
        Head::Thin { commands_end } => platform(&file[..commands_end.min(file.len())]),
        other => panic!("not thin: {other:?}"),
    }
}

// A29.1
#[test]
fn tells_ad_hoc_certificate_and_unsigned_apart() {
    let adhoc = "Executable=/x/App.app/App\nIdentifier=dev.sample\nCodeDirectory v=20400 size=1 flags=0x20002(adhoc,linker-signed)\nSignature=adhoc\nTeamIdentifier=not set\n";
    let real = "Executable=/x/App.app/App\nAuthority=Apple Development: Me (ABCDE12345)\nAuthority=Apple Worldwide Developer Relations Certification Authority\nAuthority=Apple Root CA\nTeamIdentifier=ABCDE12345\n";
    assert_eq!(signature(adhoc), Signature::AdHoc);
    assert_eq!(signature(real), Signature::Identity("Apple Development: Me (ABCDE12345)".to_string()));
    assert_eq!(signature("Executable=/x/App\nTeamIdentifier=ABCDE12345\n"), Signature::Identity(String::new()));
    assert_eq!(signature("/x/App: code object is not signed at all\n"), Signature::Unsigned);
}

// A29.1
#[test]
fn names_a_certificate_by_its_sha1() {
    // FIPS 180-4 examples, and one longer than a block
    assert_eq!(fingerprint(b""), "DA39A3EE5E6B4B0D3255BFEF95601890AFD80709");
    assert_eq!(fingerprint(b"abc"), "A9993E364706816ABA3E25717850C26C9CD0D89D");
    assert_eq!(fingerprint(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"), "84983E441C3BD26EBAAE4AA1F95129E5E54670F1");
    assert_eq!(fingerprint(&[b'a'; 1000]), "291E9A6C66994949B57BA5E650361E98FC36B1BA");
}
