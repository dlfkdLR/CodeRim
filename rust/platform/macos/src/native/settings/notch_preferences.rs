//! Native edge, size and preview controls sit next to the placement menu.
use super::*;

pub(super) fn placement_row(row: &Row) -> bool {
    matches!(&row.action, Some(DesktopAction::Command(key)) if key == "placement")
}

impl Page {
    pub(super) fn notch_position(&mut self, model: &DesktopState) {
        let ko = model.ko;
        self.group(
            localized(ko, "위치", "Edge"),
            &[
                (
                    localized(ko, "왼쪽", "Left"),
                    DesktopAction::SetEdge(Edge::Left),
                    model.edge == Edge::Left,
                ),
                (
                    localized(ko, "오른쪽", "Right"),
                    DesktopAction::SetEdge(Edge::Right),
                    model.edge == Edge::Right,
                ),
                (
                    localized(ko, "위쪽", "Top"),
                    DesktopAction::SetEdge(Edge::Top),
                    model.edge == Edge::Top,
                ),
                (
                    localized(ko, "아래쪽", "Bottom"),
                    DesktopAction::SetEdge(Edge::Bottom),
                    model.edge == Edge::Bottom,
                ),
            ],
        );
        self.group(
            localized(ko, "크기", "Size"),
            &[
                (
                    localized(ko, "작게", "Small"),
                    DesktopAction::SetSize(Size::Small),
                    model.size == Size::Small,
                ),
                (
                    localized(ko, "중간", "Medium"),
                    DesktopAction::SetSize(Size::Medium),
                    model.size == Size::Medium,
                ),
                (
                    localized(ko, "크게", "Large"),
                    DesktopAction::SetSize(Size::Large),
                    model.size == Size::Large,
                ),
            ],
        );
        self.preview(model);
        self.row(&Row {
            title: localized(ko, "가운데로 이동", "Center on edge").into(),
            detail: localized(
                ko,
                "Option을 누른 채 노치를 드래그하면 위치가 바뀝니다.",
                "Hold Option and drag the notch to reposition it.",
            )
            .into(),
            action: Some(DesktopAction::SetOffset(0.)),
        });
    }
}
