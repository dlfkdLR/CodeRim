//! Included only in a disposable copy of native/notch.rs by display_link.py.
//! No shell, monitors, application data, graphics reads or ordered windows.
use super::*;
use coderim_presentation::RingActivity;
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSApplication;
use objc2_foundation::NSDate;
use objc2_quartz_core::CACurrentMediaTime as clock;
use std::rc::Rc;

thread_local! {
    static CURRENT: RefCell<Option<Rc<Probe>>> = const { RefCell::new(None) };
    static PREFERRED: Cell<f32> = const { Cell::new(0.) };
    static REQUESTS: Cell<u32> = const { Cell::new(0) };
    static CLEARS: Cell<u32> = const { Cell::new(0) };
}

// Separate per-frame dirty rectangles from the full reset at hide.
pub(super) fn requested() {
    REQUESTS.set(REQUESTS.get() + 1);
}
pub(super) fn cleared() {
    CLEARS.set(CLEARS.get() + 1);
}

struct Paint {
    started: f64,
    finished: f64,
    callbacks: usize,
    requests: u32,
    clears: u32,
    visible: bool,
}

pub(super) struct DrawGuard(Rc<Probe>, f64);
pub(super) fn drawing(view: &Surface) -> Option<DrawGuard> {
    let probe = CURRENT.with_borrow(Clone::clone)?;
    std::ptr::eq(view, &*probe.notch.surface).then(|| DrawGuard(probe, clock()))
}

impl Drop for DrawGuard {
    fn drop(&mut self) {
        let p = &self.0;
        p.draws.borrow_mut().push(Paint {
            started: self.1,
            finished: clock(),
            callbacks: p.samples.borrow().len(),
            requests: REQUESTS.get(),
            clears: CLEARS.get(),
            visible: p.notch.panel.isVisible(),
        });
    }
}
pub(super) fn rate(original: CAFrameRateRange) -> CAFrameRateRange {
    let hz = PREFERRED.get();
    if hz == 0. {
        original
    } else {
        CAFrameRateRange {
            minimum: hz,
            maximum: hz,
            preferred: hz,
        }
    }
}

struct Sample {
    arrived: f64,
    timestamp: f64,
    target: f64,
    duration: f64,
    framebuffer: f64,
    finished: f64,
    requests: u32,
    held: bool,
    paused: bool,
    visible: bool,
}
struct Probe {
    screen: Retained<NSScreen>,
    notch: Notch,
    samples: RefCell<Vec<Sample>>,
    draws: RefCell<Vec<Paint>>,
}

// Inject a local owner at the real Surface selector instead of installing
// a full shell. The same Notch::tick and present_frame code drive each step.
pub(super) fn dispatch(view: &Surface, link: &CADisplayLink) -> bool {
    let arrived = clock();
    let Some(p) = CURRENT.with_borrow(Clone::clone) else {
        return false;
    };
    if !std::ptr::eq(view, &*p.notch.surface) {
        return false;
    }
    let timestamp = link.timestamp();
    let target = link.targetTimestamp();
    let duration = link.duration();
    let framebuffer = p.screen.lastDisplayUpdateTimestamp();
    let paused = link.isPaused();
    let before = REQUESTS.get();
    p.notch.tick(link);
    let finished = clock();
    p.samples.borrow_mut().push(Sample {
        arrived,
        timestamp,
        target,
        duration,
        framebuffer,
        finished,
        paused,
        requests: REQUESTS.get() - before,
        held: p.notch.display_link.borrow().is_some(),
        visible: p.notch.panel.isVisible(),
    });
    true
}

fn pump(deadline: f64, done: impl Fn() -> bool) {
    let run_loop = NSRunLoop::mainRunLoop();
    while !done() {
        let left = deadline - clock();
        if left <= 0. {
            break;
        }
        autoreleasepool(|_| {
            run_loop.runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(left.min(0.025)));
        });
    }
}

fn scene(mtm: MainThreadMarker, screen: Retained<NSScreen>, test: &str) -> Rc<Probe> {
    let n = Notch::new(mtm);
    assert!(!n.panel.isVisible());
    n.panel.setIgnoresMouseEvents(true);
    n.panel.setAlphaValue(0.);
    let mut model = DesktopState {
        edge: Edge::Right,
        hover: test == "idle",
        reduce_motion: false,
        animate_gradient: test == "gradient",
        ring_style: if test == "gradient" {
            RingStyle::Gradient
        } else {
            RingStyle::Usage
        },
        ..DesktopState::sample()
    };
    model.rings.resize(3, model.rings[0].clone());
    for (i, r) in model.rings.iter_mut().enumerate() {
        r.id = format!("sample{i}");
        r.activity = if test == "idle" || test == "gradient" {
            RingActivity::Idle
        } else {
            [
                RingActivity::Working,
                RingActivity::Waiting,
                RingActivity::Idle,
            ][i]
        };
        r.used_percent = Some([25., 60., 90.][i]);
    }
    let display = Display::from(&*screen);
    let start = Layout::on_display(display, &model, test != "idle", 0);
    let expanded = Layout::on_display(display, &model, true, 0);
    n.panel.setFrame_display(expanded.frame.into(), false);
    let t = now();
    let mut d = Drawing::new(start, &model, t);
    d.update(start, &model, None, false, false, t);
    if test == "idle" {
        d.update(expanded, &model, None, false, false, t);
    }
    assert!(!d.access.reduce, "Start with system Reduce Motion off");
    n.surface.ivars().replace(Some(d));
    n.sync_targets(&model);
    assert!(n.animating() && !n.panel.isVisible() && n.monitors.borrow().is_empty());
    Rc::new(Probe {
        screen,
        notch: n,
        samples: RefCell::new(Vec::with_capacity(640)),
        draws: RefCell::new(Vec::with_capacity(640)),
    })
}

fn exercise(
    mtm: MainThreadMarker,
    screen: &NSScreen,
    source: &str,
    hz: u32,
    test: &str,
    span: f64,
) {
    let run = format!("{source}-{hz}-{test}");
    let probe = scene(mtm, screen.retain(), test);
    CURRENT.set(Some(probe.clone()));
    let n = &probe.notch;
    PREFERRED.set(hz as f32);
    REQUESTS.set(0);
    CLEARS.set(0);
    // A hidden panel intentionally cannot start its own display link.
    // Install one link directly and let the real teardown invalidate it.
    // SAFETY: The production selector accepts a CADisplayLink on the main thread.
    let link = unsafe {
        if source == "screen" {
            screen.displayLinkWithTarget_selector(&n.surface, sel!(codeRimFrame:))
        } else {
            n.surface
                .displayLinkWithTarget_selector(&n.surface, sel!(codeRimFrame:))
        }
    };
    n.frame_rate(&link);
    let preferred = link.preferredFrameRateRange();
    n.display_link.replace(Some(link.clone()));
    let start = clock();
    // SAFETY: Both the link and the application loop are on the main thread.
    unsafe {
        link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes);
    }
    pump(start + span, || n.display_link.borrow().is_none());
    let end = clock();
    let active_callbacks = probe.samples.borrow().len();
    let active_requests = REQUESTS.get();
    let active_draws = probe.draws.borrow().len();
    let held = n.display_link.borrow().is_some();
    assert!(!n.panel.isVisible());
    let reason = match test {
        "idle" if !held => "idle",
        "idle" => {
            n.hide();
            "timeout"
        }
        "sleep" => {
            n.sleep(false, true);
            "sleep_callback"
        }
        _ => {
            n.hide();
            "hide"
        }
    };
    assert!(!n.panel.isVisible() && !n.animating());
    let stopped = clock();
    pump(stopped + 0.35, || false);
    let observed = clock();
    let late = probe.samples.borrow().len() - active_callbacks;
    let late_requests = REQUESTS.get() - active_requests;
    let late_draws = probe.draws.borrow().len() - active_draws;
    let retained = n.display_link.borrow().is_some();
    CURRENT.take();
    let screen_size = screen.frame().size;
    let ms = |v: f64| (v - start) * 1000.;
    let rel = |v: f64| {
        if v > 0. {
            format!("{:.6}", ms(v))
        } else {
            String::new()
        }
    };
    println!(
        "run,{run},{source},{hz},{test},{reason},{},{},{},{},{:.6},{:.6},{},{},{},{:.6},{active_callbacks},{active_requests},{active_draws},{held},{:.6},{late},{late_requests},{late_draws},{retained},{},{}",
        screen_size.width,
        screen_size.height,
        screen.backingScaleFactor(),
        screen.maximumFramesPerSecond(),
        screen.minimumRefreshInterval() * 1000.,
        screen.maximumRefreshInterval() * 1000.,
        preferred.minimum,
        preferred.maximum,
        preferred.preferred,
        ms(end),
        (observed - stopped) * 1000.,
        n.panel.isVisible(),
        CLEARS.get()
    );
    for (i, s) in probe.samples.borrow().iter().enumerate() {
        println!(
            "tick,{run},{i},{:.6},{},{},{:.6},{},{:.6},{},{},{},{},{}",
            ms(s.arrived),
            rel(s.timestamp),
            rel(s.target),
            s.duration * 1000.,
            rel(s.framebuffer),
            ms(s.finished),
            s.requests,
            s.held,
            s.paused,
            s.visible,
            i >= active_callbacks
        );
    }
    for (i, d) in probe.draws.borrow().iter().enumerate() {
        println!(
            "draw,{run},{i},{:.6},{:.6},{},{},{},{},{}",
            ms(d.started),
            ms(d.finished),
            d.callbacks,
            d.requests,
            d.clears,
            d.visible,
            i >= active_draws
        );
    }
    assert!(!retained && !n.panel.isVisible());
    n.hide();
}

pub fn run_display_link() {
    let mtm = MainThreadMarker::new().unwrap();
    let _app = NSApplication::sharedApplication(mtm);
    let screen = NSScreen::mainScreen(mtm).expect("A main screen is required");
    let run = |source, hz, test, span| {
        autoreleasepool(|_| exercise(mtm, &screen, source, hz, test, span));
    };
    // Keep presentation clocks independent. No virtual display or synthetic
    // timestamps are used, even when the operating system caps a request.
    for hz in [60, 120] {
        run("view", hz, "hidden", 0.55);
    }
    for hz in [60, 120] {
        run("screen", hz, "idle", 2.2);
        run("screen", hz, "active", 3.);
        run("screen", hz, "sleep", 1.);
    }
    run("screen", 0, "active", 2.);
    run("screen", 0, "gradient", 2.);
}
