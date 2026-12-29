use super::{Outcome, Process, SessionOwner, application, info, inspect, resolve};
use objc2::{AllocAnyThread, msg_send, rc::Retained, runtime::AnyObject};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleScript, NSAppleScriptErrorNumber, NSDictionary, NSNumber,
    NSString,
};

unsafe extern "C" {
    fn devname_r(
        dev: libc::dev_t,
        mode: libc::mode_t,
        buffer: *mut libc::c_char,
        length: libc::c_int,
    ) -> *mut libc::c_char;
}

fn path_text(bytes: &[libc::c_char]) -> Option<String> {
    let end = bytes.iter().position(|b| *b == 0)?;
    String::from_utf8(bytes[..end].iter().map(|&v| v as u8).collect()).ok()
}

fn tty(pid: u32) -> Option<String> {
    let dev = info(pid)?.e_tdev;
    if dev == u32::MAX {
        return None;
    }
    let mut bytes = [0; 128];
    // SAFETY: devname_r writes to the supplied buffer, whose exact length is passed.
    if unsafe { devname_r(dev as libc::dev_t, libc::S_IFCHR, bytes.as_mut_ptr(), 128) }.is_null() {
        return None;
    }
    let name = path_text(&bytes)?;
    if !name.starts_with("tty") || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    Some(format!("/dev/{name}"))
}

fn cwd(pid: u32) -> Option<String> {
    let mut data = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = i32::try_from(size_of::<libc::proc_vnodepathinfo>()).ok()?;
    // SAFETY: Same-user process already verified by inspect. Require a
    // complete path record. No command lines or environment are queried.
    let data = unsafe {
        if libc::proc_pidinfo(
            pid.try_into().ok()?,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            data.as_mut_ptr().cast(),
            size,
        ) != size
        {
            return None;
        }
        data.assume_init()
    };
    path_text(data.pvi_cdir.vip_path.as_flattened())
}

fn source(bundle: &str, selector: &str) -> Option<String> {
    if !selector.starts_with('/') || selector.contains(char::is_control) || selector.len() > 1024 {
        return None;
    }
    let (find, select) = match bundle {
        "com.apple.Terminal" => (
            "repeat with w in windows
                repeat with t in tabs of w
                    if tty of t is wanted then
                        if foundIt then return 2
                        set foundIt to true
                        set pickWindow to contents of w
                        set pickTab to contents of t
                    end if
                end repeat
            end repeat",
            "if tty of pickTab is not wanted then return 5
             set selected of pickTab to true
             set index of pickWindow to 1
             if tty of selected tab of front window is not wanted then return 4",
        ),
        "com.googlecode.iterm2" => (
            "repeat with w in windows
                repeat with t in tabs of w
                    repeat with s in sessions of t
                        if tty of s is wanted then
                            if foundIt then return 2
                            set foundIt to true
                            set pickWindow to contents of w
                            set pickTab to contents of t
                            set pickSession to contents of s
                        end if
                    end repeat
                end repeat
            end repeat",
            "if tty of pickSession is not wanted then return 5
             select pickWindow
             tell pickTab to select
             tell pickSession to select
             if tty of current session of current window is not wanted then return 4",
        ),
        "com.mitchellh.ghostty" => (
            "set candidates to every terminal whose working directory is wanted
             if (count of candidates) is 0 then return 5
             if (count of candidates) is not 1 then return 2
             set foundIt to true
             set pickTerminal to item 1 of candidates",
            "if working directory of pickTerminal is not wanted then return 5
             focus pickTerminal
             set candidates to every terminal whose working directory is wanted
             if (count of candidates) is not 1 then return 4
             if working directory of pickTerminal is not wanted then return 4",
        ),
        _ => return None,
    };
    let value = selector.replace('\\', "\\\\").replace('"', "\\\"");
    Some(format!(
        "try
        if application id \"{bundle}\" is not running then return 5
        set wanted to \"{value}\"
        set foundIt to false
        with timeout of 2 seconds
            tell application id \"{bundle}\"
                {find}
                if not foundIt then return 5
                {select}
            end tell
        end timeout
        return 1
        on error number problem
            if problem is -1743 or problem is -1744 or problem is -128 then return 3
            if problem is -1728 or problem is -600 then return 5
            return 6
        end try"
    ))
}

fn selection(value: i32) -> Outcome {
    match value {
        1 => Outcome::Selected,
        2 => Outcome::Ambiguous,
        3 | -1743 | -1744 | -128 => Outcome::Denied,
        4 => Outcome::AppOnly,
        5 | -1728 | -600 => Outcome::Closed,
        _ => Outcome::Failed,
    }
}

pub(super) fn select(owner: SessionOwner, bundle: &str, expected: Process) -> Outcome {
    let selector = match bundle {
        "com.mitchellh.ghostty" => cwd(owner.pid),
        "com.apple.Terminal" | "com.googlecode.iterm2" => tty(owner.pid),
        _ => None,
    };
    let Some(script) = selector.as_deref().and_then(|s| source(bundle, s)) else {
        return Outcome::AppOnly;
    };
    let Some(script) =
        NSAppleScript::initWithSource(NSAppleScript::alloc(), &NSString::from_str(&script))
    else {
        return Outcome::Failed;
    };
    if resolve(owner, inspect, application)
        .is_none_or(|app| app.processIdentifier() as u32 != expected.pid)
        || inspect(expected.pid) != Some(expected)
    {
        return Outcome::Closed;
    }
    let mut error: Option<Retained<NSDictionary<NSString, AnyObject>>> = None;
    // SAFETY: The script can fail before its error handler runs. Accept a
    // nullable descriptor and the documented NSString-keyed error out
    // parameter. Never retain or display a raw script or error message.
    unsafe {
        let response: Option<Retained<NSAppleEventDescriptor>> =
            msg_send![&*script, executeAndReturnError:&mut error];
        if let Some(descriptor) = response {
            return selection(descriptor.int32Value());
        }
        let number = error
            .and_then(|info| info.objectForKey(NSAppleScriptErrorNumber))
            .and_then(|value| value.downcast::<NSNumber>().ok())
            .map_or(0, |value| value.intValue());
        selection(number.min(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn response_does_not_treat_permission_or_ambiguity_as_a_success() {
        for (value, expected) in [
            (1, Outcome::Selected),
            (2, Outcome::Ambiguous),
            (3, Outcome::Denied),
            (-1743, Outcome::Denied),
            (-1744, Outcome::Denied),
            (-1728, Outcome::Closed),
            (-600, Outcome::Closed),
            (4, Outcome::AppOnly),
            (5, Outcome::Closed),
            (0, Outcome::Failed),
            (6, Outcome::Failed),
        ] {
            assert_eq!(selection(value), expected);
        }
        let ghost = source("com.mitchellh.ghostty", "/fixture").unwrap();
        assert!(
            ghost.find("is not 1 then return 2").unwrap()
                < ghost.find("focus pickTerminal").unwrap()
        );
        assert!(
            source("com.apple.Terminal", "/dev/ttys001")
                .unwrap()
                .contains("selected tab of front window")
        );
        assert!(
            source("com.googlecode.iterm2", "/dev/ttys001")
                .unwrap()
                .contains("current session of current window")
        );
    }
    #[test]
    fn matching_is_unique_bounded_and_never_injects_input() {
        assert!(source("unknown", "/tmp").is_none());
        assert!(source("com.apple.Terminal", "/a\nb").is_none());
        for app in [
            "com.apple.Terminal",
            "com.googlecode.iterm2",
            "com.mitchellh.ghostty",
        ] {
            let script = source(app, "/directory/quote\"\\ end").unwrap();
            assert!(script.contains("quote\\\"\\\\ end"));
            assert!(script.contains("not running then return 5"));
            assert!(
                script.contains("if foundIt then return 2")
                    || script.contains("is not 1 then return 2")
            );
            assert!(!script.contains("do script") && !script.contains("write text"));
        }
    }
}
