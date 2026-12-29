// Temporary compile-only instrumentation for native/smoke.rs.
thread_local! {
    static STEP: std::cell::Cell<Option<std::time::Instant>>=const { std::cell::Cell::new(None) };
    static SUBMISSION: std::cell::Cell<Option<std::time::Instant>>=const { std::cell::Cell::new(None) };
}

pub(super) fn submitted_parent() {
    if STEP.with(|s|s.get().is_some()) {
        SUBMISSION.with(|s|if s.get().is_none(){s.set(Some(std::time::Instant::now()));});
    }
}

// The real engine dispatches a first model after tick(). The functional
// fixture additionally waits for all background reads, which is timed separately.
pub fn first_model(model:DesktopState) {
    let start=STEP.with(|value|value.get()).expect("Native target");
    super::active(|shell|{
        shell.apply(model);
        STEP.with(|value|value.take());
        // The parent may explicitly submit the destination before entering
        // AppKit's blocking begin/endSheet slide. Preserve BOTH times.
        if let Some(frame) = SUBMISSION.with(|s|s.take()) {
            println!("FIRST {:.6} parent",frame.duration_since(start).as_secs_f64()*1000.);
            return;
        }
        let content=shell.settings.window.contentView().expect("Settings");
        let sheet=shell.picker.borrow();
        let root=sheet.as_ref().and_then(|p|p.panel.contentView());
        let first=display_view(root.as_deref().unwrap_or(&content),start,false);
        println!("FIRST {first:.6} view");
    });
}

fn display_view(view:&NSView, start:std::time::Instant, capture:bool) -> f64 {
    view.layoutSubtreeIfNeeded();
    view.window().expect("Attached view").display();
    // SAFETY: CATransaction.flush has no parameters and returns void. This
    // is a submission boundary, not proof of physical scanout.
    let _:()=unsafe{objc2::msg_send![objc2::class!(CATransaction), flush]};
    let submitted=start.elapsed().as_secs_f64()*1000.;
    if !capture { return submitted; }
    // Also time a full extra software redraw/readback outside the UI path.
    let bounds=view.bounds();
    let bitmap=view.bitmapImageRepForCachingDisplayInRect(bounds).expect("Bitmap");
    view.cacheDisplayInRect_toBitmapImageRep(bounds,&bitmap);
    submitted
}

fn pump(seconds:f64){
    let until=objc2_foundation::NSDate::dateWithTimeIntervalSinceNow(seconds);
    objc2_foundation::NSRunLoop::mainRunLoop().runUntilDate(&until);
}

fn read_gauges(shell:&Shell, phase:&str, cycles:usize){
    use std::sync::atomic::Ordering::Relaxed;
    let (ticks, monitors, deadlines)=shell.notch.lifecycle_gauges();
    let scheduled=super::SCHEDULED.load(Relaxed);
    let observing=super::OBSERVING.load(Relaxed);
    let windows=shell.app.windows();
    let visible=windows.iter().filter(|win|win.isVisible()).count();
    let settings=usize::from(shell.settings.window.isVisible());
    let notch=usize::from(shell.notch.panel.isVisible());
    let preview=super::PREVIEW_LINKS.load(Relaxed);
    let registrations=super::preview_count();
    let panel_frames=super::PANEL_TICKS.load(Relaxed);
    println!("LIFE {phase} {cycles} {} {visible} {settings} {notch} {observing} {registrations} {monitors} {scheduled} {deadlines} {ticks} {preview} {panel_frames}",
        windows.count());
}

fn cycles(shell:&Shell) {
    let mut state=DesktopState::sample();
    state.visible=true;
    state.hover=true;
    state.ring_style=RingStyle::Gradient;
    state.animate_gradient=true;
    state.reduce_motion=false;
    state.section=Section::Notch;
    shell.apply(state.clone());
    shell.settings.window.close();
    pump(1.3);
    read_gauges(shell,"collapsed",0);
    for i in 1..=100 {
        autoreleasepool(|_|{
            shell.show_settings();
            assert!(shell.settings.window.isVisible());
            assert_eq!(shell.settings.window.alphaValue(),0.);
            shell.settings.window.close();
            assert!(!shell.settings.window.isVisible());
        });
        if [1,10,50,100].contains(&i) {
            pump(0.3);
            read_gauges(shell,"collapsed",i);
        }
    }
    pump(1.1);
    read_gauges(shell,"idle",100);
    shell.notch.sleep(false,true);
    pump(0.5);
    read_gauges(shell,"asleep",100);
    shell.notch.sleep(false,false);
    state.visible=false;
    shell.apply(state);
    pump(0.5);
    read_gauges(shell,"hidden",100);
}

