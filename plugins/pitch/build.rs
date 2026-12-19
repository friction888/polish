//! Builds the WORLD vocoder (modified BSD, M. Morise) from `world/src`.

const WORLD_SOURCES: [&str; 9] =
    ["cheaptrick", "common", "d4c", "dio", "fft", "harvest", "matlabfunctions", "stonemask", "synthesis"];

fn main() {
    let mut build = cc::Build::new();
    build.cpp(true).include("world/src").opt_level(2).warnings(false);
    for name in WORLD_SOURCES {
        let path = format!("world/src/{name}.cpp");
        println!("cargo:rerun-if-changed={path}");
        build.file(path);
    }
    build.compile("world");
}
