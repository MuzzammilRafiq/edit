use crate::plan::identifier;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Default, Serialize, Deserialize)]
pub struct Options {
    pub selection: String,
    pub out: Option<PathBuf>,
    pub require_previewed: bool,
}

impl Options {
    // Reject malformed commands before they can supersede another preview.
    pub fn parse(mode: &str, args: Vec<String>) -> Result<Self> {
        let mut opt = Self::default();
        for arg in args {
            if mode == "export" && arg == "--require-previewed" && !opt.require_previewed {
                opt.require_previewed = true;
            } else if mode == "stills"
                && let Some(path) = arg.strip_prefix("--out=")
            {
                ensure!(
                    opt.out.is_none() && !path.is_empty(),
                    "Invalid or duplicate output directory"
                );
                opt.out = Some(path.into());
            } else {
                let valid = if let Some(id) = arg.strip_prefix("--scene=") {
                    identifier(id)
                } else if let Some(range) = arg.strip_prefix("--range=") {
                    range.split_once(':').is_some_and(
                        |(a, b)| matches!((a.parse::<u64>(),b.parse::<u64>()),(Ok(a),Ok(b)) if a<b),
                    )
                } else if let Some(list) = arg.strip_prefix("--at=") {
                    mode == "stills" && list.split(',').all(|i| i.parse::<u64>().is_ok())
                } else {
                    false
                };
                ensure!(
                    mode != "check" && opt.selection.is_empty() && valid,
                    "Invalid argument {arg}"
                );
                opt.selection = arg;
            }
        }
        Ok(opt)
    }
}
