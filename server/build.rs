//! Put the built player inside the program, so a project needs no web files.
use std::{env, fmt::Write, fs, path::Path};

fn main() {
    let root = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("../build/web");
    let root = root
        .canonicalize()
        .expect("Build the player first with `npm run build:web`");
    let mut code = String::from("pub const FILES: &[(&str, &[u8])] = &[\n");
    for dir in [root.clone(), root.join("assets")] {
        println!("cargo:rerun-if-changed={}", dir.display());
        let mut paths: Vec<_> = fs::read_dir(dir)
            .expect("Missing player files")
            .map(|entry| entry.unwrap().path())
            .collect();
        paths.sort();
        for path in paths {
            if path.is_file() {
                let name = path.strip_prefix(&root).unwrap();
                writeln!(code, "    ({name:?}, include_bytes!({path:?})),").unwrap();
            }
        }
    }
    code.push_str("];\n");
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("web.rs"),
        code,
    )
    .unwrap();
}
