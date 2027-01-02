//! Builds the installer out of Kept's programs, each with its icon and its version.
//! Use: kept-pack <folder with the programs> <installer to write>

/// The licenses of everything that Kept is built with, each text once.
#[cfg(windows)]
fn licenses(root: &std::path::Path) -> Result<String, Box<dyn std::error::Error>> {
    use serde_json::Value;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;
    use std::process::Command;

    let run = |program: &str, args: &[&str]| -> Result<String, Box<dyn std::error::Error>> {
        let out = Command::new(program).args(args).current_dir(root).output()?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into());
        }
        Ok(String::from_utf8(out.stdout)?)
    };
    let host = run("rustc", &["--print", "host-tuple"])?;
    let args = ["metadata", "--format-version", "1", "--locked", "--filter-platform", host.trim()];
    let all: Value = serde_json::from_str(&run("cargo", &args)?)?;
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let needs: BTreeMap<String, Vec<String>> = list(&all["resolve"]["nodes"])
        .iter()
        .map(|n| {
            // Tools that only help to build or to test are not in the programs.
            let used = |d: &Value| list(&d["dep_kinds"]).iter().any(|k| k["kind"].is_null());
            let deps = list(&n["deps"]).iter().filter(|d| used(d)).map(|d| text(&d["pkg"])).collect();
            (text(&n["id"]), deps)
        })
        .collect();
    let mut todo: Vec<String> = list(&all["workspace_members"]).iter().map(text).collect();
    let own: BTreeSet<String> = todo.iter().cloned().collect();
    let mut found = BTreeSet::new();
    while let Some(id) = todo.pop() {
        if found.insert(id.clone()) {
            todo.extend(needs.get(&id).cloned().unwrap_or_default());
        }
    }
    let mut texts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut names = vec![];
    for p in list(&all["packages"]) {
        let id = text(&p["id"]);
        if !found.contains(&id) || own.contains(&id) {
            continue;
        }
        let name = format!("{} {}", text(&p["name"]), text(&p["version"]));
        names.push(format!("{name}: {} {}", text(&p["license"]), text(&p["repository"])));
        let manifest = text(&p["manifest_path"]);
        for f in std::fs::read_dir(Path::new(&manifest).parent().ok_or("no folder")?)? {
            let f = f?;
            let file = f.file_name().to_string_lossy().to_uppercase();
            let legal = ["LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE"];
            if legal.iter().any(|l| file.starts_with(l)) && f.path().is_file() {
                let words = String::from_utf8_lossy(&std::fs::read(f.path())?).replace("\r\n", "\n");
                texts.entry(words.trim().to_string()).or_default().push(name.clone());
            }
        }
    }
    names.sort();
    let line = "-".repeat(80);
    let mut out = format!(
        "Kept is built with the work of many others. Thank you.\n\n\
         Kept itself: LICENSE.txt. The voice models by Ceva: LICENSE-DPDFNet.txt.\n\
         Most icons: Material Icons by Google, Apache License 2.0, changed in places.\n\
         The Rust standard library: MIT or Apache License 2.0, https://github.com/rust-lang/rust\n\n{}\n",
        names.join("\n")
    );
    for (words, who) in texts {
        out += &format!("\n{line}\n{}\n{line}\n\n{words}\n", who.join(", "));
    }
    Ok(out)
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use kept_setup::install::{RECORDER, WINDOW};
    use kept_setup::{package, stamp};
    use std::path::{Path, PathBuf};

    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [from, to] = &args[..] else { return Err("use: kept-pack <programs> <installer>".into()) };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let icon = std::fs::read(root.join("crates/kept-recorder/assets/tray.ico"))?;
    // Works on copies, so that the originals can be packed again.
    let stamped = |name: &str, about: &str| -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let copy = std::env::temp_dir().join(format!("kept-pack-{}-{name}", std::process::id()));
        std::fs::copy(from.join(name), &copy)?;
        stamp::stamp(&copy, &icon, about)?;
        let data = std::fs::read(&copy)?;
        std::fs::remove_file(&copy)?;
        Ok(data)
    };
    let files = [
        (RECORDER, stamped(RECORDER, "Kept")?),
        (WINDOW, stamped(WINDOW, "Kept")?),
        ("LICENSE.txt", std::fs::read(root.join("LICENSE"))?),
        ("LICENSE-DPDFNet.txt", std::fs::read(root.join("crates/kept-voice/models/LICENSE"))?),
        ("LICENSE-others.txt", licenses(&root)?.into_bytes()),
    ];
    let all = package::pack(&stamped("kept-setup.exe", "Kept Setup")?, &files)?;
    std::fs::write(to, &all)?;
    println!("{}: {:.1} MB", to.display(), all.len() as f64 / 1e6);
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
