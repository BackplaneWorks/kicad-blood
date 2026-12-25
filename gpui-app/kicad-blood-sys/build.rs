//! The bindings are kept in bindings.rs, so that building needs no libclang.
//! After a change of ffi/kicad_blood.h, write them again on a 64-bit machine:
//! `BLOOD_REGEN_BINDINGS=1 cargo check -p kicad-blood-sys` in gpui-app.
fn main() {
    let header = "../../ffi/kicad_blood.h";
    let kept = "bindings.rs";
    println!("cargo:rerun-if-changed={header}");
    println!("cargo:rerun-if-changed={kept}");
    println!("cargo:rerun-if-env-changed=BLOOD_REGEN_BINDINGS");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("bindings.rs");
    let fingerprint = std::fs::read_to_string(header)
        .unwrap()
        .replace("\r\n", "\n")
        .bytes()
        .fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        });
    let stamp = format!("// kicad_blood.h {fingerprint:016x}");
    let regenerate = std::env::var("BLOOD_REGEN_BINDINGS").as_deref() == Ok("1");
    // The kept ones hold for every 64-bit system: the ABI has fixed-width fields.
    let wide = std::env::var("CARGO_CFG_TARGET_POINTER_WIDTH").as_deref() == Ok("64");
    if wide && !regenerate {
        let source = std::fs::read_to_string(kept).unwrap_or_default();
        assert_eq!(
            source.lines().next(),
            Some(stamp.as_str()),
            "bindings.rs is not of this ffi/kicad_blood.h: run BLOOD_REGEN_BINDINGS=1 cargo check -p kicad-blood-sys in gpui-app"
        );
        std::fs::write(out, source).unwrap();
        return;
    }
    bindgen::Builder::default()
        .header(header)
        .derive_default(true)
        .allowlist_file(".*kicad_blood.h")
        .dynamic_library_name("Blood")
        .dynamic_link_require_all(true)
        .wrap_unsafe_ops(true)
        .generate()
        .expect("generate Blood bindings from ffi/kicad_blood.h")
        .write_to_file(&out)
        .unwrap();
    if wide {
        let source = std::fs::read_to_string(&out).unwrap();
        std::fs::write(kept, format!("{stamp}\n{source}")).unwrap();
    }
}
