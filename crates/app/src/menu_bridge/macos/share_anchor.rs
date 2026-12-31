use gpui::{Bounds, Pixels};
use objc2::MainThreadMarker;
use objc2::runtime::AnyClass;
use objc2_app_kit::NSView;
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSSize};

pub(crate) fn share_anchor(
    anchor: &engine::NativeView,
    button: Option<Bounds<Pixels>>,
) -> Option<engine::Rect> {
    MainThreadMarker::new()?;
    if !anchor.is_owned() {
        return None;
    }
    let host = unsafe { anchor.handle().as_ptr().cast::<NSView>().as_ref()? };
    let gpui = AnyClass::get(c"GPUIView").and_then(|class| {
        host.subviews()
            .iter()
            .find(|view| view.isKindOfClass(class))
    });
    let view = gpui.as_deref().unwrap_or(host);
    let local = picker_rect(view.bounds(), view.isFlipped(), button);
    let rect = host.convertRect_fromView(local, Some(view));
    Some(engine::Rect::new(
        rect.origin.x,
        rect.origin.y,
        rect.size.width,
        rect.size.height,
    ))
}

fn picker_rect(bounds: NSRect, flipped: bool, button: Option<Bounds<Pixels>>) -> NSRect {
    let (x, top, width, height) = match button {
        Some(button) => (
            f64::from(f32::from(button.origin.x)),
            f64::from(f32::from(button.origin.y)),
            f64::from(f32::from(button.size.width)),
            f64::from(f32::from(button.size.height)),
        ),
        None => ((bounds.size.width - 1.0) / 2.0, 36.0, 1.0, 1.0),
    };
    let y = if flipped {
        top
    } else {
        bounds.size.height - top - height
    };
    NSRect::new(
        NSPoint::new(bounds.origin.x + x, bounds.origin.y + y),
        NSSize::new(width, height),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    #[test]
    fn share_anchor_uses_logical_points_for_both_view_orientations() {
        for (dx, dy) in [(0.0, 0.0), (17.5, -13.0)] {
            let bounds = NSRect::new(NSPoint::new(dx, dy), NSSize::new(1200.0, 800.0));
            for (x, top) in [(720.5, 8.0), (205.0, 54.5), (1152.5, 54.5)] {
                let button = Bounds::new(point(px(x), px(top)), size(px(22.0), px(22.0)));
                for flipped in [false, true] {
                    let y = if flipped {
                        f64::from(top)
                    } else {
                        778.0 - f64::from(top)
                    };
                    assert_eq!(
                        picker_rect(bounds, flipped, Some(button)),
                        NSRect::new(
                            NSPoint::new(dx + f64::from(x), dy + y),
                            NSSize::new(22.0, 22.0)
                        )
                    );
                }
            }
        }
    }

    #[test]
    fn share_anchor_without_a_button_is_at_the_top_center() {
        let bounds = NSRect::new(NSPoint::new(20.0, 10.0), NSSize::new(900.0, 600.0));
        for (flipped, y) in [(true, 46.0), (false, 573.0)] {
            assert_eq!(
                picker_rect(bounds, flipped, None),
                NSRect::new(NSPoint::new(469.5, y), NSSize::new(1.0, 1.0))
            );
        }
    }
}
