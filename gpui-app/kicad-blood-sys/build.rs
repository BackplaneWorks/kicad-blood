fn main() {
    let header = "../../ffi/kicad_blood.h";
    println!("cargo:rerun-if-changed={header}");
    println!("cargo:rustc-check-cfg=cfg(blood_header)");
    if !std::path::Path::new(header).exists() {
        println!("cargo:warning=Blood header absent, bindings unavailable");
        return;
    }
    println!("cargo:rustc-cfg=blood_header");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    bindgen::Builder::default()
        .header(header)
        .allowlist_file(".*kicad_blood.h")
        .dynamic_library_name("Blood")
        .dynamic_link_require_all(true)
        .wrap_unsafe_ops(true)
        .generate()
        .expect("generate Blood bindings from ffi/kicad_blood.h")
        .write_to_file(out.join("bindings.rs"))
        .unwrap();
}
