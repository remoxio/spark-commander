//! The sidebar: the folder tree following the active panel, and the servers by protocol.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::remote::connections::Connections;
use crate::remote::{Address, Scheme};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SidebarTab {
    #[default]
    Tree,
    #[serde(alias = "Favourites")]
    Connections,
    /// Bookmarks, drives, cloud and devices.
    #[serde(alias = "Devices")]
    Places,
    /// The queue: copies, downloads and the other long work.
    Operations,
}

struct Node {
    path: PathBuf,
    name: String,
    expanded: bool,
    /// Its subfolders, once read.
    children: Option<Vec<Node>>,
}

impl Node {
    fn new(path: PathBuf, name: String) -> Self {
        Node { path, name, expanded: false, children: None }
    }

    fn read(&mut self, hidden: bool) {
        self.children = Some(subfolders(&self.path, hidden));
    }

    fn rows<'a>(&'a self, depth: usize, out: &mut Vec<Row<'a>>) {
        let leaf = self.children.as_ref().is_some_and(Vec::is_empty);
        out.push(Row { path: &self.path, name: &self.name, depth, expanded: self.expanded, leaf });
        if let (true, Some(children)) = (self.expanded, &self.children) {
            for child in children {
                child.rows(depth + 1, out);
            }
        }
    }

    fn find(&mut self, path: &Path) -> Option<&mut Node> {
        if self.path == path {
            return Some(self);
        }
        let children = self.children.as_mut()?;
        children.iter_mut().find(|c| path.starts_with(&c.path))?.find(path)
    }

    /// Rereads what is open, so new and removed folders show; closed ones are read when opened.
    fn refresh(&mut self, hidden: bool) {
        let Some(mut old) = self.children.take() else {
            return;
        };
        let mut fresh = subfolders(&self.path, hidden);
        for node in &mut fresh {
            if let Some(ix) = old.iter().position(|was| was.path == node.path && was.expanded) {
                node.expanded = true;
                node.children = old.swap_remove(ix).children;
                node.refresh(hidden);
            }
        }
        self.children = Some(fresh);
    }
}

/// A shown line of the tree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row<'a> {
    pub path: &'a Path,
    pub name: &'a str,
    pub depth: usize,
    pub expanded: bool,
    /// Read, and without subfolders.
    pub leaf: bool,
}

/// The folders of this computer, under the home folder and the file system's roots.
pub struct FolderTree {
    roots: Vec<Node>,
    hidden: bool,
}

impl FolderTree {
    pub fn new(hidden: bool) -> Self {
        let roots = roots().into_iter().map(|(name, path)| Node::new(path, name)).collect();
        FolderTree { roots, hidden }
    }

    pub fn rows(&self) -> Vec<Row<'_>> {
        let mut rows = Vec::new();
        for root in &self.roots {
            root.rows(0, &mut rows);
        }
        rows
    }

    /// Opens or closes a folder, reading its subfolders the first time.
    pub fn toggle(&mut self, path: &Path) {
        let hidden = self.hidden;
        if let Some(node) = self.node(path) {
            if node.children.is_none() {
                node.read(hidden);
            }
            node.expanded = !node.expanded;
        }
    }

    /// Opens folders down to `path`'s parent under the nearest root; false when none holds it.
    pub fn reveal(&mut self, path: &Path) -> bool {
        let hidden = self.hidden;
        let Some(mut node) = self.root_of(path) else {
            return false;
        };
        while node.path != path {
            if node.children.is_none() {
                node.read(hidden);
            }
            node.expanded = true;
            let children = node.children.as_mut().expect("just read");
            let at = match children.iter().position(|c| path.starts_with(&c.path)) {
                Some(at) => at,
                // Hidden, or made since: shown from now on.
                None => {
                    let name = path.strip_prefix(&node.path).ok().and_then(|rest| rest.iter().next());
                    let name = name.map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    children.push(Node::new(node.path.join(&name), name));
                    children.len() - 1
                }
            };
            node = &mut children[at];
        }
        true
    }

    /// Reads again every open folder; with `hidden`, dot folders show.
    pub fn refresh(&mut self, hidden: bool) {
        self.hidden = hidden;
        for root in &mut self.roots {
            root.refresh(hidden);
        }
    }

    fn root_of(&mut self, path: &Path) -> Option<&mut Node> {
        let nearest = self.roots.iter().enumerate().filter(|(_, root)| path.starts_with(&root.path));
        let ix = nearest.max_by_key(|(_, root)| root.path.components().count())?.0;
        Some(&mut self.roots[ix])
    }

    fn node(&mut self, path: &Path) -> Option<&mut Node> {
        self.root_of(path)?.find(path)
    }
}

/// Home first, then the file system's roots.
fn roots() -> Vec<(String, PathBuf)> {
    let home = std::env::home_dir().map(|home| (crate::t!("main.folder_tree.home"), home));
    let mut roots: Vec<_> = home.into_iter().collect();
    #[cfg(windows)]
    for letter in 'C'..='Z' {
        let root = format!("{letter}:\\");
        if Path::new(&root).exists() {
            roots.push((root.clone(), root.into()));
        }
    }
    #[cfg(not(windows))]
    roots.push(("/".to_owned(), PathBuf::from("/")));
    roots
}

/// `path`'s folders by name; none where it cannot be read.
fn subfolders(path: &Path, hidden: bool) -> Vec<Node> {
    let Ok(dir) = std::fs::read_dir(path) else {
        return Vec::new();
    };
    let mut nodes: Vec<Node> = dir
        .flatten()
        .filter(|entry| entry.path().is_dir())
        // Hidden as the panels hide them: dot names, and Windows' hidden attribute (AppData and its junctions).
        .filter(|entry| hidden || !crate::attributes(&entry.file_name(), entry.metadata().ok().as_ref()).0)
        .map(|entry| Node::new(entry.path(), entry.file_name().to_string_lossy().into_owned()))
        .collect();
    nodes.sort_by_cached_key(|node| node.name.to_lowercase());
    nodes
}

/// A server of the Connections section.
#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub name: String,
    pub detail: String,
    /// Its place among the saved; none for a host of `~/.ssh/config`.
    pub saved: Option<usize>,
    pub address: Address,
}

/// A group of the Connections list.
#[derive(Clone, Debug, PartialEq)]
pub enum Group {
    /// The connections in no folder, first, under no heading.
    Top,
    Folder(String),
    /// `~/.ssh/config`'s hosts, read only: that file is the user's.
    SshConfig,
}

/// Ungrouped servers, each folder's (empty ones too), then `~/.ssh/config`'s hosts.
pub fn servers(connections: &Connections, hosts: &[String]) -> Vec<(Group, Vec<Server>)> {
    let saved = |folder: Option<&str>| -> Vec<Server> {
        let inside = connections.saved.iter().enumerate().filter(|(_, c)| c.folder.as_deref() == folder);
        inside.map(|(ix, connection)| Server { name: connection.name.clone(), detail: connection.url(), saved: Some(ix), address: connection.address() }).collect()
    };
    let mut groups = vec![(Group::Top, saved(None))];
    groups.extend(connections.folders.iter().map(|folder| (Group::Folder(folder.clone()), saved(Some(folder)))));
    let host = |host: &String| Server {
        name: host.clone(),
        detail: String::new(),
        saved: None,
        address: Address { scheme: Scheme::Sftp, user: None, host: host.clone(), port: None, path: None },
    };
    if !hosts.is_empty() {
        groups.push((Group::SshConfig, hosts.iter().map(host).collect()));
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveals_reads_and_refreshes() {
        let root = std::env::temp_dir().join(format!("sc-tree-{}", std::process::id()));
        for dir in ["b/inner", "A", ".hidden", "c"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("file"), "").unwrap();
        let mut tree = FolderTree { roots: vec![Node::new(root.clone(), "test".into())], hidden: false };
        assert_eq!(tree.rows().len(), 1);
        assert!(tree.reveal(&root.join("b/inner")));
        let names: Vec<_> = tree.rows().iter().map(|row| (row.name, row.depth)).collect();
        assert_eq!(names, [("test", 0), ("A", 1), ("b", 1), ("inner", 2), ("c", 1)]);
        assert!(!tree.reveal(Path::new("/elsewhere")));
        // A new folder shows, the open ones stay open; hidden ones on request.
        std::fs::create_dir(root.join("b/new")).unwrap();
        tree.refresh(true);
        let names: Vec<_> = tree.rows().iter().map(|row| row.name).collect();
        assert_eq!(names, ["test", ".hidden", "A", "b", "inner", "new", "c"]);
        tree.toggle(&root.join("b"));
        assert_eq!(tree.rows().len(), 5);
        tree.toggle(&root.join("c"));
        let c = tree.rows().into_iter().find(|row| row.name == "c").unwrap();
        assert!(c.expanded && c.leaf);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn groups_servers_by_folder() {
        let ftp = crate::remote::connections::Connection { name: "nas".into(), scheme: Scheme::Ftp, host: "nas.lan".into(), user: Some("me".into()), folder: Some("Home".into()), ..Default::default() };
        let connections = Connections { saved: vec![ftp], folders: vec!["Work".into(), "Home".into()] };
        let groups = servers(&connections, &["homelab".into()]);
        let shown: Vec<_> = groups.iter().map(|(group, servers)| (group.clone(), servers.len())).collect();
        assert_eq!(shown, [(Group::Top, 0), (Group::Folder("Work".into()), 0), (Group::Folder("Home".into()), 1), (Group::SshConfig, 1)]);
        assert_eq!(groups[2].1[0].detail, "ftp://me@nas.lan");
        assert_eq!((groups[2].1[0].saved, groups[3].1[0].saved), (Some(0), None));
    }

    /// Settings and sessions saved under the old names still load.
    #[test]
    fn reads_the_old_names() {
        use crate::menu::Command;
        let tabs: Vec<SidebarTab> = serde_json::from_str(r#"["Favourites", "Devices"]"#).unwrap();
        assert_eq!(tabs, [SidebarTab::Connections, SidebarTab::Places]);
        let keys: std::collections::BTreeMap<Command, String> =
            serde_json::from_str(r#"{"SidebarFavourites": "a", "DirectoryHotlist": "b"}"#).unwrap();
        assert_eq!(keys.into_keys().collect::<Vec<_>>(), [Command::Bookmarks, Command::SidebarConnections]);
    }
}
