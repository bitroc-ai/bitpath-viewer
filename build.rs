fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/bitpath.rc");
    println!("cargo:rerun-if-changed=assets/bitpath.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/bitpath.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed the BitPath icon in the Windows executable");
    }
}
