use super::*;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::NSNumber;
use objc2_quartz_core::{
    CABasicAnimation, CAMediaTiming, CAMediaTimingFunction, kCAMediaTimingFunctionEaseOut,
};

pub(in super::super) fn needs_update(a: &DesktopState, b: &DesktopState) -> bool {
    a.added_providers != b.added_providers
        || a.rows != b.rows
        || a.form != b.form
        || a.ko != b.ko
        || a.reduce_motion != b.reduce_motion
        || a.usage != b.usage
        || (b.added_providers.is_some()
            && (a.alerts != b.alerts
                || a.limits_disabled != b.limits_disabled
                || (!b.search.trim().is_empty() && a.provider_choices != b.provider_choices)))
        || (b.section == Section::Usage
            && (a.chart != b.chart || a.rings != b.rings || a.usage_details != b.usage_details))
        || (b.section == Section::Notch
            && (a.edge != b.edge
                || a.size != b.size
                || a.visible != b.visible
                || a.hover != b.hover
                || a.alerts != b.alerts
                || a.ring_style != b.ring_style
                || a.animate_gradient != b.animate_gradient
                || a.gradient != b.gradient
                || a.accent != b.accent))
}

pub(super) fn animate(view: &NSView, property: &NSString, from: f64, to: f64, duration: f64) {
    view.setWantsLayer(true);
    let Some(layer) = view.layer() else {
        return;
    };
    animate_layer(&layer, property, from, to, duration);
}

pub(in super::super) fn animate_layer(
    layer: &CALayer,
    property: &NSString,
    from: f64,
    to: f64,
    duration: f64,
) {
    let anim = CABasicAnimation::animationWithKeyPath(Some(property));
    // SAFETY: Both properties are scalar Core Animation values. Animation
    // retains the numbers. The model layer always has the final value.
    unsafe {
        anim.setFromValue(Some(&NSNumber::numberWithDouble(from)));
        anim.setToValue(Some(&NSNumber::numberWithDouble(to)));
        anim.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(
            kCAMediaTimingFunctionEaseOut,
        )));
    }
    anim.setDuration(duration);
    layer.addAnimation_forKey(&anim, Some(property));
}

pub(in super::super) fn pairing_entry(view: &NSView, reduce: bool) {
    if reduce || NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
        return;
    }
    animate(view, ns_string!("opacity"), 0., 1., 0.18);
    animate(view, ns_string!("transform.scale"), 0.97, 1., 0.25);
}

impl Settings {
    pub(in crate::native) fn motion_changed(&self, model: &DesktopState, suspended: bool) {
        let stop = suspended
            || model.reduce_motion
            || !self.window.isVisible()
            || NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        if stop {
            for view in [&*self.scroll as &NSView, &*self.status, &*self.refresh] {
                remove_effects(view);
            }
        }
        if let Some(document) = self.scroll.documentView() {
            for child in document.subviews().iter() {
                if let Some(preview) = child.downcast_ref::<crate::native::notch::Preview>() {
                    preview.set_motion_stopped(stop);
                }
                if stop {
                    remove_effects(&child);
                }
            }
        }
        if stop
            && let Some(sheet) = self.window.attachedSheet()
            && let Some(content) = sheet.contentView()
        {
            remove_effects(&content);
            for child in content.subviews().iter() {
                remove_effects(&child);
            }
        }
    }
    pub(in super::super) fn refresh_feedback(&self, model: &DesktopState) {
        if !model.reduce_motion
            && !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
            && self.window.isVisible()
        {
            animate(
                &self.refresh,
                ns_string!("transform.rotation.z"),
                0.,
                -std::f64::consts::TAU,
                0.5,
            );
        }
    }
    pub(in super::super) fn animation(&self, a: &DesktopState, b: &DesktopState) {
        if b.reduce_motion
            || !self.window.isVisible()
            || NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
        {
            self.motion_changed(b, true);

            return;
        }
        if a.status != b.status && !b.status.is_empty() {
            let duration = if b.selected_provider.is_some() {
                0.16
            } else {
                0.18
            };
            animate(&self.status, ns_string!("opacity"), 0.50, 1., duration);
        }
        if a.section != b.section
            || a.selected_provider != b.selected_provider
            || a.usage.as_ref().map(|p| p.destination) != b.usage.as_ref().map(|p| p.destination)
        {
            animate(&self.scroll, ns_string!("opacity"), 0.35, 1., 0.18);
        }
    }
}

fn remove_effects(view: &NSView) {
    if let Some(button) = view.downcast_ref::<Button>() {
        button.stop_feedback();
    }
    if let Some(layer) = view.layer() {
        for key in [
            ns_string!("opacity"),
            ns_string!("transform.scale"),
            ns_string!("transform.rotation.z"),
        ] {
            layer.removeAnimationForKey(key);
        }
    }
}
