//! Value-only interface between the engine and both main-thread event loops.
#![forbid(unsafe_code)]
use serde::{Deserialize, Serialize};

mod activity;
pub use activity::{ActivityArc, RingActivity};
mod codex_login;
pub use codex_login::CodexLogin;
mod color;
pub use color::{RingAccent, RingGradient, RingSample};
pub mod focus;

/// Use the same bounded query to render results and route keyboard focus.
pub fn search_query(value: &str) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_control())
        .take(180)
        .collect()
}

/// Describes the native editors for corresponding rows. Indices are local
/// to one frame only. Changes are dispatched by stable command identifiers.
#[derive(Clone, Default, PartialEq)]
pub struct Form {
    pub searchable_settings: bool,
    pub muted_providers: std::collections::BTreeSet<String>,
    pub switches: std::collections::BTreeMap<usize, bool>,
    pub menus: std::collections::BTreeMap<usize, Options>,
    pub groups: std::collections::BTreeMap<usize, String>,
}
#[derive(Clone, PartialEq)]
pub struct Options {
    pub selection: usize,
    pub labels: Vec<String>,
    pub segmented: bool,
}
impl std::fmt::Debug for Form {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Form")
            .field("switches", &self.switches.len())
            .field("menus", &self.menus.len())
            .finish_non_exhaustive()
    }
}

pub mod notch;
pub mod provider;
pub mod usage;
pub mod widget;

/// Win32's numbered display device (e.g. DISPLAY2), independent of a process
/// HMONITOR. None follows the primary display. WPF stores distance from the
/// rail's center in DIPs. Earlier previews only have a normalized offset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WindowsPosition {
    pub display: Option<u32>,
    pub offset_dip: Option<f64>,
}

impl WindowsPosition {
    pub fn display_number(device: &str) -> Option<u32> {
        let name = device.strip_prefix(r"\\.\")?;
        let (prefix, number) = name.split_at_checked(7)?;
        if !prefix.eq_ignore_ascii_case("DISPLAY") || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        number.parse().ok()
    }

    pub fn valid(self) -> bool {
        self.offset_dip.is_none_or(f64::is_finite)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Edge {
    Left,
    #[default]
    Right,
    Top,
    Bottom,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Size {
    Small,
    #[default]
    Medium,
    Large,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Section {
    General,
    #[default]
    Usage,
    Providers,
    Notch,
    Diagnostics,
    Information,
}
impl Section {
    pub const ALL: [Self; 6] = [
        Self::General,
        Self::Usage,
        Self::Providers,
        Self::Notch,
        Self::Diagnostics,
        Self::Information,
    ];
    pub fn title(self, ko: bool) -> &'static str {
        match (self, ko) {
            (Self::General, true) => "일반",
            (Self::General, false) => "General",
            (Self::Usage, true) => "사용량",
            (Self::Usage, false) => "Usage",
            (Self::Providers, true) => "제공업체",
            (Self::Providers, false) => "Providers",
            (Self::Notch, true) => "노치",
            (Self::Notch, false) => "Notch",
            (Self::Diagnostics, true) => "진단",
            (Self::Diagnostics, false) => "Diagnostics",
            (Self::Information, true) => "정보",
            (Self::Information, false) => "Information",
        }
    }
}

#[derive(Clone, Default, PartialEq)]
pub struct Ring {
    pub card: notch::Card,
    pub activity: RingActivity,
    pub id: String,
    pub label: String,
    pub details: Vec<String>,
    pub used_percent: Option<f64>,
    pub detail: String,
    pub reset: Option<String>,
    pub state: String,
    pub color: [u8; 3],
}

impl std::fmt::Debug for Ring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Labels can include workspace names and account-specific plan text.
        f.debug_struct("Ring")
            .field("id", &self.id)
            .field("activity", &self.activity)
            .field("card", &self.card)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DesktopAction {
    Refresh,
    ToggleVisible,
    ToggleAlerts,
    ToggleHover,
    OpenSection(Section),
    OpenWidget(widget::Route),
    SelectProvider(String),
    OpenAccounts(String),
    FocusSession(u64),
    /// Notification Center supplies only the opaque serial of a live alert.
    OpenLimitAlert(u64),
    Connect(String),
    Disconnect(String),
    SetEdge(Edge),
    SetSize(Size),
    /// Offset along the chosen screen edge, normalized to -1..=1.
    SetOffset(f64),
    /// A completed Option-drag, in AppKit points from the display center.
    SetMacOffset(f64),
    SetWindowsPosition(WindowsPosition),
    Search(String),
    /// Fresh observations from the native host, not a change in user preferences.
    SystemStatus(focus::SystemStatus),
    /// Activate a row's stable command ID, never generated from user text.
    Command(String),
    /// Native dialogs never write user input back into the view model.
    Reply(u64, Reply),
    /// Wake the runtime after a worker delivered a value. Never requests a refresh.
    Background,
    Wake,
    CheckUpdates,
    Quit,
}

#[derive(Clone, Default, PartialEq)]
pub struct Row {
    pub title: String,
    pub detail: String,
    pub action: Option<DesktopAction>,
}

// Settings rows can contain a one-time device code or an account label.
impl std::fmt::Debug for Row {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Row")
            .field("interactive", &self.action.is_some())
            .finish_non_exhaustive()
    }
}

impl Row {
    /// Use the same action verb in the two native settings panels. A few
    /// diagnostic actions share a command and have distinct static titles.
    pub fn button_title(&self, ko: bool) -> &'static str {
        use DesktopAction as A;
        let Some(action) = self.action.as_ref() else {
            return "";
        };
        let (korean, english) = match action {
            A::OpenAccounts(_) => ("관리", "Manage"),
            A::OpenSection(Section::Providers) => ("목록 보기", "View list"),
            A::Connect(id)
                if matches!(id.as_str(), "codex" | "claude")
                    && matches!(
                        self.title.as_str(),
                        "기기 사용량과 계정 한도" | "Device usage and account limits"
                    ) =>
            {
                ("한도도 조회", "Include limits")
            }
            A::Connect(_) => ("연결", "Connect"),
            A::Disconnect(_) => ("연결 해제", "Disconnect"),
            A::CheckUpdates => ("확인", "Check"),
            A::Refresh => ("새로고침", "Refresh"),
            A::SetOffset(_) | A::SetMacOffset(_) => ("중앙", "Center"),
            A::ToggleAlerts | A::ToggleVisible | A::ToggleHover => ("전환", "Toggle"),
            A::SetEdge(_) | A::SetSize(_) | A::SetWindowsPosition(_) => ("선택", "Select"),
            A::Command(id) => match id.split('/').next().unwrap_or_default() {
                "confirm" => ("확인", "Confirm"),
                "cancel" | "halt" | "account-cancel" | "phone-cancel" | "import-cancel" => {
                    ("취소", "Cancel")
                }
                "retry" => ("새로고침", "Refresh"),
                "detect-local" => ("다시 확인", "Check again"),
                "retry-exports" => ("다시 저장", "Retry save"),
                "focus-retry" => ("다시 시도", "Retry"),
                "expand" | "records-expand" => ("펼치기", "Expand"),
                "collapse" | "records-collapse" => ("접기", "Collapse"),
                "resume" => ("재개", "Resume"),
                "rebuild" => ("재집계", "Rebuild"),
                "cli" => match self.title.as_str() {
                    "CLI 설치" | "Install CLI" => ("설치", "Install"),
                    "CLI 링크 해제" | "Unlink CLI" => ("링크 해제", "Unlink"),
                    _ => ("관리", "Manage"),
                },
                "clear"
                    if matches!(
                        self.title.as_str(),
                        "중단된 기록 삭제 재시도" | "Retry interrupted deletion"
                    ) =>
                {
                    ("재시도", "Retry")
                }
                "provider-picker" => ("추가", "Add"),
                "edit-connection"
                    if matches!(
                        self.title.as_str(),
                        "절대 경로 직접 입력" | "Enter an absolute path"
                    ) =>
                {
                    ("입력…", "Enter…")
                }
                "edit-connection" => ("편집", "Edit"),
                "local-limits" | "pause" => ("전환", "Toggle"),
                "account-add" => ("추가", "Add"),
                "account-view" => ("한도 보기", "View limits"),
                "account-save" => ("저장", "Save"),
                "signin" => ("로그인", "Sign in"),
                "signin-cancel" => ("취소", "Cancel"),
                "account-launch" => ("실행", "Launch"),
                "account-switch" | "account-monitor" | "account-default" | "import" => {
                    ("미리보기", "Review")
                }
                "account-new" => ("로그인", "Sign in"),
                "notch-all" => ("모두 표시", "Show all"),
                "account-browser" => ("브라우저 열기", "Open browser"),
                "account-copy" => ("링크 복사", "Copy link"),
                "account-return" => ("주소 붙여넣기…", "Paste address…"),
                "account-confirm" | "account-login-confirm" => ("전환", "Switch"),
                "account-remove" => ("제거", "Forget"),
                "paid" => ("1회 확인", "Check once"),
                "erase" | "clear" | "import-purge" => ("삭제", "Delete"),
                "up" => ("위로", "Move up"),
                "down" => ("아래로", "Move down"),
                "set" | "phone-name" | "phone-relay" => ("편집", "Edit"),
                "phone-qr" => ("QR 보기", "Show QR"),
                "phone-preview" => ("미리보기", "Preview"),
                "phone-pair" => ("연결", "Pair"),
                "phone-restore" => ("다시 연결", "Reconnect"),
                "phone-disconnect" | "claude-remove" => ("연결 해제", "Disconnect"),
                "claude-replace" => ("교체", "Replace"),
                "connect-device" => ("기록만 사용", "Use logs only"),
                "claude-hook" => ("연결", "Connect"),
                "import-start" => ("시작", "Start"),
                "notification-request" => ("승인 요청", "Request access"),
                "import-apply" => ("활성화", "Activate"),
                "import-restore" => ("비교", "Compare"),
                "import-discard" => ("삭제…", "Delete…"),
                "import-rollback" => ("되돌리기", "Revert"),
                "import-close" => ("닫기", "Close"),
                "chats-next" | "detail-next" => ("다음", "Next"),
                "chats-prev" | "detail-prev" => ("이전", "Previous"),
                "reset-filter" => ("초기화", "Reset"),
                "source" | "range" | "dimension" | "bucket" | "conversation" => ("선택", "Select"),
                "chat"
                | "chats"
                | "activity"
                | "drill"
                | "licenses"
                | "releases"
                | "accounts"
                | "import-read"
                | "rebuild-settings"
                | "open-log"
                | "login-settings"
                | "notification-settings"
                | "project"
                | "focus-usage"
                | "reconnect" => ("열기", "Open"),
                _ if matches!(self.detail.as_str(), "켬" | "On") => ("끄기", "Turn off"),
                _ if matches!(self.detail.as_str(), "끔" | "Off") => ("켜기", "Turn on"),
                _ => ("변경", "Change"),
            },
            _ => ("열기", "Open"),
        };
        if ko { korean } else { english }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Controls {
    #[default]
    Automatic,
    Leading,
    Trailing,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RingStyle {
    #[default]
    Usage,
    Fixed,
    Gradient,
}

/// Each request is initiated explicitly by the user. Consume serials at most
/// once on the UI thread, then send DesktopAction::Reply for the same serial.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    pub serial: u64,
    pub effect: Effect,
}
#[derive(Clone, Eq, PartialEq)]
pub enum Effect {
    ChoosePath {
        title: String,
        directory: bool,
        initial: Option<String>,
    },
    Connection {
        title: String,
        detail: String,
        /// Localized label, masked input, existing value present. Values are never sent to the UI.
        fields: Vec<(String, bool, bool)>,
    },
    Input {
        title: String,
        detail: String,
        secret: bool,
    },
    ShowSettings,
    LoginItem(bool),
    CheckUpdates,
    PreviewChime(String),
    Open(String),
    CodexSignIn {
        link: CodexLogin,
        copy: bool,
    },
    /// Transient live process identity from an explicitly selected session.
    FocusOwner(focus::SessionOwner),
    ShowQr {
        title: String,
        payload: String,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub enum Reply {
    Text(String),
    Fields(Vec<String>),
    Focus(focus::Outcome),
    Success,
    Cancel,
    Failed,
    NeedsApproval,
}
impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Text(_) => "Text([redacted])",
            Self::Fields(_) => "Fields([redacted])",
            Self::Focus(result) => return f.debug_tuple("Focus").field(result).finish(),
            Self::Success => "Success",
            Self::Cancel => "Cancel",
            Self::Failed => "Failed",
            Self::NeedsApproval => "NeedsApproval",
        })
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Chart {
    pub title: String,
    pub bars: Vec<Bar>,
}
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Bar {
    pub label: String,
    pub value: i64,
    pub detail: String,
    pub action: Option<String>,
}

/// Monotone only for the lifetime of one desktop writer. Carry the most
/// recent invalidation through intervening status updates and coalesced frames.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WidgetRevision {
    pub publication: u64,
    pub invalidation: u64,
}

/// Ephemeral view of this Mac's default login. Row redacts the text in debug output.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalLogin {
    pub profile: Row,
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccountPanel {
    /// A monitoring override is independent of the Mac's default login.
    pub monitored: Option<String>,
    pub provider: String,
    pub local: Option<LocalLogin>,
    pub rows: Vec<Row>,
    pub busy: bool,
    pub signing_in: bool,
    pub reviewing: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DesktopState {
    pub accounts: Option<AccountPanel>,
    pub provider_choices: Vec<provider::Choice>,
    /// Invalidates notifications and focus targets surviving a scope change.
    pub task_revision: u64,
    /// Only these quota/recovery banners may be posted or activated.
    pub limit_alerts: std::collections::BTreeSet<u64>,
    pub widget_revision: WidgetRevision,
    /// Complete readings for settings, provider details and widgets.
    pub rings: Vec<Ring>,
    pub notch_providers: Option<std::collections::BTreeSet<String>>,
    pub chart: Option<Chart>,
    pub usage: Option<usage::UsagePage>,
    pub request: Option<Request>,
    pub controls: Controls,
    pub ring_style: RingStyle,
    pub accent: RingAccent,
    pub gradient: RingGradient,
    pub animate_gradient: bool,
    pub folded_arcs: bool,
    pub expand_serial: Option<u64>,
    /// Localized activity rows can open a specific chat.
    pub activity: Vec<Row>,
    pub edge: Edge,
    pub size: Size,
    pub offset: f64,
    /// Positive values move down or right. Older previews use `offset`.
    pub macos_offset_points: Option<f64>,
    pub windows_position: WindowsPosition,
    pub hover: bool,
    pub visible: bool,
    pub alerts: bool,
    /// Remains available even on frames without a notification.
    pub task_banners: bool,
    pub ko: bool,
    pub reduce_motion: bool,
    pub remaining: bool,
    /// Stable navigation identifiers, independent of localized labels.
    pub form: Form,
    pub selected_provider: Option<String>,
    pub added_providers: Option<Vec<String>>,
    pub limits_disabled: Vec<String>,
    pub collection_disabled: Vec<String>,
    pub section: Section,
    pub usage_details: bool,
    pub reviewing: bool,
    pub rows: Vec<Row>,
    pub search: String,
    pub status: String,
    /// Optional transient request. Deduplicate by serial on the main thread.
    pub notification: Option<Notification>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    /// Task banners can be revoked independently of quota and recovery alerts.
    /// This also applies to silent tasks without a session title.
    pub task: bool,
    /// Optional opaque jump target. Sound preferences apply independently.
    pub activity: Option<u64>,
    pub banner: bool,
    pub serial: u64,
    pub title: String,
    pub body: String,
    pub sound: NotificationSound,
}

#[derive(Clone, PartialEq, Eq)]
pub enum NotificationSound {
    Silent,
    System,
    Finished(String),
    NeedsInput(String),
}

impl std::fmt::Debug for NotificationSound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Silent => "Silent",
            Self::System => "System",
            Self::Finished(_) => "Finished",
            Self::NeedsInput(_) => "NeedsInput",
        })
    }
}

pub fn valid_chime_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 255
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

impl Default for DesktopState {
    fn default() -> Self {
        Self {
            accounts: None,
            provider_choices: Vec::new(),
            task_revision: 0,
            limit_alerts: Default::default(),
            widget_revision: WidgetRevision::default(),
            rings: Vec::new(),
            notch_providers: None,
            chart: None,
            usage: None,
            request: None,
            controls: Controls::Automatic,
            ring_style: RingStyle::Usage,
            accent: RingAccent::default(),
            gradient: RingGradient::default(),
            animate_gradient: false,
            folded_arcs: false,
            expand_serial: None,
            activity: Vec::new(),
            edge: Edge::Right,
            size: Size::Medium,
            offset: 0.0,
            macos_offset_points: None,
            windows_position: WindowsPosition::default(),
            hover: true,
            visible: true,
            alerts: false,
            task_banners: false,
            ko: false,
            reduce_motion: false,
            remaining: false,
            form: Form::default(),
            selected_provider: None,
            added_providers: None,
            limits_disabled: Vec::new(),
            collection_disabled: Vec::new(),
            section: Section::Usage,
            usage_details: true,
            reviewing: false,
            rows: Vec::new(),
            search: String::new(),
            status: String::new(),
            notification: None,
        }
    }
}

impl DesktopState {
    /// Use the same order for drawing, paging, mouse targets and VoiceOver.
    /// Do not clone account cards or remove providers from other views.
    pub fn notch_rings(&self) -> impl Iterator<Item = &Ring> + Clone {
        self.rings
            .iter()
            .filter(|ring| self.shows_in_notch(&ring.id))
    }

    pub fn shows_in_notch(&self, id: &str) -> bool {
        self.notch_providers
            .as_ref()
            .is_none_or(|ids| ids.contains(id))
    }

    pub fn notch_count(&self) -> usize {
        if self.notch_providers.is_none() {
            self.rings.len()
        } else {
            self.notch_rings().count()
        }
    }

    pub fn notch_visible(&self) -> bool {
        self.visible && (self.notch_providers.is_none() || self.notch_rings().next().is_some())
    }

    /// Keep toolbar, keyboard shortcut, and the source screen in agreement.
    pub fn settings_back(&self) -> Option<DesktopAction> {
        if self.reviewing {
            return None;
        }
        match self.section {
            Section::Providers if self.selected_provider.is_some() => {
                match self.rows.first().and_then(|row| row.action.as_ref()) {
                    Some(DesktopAction::OpenSection(section)) => {
                        Some(DesktopAction::OpenSection(*section))
                    }
                    _ => Some(DesktopAction::OpenSection(Section::Providers)),
                }
            }
            Section::Usage if self.usage.as_ref().is_some_and(|p| p.can_go_back) => {
                Some(DesktopAction::Command("usage/back".into()))
            }
            _ => None,
        }
    }

    pub fn can_search(&self) -> bool {
        !self.reviewing
            && ((self.section == Section::General && self.form.searchable_settings)
                || (self.section == Section::Providers && self.selected_provider.is_none())
                || (self.section == Section::Usage
                    && self.usage_details
                    && self.usage.as_ref().is_none_or(|page| page.search_enabled)))
    }

    /// For explicit smoke tests only. Never use as a fallback for missing user data.
    pub fn sample() -> Self {
        Self {
            rings: vec![Ring {
                card: notch::Card {
                    refresh: Some(DesktopAction::Command("ring-refresh/codex/0".into())),
                    account: Some(DesktopAction::OpenAccounts("codex".into())),
                    plan: Some("Test plan".into()),
                    today: Some("1,200".into()),
                    limits: vec![
                        notch::Limit {
                            id: "5h".into(),
                            name: "5 hours".into(),
                            reading: notch::percent_pair(60., false),
                            reset: Some("14:00".into()),
                            used_percent: Some(60.),
                            ..Default::default()
                        },
                        notch::Limit {
                            id: "week".into(),
                            name: "Week".into(),
                            reading: notch::percent_pair(20., false),
                            used_percent: Some(20.),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
                activity: RingActivity::Idle,
                id: "codex".into(),
                label: "Codex".into(),
                details: vec![
                    "Test plan".into(),
                    "5h · 60% · 14:00".into(),
                    "Week · 20%".into(),
                ],
                used_percent: Some(60.0),
                detail: "60% · 1,200 tokens".into(),
                reset: Some("14:00".into()),
                state: "Test".into(),
                color: [36, 178, 147],
            }],
            rows: vec![Row {
                title: "Codex".into(),
                detail: "1,200 tokens".into(),
                action: Some(DesktopAction::SelectProvider("codex".into())),
            }],
            status: "CodeRim · Preview".into(),
            ..Self::default()
        }
    }
}

/// Detailed and screen-reader counts always preserve every digit. Compact
/// labels keep one decimal place, rounding without floating-point conversion.
pub fn count(value: i64, compact: bool) -> String {
    let sign = if value < 0 { "−" } else { "" };
    let magnitude = u128::from(value.unsigned_abs());
    if compact {
        for (factor, unit) in [
            (1_000_000_000_000, "T"),
            (1_000_000_000, "B"),
            (1_000_000, "M"),
            (1000, "K"),
        ] {
            // Promote 999.95 of the previous unit, avoiding "1000K".
            if magnitude >= factor || (magnitude >= 1000 && magnitude * 20_000 >= factor * 19_999) {
                let tenths = (magnitude * 10 + factor / 2) / factor;
                return if tenths.is_multiple_of(10) {
                    format!("{sign}{}{unit}", tenths / 10)
                } else {
                    format!("{sign}{}.{:01}{unit}", tenths / 10, tenths % 10)
                };
            }
        }
    }
    let digits = magnitude.to_string();
    let mut label = String::from(sign);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            label.push(',');
        }
        label.push(digit);
    }
    label
}

impl std::fmt::Debug for Effect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::ShowSettings => "ShowSettings",
            Self::ShowQr { .. } => "ShowQr([redacted])",
            Self::Open(_) => "Open([redacted])",
            Self::CodexSignIn { .. } => "CodexSignIn([redacted])",
            Self::FocusOwner(_) => "FocusOwner([redacted])",
            Self::Input { .. } => "Input",
            Self::ChoosePath { .. } => "ChoosePath",
            Self::Connection { .. } => "Connection",
            Self::LoginItem(_) => "LoginItem",
            Self::CheckUpdates => "CheckUpdates",
            Self::PreviewChime(_) => "PreviewChime([redacted])",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_search_and_keyboard_compare_the_same_visible_query() {
        assert_eq!(search_query("한\t글\n 🌙"), "한글 🌙");
        let long = "한🌙".repeat(90);
        assert_eq!(search_query(&format!("\n{long}z")), long);
    }

    #[test]
    fn model_metrics_preserve_the_visible_number_without_ocr() {
        let rows = [(100_000, 10_000), (200_000, 20_000), (300_000, 30_000)];
        assert_eq!(
            rows.map(|(i, o)| count(i + o, false)),
            ["110,000", "220,000", "330,000"]
        );
        assert_eq!(
            count(rows.iter().map(|(i, o)| i + o).sum(), false),
            "660,000"
        );
        assert_eq!(count(i64::MAX, false), "9,223,372,036,854,775,807");
    }
    #[test]
    fn compact_labels_round_across_units() {
        assert_eq!(count(999, false), "999");
        assert_eq!(count(1250, true), "1.3K");
        assert_eq!(count(999_950, true), "1M");
        assert_eq!(count(1_100_000, true), "1.1M");
    }
}

#[cfg(test)]
mod action_labels {
    use super::*;

    #[test]
    fn native_commands_have_localized_stable_verbs() {
        for (id, detail, ko, en) in [
            ("account-launch", "Example name", "실행", "Launch"),
            ("paid", "", "1회 확인", "Check once"),
            ("clear/codex", "untrusted", "삭제", "Delete"),
            ("set/token", "On", "편집", "Edit"),
            ("import-rollback", "", "되돌리기", "Revert"),
            ("import-restore/fixture", "", "비교", "Compare"),
            ("import-discard/fixture", "", "삭제…", "Delete…"),
            ("mute", "Off", "켜기", "Turn on"),
            ("login", "켬", "끄기", "Turn off"),
            ("account-switch/private", "", "미리보기", "Review"),
        ] {
            let row = Row {
                title: "Example".into(),
                detail: detail.into(),
                action: Some(DesktopAction::Command(id.into())),
            };
            assert_eq!(row.button_title(true), ko);
            assert_eq!(row.button_title(false), en);
        }
        assert_eq!(Row::default().button_title(true), "");
    }

    #[test]
    fn diagnostic_cli_actions_describe_the_effect_of_the_next_click() {
        for (titles, ko, en) in [
            (["CLI 설치", "Install CLI"], "설치", "Install"),
            (["CLI 링크 해제", "Unlink CLI"], "링크 해제", "Unlink"),
        ] {
            for title in titles {
                let row = Row {
                    title: title.into(),
                    detail: "~/.local/bin/coderim-preview".into(),
                    action: Some(DesktopAction::Command("cli".into())),
                };
                assert_eq!(row.button_title(true), ko);
                assert_eq!(row.button_title(false), en);
            }
        }
    }
}

/// Restrict native browser handoff to the two supported interactive flows.
/// Callback URLs are local and carry no user-chosen destination.
pub fn sign_in_destination(value: &str) -> bool {
    if value == "https://github.com/login/device" {
        return true;
    }
    if !value.starts_with("https://accounts.google.com/o/oauth2/v2/auth?")
        || value.len() > 4096
        || !value.is_ascii()
        || value
            .bytes()
            .any(|c| c.is_ascii_whitespace() || c.is_ascii_control())
        || value.contains(['\\', '"', '\'', '#'])
    {
        return false;
    }
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    let mut fields = std::collections::BTreeMap::new();
    for (key, val) in url.query_pairs() {
        if !matches!(
            key.as_ref(),
            "client_id"
                | "response_type"
                | "redirect_uri"
                | "scope"
                | "state"
                | "code_challenge"
                | "code_challenge_method"
                | "access_type"
                | "prompt"
                | "include_granted_scopes"
        ) || val.is_empty()
            || val.chars().any(char::is_control)
            || fields.insert(key, val).is_some()
        {
            return false;
        }
    }
    let value = |key: &str| fields.get(key).map(|v| v.as_ref()).unwrap_or_default();
    let Ok(callback) = url::Url::parse(value("redirect_uri")) else {
        return false;
    };
    callback.port().is_some_and(|port| {
        port >= 1024 && value("redirect_uri") == format!("http://127.0.0.1:{port}/callback")
    }) && value("response_type") == "code"
        && value("code_challenge_method") == "S256"
        && value("code_challenge").len() >= 43
        && value("state").len() >= 16
        && value("client_id").ends_with(".apps.googleusercontent.com")
        && !value("scope").is_empty()
}

#[test]
fn only_registered_sign_in_pages_with_local_callbacks_can_be_opened() {
    let base = "https://accounts.google.com/o/oauth2/v2/auth";
    let mut url = url::Url::parse(base).unwrap();
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", "fixture.apps.googleusercontent.com")
        .append_pair("redirect_uri", "http://127.0.0.1:40501/callback")
        .append_pair("scope", "openid email")
        .append_pair("code_challenge", &"z".repeat(43))
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &"s".repeat(32));
    let url = url.as_str();
    assert!(sign_in_destination("https://github.com/login/device"));
    assert!(sign_in_destination(url));
    for invalid in [
        "https://github.com/login/device?user_code=example".into(),
        url.replace("127.0.0.1", "example.invalid"),
        url.replace("40501", "80"),
        url.replace("S256", "plain"),
        url.replace("accounts.google.com", "example.invalid"),
        url.replace("state=", "unknown="),
        format!("{url}&redirect_uri=http://example.invalid"),
        format!("{url}&client_secret=never-open"),
        format!("{url}#fragment"),
    ] {
        assert!(!sign_in_destination(&invalid))
    }
}
