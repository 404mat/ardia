use std::{
    any::Any,
    cell::RefCell,
    ffi::c_void,
    ptr::NonNull,
    rc::{Rc, Weak},
};

use gpui::{Corners, NativeViewId, PaintNativeView, ScaledPixels, Scene};
use gpui_util::ResultExt as _;

use crate::linux::{HostLoop, WaylandNativeView, WaylandViewPlacement};

struct AttachedView {
    id: NativeViewId,
    token: u64,
    host: Box<dyn WaylandNativeView>,
    placement: Option<WaylandViewPlacement>,
}

pub(super) struct WaylandNativeViews {
    host: Option<Rc<dyn HostLoop>>,
    parent: u64,
    views: RefCell<Vec<AttachedView>>,
}

struct Attachment {
    views: Weak<WaylandNativeViews>,
    id: NativeViewId,
}

impl Drop for Attachment {
    fn drop(&mut self) {
        if let Some(views) = self.views.upgrade() {
            views.views.borrow_mut().retain(|view| view.id != self.id);
        }
    }
}

impl WaylandNativeViews {
    pub(super) fn new(host: Option<Rc<dyn HostLoop>>, parent: u64) -> Rc<Self> {
        Rc::new(Self {
            host,
            parent,
            views: RefCell::new(Vec::new()),
        })
    }

    pub(super) fn attach(
        self: &Rc<Self>,
        id: NativeViewId,
        token: NonNull<c_void>,
    ) -> Option<Box<dyn Any>> {
        let host = self.host.as_ref()?;
        let token = token.as_ptr() as usize as u64;
        if self
            .views
            .borrow()
            .iter()
            .any(|view| view.token == token || view.id == id)
        {
            return None;
        }
        let host = host.attach_wayland_view(self.parent, token).log_err()?;
        self.views.borrow_mut().push(AttachedView {
            id,
            token,
            host,
            placement: None,
        });
        Some(Box::new(Attachment {
            views: Rc::downgrade(self),
            id,
        }))
    }

    pub(super) fn detach_all(&self) {
        self.views.borrow_mut().clear();
    }

    pub(super) fn draw(&self, scene: &Scene, scale: f32) {
        let mut views = self.views.borrow_mut();
        let mut above = None;
        for painted in scene.attached_native_views() {
            let Some(view) = views.iter_mut().find(|view| view.id == painted.id) else {
                continue;
            };
            let placement = placement(painted, scale, above)
                .filter(|_| !scene.has_gpu_paint_above_native_view(painted));
            match placement {
                Some(placement) => {
                    if view.host.place(placement).log_err().is_some() {
                        view.placement = Some(placement);
                        above = Some(view.token);
                    } else {
                        view.host.hide();
                        view.placement = None;
                    }
                }
                None => {
                    if view.placement.take().is_some() {
                        view.host.hide();
                    }
                }
            }
        }
        for view in views.iter_mut() {
            if !scene
                .attached_native_views()
                .any(|painted| painted.id == view.id)
                && view.placement.take().is_some()
            {
                view.host.hide();
            }
        }
    }
}

fn placement(
    painted: &PaintNativeView,
    scale: f32,
    above: Option<u64>,
) -> Option<WaylandViewPlacement> {
    if !scale.is_finite()
        || scale <= 0.0
        || scale > 16.0
        || painted.is_transformed()
        || painted.opacity != 1.0
        || painted.hole_corner_radii != Corners::<ScaledPixels>::default()
        || painted.bounds.intersect(&painted.content_mask.bounds) != painted.bounds
    {
        return None;
    }
    let bounds = painted.bounds;
    if bounds.size.width.0 > 32767.0 || bounds.size.height.0 > 32767.0 {
        return None;
    }
    let values = [
        bounds.origin.x.0 / scale,
        bounds.origin.y.0 / scale,
        (bounds.origin.x + bounds.size.width).0 / scale,
        (bounds.origin.y + bounds.size.height).0 / scale,
    ];
    if values
        .iter()
        .any(|value| !value.is_finite() || value.abs() > 32767.0)
    {
        return None;
    }
    let [left, top, right, bottom] = values.map(|value| value.round() as i32);
    if right <= left || bottom <= top {
        return None;
    }
    Some(WaylandViewPlacement {
        bounds: [left, top, right - left, bottom - top],
        scale,
        above,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Bounds, ContentMask, HitboxId, Hsla, Quad, point, size};

    fn page(id: u64) -> PaintNativeView {
        PaintNativeView::new(
            NativeViewId::for_test(id),
            HitboxId::placeholder(),
            Bounds::new(
                point(ScaledPixels(20.0), ScaledPixels(40.0)),
                size(ScaledPixels(200.0), ScaledPixels(100.0)),
            ),
            ContentMask::default(),
            Hsla::transparent_black(),
        )
    }

    #[test]
    fn placement_scales_edges_and_refuses_unsupported_composition() {
        let mut page = page(1);
        page.content_mask.bounds = page.bounds;
        assert_eq!(
            placement(&page, 2.0, Some(8)),
            Some(WaylandViewPlacement {
                bounds: [10, 20, 100, 50],
                scale: 2.0,
                above: Some(8)
            })
        );
        assert!(placement(&page, f32::NAN, None).is_none());
        assert!(placement(&page, 0.0, None).is_none());
        page.opacity = 0.5;
        assert!(placement(&page, 2.0, None).is_none());
        page.opacity = 1.0;
        page.hole_corner_radii.top_left = ScaledPixels(4.0);
        assert!(placement(&page, 2.0, None).is_none());
        page.hole_corner_radii = Corners::default();
        page.content_mask.bounds.size.width = ScaledPixels(100.0);
        assert!(placement(&page, 2.0, None).is_none());
    }

    #[test]
    fn a_shell_overlay_above_the_page_prevents_native_overpaint() {
        let mut page = page(1);
        page.content_mask.bounds = page.bounds;
        let mut scene = Scene::default();
        scene.insert_primitive(page);
        scene.insert_primitive(Quad {
            bounds: page.bounds,
            content_mask: page.content_mask,
            ..Default::default()
        });
        scene.finish();
        let page = scene.attached_native_views().next().unwrap();
        assert!(scene.has_gpu_paint_above_native_view(page));
    }
}
