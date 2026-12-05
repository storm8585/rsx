## rsx

![Rust](https://img.shields.io/badge/Rust-2024%20Edition-orange?logo=rust)
![License](https://img.shields.io/badge/License-Apache--2.0-blue)
![Status](https://img.shields.io/badge/Status-Active%20Development-brightgreen)

**rsx** — Unified Dalvik/Java, Kotlin/Jetpack Compose, and native ELF (`.so`) decompiler and static analyzer written in Rust.

`rsx` eliminates context switching between Java/DEX decompilers and native disassemblers when analyzing Android binaries. Bytecode and native shared libraries are lowered into a single IR so JNI boundaries (`Java_*`, `JNI_OnLoad`), Android resources (`R.*`), and structured Java/Kotlin control flow can be inspected in one pass — with a streaming low-memory pipeline designed to run smoothly even on 4 GB RAM / HDD systems.

> [!WARNING]
> **rsx** is currently under **active development (early stage / work in progress)** and is not yet feature-complete. Bugs, incomplete decompilation on complex/obfuscated (ProGuard/R8) bytecode, and missing edge cases may occur.

---

### Main Features

- **Unified APK / DEX / ELF Analysis:** Decompile `.apk` archives, standalone `.dex` files, and inspect `.so` ELF32/ELF64 shared libraries (ARM, AArch64, x86, x86_64, RISC-V64) with automatic DEX ↔ `.so` JNI binding resolution.
- **Automatic Kotlin & Jetpack Compose Output (`--lang auto`):**
  - Detects Kotlin classes and emits clean `.kt` files (`val`/`var`, `object`, `suspend fun`, `when`, `as`, `is`).
  - Recovers parameter names from DEX `debug_info_item` and `kotlin.jvm.internal.Intrinsics.checkNotNullParameter`.
  - Resolves Kotlin `$default(...)` bitmasks and strips Jetpack Compose compiler boilerplate (`$composer`, `$changed`, `startRestartGroup`, `isTraceInProgress`, `skipToGroupEnd`) to highlight `@Composable` UI calls.
  - Cleans up coroutine `ResultKt.throwOnFailure` noise.
- **Java Decompilation (`--lang java`):**
  - Structured `if` / `else if` / `else`, `while`, `do-while`, `switch`, `try/catch`, `synchronized`, `break`/`continue`, and ternary expressions.
  - Recovers generic types (`List<T>`, `Continuation<Unit>`, wildcards) from `dalvik/annotation/Signature`.
  - Extracts constant field initializers from `<clinit>` and constructors, unwraps synthetic `access$...` bridges, simplifies `StringBuilder` chains to `+`, and deboxes primitive wrappers.
- **Resource ID Resolution:** Parses `resources.arsc` and replaces raw `0x7f...` integer IDs with readable `R.type.name` references.
- **Low-Memory Streaming Mode:** Processes classes in 512-class batches with sequential disk writes and immediate IR pruning so large APKs run without swap thrashing on low-RAM / HDD machines.

---

### Download (Prebuilt Binaries — No Compilation Required)

Download the latest ready-to-run binary from **[GitHub Releases](https://github.com/storm8585/rsx/releases/latest)**:

- **Windows (`rsx-windows-x86_64.zip`):**
  Extract the `.zip` archive and run in PowerShell or CMD:
  ```powershell
  .\rsx.exe app.apk --output .\out_dir
  ```
- **Linux (`rsx-linux-x86_64.tar.gz`):**
  ```bash
  tar -xzf rsx-linux-x86_64.tar.gz
  chmod +x rsx
  ./rsx app.apk --output ./out_dir
  ```
- **macOS (`rsx-macos-arm64.tar.gz`):**
  ```bash
  tar -xzf rsx-macos-arm64.tar.gz
  chmod +x rsx
  ./rsx app.apk --output ./out_dir
  ```

---

### Build from Source (Optional)

If you prefer to build from source, clone the repository and build with Cargo (requires [Rust](https://rustup.rs/) 1.85+ / 2024 edition).

#### Linux / macOS

```bash
git clone https://github.com/storm8585/rsx.git
cd rsx
cargo build --release
```

The compiled binary will be at `./target/release/rsx`.  
Optionally install it into your `PATH`:

```bash
cargo install --path crates/rsx-cli
```

Run on Linux:

```bash
./target/release/rsx app.apk --output ./out_dir
```

#### Windows (PowerShell / CMD)

Make sure you have [Rust (rustup)](https://rustup.rs/) and the Visual Studio C++ Build Tools installed, then run:

```powershell
git clone https://github.com/storm8585/rsx.git
cd rsx
cargo build --release
```

The compiled binary will be at `.\target\release\rsx.exe`.  
Optionally install it globally into `%USERPROFILE%\.cargo\bin`:

```powershell
cargo install --path crates\rsx-cli
```

Run on Windows:

```powershell
.\target\release\rsx.exe app.apk --output .\out_dir
```

---

### Usage

```text
rsx [OPTIONS] <INPUT>...
```

**Options:**
- `-o, --output <DIR>` — Decompile and save sources to `<DIR>/sources` (uses streaming low-memory mode).
- `--lang <LANG>` — Output language: `auto` (default: `.kt` for Kotlin, `.java` for Java), `java`, or `kotlin`.
- `-j, --jobs <N>` — Number of worker threads (default: `clamp(cpus - 1, 1, 4)` to keep the desktop responsive).
- `-c, --classes` — List discovered classes and superclasses.
- `--dump <FILTER>` — Print decompiled source of classes matching `<FILTER>` to stdout.
- `-v, -vv` — Increase logging verbosity (`debug` / `trace`).

**Examples:**

```bash
# Decompile an APK (auto-detects Kotlin/Compose vs Java)
rsx app.apk --output ./out_dir

# Low-RAM / HDD friendly run with 2 worker threads
rsx -j 2 app.apk --output ./out_dir

# Force Java output for all classes
rsx app.apk --lang java --output ./out_java

# Inspect a single class to stdout
rsx app.apk --dump MainActivity

# Inspect a DEX and native .so together for JNI bindings
rsx classes.dex libnative.so
```

---

### Workspace Layout

- `crates/rsx-core` — Unified IR (`Program`, `ClassDef`, `MethodDef`, `BasicBlock`, `Instruction`, `Region`, `NativeLib`), type system, parallel pass `Pipeline` (`BlockSplitter` → `DomTree` → `Ssa` → `TypeInfer` → `ExprFold` → `ExtractFieldInit` → `Region` → `NestClasses`), and Java/Kotlin codegen (`SourceWriter`).
- `crates/rsx-dex` — Cached DEX parser (`header`, `string_ids` MUTF-8 with ASCII fast-path, `type_ids`, `proto_ids`, `field_ids`, `method_ids`, `class_defs`, `annotations` generics, `debug_info` param names) and Dalvik bytecode decoder.
- `crates/rsx-elf` — ELF32/ELF64 parser for `.so` libraries with `.dynsym`/`.symtab` and JNI export detection.
- `crates/rsx-apk` — APK/ZIP extractor loading `classes*.dex`, `lib/*/*.so`, and `resources.arsc`.
- `crates/rsx-cli` — Command-line interface (`rsx`).

---

### Development & Testing

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

---

### Status & Roadmap

`rsx` is actively being developed:
- [x] DEX / APK / ELF (`.so`) parsing and DEX ↔ JNI symbol matching
- [x] CFG, dominator tree, SSA (`Phi`), type inference, expression folding, and region structuring (`if/else if/else`, `while`, `do-while`, `switch`, `try/catch`, `synchronized`, `break`/`continue`)
- [x] Automatic Kotlin (`.kt`) + Jetpack Compose (`@Composable`) + `suspend` output
- [x] `resources.arsc` (`R.*`), `dalvik/annotation/Signature` generics, and `debug_info` parameter names
- [x] Low-memory streaming mode for 4 GB RAM / HDD systems
- [ ] Full `try/catch/finally` separation and `invoke-custom` (`makeConcatWithConstants`) lifting
- [ ] Native AArch64 / ARMv7 disassembly lifting and `JNI_OnLoad` (`RegisterNatives`) analysis

---

### Inspiration & Credits

- **Inspiration:** Architectural ideas, pass ordering, and region/simplification techniques were heavily inspired by **[jadx](https://github.com/skylot/jadx)** by skylot.
- **Developer:** [storm8585](https://github.com/storm8585) (`akhallabs@gmail.com`)
- **AI Assistance:** This project was designed and developed with AI assistance.

### License

Apache-2.0 — see [LICENSE](LICENSE) for details.
