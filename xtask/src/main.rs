//! `cargo xtask bundle <package>... [cargo args]`.
//!
//! nice-plug-xtask changes to the *outermost* folder with a Cargo.toml, which is the main checkout
//! when this runs from a worktree under `.claude/worktrees/`. So `bundle` is handled here, from this
//! workspace's own root; other commands go to nice-plug-xtask unchanged.

use std::path::Path;

fn main() -> nice_plug_xtask::Result<()> {
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask lives in the workspace");
    std::env::set_current_dir(workspace_root)?;

    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("bundle") {
        return nice_plug_xtask::main();
    }
    let (packages, cargo_args): (Vec<String>, Vec<String>) = {
        let rest: Vec<String> = args.filter(|arg| arg != "-p").collect();
        let first_option = rest.iter().position(|arg| arg.starts_with('-')).unwrap_or(rest.len());
        (rest[..first_option].to_vec(), rest[first_option..].to_vec())
    };
    if packages.is_empty() {
        eprintln!("usage: cargo xtask bundle <package>... [cargo args]");
        std::process::exit(2);
    }
    nice_plug_xtask::build(&packages, &cargo_args)?;
    let target_dir = workspace_root.join("target");
    for package in &packages {
        nice_plug_xtask::bundle(&target_dir, package, &cargo_args, false)?;
    }
    Ok(())
}
