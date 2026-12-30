use super::*;
use coderim_runtime::diagnostics;
pub(super) use coderim_runtime::diagnostics::Event;

impl App {
    pub(super) fn diagnose(&mut self, event: Event, id: Option<&str>) {
        if self.prefs.diagnostics
            && diagnostics::record(&self.paths.root, event, id, Timestamp::now()).is_err()
        {
            self.message(
                "진단 기록을 저장하지 못했습니다. 진단 폴더와 권한을 확인하세요.",
                "Could not save diagnostics. Check the diagnostics folder and permissions.",
            );
        }
    }

    pub(super) fn toggle_logging(&mut self) -> Result<()> {
        let mut next = self.prefs.clone();
        next.diagnostics = !next.diagnostics;
        if next.diagnostics {
            diagnostics::directory(&self.paths.root)?;
            self.apply_preferences(next)?;
            self.diagnose(Event::Enabled, None);
        } else {
            self.prefs.diagnostics = false;
        }
        Ok(())
    }

    pub(super) fn reveal_diagnostics(&self) -> Result<()> {
        let folder = diagnostics::directory(&self.paths.root)?.canonicalize()?;
        #[cfg(target_os = "macos")]
        {
            let result = std::process::Command::new("/usr/bin/open")
                .arg(&folder)
                .status()?;
            if !result.success() {
                return Err("Could not open Diagnostics".into());
            }
        }
        #[cfg(windows)]
        {
            let base =
                PathBuf::from(std::env::var_os("SystemRoot").ok_or("Missing system directory")?);
            if !base.is_absolute() {
                return Err("Invalid system directory".into());
            }
            std::process::Command::new(base.join("explorer.exe"))
                .arg(&folder)
                .spawn()?;
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            let _ = folder;
        }
        Ok(())
    }

    pub(super) fn diagnostic_rows(&self, r: &mut view::Rows) {
        let p = &self.prefs;
        let mac = self.paths.profile == Profile::Mac;
        r.toggle("디버그 로그", "Debug logging", p.diagnostics, "debug-log");
        let retention = self.text(
            "최근 128건의 시각, 서비스 ID와 결과 코드만 저장합니다.",
            "Keeps only the last 128 timestamps, service IDs and result codes.",
        );
        if mac {
            r.cmd("로그 폴더 열기", "Open log folder", retention, "open-log");
        } else {
            r.info("로컬 진단 기록", "Local diagnostics", retention);
        }
        let mut methods = Vec::new();
        for id in &p.ordered {
            let method = match id.as_str() {
                "codex" => "Codex · app-server",
                "claude" => "Claude · statusLine",
                "ollama-local" => "Ollama · localhost",
                _ => continue,
            };
            if mac {
                methods.push(method);
            } else {
                r.info("조회 방식", "Data source", method);
            }
        }
        if !methods.is_empty() {
            r.info("조회 방식", "Data sources", methods.join("\n"));
        }
    }
}

pub(super) fn apple_build() -> String {
    let numeric = |v: &str| v.parse::<u64>().expect("Cargo version");
    let marketing = numeric(env!("CARGO_PKG_VERSION_MAJOR")) * 10000
        + numeric(env!("CARGO_PKG_VERSION_MINOR")) * 100
        + numeric(env!("CARGO_PKG_VERSION_PATCH"));
    let revision = env!("CARGO_PKG_VERSION_PRE")
        .strip_prefix("rust.")
        .unwrap_or("1");
    format!("{marketing}.{revision}")
}

#[derive(Default)]
pub(super) struct Inspection {
    pub expanded: BTreeSet<String>,
    pub notifications: coderim_presentation::focus::Authorization,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rebuild {
    Ready,
    CollectionOff,
    Paused,
    Running,
    Clearing,
    Interrupted,
    Transferring,
    Unavailable,
}

impl App {
    /// One policy for the provider page, diagnostics and delayed commands.
    /// Read-only projection remains available while collection is paused.
    pub(super) fn rebuild_state(&self, id: &str) -> Rebuild {
        let Some(source) = local_source(id) else {
            return Rebuild::Unavailable;
        };
        if self.transfer.showing() || self.transfer.committing {
            return Rebuild::Transferring;
        }
        if self.clearing.contains(id) {
            return Rebuild::Clearing;
        }
        if self.incomplete_clear.contains(id) {
            return Rebuild::Interrupted;
        }
        let (Some(service), Some(monitor)) = (self.services.get(id), self.prefs.monitors.get(id))
        else {
            return Rebuild::Unavailable;
        };
        if monitor.paused {
            return Rebuild::Paused;
        }
        if !self.prefs.collects(id) {
            return Rebuild::CollectionOff;
        }
        if service.local_job.busy() {
            return Rebuild::Running;
        }
        if self.observed_paths(source).is_none() {
            return Rebuild::Unavailable;
        }
        Rebuild::Ready
    }

    pub(super) fn rebuild_message(&self, state: Rebuild) -> &'static str {
        match state {
            Rebuild::Ready => self.text("원본을 다시 읽는 중입니다.", "Reading source logs again."),
            Rebuild::CollectionOff => self.text(
                "기기 기록 수집이 꺼져 있습니다. 서비스 설정에서 수집을 켜세요.",
                "Device collection is off. Turn it on in the provider settings.",
            ),
            Rebuild::Paused => self.text(
                "감시가 일시 중지되었습니다. 서비스 설정에서 조회를 재개하세요.",
                "Monitoring is paused. Resume it in the provider settings.",
            ),
            Rebuild::Running => self.text(
                "이미 기기 기록을 처리하고 있습니다.",
                "Device history is already being processed.",
            ),
            Rebuild::Clearing => self.text("기록을 삭제하는 중입니다.", "Clearing device history."),
            Rebuild::Interrupted => self.text(
                "진단에서 중단된 삭제를 먼저 마치세요.",
                "Finish the interrupted deletion in Diagnostics first.",
            ),
            Rebuild::Transferring => self.text(
                "기록을 이전하는 중에는 다시 집계할 수 없습니다.",
                "Wait for history migration to finish.",
            ),
            Rebuild::Unavailable => self.text(
                "서비스와 감시 프로필을 확인하세요.",
                "Check the provider and monitored profile.",
            ),
        }
    }

    pub(super) fn rebuild_row(&self, rows: &mut view::Rows, id: &str, diagnostics: bool) {
        let name = contract::provider(id).map_or(id, |p| p.display_name());
        let state = self.rebuild_state(id);
        if state == Rebuild::Ready {
            rows.cmd(
                "다시 집계",
                "Rebuild history",
                name,
                format!("rebuild/{id}"),
            );
        } else if diagnostics
            && matches!(
                state,
                Rebuild::CollectionOff | Rebuild::Paused | Rebuild::Unavailable
            )
        {
            rows.cmd(
                "서비스 설정",
                "Provider settings",
                format!("{name} · {}", self.rebuild_message(state)),
                format!("rebuild-settings/{id}"),
            );
        } else {
            rows.info("기기 기록", "Device history", self.rebuild_message(state));
        }
    }
}
