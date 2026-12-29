//! The provider order is shared with the notch. Editing is local to this view.
use super::*;

impl Shell {
    pub(in crate::native) fn toggle_provider_edit(&self) {
        let model = self.model.borrow();
        let Some(settings) = self.settings.get() else {
            return;
        };
        if model.added_providers.as_ref().is_none_or(Vec::is_empty)
            || settings.window.attachedSheet().is_some()
        {
            return;
        }
        settings
            .editing_providers
            .set(!settings.editing_providers.get());
        settings.render(&model, false);
    }
}

impl Page {
    pub(in super::super) fn provider_list(
        &mut self,
        model: &DesktopState,
        added: &[String],
        editing: bool,
    ) {
        let searching = !model.search.trim().is_empty();
        let mut monitored = Vec::new();
        let mut available = Vec::new();
        for row in &model.rows {
            let Some(DesktopAction::SelectProvider(id)) = &row.action else {
                continue;
            };
            let mut entry = Entry {
                id,
                title: &row.title,
                detail: &row.detail,
            };
            if added.contains(id) {
                monitored.push(entry);
            } else if searching {
                if let Some(choice) = model.provider_choices.iter().find(|c| c.id == *id) {
                    entry.detail = &choice.detail;
                }
                available.push(entry);
            }
        }
        // Preserve the relative order of every monitored row. Relevance only
        // sorts the unregistered results, which are never drag destinations.
        available.sort_by_cached_key(|entry| {
            coderim_contracts::provider(entry.id).and_then(|d| search_rank(d, &model.search))
        });
        let title = if !monitored.is_empty() {
            localized(self.ko, "추가한 제공업체", "Added Providers")
        } else if searching && !available.is_empty() {
            localized(self.ko, "추가 가능", "Available to Add")
        } else {
            localized(self.ko, "제공업체", "Providers")
        };
        self.provider_heading(title, !monitored.is_empty(), editing);
        if monitored.is_empty() && available.is_empty() {
            let note = if searching {
                no_results(self.ko)
            } else {
                localized(
                    self.ko,
                    "자동 감지된 도구는 일반에서 확인하세요.",
                    "Check General for tools detected on this Mac.",
                )
            };
            let text = self.wrapped(
                note,
                13.,
                0.,
                &NSColor::secondaryLabelColor(),
                rect(Self::PAD, self.y + 6., self.width, 18. * self.scale),
            );
            self.y += text.frame().size.height + 16.;
            return;
        }
        if !monitored.is_empty() {
            self.provider_group(model, &monitored, true, editing);
            if editing {
                let note = self.wrapped(
                    localized(
                        self.ko,
                        "모니터링을 중지해도 로그인과 기기 기록은 유지됩니다.",
                        "Stopping monitoring keeps your sign-in and device history.",
                    ),
                    12.,
                    0.,
                    &NSColor::secondaryLabelColor(),
                    rect(Self::PAD, self.y + 7., self.width, 16. * self.scale),
                );
                self.y += note.frame().size.height + 7.;
            }
            if !available.is_empty() {
                self.group_title(localized(self.ko, "추가 가능", "Available to Add"));
            }
        }
        if !available.is_empty() {
            self.provider_group(model, &available, false, false);
        }
        self.y += 12.;
    }

    fn provider_heading(&mut self, title: &str, can_edit: bool, editing: bool) {
        let ko = self.ko;
        let add_title = localized(ko, "제공업체 추가…", "Add Provider…");
        let add = Button::new(
            self.mtm,
            add_title,
            NSRect::ZERO,
            Click::Send(DesktopAction::Command("provider-picker".into())),
            false,
        );
        add.icon("plus", add_title);
        add.setImagePosition(NSCellImagePosition::ImageLeading);
        self.size_button(&add);
        add.sizeToFit();
        let add_w = add.frame().size.width + 12.;
        let edit = can_edit.then(|| {
            let (title, help) = if editing {
                (
                    localized(ko, "완료", "Done"),
                    localized(ko, "제공업체 편집 완료", "Finish editing providers"),
                )
            } else {
                (
                    localized(ko, "편집", "Edit"),
                    localized(
                        ko,
                        "순서 변경 또는 모니터링 중지",
                        "Reorder providers or stop monitoring",
                    ),
                )
            };
            let button = Button::new(
                self.mtm,
                title,
                NSRect::ZERO,
                Click::Send(DesktopAction::Command("edit-providers".into())),
                false,
            );
            button.setBordered(false);
            button.setContentTintColor(Some(&NSColor::controlAccentColor()));
            button.setToolTip(Some(&NSString::from_str(help)));
            button.setAccessibilityHelp(Some(&NSString::from_str(help)));
            self.size_button(&button);
            button.sizeToFit();
            button
        });
        let edit_w = edit
            .as_ref()
            .map_or(0., |b| (b.frame().size.width + 12.).max(48.));
        let buttons = add_w + edit_w + 8.;
        let stack = self.width - buttons < 116. * self.scale;
        let text = self.wrapped(
            title,
            14.,
            0.28,
            &NSColor::labelColor(),
            rect(
                Self::PAD,
                self.y,
                if stack {
                    self.width
                } else {
                    self.width - buttons
                },
                19. * self.scale,
            ),
        );
        let h = text.frame().size.height;
        let control_h = if self.scale > 1.1 { 38. } else { 30. };
        let row_h = h.max(control_h);
        let y = self.y
            + if stack {
                h + 4.
            } else {
                (row_h - control_h) / 2.
            };
        if !stack {
            text.setFrameOrigin(NSPoint::new(Self::PAD, self.y + (row_h - h) / 2.));
        }
        let right = Self::PAD + self.width;
        if let Some(edit) = edit {
            edit.setFrame(rect(
                if stack {
                    Self::PAD
                } else {
                    right - add_w - edit_w - 4.
                },
                y,
                edit_w,
                control_h,
            ));
            self.view.addSubview(&edit);
        }
        add.setFrame(rect(right - add_w, y, add_w, control_h));
        self.view.addSubview(&add);
        self.y = if stack { y + control_h } else { self.y + row_h } + 7.;
    }

    fn provider_group(
        &mut self,
        model: &DesktopState,
        rows: &[Entry<'_>],
        linked: bool,
        editing: bool,
    ) {
        let top = self.y;
        let panel = self.panel();
        for (index, row) in rows.iter().enumerate() {
            if index > 0 {
                self.separator();
            }
            let order = linked && rows.len() > 1;
            let mut actions = Vec::new();
            if editing {
                if order {
                    for (peer, symbol, title) in [
                        (
                            index.checked_sub(1),
                            "chevron.up",
                            localized(self.ko, "위로", "Move up"),
                        ),
                        (
                            Some(index + 1),
                            "chevron.down",
                            localized(self.ko, "아래로", "Move down"),
                        ),
                    ] {
                        let target = peer.and_then(|n| rows.get(n)).map(|r| r.id);
                        let intent = DesktopAction::Command(format!(
                            "reorder/{}/{}",
                            row.id,
                            target.unwrap_or(row.id)
                        ));
                        let action = self.provider_icon(row, symbol, title, intent);
                        action.setEnabled(target.is_some());
                        actions.push(action);
                    }
                }
                let title = localized(self.ko, "모니터링 중지", "Stop Monitoring");
                let stop = Button::new(
                    self.mtm,
                    title,
                    NSRect::ZERO,
                    Click::Send(DesktopAction::Disconnect(row.id.into())),
                    false,
                );
                stop.setControlSize(NSControlSize::Small);
                self.size_button(&stop);
                stop.sizeToFit();
                stop.setAccessibilityLabel(Some(&NSString::from_str(&format!(
                    "{} · {title}",
                    row.title
                ))));
                stop.setFrameSize(NSSize::new(
                    stop.frame().size.width + 10.,
                    if self.scale > 1.1 { 38. } else { 28. },
                ));
                actions.push(stop);
            } else if linked && !model.limits_disabled.iter().any(|id| id == row.id) {
                let muted = model.form.muted_providers.contains(row.id);
                let label = if !model.alerts {
                    localized(self.ko, "한도 알림 꺼짐", "Limit alerts are off")
                } else if muted {
                    localized(self.ko, "한도 알림 음소거 해제", "Unmute limit alerts")
                } else {
                    localized(self.ko, "한도 알림 음소거", "Mute limit alerts")
                };
                let toggle = self.provider_icon(
                    row,
                    if muted || !model.alerts {
                        "bell.slash"
                    } else {
                        "bell"
                    },
                    label,
                    DesktopAction::Command(format!("list-mute/{}", row.id)),
                );
                toggle.setEnabled(model.alerts);
                actions.push(toggle);
            }
            let caption = if linked {
                localized(self.ko, "상세 보기", "Details")
            } else {
                localized(self.ko, "연결 설정", "Set Up")
            };
            let detail = self.provider_icon(
                row,
                "chevron.forward",
                caption,
                DesktopAction::SelectProvider(row.id.into()),
            );
            detail.setAccessibilityHelp(Some(&NSString::from_str(row.detail)));
            self.provider_row(row, &detail, &actions, order);
        }
        self.end_panel((panel, top));
    }
}

#[cfg(test)]
#[test]
fn provider_list_updates_only_for_visible_connection_changes() {
    let mut before = DesktopState {
        section: Section::Providers,
        added_providers: Some(vec!["codex".into()]),
        provider_choices: vec![Choice {
            id: "claude".into(),
            status: Status::Setup,
            detail: "Device history".into(),
            retry: None,
        }],
        ..DesktopState::default()
    };
    let mut after = before.clone();
    after.alerts = true;
    assert!(needs_update(&before, &after));
    after.alerts = false;
    after.limits_disabled.push("codex".into());
    assert!(needs_update(&before, &after));
    after.limits_disabled.clear();
    after.provider_choices[0].detail = "Sign-in detected".into();
    assert!(!needs_update(&before, &after));
    before.search = "Claude".into();
    after.search.clone_from(&before.search);
    assert!(needs_update(&before, &after));
}
