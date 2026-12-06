fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest::embed_manifest(embed_manifest::new_manifest("BatterySight"))
            .expect("unable to embed the application manifest");
        embed_resource::compile("batterysight.rc", embed_resource::NONE)
            .manifest_required()
            .expect("unable to embed the icon");
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=batterysight.rc");
    println!("cargo:rerun-if-changed=../../assets/icon/batterysight.ico");
}
