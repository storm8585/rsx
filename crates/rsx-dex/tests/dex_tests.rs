use rsx_core::RsxError;
use rsx_core::ir::{BinaryOp, Op, OpPayload, Operand, ValueType};
use rsx_dex::{DexFile, NO_INDEX, decode_method_insns};

fn write_u32(buf: &mut [u8], off: usize, val: u32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

fn write_u16(buf: &mut [u8], off: usize, val: u16) {
    buf[off..off + 2].copy_from_slice(&val.to_le_bytes());
}

#[test]
fn reject_invalid_magic() {
    let buf = vec![0u8; 112];
    let err = DexFile::parse(&buf).unwrap_err();
    assert!(matches!(err, RsxError::InvalidDex { .. }));
}

#[test]
fn reject_truncated_file_size() {
    let mut buf = vec![0u8; 112];
    buf[0..8].copy_from_slice(b"dex\n035\0");
    write_u32(&mut buf, 32, 512);
    write_u32(&mut buf, 36, 112);
    write_u32(&mut buf, 40, 0x1234_5678);
    let err = DexFile::parse(&buf).unwrap_err();
    assert!(matches!(err, RsxError::InvalidDex { .. }));
}

#[test]
fn parse_minimal_dex_header_and_mutf8_string() {
    let mut buf = vec![0u8; 128];
    buf[0..8].copy_from_slice(b"dex\n035\0");
    write_u32(&mut buf, 32, 128);
    write_u32(&mut buf, 36, 112);
    write_u32(&mut buf, 40, 0x1234_5678);
    write_u32(&mut buf, 56, 1);
    write_u32(&mut buf, 60, 112);
    write_u32(&mut buf, 112, 116);
    buf[116] = 3;
    buf[117..122].copy_from_slice(&[b'a', 0xc0, 0x80, b'b', 0]);

    let dex = DexFile::parse(&buf).unwrap();
    assert_eq!(dex.version_str(), "035");
    assert_eq!(dex.get_string(0).unwrap(), "a\0b");
}

#[test]
fn parse_tables_class_data_and_load_program() {
    let mut buf = vec![0u8; 360];
    buf[0..8].copy_from_slice(b"dex\n035\0");
    write_u32(&mut buf, 32, 360);
    write_u32(&mut buf, 36, 112);
    write_u32(&mut buf, 40, 0x1234_5678);

    let strings: [&[u8]; 5] = [
        b"I",
        b"V",
        b"Lcom/example/Main;",
        b"Ljava/lang/Object;",
        b"init",
    ];

    write_u32(&mut buf, 56, 5);
    write_u32(&mut buf, 60, 112);
    write_u32(&mut buf, 64, 4);
    write_u32(&mut buf, 68, 132);
    write_u32(&mut buf, 72, 1);
    write_u32(&mut buf, 76, 148);
    write_u32(&mut buf, 88, 1);
    write_u32(&mut buf, 92, 160);
    write_u32(&mut buf, 96, 1);
    write_u32(&mut buf, 100, 168);

    let mut str_data_off = 208usize;
    for (i, s) in strings.iter().enumerate() {
        write_u32(&mut buf, 112 + i * 4, str_data_off as u32);
        buf[str_data_off] = s.len() as u8;
        buf[str_data_off + 1..str_data_off + 1 + s.len()].copy_from_slice(s);
        buf[str_data_off + 1 + s.len()] = 0;
        str_data_off += 2 + s.len();
        if i < 4 {
            write_u32(&mut buf, 132 + i * 4, i as u32);
        }
    }

    let params_off = 200usize;
    write_u32(&mut buf, params_off, 1);
    write_u16(&mut buf, params_off + 4, 0);

    write_u32(&mut buf, 148, 1);
    write_u32(&mut buf, 152, 1);
    write_u32(&mut buf, 156, params_off as u32);

    write_u16(&mut buf, 160, 2);
    write_u16(&mut buf, 162, 0);
    write_u32(&mut buf, 164, 4);

    let class_data_off = 320u32;
    write_u32(&mut buf, 168, 2);
    write_u32(&mut buf, 172, 1);
    write_u32(&mut buf, 176, 3);
    write_u32(&mut buf, 184, NO_INDEX);
    write_u32(&mut buf, 192, class_data_off);

    let cd = class_data_off as usize;
    buf[cd] = 0;
    buf[cd + 1] = 0;
    buf[cd + 2] = 1;
    buf[cd + 3] = 0;
    buf[cd + 4] = 0;
    buf[cd + 5] = 0x89;
    buf[cd + 6] = 0x02;
    buf[cd + 7] = 0;

    let dex = DexFile::parse(&buf).unwrap();
    let program = dex.load_program().unwrap();
    assert_eq!(program.classes.len(), 1);
    let cls = &program.classes[0];
    assert_eq!(cls.full_name, "com.example.Main");
    assert_eq!(cls.super_class.as_deref(), Some("java.lang.Object"));
    assert_eq!(cls.methods.len(), 1);
    let m = &cls.methods[0];
    assert_eq!(m.name, "init");
    assert!(m.modifiers.is_native());
    assert_eq!(m.param_types, vec![ValueType::INT]);
    assert_eq!(m.return_type, ValueType::VOID);
}

#[test]
fn decode_const_add_return_bytecode() {
    let mut buf = vec![0u8; 200];
    buf[0..8].copy_from_slice(b"dex\n035\0");
    write_u32(&mut buf, 32, 200);
    write_u32(&mut buf, 36, 112);
    write_u32(&mut buf, 40, 0x1234_5678);

    let code_off = 128usize;
    write_u16(&mut buf, code_off, 1);
    write_u32(&mut buf, code_off + 12, 4);
    write_u16(&mut buf, code_off + 16, 0x5012);
    write_u16(&mut buf, code_off + 18, 0x0090);
    write_u16(&mut buf, code_off + 20, 0x0000);
    write_u16(&mut buf, code_off + 22, 0x000f);

    let dex = DexFile::parse(&buf).unwrap();
    let insns = decode_method_insns(&dex, &buf, code_off as u32).unwrap();
    assert_eq!(insns.len(), 3);
    assert_eq!(insns[0].op, Op::Const);
    assert_eq!(insns[0].operands[0], Operand::Int(5));
    assert_eq!(insns[1].op, Op::Binary);
    assert_eq!(insns[1].payload, OpPayload::Binary(BinaryOp::Add));
    assert_eq!(insns[2].op, Op::Return);
}

#[test]
fn decode_2addr_lit8_and_reject_oob_branch() {
    let mut buf = vec![0u8; 200];
    buf[0..8].copy_from_slice(b"dex\n035\0");
    write_u32(&mut buf, 32, 200);
    write_u32(&mut buf, 36, 112);
    write_u32(&mut buf, 40, 0x1234_5678);

    let code_off = 128usize;
    write_u16(&mut buf, code_off, 2);
    write_u32(&mut buf, code_off + 12, 4);
    write_u16(&mut buf, code_off + 16, 0x10b0);
    write_u16(&mut buf, code_off + 18, 0x00d8);
    write_u16(&mut buf, code_off + 20, 0x0700);
    write_u16(&mut buf, code_off + 22, 0x000e);

    let dex = DexFile::parse(&buf).unwrap();
    let insns = decode_method_insns(&dex, &buf, code_off as u32).unwrap();
    assert_eq!(insns.len(), 3);
    assert_eq!(insns[0].payload, OpPayload::Binary(BinaryOp::Add));
    assert_eq!(insns[1].payload, OpPayload::Binary(BinaryOp::Add));
    assert_eq!(insns[1].operands[1], Operand::Int(7));
    assert_eq!(insns[2].op, Op::Return);

    write_u32(&mut buf, code_off + 12, 1);
    write_u16(&mut buf, code_off + 16, 0xf028);
    let dex = DexFile::parse(&buf).unwrap();
    let err = decode_method_insns(&dex, &buf, code_off as u32).unwrap_err();
    assert!(matches!(err, RsxError::InvalidDex { .. }));
}

#[test]
fn mutf8_non_ascii_and_surrogate_pair() {
    let mut buf = vec![0u8; 256];
    buf[0..8].copy_from_slice(b"dex\n035\0");
    write_u32(&mut buf, 32, 256);
    write_u32(&mut buf, 36, 112);
    write_u32(&mut buf, 40, 0x1234_5678);

    // 2 strings: [0] = "a\0é", [1] = "🦀" (surrogate pair in MUTF-8: ED A0 BE ED B6 80)
    write_u32(&mut buf, 56, 2);
    write_u32(&mut buf, 60, 112);

    let s0_off = 128usize;
    let s1_off = 144usize;
    write_u32(&mut buf, 112, s0_off as u32);
    write_u32(&mut buf, 116, s1_off as u32);

    // "a\0é" -> utf16 len 3: 'a' (0x61), '\0' (0xc0, 0x80), 'é' (0xc3, 0xa9), NUL
    buf[s0_off..s0_off + 7].copy_from_slice(&[3, b'a', 0xc0, 0x80, 0xc3, 0xa9, 0]);
    // "🦀" (U+1F980 -> D83E DD80) -> MUTF-8: ED A0 BE ED B6 80, NUL
    buf[s1_off..s1_off + 8].copy_from_slice(&[2, 0xed, 0xa0, 0xbe, 0xed, 0xb6, 0x80, 0]);

    let dex = DexFile::parse(&buf).unwrap();
    assert_eq!(dex.get_string(0).unwrap(), "a\0é");
    assert_eq!(dex.get_string(0).unwrap(), "a\0é"); // cached hit
    assert_eq!(dex.get_string(1).unwrap(), "🦀");
}

#[test]
fn reject_oob_indices_and_corrupt_header_sizes() {
    let mut buf = vec![0u8; 160];
    buf[0..8].copy_from_slice(b"dex\n035\0");
    write_u32(&mut buf, 32, 160);
    write_u32(&mut buf, 36, 112);
    write_u32(&mut buf, 40, 0x1234_5678);
    // Deliberately absurd string_ids_size -> must be rejected cleanly without OOM
    write_u32(&mut buf, 56, u32::MAX);
    write_u32(&mut buf, 60, 120);
    assert!(matches!(
        DexFile::parse(&buf),
        Err(RsxError::InvalidDex { .. })
    ));

    // Valid empty tables -> OOB index lookups must fail cleanly
    write_u32(&mut buf, 56, 0);
    write_u32(&mut buf, 60, 0);
    let dex = DexFile::parse(&buf).unwrap();
    assert!(matches!(
        dex.get_string(0),
        Err(RsxError::InvalidDex { .. })
    ));
    assert!(matches!(
        dex.get_type_name(0),
        Err(RsxError::InvalidDex { .. })
    ));
    assert!(matches!(dex.field(0), Err(RsxError::InvalidDex { .. })));
    assert!(matches!(dex.method(0), Err(RsxError::InvalidDex { .. })));
    assert!(matches!(dex.class_def(0), Err(RsxError::InvalidDex { .. })));
}
