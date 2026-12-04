fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.ico");
    println!("cargo:rerun-if-changed=app-paused.ico");
    println!("cargo:rerun-if-env-changed=LLVM_RC");
    let resource = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("app.res");
    let status = std::process::Command::new(std::env::var_os("LLVM_RC").expect("Set LLVM_RC"))
        .arg("/fo")
        .arg(&resource)
        .arg("app.rc")
        .status()
        .expect("Run LLVM resource compiler");
    assert!(status.success(), "Resource compilation failed");
    println!("cargo:rustc-link-arg-bin=kvm-compatibility=/SUBSYSTEM:WINDOWS,6.01");
    println!("cargo:rustc-link-arg-bin=kvm-compatibility=/MANIFEST:NO");
    println!("cargo:rustc-link-arg-bin=kvm-compatibility=/DEBUG:NONE");
    println!(
        "cargo:rustc-link-arg-bin=kvm-compatibility={}",
        resource.display()
    );
}
