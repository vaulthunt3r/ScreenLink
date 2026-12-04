use std::{
    env,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    for item in fs::read_dir(dir).unwrap() {
        let path = item.unwrap().path();
        if path.is_dir() {
            collect(&path, files);
        } else {
            files.push(path);
        }
    }
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let version = manifest
        .lines()
        .find_map(|s| s.strip_prefix("version = \""))
        .unwrap()
        .trim_end_matches('"');
    let base = format!("ScreenLink-{version}-x64");
    let dir = root.join("dist").join(&base);
    let msi = root.join("dist").join(format!("{base}.msi"));
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed={}", msi.display());
    println!("cargo:rerun-if-changed={}", dir.display());
    for file in [
        "app.ico",
        "Cargo.toml",
        "setup/setup.rc.in",
        "setup/setup.manifest",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(file).display());
    }
    let mut files = [
        "ScreenLink.exe",
        "README.txt",
        "README-RU.txt",
        "THIRD-PARTY-NOTICES.txt",
    ]
    .map(|v| dir.join(v))
    .to_vec();
    collect(&dir.join("licenses"), &mut files);
    files[4..].sort();
    let mut code = format!("pub const VERSION:&str={version:?};\npub const MSI:&[u8]=include_bytes!({msi:?});\npub const FILES:&[(&str,&[u8])]=&[\n");
    for file in files {
        let rel = file.strip_prefix(&dir).unwrap().to_str().unwrap();
        writeln!(&mut code, "({rel:?}, include_bytes!({file:?})),").unwrap();
    }
    code.push_str("];");
    fs::write(out.join("payload.rs"), code).unwrap();
    let res = out.join("setup.res");
    let resource_script = out.join("setup.rc");
    let source = fs::read_to_string(root.join("setup/setup.rc.in")).unwrap();
    let numeric = format!("{},0", version.replace('.', ","));
    fs::write(
        &resource_script,
        source
            .replace("@NUMERIC@", &numeric)
            .replace("@VERSION@", version),
    )
    .unwrap();
    let ok = Command::new(env::var_os("LLVM_RC").unwrap())
        .current_dir(root)
        .args(["/fo"])
        .arg(&res)
        .arg(resource_script)
        .status()
        .unwrap();
    assert!(ok.success());
    for arg in [
        "/SUBSYSTEM:WINDOWS,6.01",
        "/MANIFEST:NO",
        "/DEBUG:NONE",
        res.to_str().unwrap(),
    ] {
        println!("cargo:rustc-link-arg={arg}");
    }
}
