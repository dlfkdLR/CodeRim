#![cfg_attr(windows, windows_subsystem = "windows")]
//! Preview entry point. The native event loop always lives on the main thread.
#![forbid(unsafe_code)]
#[cfg(any(target_os = "macos", windows, test))]
mod engine;
mod erasure;
mod offline;
mod recovery;
#[cfg(target_os = "macos")]
use coderim_macos as shell;
#[cfg(windows)]
use coderim_windows as shell;

#[cfg(any(target_os = "macos", windows))]
fn main() -> Result<(), String> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    match args.first().and_then(|s| s.to_str()) {
        None if args.is_empty() => engine::run(),
        Some("--self-test") => shell::self_test(),
        #[cfg(target_os = "macos")]
        Some("--self-test-layout") if args.len() == 2 => {
            engine::flow::layout(std::path::PathBuf::from(&args[1])).map_err(|e| e.to_string())
        }
        Some("--run-selected") if args.len() == 2 => {
            engine::tools::run_selected(args[1].to_str().ok_or("Unknown tool")?)
        }
        Some("--self-test-flow" | "--self-test-catalog")
            if (args[0] == "--self-test-flow" && args.len() == 2)
                || (args[0] == "--self-test-catalog" && args.len() == 3) =>
        {
            engine::flow::exercise(
                std::path::PathBuf::from(&args[1]),
                coderim_contracts::Profile::native(),
                args.get(2).map(std::path::PathBuf::from),
                |initial, steps, update| shell::verify_flow(initial, steps, update),
            )
            .map_err(|e| e.to_string())
        }
        Some("--preview") => {
            use coderim_presentation::{DesktopAction, DesktopState};
            use std::sync::mpsc;
            let (action, events) = mpsc::channel();
            let (updates, frames) = mpsc::channel();
            let mut state = DesktopState::sample();
            let initial = state.clone();
            let task = std::thread::spawn(move || {
                while let Ok(action) = events.recv() {
                    match action {
                        DesktopAction::Quit => break,
                        DesktopAction::SetEdge(edge) => state.edge = edge,
                        DesktopAction::SetSize(size) => state.size = size,
                        DesktopAction::ToggleHover => state.hover = !state.hover,
                        DesktopAction::ToggleVisible => state.visible = !state.visible,
                        DesktopAction::ToggleAlerts => state.alerts = !state.alerts,
                        DesktopAction::SetPrivacy(enabled) => state.privacy = enabled,
                        DesktopAction::OpenSection(section) => state.section = section,
                        DesktopAction::SetOffset(offset) => {
                            state.offset = offset.clamp(-1.0, 1.0);
                            state.macos_offset_points = None;
                            state.windows_position.offset_dip = None;
                        }
                        DesktopAction::SetMacOffset(points) if points.is_finite() => {
                            state.macos_offset_points = Some(points);
                        }
                        DesktopAction::SetWindowsPosition(position) if position.valid() => {
                            state.windows_position = position;
                        }
                        _ => continue,
                    }
                    if updates.send(state.clone()).is_err() {
                        break;
                    }
                }
            });
            let result = shell::run(initial, action.clone(), frames);
            let _ = action.send(DesktopAction::Quit);
            task.join().map_err(|_| "preview task failed")?;
            result
        }
        _ => offline::run(args).map_err(|e| e.to_string()),
    }
}
#[cfg(not(any(target_os = "macos", windows)))]
fn main() -> Result<(), String> {
    offline::run(std::env::args_os().skip(1).collect()).map_err(|e| e.to_string())
}
