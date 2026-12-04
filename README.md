# rsx

Unified Dalvik/Java and native ELF (`.so`) decompiler and static analyzer written in Rust.

`rsx` aims to eliminate context switching between Java/DEX decompilers and native disassemblers when analyzing Android binaries. Bytecode and native shared libraries are lowered into a single workspace IR so JNI boundaries (`Java_*`, `JNI_OnLoad`), cross-references, and control flow can be inspected in one pass.

## Workspace Layout

- `crates/rsx-core` — Unified IR (`Program`, `ClassDef`, `MethodDef`, `BasicBlock`, `Instruction`, `NativeLib`), type system (`ValueType`, `Primitive`), pass `Pipeline`, and `SourceWriter`.
- `crates/rsx-dex` — Zero-copy DEX header, ULEB128, MUTF-8 string table, and type table parser.
- `crates/rsx-elf` — ELF32/ELF64 parser for `.so` libraries (ARM, AArch64, x86, x86_64, RISC-V64) with `.dynsym`/`.symtab` and JNI export detection.
- `crates/rsx-apk` — APK/AAB container and Android resource handling.
- `crates/rsx-cli` — Command-line interface (`rsx`).

## Build and Test

```bash
cargo build
cargo test
cargo clippy -- -D warnings
```

Inspect a `.dex` or `.so` binary:

```bash
cargo run -p rsx-cli -- path/to/classes.dex
cargo run -p rsx-cli -- path/to/libnative.so
```

## Architecture

1. **Frontends (`rsx-dex`, `rsx-elf`, `rsx-apk`)**: Parse DEX bytecode, native ELF shared objects, and APK containers into `Program`.
2. **Pass Pipeline (`rsx-core::pass`)**: Trait-based transformation passes (`Pass`) executed across program, class, and method scopes.
3. **Analysis & Recovery**: CFG construction, dominator trees, SSA form, constraint-based type inference, and region structuring.
4. **Cross-Layer JNI Resolution**: Maps `native` Java methods in DEX directly to exported symbols in `.so` libraries.
5. **Codegen (`rsx-core::codegen`)**: Structured Java/pseudo-C output via `SourceWriter`.

## Status

Testing / Alpha:
- [x] Workspace layout, core IR, pass pipeline, and `SourceWriter`
- [x] DEX header, ULEB128, MUTF-8 string/type ID parsing
- [x] ELF32/ELF64 `.so` section, symbol, and JNI export extraction
- [ ] Dalvik instruction decoding & basic block splitting
- [ ] CFG, dominator tree, and SSA transform
- [ ] Type inference & region structuring
- [ ] Native disassembly lifting (AArch64 / ARMv7) & JNI cross-referencing

## License

Apache-2.0
