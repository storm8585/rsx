# rsx

Unified Dalvik/Java and native ELF (`.so`) decompiler and static analyzer written in Rust.

`rsx` aims to eliminate context switching between Java/DEX decompilers and native disassemblers when analyzing Android binaries. Bytecode and native shared libraries are lowered into a single workspace IR so JNI boundaries (`Java_*`, `JNI_OnLoad`), cross-references, and control flow can be inspected in one pass.

## Workspace Layout

- `crates/rsx-core` — Unified IR (`Program`, `ClassDef`, `MethodDef`, `BasicBlock`, `Instruction`, `Region`, `NativeLib`), type system (`ValueType`, `Primitive`), parallel `Pipeline` (`rayon`), and Java codegen (`SourceWriter`, `emit_class`, `save_program`).
- `crates/rsx-dex` — Zero-copy DEX parser (`header`, `string_ids` MUTF-8, `type_ids`, `proto_ids`, `field_ids`, `method_ids`, `class_defs`, `class_data_item`), Dalvik bytecode decoder, `try/catch`, and `switch` payload parsing.
- `crates/rsx-elf` — ELF32/ELF64 parser for `.so` libraries (ARM, AArch64, x86, x86_64, RISC-V64) with `.dynsym`/`.symtab` and JNI export detection.
- `crates/rsx-apk` — APK/ZIP container extractor loading `classes*.dex` and `lib/*/*.so` into `Program`.
- `crates/rsx-cli` — Command-line interface (`rsx`) supporting `.apk`, `.dex`, and `.so` inputs.

## Build and Test

```bash
cargo build --release
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Decompile an APK to disk or inspect a binary:

```bash
rsx app.apk -o out_dir
rsx app.apk --dump MainActivity
rsx classes.dex libnative.so
```

## Architecture

1. **Frontends (`rsx-apk`, `rsx-dex`, `rsx-elf`)**: Extract and parse APK containers, DEX bytecode, and native ELF shared objects into `Program`.
2. **Parallel Pass Pipeline (`rsx-core::pass`)**: `BlockSplitterPass` -> `DomTreePass` -> `SsaPass` -> `TypeInferPass` -> `ExprFoldPass` -> `RegionPass` -> `NestClassesPass`, executed in parallel across classes via `rayon`.
3. **Cross-Layer JNI Resolution**: Maps `native` Java methods in DEX to exported `Java_*` symbols in `.so` libraries.
4. **Codegen (`rsx-core::codegen`)**: Emits structured Java (`if`/`else`, `while`, `switch`, `try/catch`, imports, inner classes) to `<out>/sources/...` via `SourceWriter`.

## Status

Testing / Alpha:
- [x] Workspace layout, unified IR, parallel pass `Pipeline`, and `SourceWriter`
- [x] DEX header, ULEB128/SLEB128, MUTF-8 strings, tables, and `class_data_item` parsing
- [x] Dalvik bytecode decoding (`try/catch`, `packed-switch`/`sparse-switch`, `invoke-*/range`)
- [x] CFG (`BlockSplitterPass`), Cooper-Harvey-Kennedy dominator tree, SSA (`Op::Phi`), and type inference
- [x] Expression folding, `Region` structuring (`if/else`, `while`, `switch`, `try/catch`), inner class nesting, and `-o` Java output
- [x] ELF32/ELF64 `.so` section/symbol extraction and DEX <-> `.so` JNI binding resolution
- [ ] Debug info (`debug_info_off`), annotations, and enum recovery
- [ ] Native disassembly lifting (AArch64 / ARMv7) and `JNI_OnLoad` (`RegisterNatives`) analysis

## License

Apache-2.0
