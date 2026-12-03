use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

const PAGES: &str = include_str!("../../../../examples/ui_gallery/pages.txt");
const OPEN_SURFACES: &str = include_str!("../../../../examples/ui_gallery/open-surfaces.txt");

#[derive(clap::Args)]
pub(super) struct GalleryBaselineArgs {
    /// Output folder [default: examples/ui_gallery/baseline in the repository].
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,
    /// Print each planned PNG path without capturing anything.
    #[arg(long)]
    dry_run: bool,
}

pub(super) fn gallery_baseline(root: &Path, args: &GalleryBaselineArgs) -> io::Result<()> {
    let out = match &args.out {
        Some(out) => std::path::absolute(out)?,
        None => root.join("examples/ui_gallery/baseline"),
    };
    let _group = tracing::info_span!("gallery-baseline", dry_run = args.dry_run).entered();
    for appearance in ["light", "dark"] {
        let folder = out.join(appearance);
        if !args.dry_run {
            fs::create_dir_all(&folder)?;
        }
        for page in PAGES.lines().chain(OPEN_SURFACES.lines()) {
            let png = folder.join(format!("{page}.png"));
            if !args.dry_run {
                let status =
                    Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
                        .current_dir(root)
                        .args([
                            "run",
                            "--quiet",
                            "-p",
                            "screenshot",
                            "--",
                            "--view",
                            "gallery",
                            "--gallery",
                            page,
                            "--appearance",
                            appearance,
                            "--out",
                        ])
                        .arg(&png)
                        .status()?;
                if !status.success() {
                    return Err(io::Error::other(format!(
                        "capture for {page} in {appearance} failed ({status})"
                    )));
                }
            }
            println!("{}", png.display());
        }
    }
    Ok(())
}
