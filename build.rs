use std::process::Command;

fn main() {
    for path in [
        "LICENSE",
        "ui",
        "package.json",
        "package-lock.json",
        "tsconfig.json",
        "docs/third-party.md",
        "src/workbench.html",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let status = Command::new("node")
        .arg("ui/build.mjs")
        .arg(std::env::var_os("OUT_DIR").unwrap())
        .status()
        .expect("Install Node.js and run npm ci --ignore-scripts to build the Workbench");
    assert!(
        status.success(),
        "Workbench build failed. Check npm ci --ignore-scripts and npm run check."
    );
}
