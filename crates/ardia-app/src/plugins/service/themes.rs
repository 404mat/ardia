use super::PluginService;

impl PluginService {
    pub fn theme_mark(&self, plugin: &str, id: &str) -> Option<String> {
        let state = self.state.lock();
        state
            .active(plugin)?
            .contributes
            .themes
            .iter()
            .any(|t| t.id == id)
            .then_some(())?;
        state.listings.get(plugin)?.hash.clone()
    }

    pub fn theme_folder(&self, plugin: &str) -> Option<std::path::PathBuf> {
        let folder = self.state.lock().listings.get(plugin)?.folder.clone();
        std::fs::canonicalize(folder).ok()
    }

    pub fn theme_text(&self, plugin: &str, id: &str) -> Result<(String, String), String> {
        let missing = || format!("{plugin} has no theme {id} that is on.");
        let (listing, approved, file) = {
            let state = self.state.lock();
            let manifest = state.active(plugin).ok_or_else(missing)?;
            let spec = manifest
                .contributes
                .themes
                .iter()
                .find(|t| t.id == id)
                .ok_or_else(missing)?;
            let listing = state.listings.get(plugin).cloned().ok_or_else(missing)?;
            let approved = listing.hash.clone().ok_or_else(missing)?;
            (listing, approved, spec.file.clone())
        };
        let path = self
            .folders
            .approved_folder(&listing, &approved)
            .map_err(|_| format!("{plugin} changed since you approved it."))?;
        let unreadable = || format!("{plugin}/{file} can't be read");
        if !super::super::manifest::is_plugin_path(&file) {
            return Err(unreadable());
        }
        let folder = super::super::beneath::Folder::open(&path).map_err(|_| unreadable())?;
        if !listing.official && folder.id().ok().as_deref() != Some(listing.folder_id.as_str()) {
            return Err(format!("{plugin} changed since you approved it."));
        }
        let bytes = match folder.read_path_bounded(&file, crate::config_theme::MAX_FILE) {
            Ok(Some(bytes)) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::FileTooLarge => {
                return Err(format!("{plugin}/{file} is over 1 MB"));
            }
            _ => return Err(unreadable()),
        };
        let text = String::from_utf8(bytes).map_err(|_| format!("{plugin}/{file} isn't text"))?;
        Ok((format!("{plugin}/{file}"), text))
    }
}
