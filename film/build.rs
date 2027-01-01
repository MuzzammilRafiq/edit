fn main() {
    println!("cargo:rustc-check-cfg=cfg(has_libav)");
    println!("cargo:rerun-if-changed=src/libav_decoder.c");

    let libs = ["libavformat", "libavcodec", "libswscale", "libavutil"];
    let mut probed = Vec::with_capacity(libs.len());
    for lib in libs {
        match pkg_config::Config::new().cargo_metadata(false).probe(lib) {
            Ok(info) => probed.push(info),
            Err(_) => return,
        }
    }

    let mut build = cc::Build::new();
    build.file("src/libav_decoder.c").opt_level(3).warnings(false);
    for info in &probed {
        for inc in &info.include_paths {
            build.include(inc);
        }
    }
    build.compile("edit_libav");

    for lib in libs {
        let _ = pkg_config::Config::new().probe(lib);
    }
    println!("cargo:rustc-cfg=has_libav");
}
