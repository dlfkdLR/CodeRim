//! A local preview MSI and a GitHub prerelease use the same signed handoff.
//! Store and portable installations retain their original informational flow.
use super::desktop;
use crate::model::{text, wide};
use coderim_presentation::Reply;
use coderim_update_worker::{
    Architecture, Version,
    preview::{Authorization, Build},
    releases::{PAGES, PER_PAGE, PreviewSearch, REPOSITORY, Search},
    windows::{Handoff, installed_preview, prepare},
};
use reqwest::{
    StatusCode,
    blocking::Client,
    header::{ACCEPT, CONTENT_ENCODING, CONTENT_RANGE},
    redirect::Policy,
};
use std::{
    ffi::OsString,
    io::Read,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::HWND,
        UI::{
            Controls::{
                Dialogs::*, TASKDIALOG_BUTTON, TASKDIALOGCONFIG, TDCBF_CANCEL_BUTTON,
                TDF_ALLOW_DIALOG_CANCELLATION, TDF_USE_COMMAND_LINKS, TaskDialogIndirect,
            },
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

enum Source {
    Online(Client, String),
    File(PathBuf),
}

struct Offer {
    authorization: Authorization,
    source: Source,
}

enum Status {
    Choose,
    NoPreview,
    Offer(Box<Offer>),
    Ready(Handoff),
    Current,
    Available {
        version: Version,
        authenticated: bool,
    },
    Store,
}

fn get(client: &Client, url: &str, limit: usize, end: Instant) -> Result<Vec<u8>, ()> {
    let time = end.checked_duration_since(Instant::now()).ok_or(())?;
    let response = client
        .get(url)
        .timeout(time)
        .header(
            ACCEPT,
            if url.starts_with("https://api.github.com/") {
                "application/vnd.github+json"
            } else {
                "application/octet-stream"
            },
        )
        .send()
        .map_err(|_| ())?;
    if response.status() != StatusCode::OK
        || response.headers().contains_key(CONTENT_ENCODING)
        || response.headers().contains_key(CONTENT_RANGE)
        || response.content_length().is_some_and(|n| n > limit as u64)
    {
        return Err(());
    }
    let mut bytes = Vec::new();
    response
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ())?;
    if bytes.is_empty() || bytes.len() > limit || Instant::now() > end {
        return Err(());
    }
    Ok(bytes)
}

fn start() -> Result<Status, ()> {
    if desktop::packaged() {
        return Ok(Status::Store);
    }
    if installed_preview().map_err(|_| ())? {
        return Ok(Status::Choose);
    }
    check(false)
}

fn check(preview: bool) -> Result<Status, ()> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let client = Client::builder()
        .https_only(true)
        .user_agent(concat!("CodeRim-Windows/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(5))
        .redirect(Policy::custom(|attempt| {
            let to = attempt.url();
            let source = attempt.previous().first().and_then(|u| u.host_str());
            if attempt.previous().len() <= 3
                && source == Some("github.com")
                && to.scheme() == "https"
                && to.username().is_empty()
                && to.password().is_none()
                && to.port().is_none()
                && to.fragment().is_none()
                && matches!(
                    to.host_str(),
                    Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
                )
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|_| ())?;
    let mut search = Search::default();
    let mut previews = PreviewSearch::default();
    let arch = Architecture::current().map_err(|_| ())?;
    for page in 1..=PAGES {
        let url = format!(
            "https://api.github.com/repos/dlfkdLR/CodeRim/releases?per_page={PER_PAGE}&page={page}"
        );
        let limit = if preview {
            previews.remaining()
        } else {
            search.remaining()
        };
        let data = get(&client, &url, limit, deadline)?;
        let done = if preview {
            previews.push(&data, arch)
        } else {
            search.push(&data, arch)
        };
        if done.map_err(|_| ())? {
            break;
        }
    }
    if preview {
        let Some(candidate) = previews.finish().map_err(|_| ())? else {
            return Ok(Status::NoPreview);
        };
        if candidate.build <= Build::current().map_err(|_| ())? {
            return Ok(Status::NoPreview);
        }
        let raw = get(
            &client,
            &format!("{}.manifest.json", candidate.download),
            4096,
            deadline,
        )?;
        let signature = get(
            &client,
            &format!("{}.manifest.sig", candidate.download),
            128,
            deadline,
        )?;
        let authorization = candidate.authenticate(&raw, &signature).map_err(|_| ())?;
        return Ok(Status::Offer(Box::new(Offer {
            authorization,
            source: Source::Online(client, candidate.download),
        })));
    }
    let candidate = search.finish().map_err(|_| ())?;
    if candidate.version <= Version::current() {
        return Ok(Status::Current);
    }
    let authenticated = candidate.signed_metadata_available();
    if authenticated {
        let download = &candidate.download;
        let manifest = get(
            &client,
            &format!("{download}.manifest.json"),
            4096,
            deadline,
        )?;
        let signature = get(&client, &format!("{download}.manifest.sig"), 128, deadline)?;
        candidate
            .authenticate(&manifest, &signature, Version::current())
            .map_err(|_| ())?;
    }
    Ok(Status::Available {
        version: candidate.version,
        authenticated,
    })
}

impl Offer {
    fn stage(self) -> Result<Status, ()> {
        let auth = self.authorization;
        let ready = match self.source {
            Source::File(path) => {
                let file = auth
                    .open_installer(path.parent().ok_or(())?)
                    .map_err(|_| ())?;
                prepare(auth, file)
            }
            Source::Online(client, url) => {
                let response = client
                    .get(url)
                    .timeout(Duration::from_secs(180))
                    .header(ACCEPT, "application/octet-stream")
                    .send()
                    .map_err(|_| ())?;
                if response.status() != StatusCode::OK
                    || response.headers().contains_key(CONTENT_ENCODING)
                    || response.headers().contains_key(CONTENT_RANGE)
                    || response.content_length().is_some_and(|n| n != auth.size())
                {
                    return Err(());
                }
                prepare(auth, response)
            }
        }
        .map_err(|_| ())?;
        Ok(Status::Ready(ready))
    }
}

fn select_local(owner: HWND, ko: bool) -> Result<Option<PathBuf>, ()> {
    let mut name = vec![0u16; 32768];
    let title = wide(text(
        ko,
        "Choose a signed preview MSI",
        "서명된 미리보기 MSI 선택",
    ));
    let mut settings = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: w!("CodeRim Rust Preview (*.msi)\0*.msi\0"),
        lpstrFile: name.as_mut_ptr(),
        nMaxFile: name.len() as u32,
        lpstrTitle: title.as_ptr(),
        Flags: OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT
            | OFN_EXPLORER,
        ..Default::default()
    };
    // SAFETY: Both mutable filename storage and the title live through
    // the modal dialog. The selected file is inspected, never shell-opened.
    if unsafe { GetOpenFileNameW(&mut settings) } == 0 {
        // SAFETY: Reads this thread's common-dialog error after a false result.
        return if unsafe { CommDlgExtendedError() } == 0 {
            Ok(None)
        } else {
            Err(())
        };
    }
    let len = name.iter().position(|unit| *unit == 0).ok_or(())?;
    Ok(Some(OsString::from_wide(&name[..len]).into()))
}

pub(super) enum Completion {
    Done(Reply),
    Restart,
}

pub(super) struct Check {
    receiver: Receiver<Result<Status, ()>>,
    pub serial: u64,
}

fn background(
    run: impl FnOnce() -> Result<Status, ()> + Send + 'static,
) -> Result<Receiver<Result<Status, ()>>, ()> {
    let (tx, receiver) = mpsc::channel();
    thread::Builder::new()
        .name("coderim-release-check".into())
        .spawn(move || {
            // Losing the dashboard drops the handoff and writes cancellation.
            let _ = tx.send(run());
        })
        .map_err(|_| ())?;
    Ok(receiver)
}

fn message(owner: HWND, value: &str, flags: u32) -> i32 {
    // SAFETY: Local text contains only a typed build or file size.
    unsafe {
        MessageBoxW(
            owner,
            wide(value).as_ptr(),
            w!("CodeRim Rust Preview"),
            flags,
        )
    }
}

/// Give each action a descriptive, keyboard-accessible command link.
/// Neither opening a dialog nor pressing Enter by default grants consent.
fn choose(owner: HWND, heading: &str, body: &str, actions: &[&str]) -> Result<Option<usize>, ()> {
    let heading = wide(heading);
    let body = wide(body);
    let labels: Vec<_> = actions.iter().map(|label| wide(label)).collect();
    let buttons: Vec<_> = labels
        .iter()
        .enumerate()
        .map(|(i, label)| TASKDIALOG_BUTTON {
            nButtonID: 1000 + i as i32,
            pszButtonText: label.as_ptr(),
        })
        .collect();
    let config = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: owner,
        pszWindowTitle: w!("CodeRim Rust Preview"),
        pszMainInstruction: heading.as_ptr(),
        pszContent: body.as_ptr(),
        dwCommonButtons: TDCBF_CANCEL_BUTTON,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_USE_COMMAND_LINKS,
        nDefaultButton: IDCANCEL,
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        ..Default::default()
    };
    let mut result = 0;
    // SAFETY: The labels, button array and UTF-16 strings remain live until
    // the synchronous native dialog closes. No callbacks are registered.
    if unsafe {
        TaskDialogIndirect(
            &config,
            &mut result,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } < 0
    {
        return Err(());
    }
    if result == IDCANCEL {
        return Ok(None);
    }
    let selected = usize::try_from(result - 1000).map_err(|_| ())?;
    if selected >= buttons.len() {
        return Err(());
    }
    Ok(Some(selected))
}

impl Check {
    pub fn start(serial: u64) -> Result<Self, ()> {
        Ok(Self {
            receiver: background(start)?,
            serial,
        })
    }

    pub fn poll(&mut self, owner: HWND, ko: bool) -> Option<Completion> {
        match self.advance(owner, ko) {
            Ok(result) => result,
            Err(()) => {
                message(
                    owner,
                    text(
                        ko,
                        "Could not verify or prepare the update. The app will stay open. Check the preview installer, both signed metadata files and the installed app.",
                        "업데이트를 확인하거나 준비하지 못했습니다. 앱은 계속 실행됩니다. 미리보기 설치 파일과 매니페스트·서명 파일, 설치된 앱을 확인하세요.",
                    ),
                    MB_ICONWARNING | MB_OK,
                );
                Some(Completion::Done(Reply::Failed))
            }
        }
    }

    fn advance(&mut self, owner: HWND, ko: bool) -> Result<Option<Completion>, ()> {
        let status = match self.receiver.try_recv() {
            Ok(result) => result?,
            Err(TryRecvError::Empty) => return Ok(None),
            Err(TryRecvError::Disconnected) => return Err(()),
        };
        let finish = |r| Ok(Some(Completion::Done(r)));
        let notice = match status {
            Status::Choose => {
                let heading = text(ko, "Check for a preview update", "미리보기 업데이트 확인");
                let body = text(
                    ko,
                    "The installer, manifest and signature must belong to the same preview release.",
                    "같은 미리보기 버전의 설치 파일과 매니페스트, 서명이 필요합니다.",
                );
                let github = text(ko, "Check GitHub releases", "GitHub에서 릴리스 확인");
                let local = text(ko, "Choose a local MSI", "컴퓨터에서 MSI 선택");
                self.receiver = match choose(owner, heading, body, &[github, local])? {
                    Some(0) => background(|| check(true))?,
                    Some(1) => {
                        let Some(path) = select_local(owner, ko)? else {
                            return finish(Reply::Cancel);
                        };
                        background(move || {
                            let authorization = Authorization::from_local(&path).map_err(|_| ())?;
                            Ok(Status::Offer(Box::new(Offer {
                                authorization,
                                source: Source::File(path),
                            })))
                        })?
                    }
                    None => return finish(Reply::Cancel),
                    _ => return Err(()),
                };
                return Ok(None);
            }
            Status::NoPreview => text(
                ko,
                "No newer signed preview is available.",
                "새로운 서명된 미리보기 버전이 없습니다.",
            ),
            Status::Offer(offer) => {
                let build = offer.authorization.identity().build;
                let mb = offer.authorization.size().div_ceil(1_048_576);
                let ask = text(
                    ko,
                    "The publisher signed this preview manifest. Prepare the installer, verify its contents, then close and restart CodeRim Preview to install it? Your regular installation stays separate.",
                    "미리보기 매니페스트의 게시자 서명을 확인했습니다. 설치 파일을 준비하고 검증한 뒤, 미리보기를 종료하고 설치 후 다시 실행할까요? 기존 정식 설치는 그대로 유지됩니다.",
                );
                let install = text(ko, "Verify, install and restart", "검증 후 설치하고 재시작");
                if choose(
                    owner,
                    &format!("CodeRim {build} ({mb} MiB)"),
                    ask,
                    &[install],
                )? != Some(0)
                {
                    return finish(Reply::Cancel);
                }
                self.receiver = background(move || offer.stage())?;
                return Ok(None);
            }
            Status::Ready(handoff) => {
                handoff.confirm().map_err(|_| ())?;
                return Ok(Some(Completion::Restart));
            }
            Status::Current => text(
                ko,
                "No newer stable Windows build was found.",
                "더 새로운 Windows 정식 버전이 없습니다.",
            ),
            Status::Store => text(
                ko,
                "Open Microsoft Store to check for app updates.",
                "Microsoft Store에서 앱 업데이트를 확인하세요.",
            ),
            Status::Available {
                version,
                authenticated,
            } => {
                let evidence = if authenticated {
                    text(
                        ko,
                        "The installer manifest signature was verified.",
                        "설치 매니페스트 서명을 확인했습니다.",
                    )
                } else {
                    text(
                        ko,
                        "No signed installer metadata is available.",
                        "서명된 설치 매니페스트가 없습니다.",
                    )
                };
                let prompt = text(
                    ko,
                    "Open the official release page? This copy will not replace an installation.",
                    "공식 릴리스 페이지를 여시겠어요? 기존 설치를 자동으로 변경하지 않습니다.",
                );
                return finish(
                    match message(
                        owner,
                        &format!("CodeRim {version}\n{evidence}\n\n{prompt}"),
                        MB_YESNO | MB_DEFBUTTON2 | MB_ICONINFORMATION,
                    ) {
                        IDYES => desktop::open(owner, &format!("{REPOSITORY}/releases")),
                        IDNO => Reply::Cancel,
                        _ => Reply::Failed,
                    },
                );
            }
        };
        if message(owner, notice, MB_OK | MB_ICONINFORMATION) == 0 {
            return Err(());
        }
        finish(Reply::Success)
    }
}
