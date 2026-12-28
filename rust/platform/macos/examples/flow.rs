//! Standalone native-control fixture. The desktop --self-test-flow command
//! replaces this deterministic reducer with its isolated real engine.
#[cfg(target_os = "macos")]
fn main() -> Result<(), String> {
    use coderim_presentation::{Bar, Chart, DesktopAction as A, DesktopState, Ring, Row, Section};
    let steps = [
        A::SelectProvider("codex".into()),
        A::Connect("codex".into()),
        A::Command("halt".into()),
        A::Command("retry".into()),
        A::OpenSection(Section::Providers),
        A::SelectProvider("claude".into()),
        A::Connect("claude".into()),
        A::OpenSection(Section::Usage),
    ];
    let frame = |index: usize| {
        let mut state = DesktopState {
            section: Section::Providers,
            ..Default::default()
        };
        if let Some(action) = steps.get(index) {
            state.rows.push(Row {
                title: "Provider".into(),
                detail: "Synthetic".into(),
                action: Some(action.clone()),
            });
        } else {
            state = DesktopState::sample();
            state.rings.push(Ring {
                id: "claude".into(),
                label: "Claude".into(),
                ..Default::default()
            });
            state.chart = Some(Chart {
                title: "Daily tokens".into(),
                bars: vec![Bar {
                    label: "01/15".into(),
                    value: 1200,
                    ..Default::default()
                }],
            });
        }
        state
    };
    let mut index = 0;
    coderim_macos::verify_flow(frame(index), &steps, |_| {
        index += 1;
        Ok(frame(index))
    })
}

#[cfg(not(target_os = "macos"))]
fn main() {}
