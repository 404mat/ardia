use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use ardia_state::downloads::{Download, DownloadState};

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

pub fn plain_path(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .all(|part| !matches!(part, Component::ParentDir | Component::CurDir))
}

pub fn regular_file_on_disk(path: &Path) -> bool {
    plain_path(path)
        && std::fs::symlink_metadata(path).is_ok_and(|found| found.file_type().is_file())
}

pub fn draggable_download(download: &Download) -> bool {
    download.state == DownloadState::Finished
        && !download.path.is_empty()
        && plain_path(Path::new(&download.path))
}

pub fn dragged_file(path: &str) -> Option<ExternalPaths> {
    (!path.is_empty() && plain_path(Path::new(path)))
        .then(|| ExternalPaths(smallvec::smallvec![PathBuf::from(path)]))
}

pub fn outbound(paths: &ExternalPaths) -> Option<ExternalDragPayload> {
    let entries: Vec<(PathBuf, bool)> = paths
        .paths()
        .iter()
        .filter(|path| regular_file_on_disk(path))
        .map(|path| (path.clone(), false))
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

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ardia-file-drag-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn download(state: &str, path: &str) -> Download {
        serde_json::from_value(serde_json::json!({
            "id": "d1",
            "path": path,
            "state": state,
        }))
        .unwrap()
    }

    #[test]
    fn relative_and_dotted_paths_never_drag() {
        let dir = scratch("dotted");
        let file = dir.join("report.pdf");
        std::fs::write(&file, b"pdf").unwrap();
        assert!(dragged_file("report.pdf").is_none());
        assert!(dragged_file("./report.pdf").is_none());
        let through_parent = dir
            .join("..")
            .join(dir.file_name().unwrap())
            .join("report.pdf");
        assert!(dragged_file(&through_parent.to_string_lossy()).is_none());
        assert!(!regular_file_on_disk(&through_parent));
        assert!(dragged_file(&file.to_string_lossy()).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folders_never_leave_the_window() {
        let dir = scratch("folder");
        assert!(outbound(&ExternalPaths(smallvec::smallvec![dir.clone()])).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_in_place_of_the_download_never_leaves_the_window() {
        let dir = scratch("symlink");
        let secret = dir.join("secret.txt");
        std::fs::write(&secret, b"secret").unwrap();
        let link = dir.join("report.pdf");
        std::os::unix::fs::symlink(&secret, &link).unwrap();
        assert!(outbound(&ExternalPaths(smallvec::smallvec![link.clone()])).is_none());
        assert!(!regular_file_on_disk(&link));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_finished_downloads_with_a_plain_path_drag() {
        let dir = scratch("states");
        let path = dir.join("photo.png").to_string_lossy().into_owned();
        assert!(draggable_download(&download("finished", &path)));
        for state in ["downloading", "failed", "cancelled"] {
            assert!(!draggable_download(&download(state, &path)), "{state}");
        }
        assert!(!draggable_download(&download("finished", "")));
        assert!(!draggable_download(&download("finished", "photo.png")));
        let dotted = dir
            .join("..")
            .join("photo.png")
            .to_string_lossy()
            .into_owned();
        assert!(!draggable_download(&download("finished", &dotted)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
