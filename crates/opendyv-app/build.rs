fn main() {
    println!("cargo::rerun-if-changed=opendyv.manifest");
    if std::env::var_os("CARGO_FEATURE_PORTABLE_MCP").is_some()
        && std::env::var("TARGET").is_ok_and(|target| target.ends_with("-windows-gnu"))
    {
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        // Prefer static archives for OpenH264 without changing other workspace binaries.
        for lib in ["libstdc++.a", "libwinpthread.a"] {
            let output = std::process::Command::new("gcc").arg(format!("-print-file-name={lib}")).output().unwrap();
            let path = String::from_utf8(output.stdout).unwrap();
            assert!(output.status.success() && std::path::Path::new(path.trim()).is_file(), "missing {lib}");
            std::fs::copy(path.trim(), out.join(lib)).unwrap();
        }
        println!("cargo::rustc-link-search=native={}", out.display());
        println!("cargo::rustc-link-arg-bin=opendyv=-static-libgcc");
    }
    if std::env::var("TARGET").is_ok_and(|target| target.ends_with("-windows-msvc")) {
        let root = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo::rustc-link-arg-bin=opendyv=/MANIFEST:EMBED");
        println!("cargo::rustc-link-arg-bin=opendyv=/MANIFESTINPUT:{root}/opendyv.manifest");
    }
}
