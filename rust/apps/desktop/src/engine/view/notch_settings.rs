//! Notch and notifications preferences.
use super::*;

impl App {
    fn task_alert_options(&self, r: &mut Rows) {
        let p = &self.prefs;
        let mac = self.paths.profile == Profile::Mac;
        if mac {
            if !p.completion {
                return;
            }
            r.group("작업 알림 방식", "Task alert options");
        }
        r.toggle(
            "작업 알림 때 노치 펼치기",
            "Expand on task alerts",
            p.peek_on_completion,
            "completion-peek",
        );
        if mac {
            r.toggle(
                "작업 알림 배너",
                "Task notification banners",
                p.completion_banners,
                "completion-banners",
            );
            if !p.play_sound {
                return;
            }
            r.cmd(
                "작업 완료음",
                "Completion sound",
                &p.finished_chime,
                "finished-chime",
            );
            r.cmd(
                "입력 대기음",
                "Needs input sound",
                &p.waiting_chime,
                "waiting-chime",
            );
        } else {
            r.toggle("알림 소리", "Sound", p.play_sound, "sound");
        }
        r.toggle(
            "하위 에이전트 소리",
            "Subagent sounds",
            p.child_sound,
            "child-sound",
        );
    }

    pub(super) fn notch(&self, r: &mut Rows) {
        let p = &self.prefs;
        let mac = self.paths.profile == Profile::Mac;
        if mac {
            r.group("표시 및 알림", "Visibility and alerts");
        } else {
            r.group("표시 방식", "Visibility");
        }
        r.row(
            self.text("노치 표시", "Show notch"),
            r.on(p.visible),
            Some(Action::ToggleVisible),
        );
        r.row(
            self.text(
                if mac {
                    "포인터를 올리면 펼치기"
                } else {
                    "호버 시 펼치기"
                },
                "Expand on hover",
            ),
            r.on(p.hover),
            Some(Action::ToggleHover),
        );
        if !mac {
            r.group("작업 알림", "Task alerts");
        }
        r.toggle(
            "작업 완료·입력 대기 알림",
            "Completion and input alerts",
            p.completion,
            "completion",
        );
        if mac {
            // Limit and recovery notifications share the sound preference.
            r.toggle(
                "알림을 받을 때 소리 재생",
                "Play sounds for enabled alerts",
                p.play_sound,
                "sound",
            );
        } else {
            self.task_alert_options(r);
        }
        r.row(
            if mac {
                self.text(
                    "한도 알림 · 80%, 100% 사용 시",
                    "Limit alerts at 80% and 100% used",
                )
            } else {
                self.text("한도 알림", "Limit alerts")
            },
            r.on(p.thresholds),
            Some(Action::ToggleAlerts),
        );
        if mac {
            if !p.visible {
                r.info(
                    "노치 숨김",
                    "Notch hidden",
                    self.text(
                        "노치만 숨깁니다. 알림과 iPhone 공유 설정은 유지됩니다.",
                        "Notifications and iPhone sharing keep their current settings.",
                    ),
                );
            }
            self.task_alert_options(r);
        } else {
            for (edge, ko, en) in [
                (Edge::Left, "왼쪽", "Left"),
                (Edge::Right, "오른쪽", "Right"),
                (Edge::Top, "위", "Top"),
                (Edge::Bottom, "아래", "Bottom"),
            ] {
                r.row(
                    self.text(ko, en),
                    if p.edge == edge { "✓" } else { "" },
                    Some(Action::SetEdge(edge)),
                );
            }
            for (size, ko, en) in [
                (Size::Small, "작게", "Small"),
                (Size::Medium, "중간", "Medium"),
                (Size::Large, "크게", "Large"),
            ] {
                r.row(
                    self.text(ko, en),
                    if p.size == size { "✓" } else { "" },
                    Some(Action::SetSize(size)),
                );
            }
            r.row(
                self.text("가운데로 이동", "Center on edge"),
                self.text("Alt 키를 누르고 끌어 이동", "Alt-drag to move"),
                Some(Action::SetOffset(0.)),
            );
        }
        r.cmd(
            "컨트롤 배치",
            "Controls",
            match p.controls {
                Controls::Automatic => self.text("자동", "Automatic"),
                Controls::Leading => self.text("위·왼쪽", "Top or left"),
                Controls::Trailing => self.text("아래·오른쪽", "Bottom or right"),
            },
            "placement",
        );
        if mac {
            r.group("알림 설정", "Notification settings");
            self.authorization_row(r);
            r.row(
                self.text(
                    "서비스별 음소거와 회복 알림",
                    "Mute and recovery by provider",
                ),
                self.text(
                    "제공업체에서 서비스를 선택하세요. 회복 알림은 원하는 한도에 신청합니다.",
                    "Select a provider to mute alerts or request recovery for a specific limit.",
                ),
                Some(Action::OpenSection(Section::Providers)),
            );
        }
        r.group("링과 한도", "Rings and limits");
        r.cmd(
            "링 색상",
            "Ring colors",
            match p.style {
                RingStyle::Usage => self.text("사용량", "Usage"),
                RingStyle::Fixed => self.text("단색", "Fixed"),
                RingStyle::Gradient => self.text("그라데이션", "Gradient"),
            },
            "style",
        );
        if p.style == RingStyle::Gradient {
            r.cmd(
                "그라데이션 종류",
                "Gradient preset",
                p.gradient.title(p.ko),
                "palette",
            );
            r.toggle(
                "그라데이션 움직임",
                "Animate gradient",
                p.animate_gradient,
                "gradient",
            );
        } else {
            r.cmd("기본 색상", "Ring accent", p.accent.title(p.ko), "accent");
            if p.style == RingStyle::Usage {
                r.info(
                    "사용량별 색상",
                    "Usage colors",
                    if mac {
                        self.text(
                            "사용률 50%부터 노란색, 70%부터 주황색입니다. 한도 알림 기준과는 별개입니다.",
                            "Yellow at 50% used, orange at 70%. Colors don’t change alert thresholds.",
                        )
                    } else {
                        self.text("50%부터 노랑, 70%부터 주황", "Yellow from 50%, orange from 70%")
                    },
                );
            }
        }
        r.toggle("잔여율로 표시", "Show remaining", p.remaining, "remaining");
        r.toggle("사용 속도 비교", "Compare usage pace", p.pace, "pace");
        if mac {
            r.cmd(
                "초기화 시각",
                "Reset times",
                if p.automatic_resets {
                    self.text("자동", "Automatic")
                } else if p.relative_resets {
                    self.text("남은 시간", "Time remaining")
                } else {
                    self.text("날짜와 시각", "Date and time")
                },
                "resets",
            );
            r.toggle(
                "접힌 노치에 원호 표시",
                "Show arcs when folded",
                p.folded_arcs,
                "folded-arcs",
            );
            r.row(
                "Ollama Cloud",
                self.text("제공업체 설정에서 연결", "Connect in provider settings"),
                Some(Action::SelectProvider("ollama".into())),
            );
        } else {
            r.toggle(
                "초기화까지 남은 시간",
                "Relative reset times",
                p.relative_resets,
                "resets",
            );
        }
        r.group("작업 목록", "Sessions");
        r.toggle(
            "상태 미상 작업 표시",
            "Show unknown activity",
            p.show_unknown,
            "unknown",
        );
        r.toggle(
            "대화 토큰 표시",
            "Show chat tokens",
            p.show_activity_tokens,
            "activity-tokens",
        );
        r.toggle(
            "작업 시간 표시",
            "Show elapsed time",
            p.show_duration,
            "duration",
        );
    }
}
