use rsx_core::RsxError;
use rsx_core::ir::NativeArch;
use rsx_elf::parse_elf;

#[test]
fn reject_non_elf() {
    let err = parse_elf("bad.so", b"not an elf").unwrap_err();
    assert!(matches!(err, RsxError::InvalidElf { .. }));
}

#[test]
fn parse_minimal_elf64_arm64_with_jni() {
    let mut buf = vec![0u8; 64 + 64 * 3 + 24 * 2 + 32];
    buf[0..4].copy_from_slice(&[0x7f, b'E', b'L', b'F']);
    buf[4] = 2;
    buf[5] = 1;
    buf[6] = 1;
    buf[16..18].copy_from_slice(&3u16.to_le_bytes());
    buf[18..20].copy_from_slice(&0xb7u16.to_le_bytes());
    buf[24..32].copy_from_slice(&0x1000u64.to_le_bytes());
    buf[40..48].copy_from_slice(&64u64.to_le_bytes());
    buf[58..60].copy_from_slice(&64u16.to_le_bytes());
    buf[60..62].copy_from_slice(&3u16.to_le_bytes());
    buf[62..64].copy_from_slice(&2u16.to_le_bytes());

    let strtab_off = 64 + 64 * 3 + 48;
    let sym_name = b"\0Java_com_example_Main_init\0";
    buf[strtab_off..strtab_off + sym_name.len()].copy_from_slice(sym_name);

    let sym_off = 64 + 64 * 3 + 24;
    buf[sym_off..sym_off + 4].copy_from_slice(&1u32.to_le_bytes());
    buf[sym_off + 4] = (1 << 4) | 2;
    buf[sym_off + 6..sym_off + 8].copy_from_slice(&1u16.to_le_bytes());
    buf[sym_off + 8..sym_off + 16].copy_from_slice(&0x2000u64.to_le_bytes());
    buf[sym_off + 16..sym_off + 24].copy_from_slice(&0x40u64.to_le_bytes());

    let dynsym_sh = 64 + 64;
    buf[dynsym_sh + 4..dynsym_sh + 8].copy_from_slice(&11u32.to_le_bytes());
    buf[dynsym_sh + 24..dynsym_sh + 32].copy_from_slice(&((64 + 64 * 3) as u64).to_le_bytes());
    buf[dynsym_sh + 32..dynsym_sh + 40].copy_from_slice(&48u64.to_le_bytes());
    buf[dynsym_sh + 40..dynsym_sh + 44].copy_from_slice(&2u32.to_le_bytes());
    buf[dynsym_sh + 56..dynsym_sh + 64].copy_from_slice(&24u64.to_le_bytes());

    let strtab_sh = 64 + 64 * 2;
    buf[strtab_sh + 4..strtab_sh + 8].copy_from_slice(&3u32.to_le_bytes());
    buf[strtab_sh + 24..strtab_sh + 32].copy_from_slice(&(strtab_off as u64).to_le_bytes());
    buf[strtab_sh + 32..strtab_sh + 40].copy_from_slice(&(sym_name.len() as u64).to_le_bytes());

    let lib = parse_elf("libnative.so", &buf).unwrap();
    assert_eq!(lib.arch, NativeArch::Arm64);
    assert!(lib.is_64bit);
    assert_eq!(lib.entry_point, 0x1000);
    let jni: Vec<_> = lib.jni_exports().collect();
    assert_eq!(jni.len(), 1);
    assert_eq!(jni[0].name, "Java_com_example_Main_init");
    assert!(jni[0].is_function);
}
