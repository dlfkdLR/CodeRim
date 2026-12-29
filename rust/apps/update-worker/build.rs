#[path = "../../platform/windows/packaging/resources.rs"]
mod resources;

fn main() {
    resources::embed(
        "coderim-update-worker",
        "CodeRim.UpdateWorker.exe",
        "CodeRim Update Worker",
    );
}
