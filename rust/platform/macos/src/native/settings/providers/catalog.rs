//! One scannable list keeps names, connection requirements and commands in
//! consistent columns. A row opens settings. Only an explicit Add or Retry
//! can start a request.
use super::*;

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Group {
    Device,
    Other,
    Added,
    Search,
}

struct Hit<'a> {
    descriptor: &'static Descriptor,
    choice: &'a Choice,
    group: Group,
    rank: Match,
}

fn results<'a>(choices: &'a [Choice], initial: &[String], query: &str) -> Vec<Hit<'a>> {
    let searching = !query.trim().is_empty();
    let mut hits = choices
        .iter()
        .filter_map(|choice| {
            let descriptor = coderim_contracts::provider(&choice.id)?;
            let rank = search_rank(descriptor, query)?;
            // Add changes the actions in place. A new registration must not
            // move to another group underneath the pointer.
            let group = if searching {
                Group::Search
            } else if initial.contains(&choice.id) && choice.is_added() {
                Group::Added
            } else if matches!(choice.id.as_str(), "codex" | "claude") {
                Group::Device
            } else {
                Group::Other
            };
            Some(Hit {
                descriptor,
                choice,
                group,
                rank,
            })
        })
        .collect::<Vec<_>>();
    hits.sort_by_cached_key(|hit| {
        let name = if hit.group == Group::Device {
            String::new()
        } else {
            hit.descriptor.display_name().to_lowercase()
        };
        (hit.group, hit.rank, name)
    });
    hits
}

impl Picker {
    pub(super) fn render_in_appearance(&self, top: f64) {
        let query = self.search.stringValue().to_string();
        let mut page = Page::new(
            self.panel.mtm(),
            self.scroll.contentSize(),
            self.ko,
            self.scale,
        );
        let choices = self.choices.borrow();
        let pending = self.pending.borrow();
        let entries = results(&choices, &self.initial, &query);
        let searching = !query.trim().is_empty();
        let added = choices.iter().filter(|choice| choice.is_added()).count();
        let count = entries.len();
        let summary = match (searching, self.ko) {
            (true, true) => format!("검색 결과 {count}개"),
            (true, false) if count == 1 => "1 result".to_owned(),
            (true, false) => format!("{count} results"),
            (false, _) if added == 0 => String::new(),
            (false, true) => format!("{added}개 추가됨"),
            (false, false) => format!("{added} added"),
        };
        self.last_query.replace(query);
        let summary = NSString::from_str(&summary);
        self.summary.setStringValue(&summary);
        self.summary.setAccessibilityLabel(Some(&summary));
        let frame = self.summary.frame();
        self.summary.sizeToFit();
        self.summary
            .setHidden(summary.length() == 0 || self.summary.frame().size.width > frame.size.width);
        self.summary.setFrame(frame);

        if entries.is_empty() {
            let field = page.wrapped(
                no_results(self.ko),
                13.,
                0.,
                &NSColor::secondaryLabelColor(),
                rect(Page::PAD, 24., page.width, 20. * self.scale),
            );
            field.setAlignment(NSTextAlignment::Center);
            page.y = field.frame().origin.y + field.frame().size.height;
        }
        for hits in entries.chunk_by(|a, b| a.group == b.group) {
            match hits[0].group {
                Group::Device => {
                    page.group_title(localized(self.ko, "이 Mac의 사용량", "Usage on This Mac"))
                }
                Group::Other if entries[0].group == Group::Device => {
                    page.group_title(localized(self.ko, "다른 제공업체", "Other Providers"))
                }
                Group::Added => {
                    page.group_title(localized(self.ko, "추가한 제공업체", "Added Providers"))
                }
                Group::Other | Group::Search => {}
            }
            for (index, hit) in hits.iter().enumerate() {
                if index > 0 {
                    page.separator();
                }
                page.catalog_row(hit, pending.contains(&hit.choice.id));
            }
        }
        page.finish(&self.scroll, top);
    }
}

impl Page {
    fn catalog_row(&mut self, hit: &Hit<'_>, adding: bool) {
        let choice = hit.choice;
        let d = hit.descriptor;
        let ko = self.ko;
        let ready = matches!(choice.status, Status::Ready | Status::SaveFailed);
        let setup = choice.status == Status::Setup;
        let entry = Entry {
            id: &d.id,
            title: d.display_name(),
            detail: if adding {
                localized(ko, "추가 중…", "Adding…")
            } else {
                &choice.detail
            },
        };
        let help = if setup || ready {
            if ko { &d.guide_ko } else { &d.guide }
        } else {
            &choice.detail
        };
        let action = |verb: &str, intent: DesktopAction| {
            let button = Button::new(self.mtm, verb, NSRect::ZERO, Click::Send(intent), false);
            self.size_button(&button);
            button.sizeToFit();
            button.setFrameSize(NSSize::new(
                (button.frame().size.width + 10.).max(76.),
                if self.scale > 1.1 { 38. } else { 28. },
            ));
            button.setAccessibilityLabel(Some(&NSString::from_str(&format!(
                "{} · {verb}",
                d.display_name()
            ))));
            button.setAccessibilityHelp(Some(&NSString::from_str(help)));
            button
        };
        let primary = if ready {
            let button = action(
                localized(ko, "추가", "Add"),
                DesktopAction::Command(format!("picker-add/{}", d.id)),
            );
            // Include the actual data sources and any iPhone sharing notice.
            // The separate settings button keeps the full setup guide.
            button.setAccessibilityHelp(Some(&NSString::from_str(&choice.detail)));
            button.setEnabled(!adding);
            Some(button)
        } else {
            choice.retry.as_ref().map(|command| {
                action(
                    localized(ko, "재시도", "Retry"),
                    DesktopAction::Command(command.clone()),
                )
            })
        };
        let select = DesktopAction::SelectProvider(d.id.clone());
        let settings = if primary.is_some() {
            let details = self.provider_icon(
                &entry,
                "info.circle",
                localized(ko, "설정 열기", "Open Settings"),
                select,
            );
            details.setAccessibilityHelp(Some(&NSString::from_str(help)));
            details
        } else {
            let caption = if setup {
                localized(ko, "설정…", "Set Up…")
            } else {
                localized(ko, "관리…", "Manage…")
            };
            action(caption, select)
        };
        self.provider_row(&entry, &settings, primary.as_slice(), false);
    }
}
