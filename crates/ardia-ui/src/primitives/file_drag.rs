use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AppContext as _, Context, ExternalDragPayload, ExternalPaths, FileDragPaths, Image,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement, Styled as _,
    StyledImage as _, Window, div,
};

use crate::scale::px;

pub const FILE_DRAG_ICON: f32 = 32.0;

pub struct FileDragGhost {
    icon: Option<Arc<Image>>,
}

impl Render for FileDragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size(px(FILE_DRAG_ICON))
            .children(self.icon.clone().map(|icon| {
                gpui::img(icon)
                    .size(px(FILE_DRAG_ICON))
                    .object_fit(gpui::ObjectFit::Contain)
            }))
    }
}

pub fn dragged_file(path: &str) -> Option<ExternalPaths> {
    (!path.is_empty()).then(|| ExternalPaths(smallvec::smallvec![PathBuf::from(path)]))
}

pub fn outbound(paths: &ExternalPaths) -> Option<ExternalDragPayload> {
    let entries: Vec<(PathBuf, bool)> = paths
        .paths()
        .iter()
        .filter(|path| path.exists())
        .map(|path| (path.clone(), path.is_dir()))
        .collect();
    if entries.is_empty() {
        return None;
    }
    ardia_telemetry::counts::count("download_files_dragged_out");
    Some(ExternalDragPayload::Files(FileDragPaths::new(entries)))
}

pub fn drags_file<E: StatefulInteractiveElement>(
    element: E,
    path: &str,
    icon: Option<Arc<Image>>,
) -> E {
    let Some(file) = dragged_file(path) else {
        return element;
    };
    element
        .on_drag(file, move |_, _, _, cx| {
            let icon = icon.clone();
            cx.new(|_| FileDragGhost { icon })
        })
        .external_drag_payload::<ExternalPaths>(|paths, _, _| outbound(paths))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_still_on_disk_leave_the_window() {
        let dir = std::env::temp_dir().join(format!("ardia-file-drag-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("report.pdf");
        std::fs::write(&file, b"pdf").unwrap();
        let gone = dir.join("gone.pdf");
        let paths = ExternalPaths(smallvec::smallvec![file.clone(), gone]);
        match outbound(&paths) {
            Some(ExternalDragPayload::Files(files)) => {
                assert_eq!(files.entries(), &[(file, false)])
            }
            other => panic!("expected the file, got {other:?}"),
        }
        assert!(outbound(&ExternalPaths(smallvec::smallvec![dir.join("x")])).is_none());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(dragged_file("").is_none());
    }
}
