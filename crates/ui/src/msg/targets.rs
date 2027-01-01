use std::sync::Arc;

use gpui::{Pixels, Point};
use state::{GroupId, ProfileId, TabId};

use crate::popovers::context_menu::MenuEntry;

#[derive(Clone, Debug, PartialEq)]
pub enum MenuTarget {
    Page(TabId),
    App,
    SidebarOverflow,
    StripOverflow,
    Tab(TabId),
    Group(GroupId),
    StripFolder(GroupId),
    Profile,
    NewTab,
    CastSource(TabId),
    Extensions,
    ToolbarExtensions(TabId, Point<Pixels>),
    Extension(String),
    CastRoutes,
    Download(String),
    DownloadsButton,
    ProfileItem(ProfileId),
    LiveFolder(String),
    LiveItem {
        folder: String,
        item: String,
        tab: Option<TabId>,
    },
    Reload(TabId),
    SplitPane(TabId),
    PaneToolbar(crate::content::toolbar_menus::PaneMenu),
    UrlBar(TabId, Option<state::omnibox::PasteAction>),
    Site(crate::site::menus::SiteMenu),
    LittleProfile,
    TileFolder(String),
    TileFolderActions(String),
    Choices(TabId, MenuChoices),
}

#[derive(Clone, PartialEq)]
pub struct MenuChoices(pub Arc<Vec<MenuEntry>>);

impl std::fmt::Debug for MenuChoices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MenuChoices({})", self.0.len())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RenameTarget {
    Tab(TabId),
    Group(GroupId),
}
