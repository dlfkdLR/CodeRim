#[path = "../../platform/windows/packaging/resources.rs"]
mod resources;

fn main() {
    resources::embed("coderim-desktop", "CodeRim.exe", "CodeRim");
}
