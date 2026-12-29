fn main() {
    #[cfg(feature = "hardware-h264")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=src/mf_encoder.cpp");
        cc::Build::new().cpp(true).file("src/mf_encoder.cpp").std("c++17").compile("opendyv_mf");
        for lib in ["mfplat", "mfuuid", "ole32", "oleaut32", "uuid"] {
            println!("cargo:rustc-link-lib={lib}");
        }
    }
}
