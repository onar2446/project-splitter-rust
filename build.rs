use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest = fs::read("app.manifest").expect("read Windows manifest");
    // Standard Win32 .res records: null header, then RT_MANIFEST / ID 1.
    let mut resource = Vec::new();
    for data in [&[][..], manifest.as_slice()] {
        let kind = if data.is_empty() { 0u16 } else { 24u16 };
        resource.extend_from_slice(&(data.len() as u32).to_le_bytes());
        resource.extend_from_slice(&32u32.to_le_bytes());
        for word in [0xffffu16, kind, 0xffff, if kind == 0 { 0 } else { 1 }] {
            resource.extend_from_slice(&word.to_le_bytes());
        }
        resource.extend_from_slice(&0u32.to_le_bytes());
        resource.extend_from_slice(&0u16.to_le_bytes()); // memory flags
        resource.extend_from_slice(&0u16.to_le_bytes()); // neutral language
        resource.extend_from_slice(&0u32.to_le_bytes());
        resource.extend_from_slice(&0u32.to_le_bytes());
        resource.extend_from_slice(data);
        while resource.len() % 4 != 0 {
            resource.push(0);
        }
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let res = out.join("app.res");
    fs::write(&res, resource).expect("write manifest resource");
    let linked = if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        let object = out.join("app.o");
        let compiler = env::var_os("WINDRES").unwrap_or_else(|| "windres".into());
        let status = Command::new(compiler)
            .args(["-J", "res", "-O", "coff", "-i"])
            .arg(&res)
            .arg("-o")
            .arg(&object)
            .status()
            .expect("run windres (set WINDRES if needed)");
        assert!(
            status.success(),
            "windres failed to compile manifest resource"
        );
        object
    } else {
        res
    };
    println!(
        "cargo:rustc-link-arg-bin=project-splitter-gui={}",
        linked.display()
    );
}
