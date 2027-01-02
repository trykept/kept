//! Stands in for a C compiler, for assembly files only: rustc assembles them.
//!
//! The voice model's library has parts in assembly. The Windows GNU toolchain that Rust
//! installs comes without a program that can read them. setup-toolchain.ps1 builds this one.

use std::process::{exit, Command};
use std::{env, fs};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let source = args.iter().find(|s| s.to_lowercase().ends_with(".s"));
    let out = args.iter().position(|s| s == "-o").and_then(|n| args.get(n + 1));
    let (Some(source), Some(out)) = (source, out) else {
        eprintln!("only assembly files can be built without a C compiler");
        exit(1)
    };
    let text = fs::read_to_string(source).expect("the assembly file cannot be read");
    if text.lines().any(|l| l.trim_start().starts_with("#include <") || l.trim_start().starts_with("#if")) {
        eprintln!("{source} needs a real C compiler");
        exit(1)
    }
    let wrapped = format!("{out}.rs");
    let code = format!(
        "#![no_std]\n#![crate_type=\"lib\"]\n\
         core::arch::global_asm!(r####\"{text}\"####, options(att_syntax, raw));\n"
    );
    fs::write(&wrapped, code).expect("the wrapped file cannot be written");
    // Allows every instruction. The library asks the processor what it has before using them.
    let done = Command::new("rustc")
        .args(["--emit=obj", "-Ccodegen-units=1", "-Cpanic=abort", "-Ctarget-cpu=sapphirerapids"])
        .args(["-Ctarget-feature=+avxvnni", "--crate-name=asm", "-o", out, &wrapped])
        .env_remove("RUSTFLAGS")
        .status()
        .expect("rustc cannot be started");
    exit(done.code().unwrap_or(1))
}
