use std::{env, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=RUSTC");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    println!("cargo:rustc-env=EDIT_RUSTC={}", env::var("RUSTC").unwrap());
    let output = Command::new("pkg-config")
        .args(["--libs-only-L", "cairo", "freetype2"])
        .output()
        .expect("pkg-config is required");
    assert!(
        output.status.success(),
        "Install Cairo and FreeType development libraries"
    );
    let text = String::from_utf8(output.stdout).unwrap();
    let paths =
        env::join_paths(text.split_whitespace().filter_map(|s| s.strip_prefix("-L"))).unwrap();
    println!("cargo:rustc-env=EDIT_LINK_DIRS={}", paths.to_string_lossy());
}
