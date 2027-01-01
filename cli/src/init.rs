//! Create a project. Everything an agent needs is inside the new folder.
use anyhow::{Context, Result, bail, ensure};
use edit_film::host::{extension, frames, identifier, number, probe};
use std::{
    collections::BTreeMap,
    fmt::Write,
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const INTER: &[u8] = include_bytes!("../../template/assets/fonts/inter.woff2");
const FILES: [(&str, &str); 8] = [
    ("AGENTS.md", include_str!("../../template/AGENTS.md")),
    ("CLAUDE.md", include_str!("../../template/CLAUDE.md")),
    (".gitignore", include_str!("../../template/gitignore")),
    (
        ".cargo/config.toml",
        include_str!("../../template/cargo-config.toml"),
    ),
    (
        ".agents/skills/make-video/SKILL.md",
        include_str!("../../template/.agents/skills/make-video/SKILL.md"),
    ),
    (
        "assets/fonts/OFL-inter.txt",
        include_str!("../../template/assets/fonts/OFL-inter.txt"),
    ),
    ("Cargo.toml", include_str!("../../template/Cargo.toml.in")),
    // Start with the library versions Edit was tested with.
    ("Cargo.lock", include_str!("../../Cargo.lock")),
];

struct Import {
    source: PathBuf,
    id: String,
    kind: &'static str,
    file: String,
}

pub fn create(target: &Path, sources: &[String]) -> Result<()> {
    // Read every source first, so a bad file leaves nothing behind.
    let (imports, code) = import(sources)?;
    let existed = target.exists();
    if existed {
        ensure!(
            fs::read_dir(target)?.all(|entry| entry
                .is_ok_and(|e| matches!(e.file_name().to_str(), Some(".git" | ".DS_Store")))),
            "{} already contains files",
            target.display()
        );
    } else {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        // Only roll back a directory this invocation created.
        fs::create_dir(target)?;
    }
    let root = target.canonicalize()?;
    let result = fill(&root, &imports, &code);
    if result.is_err() && !existed {
        let _ = fs::remove_dir_all(&root);
    }
    result?;
    println!(
        "Created {}\n\nOpen this folder in your coding agent and describe the video you want.",
        root.display()
    );
    Ok(())
}

/// Plan the copies and write a first film that plays every video in order.
fn import(sources: &[String]) -> Result<(Vec<Import>, Option<String>)> {
    let mut imports = Vec::new();
    let mut counts = BTreeMap::new();
    let mut format = None;
    let mut scenes = String::new();
    for source in sources {
        let path = Path::new(source);
        let meta = path
            .metadata()
            .with_context(|| format!("Cannot read {source}"))?;
        ensure!(meta.is_file() && meta.len() > 0, "Invalid file {source}");
        let info = probe(path)?;
        let (kind, prefix, dir) = match info["kind"].as_str() {
            Some("video") => ("video", "take", "footage"),
            Some("audio") => ("audio", "audio", "audio"),
            Some("image") => ("image", "image", "images"),
            Some("font") => ("font", "font", "fonts"),
            _ => bail!("Unsupported file {source}"),
        };
        let count = counts.entry(kind).or_insert(0);
        *count += 1;
        let id = format!("{prefix}{count}");
        if kind == "video" {
            if format.is_none() {
                let size = serde_json::from_value::<[u32; 2]>(info["size"].clone())?
                    .map(|n| n.max(4).div_ceil(2) * 2);
                let rate = serde_json::from_value(info["rate"].clone()).unwrap_or([30, 1]);
                format = Some((size, rate));
            }
            let seconds = number(&info["duration"]).context("Missing duration")?;
            let length = frames(seconds, format.unwrap().1);
            writeln!(
                scenes,
                "        .scene(Scene::new({id:?}, {length}).clip(Clip::new({id:?}, 0)))"
            )?;
        }
        imports.push(Import {
            source: path.into(),
            file: format!("{dir}/{id}.{}", extension(path)),
            id,
            kind,
        });
    }
    let Some((size, rate)) = format else {
        return Ok((imports, None));
    };
    let mut code = format!(
        "use edit_film::{{Clip, Film, Result, Scene}};\n\nfn main() -> Result<()> {{\n    edit_film::main(film)\n}}\n\nfn film() -> Film {{\n    Film::new({size:?}, {rate:?})\n        .asset(\"Inter\", \"font\", \"fonts/inter.woff2\")\n"
    );
    for i in &imports {
        writeln!(
            code,
            "        .asset({:?}, {:?}, {:?})",
            i.id, i.kind, i.file
        )?;
    }
    code.push_str(&scenes);
    code.push_str("}\n");
    Ok((imports, Some(code)))
}

fn fill(root: &Path, imports: &[Import], code: &Option<String>) -> Result<()> {
    let name = root
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| identifier(n) && n.starts_with(|c: char| c.is_ascii_alphabetic()))
        .context("Start the folder name with a letter and use only letters, numbers, - and _")?;
    // Edit is not published yet, so projects build against the source it came from.
    let library = Path::new(env!("CARGO_MANIFEST_DIR")).with_file_name("film");
    ensure!(
        library.join("Cargo.toml").is_file(),
        "Edit's source has moved from {}. Build `edit` again",
        library.display()
    );
    for dir in ["footage", "audio", "images", "fonts"] {
        fs::create_dir_all(root.join("assets").join(dir))?;
    }
    for dir in [
        ".cargo",
        ".agents/skills/make-video",
        ".claude/skills",
        "src",
    ] {
        fs::create_dir_all(root.join(dir))?;
    }
    for (path, text) in FILES {
        let text = if path == "Cargo.toml" {
            text.replace("${name}", name)
                .replace("\"${library}\"", &format!("{:?}", library))
        } else {
            text.to_owned()
        };
        fs::write(root.join(path), text)?;
    }
    symlink(
        "../../.agents/skills/make-video",
        root.join(".claude/skills/make-video"),
    )?;
    fs::write(root.join("assets/fonts/inter.woff2"), INTER)?;
    for i in imports {
        fs::copy(&i.source, root.join("assets").join(&i.file))
            .with_context(|| format!("Copying {}", i.source.display()))?;
    }
    if let Some(code) = code {
        fs::write(root.join("src/main.rs"), code)?;
    } else {
        fs::write(
            root.join("src/main.rs"),
            include_str!("../../template/src/main.rs"),
        )?;
        fs::write(
            root.join("src/opening.rs"),
            include_str!("../../template/src/opening.rs").replace("${name}", name),
        )?;
    }
    // History is useful but optional, and a parent repository already provides it.
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(root)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    if !git(&["rev-parse", "--is-inside-work-tree"]) {
        git(&["init", "--quiet"]);
    }
    Ok(())
}
