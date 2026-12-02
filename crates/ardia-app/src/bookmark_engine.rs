use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ardia_engine::Services;
use ardia_state::bookmarks::{BookmarkNode, BookmarkTree, bookmark_uuid_for, is_bookmark_uuid};
use ardia_state::ids::BookmarkId;
use ardia_state::sync_engine::IndexMap;
use ardia_state::{BrowserState, ProfileId};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use crate::coordinator::AppCoordinator;

const MAX_APPLY_RETRIES: u8 = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct FlatNode {
    pub folder: bool,
    pub parent: Option<String>,
    pub title: String,
    pub url: Option<String>,
    pub added_at: i64,
    pub key: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flat {
    pub nodes: IndexMap<String, FlatNode>,
    pub children: HashMap<String, Vec<String>>,
}

pub fn roots_for(engine: &str) -> (String, String) {
    let name = if engine.is_empty() { "default" } else { engine };
    (format!("bar@{name}"), format!("other@{name}"))
}

pub fn flat_from_tree(tree: &BookmarkTree) -> Flat {
    let mut flat = Flat {
        nodes: IndexMap::with_capacity(tree.len()),
        children: HashMap::new(),
    };
    let (bar, other) = roots_for(&tree.engine_profile);
    for root in [bar, other] {
        if tree.get(&root).is_none() || flat.nodes.contains_key(&root) {
            continue;
        }
        let mut stack: Vec<(String, Option<String>)> = vec![(root, None)];
        while let Some((id, parent)) = stack.pop() {
            if flat.nodes.contains_key(&id) {
                continue;
            }
            let Some(node) = tree.get(&id) else { continue };
            if let Some(parent) = &parent {
                flat.children
                    .entry(parent.clone())
                    .or_default()
                    .push(id.clone());
            }
            let (folder, url, added_at, key) = match node {
                BookmarkNode::Url {
                    url,
                    added_at,
                    sync_key,
                    ..
                } => (false, Some(url.clone()), *added_at, sync_key.clone()),
                BookmarkNode::Folder {
                    added_at, sync_key, ..
                } => (true, None, *added_at, sync_key.clone()),
            };
            flat.nodes.insert(
                id.clone(),
                FlatNode {
                    folder,
                    parent,
                    title: node.title().to_owned(),
                    url,
                    added_at,
                    key,
                },
            );
            if folder {
                let kids = tree.children(&id);
                flat.children
                    .entry(id.clone())
                    .or_insert_with(|| Vec::with_capacity(kids.len()));
                for child in kids.iter().rev() {
                    if !flat.nodes.contains_key(child.as_str()) {
                        stack.push((child.as_str().to_owned(), Some(id.clone())));
                    }
                }
            }
        }
    }
    flat
}

fn engine_node(value: &Value, id: &str, parent: Option<&str>, flat: &mut Flat, depth: usize) {
    if depth > ardia_state::bookmarks::MAX_BOOKMARK_DEPTH + 1 || flat.nodes.contains_key(id) {
        return;
    }
    let folder = value.get("k").and_then(Value::as_str) != Some("u");
    flat.nodes.insert(
        id.to_owned(),
        FlatNode {
            folder,
            parent: parent.map(str::to_owned),
            title: value
                .get("t")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            url: (!folder).then(|| {
                value
                    .get("u")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            }),
            added_at: value
                .get("a")
                .and_then(Value::as_f64)
                .filter(|a| a.is_finite())
                .map_or(0, |a| a as i64),
            key: value.get("key").and_then(Value::as_str).map(str::to_owned),
        },
    );
    if !folder {
        return;
    }
    let mut kids = Vec::new();
    if depth <= ardia_state::bookmarks::MAX_BOOKMARK_DEPTH {
        for child in value
            .get("c")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(child_id) = child.get("id").and_then(Value::as_str) else {
                continue;
            };
            if flat.nodes.contains_key(child_id) {
                continue;
            }
            kids.push(child_id.to_owned());
            engine_node(child, child_id, Some(id), flat, depth + 1);
        }
    }
    flat.children.insert(id.to_owned(), kids);
}

pub fn flat_from_engine(tree: &Value, engine: &str) -> Option<Flat> {
    let (bar, other) = roots_for(engine);
    let bar_node = tree.get("bar")?;
    let other_node = tree.get("other")?;
    let mut flat = Flat::default();
    engine_node(bar_node, &bar, None, &mut flat, 0);
    engine_node(other_node, &other, None, &mut flat, 0);
    Some(flat)
}

fn op_parent(engine: &str, id: &str) -> String {
    let (bar, other) = roots_for(engine);
    if id == bar {
        "bar".into()
    } else if id == other {
        "other".into()
    } else {
        id.to_owned()
    }
}

fn flat_parent(engine: &str, id: &str) -> String {
    let (bar, other) = roots_for(engine);
    match id {
        "bar" => bar,
        "other" => other,
        _ => id.to_owned(),
    }
}

fn longest_rising(values: &[i64]) -> Vec<bool> {
    let mut kept = vec![false; values.len()];
    let mut before = vec![usize::MAX; values.len()];
    let mut tails: Vec<usize> = Vec::new();
    for (i, value) in values.iter().enumerate() {
        if *value < 0 {
            continue;
        }
        let (mut low, mut high) = (0, tails.len());
        while low < high {
            let middle = (low + high) >> 1;
            if values[tails[middle]] < *value {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        if low > 0 {
            before[i] = tails[low - 1];
        }
        if low == tails.len() {
            tails.push(i);
        } else {
            tails[low] = i;
        }
    }
    let mut at = tails.last().copied().unwrap_or(usize::MAX);
    while at != usize::MAX {
        kept[at] = true;
        at = before[at];
    }
    kept
}

struct SlotCounts {
    sums: Vec<i64>,
}

impl SlotCounts {
    fn new(filled: &[bool]) -> Self {
        let mut sums = vec![0i64; filled.len() + 1];
        for i in 1..=filled.len() {
            sums[i] += i64::from(filled[i - 1]);
            let up = i + i.isolate_lowest_one();
            if up <= filled.len() {
                sums[up] += sums[i];
            }
        }
        SlotCounts { sums }
    }

    fn add(&mut self, slot: usize, by: i64) {
        let mut i = slot + 1;
        while i < self.sums.len() {
            self.sums[i] += by;
            i += i.isolate_lowest_one();
        }
    }

    fn before(&self, slot: usize) -> i64 {
        let mut count = 0;
        let mut i = slot;
        while i > 0 {
            count += self.sums[i];
            i -= i.isolate_lowest_one();
        }
        count
    }
}

struct Places {
    places: HashMap<String, usize>,
    have_at: HashMap<String, usize>,
    old_slot: Vec<usize>,
    new_slot: Vec<usize>,
    counts: SlotCounts,
}

impl Places {
    fn new(have: &[String], want: &[String]) -> Option<Places> {
        if have == want {
            return None;
        }
        let have_at: HashMap<String, usize> = have
            .iter()
            .enumerate()
            .map(|(i, id)| (id.clone(), i))
            .collect();
        let positions: Vec<i64> = want
            .iter()
            .map(|id| have_at.get(id).map_or(-1, |i| *i as i64))
            .collect();
        let kept = longest_rising(&positions);
        let kept_at: HashMap<&String, usize> = want
            .iter()
            .enumerate()
            .filter(|(i, _)| kept[*i])
            .map(|(i, id)| (id, i))
            .collect();
        let mut new_slot = vec![0usize; want.len()];
        let mut old_slot = vec![0usize; have.len()];
        let mut slots = 0usize;
        let run = |from: usize, slots: &mut usize, new_slot: &mut Vec<usize>| {
            let mut i = from;
            while i < want.len() && !kept[i] {
                new_slot[i] = *slots;
                *slots += 1;
                i += 1;
            }
        };
        run(0, &mut slots, &mut new_slot);
        for (i, id) in have.iter().enumerate() {
            old_slot[i] = slots;
            slots += 1;
            if let Some(at) = kept_at.get(id) {
                run(at + 1, &mut slots, &mut new_slot);
            }
        }
        let mut filled = vec![false; slots];
        for slot in &old_slot {
            filled[*slot] = true;
        }
        let places = want
            .iter()
            .enumerate()
            .filter(|(i, _)| !kept[*i])
            .map(|(i, id)| (id.clone(), i))
            .collect();
        Some(Places {
            places,
            have_at,
            old_slot,
            new_slot,
            counts: SlotCounts::new(&filled),
        })
    }

    fn take(&mut self, id: &str) -> Option<usize> {
        let i = *self.places.get(id)?;
        if let Some(was) = self.have_at.get(id) {
            self.counts.add(self.old_slot[*was], -1);
        }
        let index = self.counts.before(self.new_slot[i]);
        self.counts.add(self.new_slot[i], 1);
        Some(index.max(0) as usize)
    }
}

pub fn bookmark_ops(from: &Flat, to: &Flat, engine: &str) -> Vec<Value> {
    let (bar, other) = roots_for(engine);
    let mut parent_of: HashMap<String, Option<String>> = from
        .nodes
        .iter()
        .map(|(id, n)| (id.clone(), n.parent.clone()))
        .collect();
    let mut ops = Vec::new();
    let mut queue = vec![bar, other];
    let mut next = 0;
    while next < queue.len() {
        let folder = queue[next].clone();
        next += 1;
        let want: &[String] = to.children.get(&folder).map_or(&[], Vec::as_slice);
        let from_kids: &[String] = from.children.get(&folder).map_or(&[], Vec::as_slice);
        let same_order = from_kids == want
            && from_kids
                .iter()
                .all(|id| parent_of.get(id).and_then(|p| p.as_deref()) == Some(folder.as_str()));
        let mut places = if same_order {
            None
        } else {
            let have: Vec<String> = from_kids
                .iter()
                .filter(|id| parent_of.get(*id).and_then(|p| p.as_deref()) == Some(folder.as_str()))
                .cloned()
                .collect();
            Places::new(&have, want)
        };
        for id in want {
            let Some(node) = to.nodes.get(id) else {
                continue;
            };
            let was = from.nodes.get(id);
            let place = places.as_mut().and_then(|p| p.take(id));
            if !parent_of.contains_key(id) {
                let mut op = Map::new();
                op.insert("op".into(), "add".into());
                op.insert("id".into(), id.clone().into());
                op.insert("k".into(), if node.folder { "f" } else { "u" }.into());
                op.insert("t".into(), node.title.clone().into());
                if let Some(url) = &node.url {
                    op.insert("u".into(), url.clone().into());
                }
                op.insert("a".into(), node.added_at.into());
                if let Some(key) = &node.key {
                    op.insert("key".into(), key.clone().into());
                }
                op.insert("parent".into(), op_parent(engine, &folder).into());
                op.insert("index".into(), place.unwrap_or(0).into());
                ops.push(Value::Object(op));
                parent_of.insert(id.clone(), Some(folder.clone()));
            } else {
                if let Some(index) = place {
                    ops.push(json!({ "op": "move", "id": id, "parent": op_parent(engine, &folder), "index": index }));
                    parent_of.insert(id.clone(), Some(folder.clone()));
                }
                if let Some(was) = was
                    && (was.title != node.title || (node.url.is_some() && was.url != node.url))
                {
                    let mut op = Map::new();
                    op.insert("op".into(), "update".into());
                    op.insert("id".into(), id.clone().into());
                    op.insert("t".into(), node.title.clone().into());
                    if let Some(url) = &node.url {
                        op.insert("u".into(), url.clone().into());
                    }
                    ops.push(Value::Object(op));
                }
            }
            if node.folder {
                queue.push(id.clone());
            }
        }
    }
    for (id, node) in &from.nodes {
        if to.nodes.contains_key(id) || node.parent.is_none() {
            continue;
        }
        let mut under = false;
        let mut at = parent_of.get(id).cloned().flatten();
        let mut hops = 0;
        while let Some(parent) = at.filter(|_| !under && hops < 256) {
            under = !to.nodes.contains_key(&parent);
            at = parent_of.get(&parent).cloned().flatten();
            hops += 1;
        }
        if !under {
            ops.push(json!({ "op": "remove", "id": id }));
        }
    }
    ops
}

fn keeps_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
        && !rest.is_empty()
}

pub fn apply_ops(tree: &Flat, ops: &[Value], engine: &str) -> Flat {
    let mut flat = tree.clone();
    let text = |op: &Value, key: &str| op.get(key).and_then(Value::as_str).map(str::to_owned);
    let detach = |flat: &mut Flat, id: &str| {
        if let Some(parent) = flat.nodes.get(id).and_then(|n| n.parent.clone())
            && let Some(list) = flat.children.get_mut(&parent)
        {
            list.retain(|c| c != id);
        }
    };
    let attach = |flat: &mut Flat, id: &str, parent: &str, index: Option<usize>| {
        if let Some(list) = flat.children.get_mut(parent) {
            let at = index.unwrap_or(list.len()).min(list.len());
            list.insert(at, id.to_owned());
        }
        if let Some(node) = flat.nodes.get_mut(id) {
            node.parent = Some(parent.to_owned());
        }
    };
    let inside = |flat: &Flat, id: &str, of: &str| {
        let mut at = Some(of.to_owned());
        let mut hops = 0;
        while let Some(current) = at {
            if current == id || hops > 256 {
                return true;
            }
            at = flat.nodes.get(&current).and_then(|n| n.parent.clone());
            hops += 1;
        }
        false
    };
    for op in ops {
        let Some(id) = text(op, "id") else { break };
        let kind = text(op, "op").unwrap_or_default();
        let node = flat.nodes.get(&id).cloned();
        match kind.as_str() {
            "remove" => {
                if node.as_ref().is_none_or(|n| n.parent.is_none()) {
                    break;
                }
                detach(&mut flat, &id);
                let mut dropping = vec![id.clone()];
                while let Some(gone) = dropping.pop() {
                    if let Some(children) = flat.children.remove(&gone) {
                        dropping.extend(children);
                    }
                    flat.nodes.shift_remove(&gone);
                }
            }
            "update" => {
                let Some(mut node) = node.filter(|n| n.parent.is_some()) else {
                    break;
                };
                if let Some(t) = text(op, "t") {
                    node.title = t;
                }
                if let Some(u) = text(op, "u").filter(|u| !node.folder && keeps_url(u)) {
                    node.url = Some(u);
                }
                flat.nodes.insert(id, node);
            }
            _ => {
                let parent = flat_parent(engine, &text(op, "parent").unwrap_or_default());
                if !flat.nodes.get(&parent).is_some_and(|n| n.folder) {
                    break;
                }
                let index = op.get("index").and_then(Value::as_u64).map(|i| i as usize);
                if kind == "add" && node.is_some() && op.get("ifAbsent") == Some(&Value::Bool(true))
                {
                    continue;
                }
                if kind == "move" || node.is_some() {
                    let Some(node) = node.filter(|n| n.parent.is_some()) else {
                        break;
                    };
                    if inside(&flat, &id, &parent) {
                        break;
                    }
                    detach(&mut flat, &id);
                    attach(&mut flat, &id, &parent, index);
                    if kind == "add"
                        && let Some(current) = flat.nodes.get_mut(&id)
                    {
                        current.title = text(op, "t").unwrap_or_default();
                        if let Some(u) = text(op, "u").filter(|u| !node.folder && keeps_url(u)) {
                            current.url = Some(u);
                        }
                    }
                    continue;
                }
                let folder = text(op, "k").as_deref() != Some("u");
                let url = text(op, "u").unwrap_or_default();
                if !folder && !keeps_url(&url) {
                    continue;
                }
                flat.nodes.insert(
                    id.clone(),
                    FlatNode {
                        folder,
                        parent: Some(parent.clone()),
                        title: text(op, "t").unwrap_or_default(),
                        url: (!folder).then_some(url),
                        added_at: op.get("a").and_then(Value::as_f64).map_or(0, |a| a as i64),
                        key: text(op, "key"),
                    },
                );
                if folder {
                    flat.children.insert(id.clone(), Vec::new());
                }
                attach(&mut flat, &id, &parent, index);
            }
        }
    }
    flat
}

pub fn tree_from_flat(
    flat: &Flat,
    engine: &str,
    previous: Option<&BookmarkTree>,
    now: i64,
) -> BookmarkTree {
    let (bar, other) = roots_for(engine);
    let mut nodes = Vec::with_capacity(flat.nodes.len());
    for (id, node) in &flat.nodes {
        let bookmark = BookmarkId::new(id.as_str());
        let title = if *id == bar {
            "Bookmarks Bar".to_owned()
        } else if *id == other {
            "Other Bookmarks".to_owned()
        } else {
            node.title.clone()
        };
        if node.folder {
            nodes.push(BookmarkNode::Folder {
                id: bookmark,
                parent_id: node.parent.as_deref().map(BookmarkId::new),
                title,
                children: flat
                    .children
                    .get(id)
                    .into_iter()
                    .flatten()
                    .map(|c| BookmarkId::new(c.as_str()))
                    .collect(),
                added_at: node.added_at,
                sync_key: node.key.clone(),
            });
        } else {
            let favicon = previous.and_then(|t| t.get(id)).and_then(|n| match n {
                BookmarkNode::Url { favicon, .. } => favicon.clone(),
                BookmarkNode::Folder { .. } => None,
            });
            nodes.push(BookmarkNode::Url {
                id: bookmark,
                parent_id: BookmarkId::new(node.parent.as_deref().unwrap_or(&other)),
                title,
                url: node.url.clone().unwrap_or_default(),
                favicon,
                added_at: node.added_at,
                sync_key: node.key.clone(),
            });
        }
    }
    BookmarkTree::from_nodes(engine, nodes, now)
}

#[derive(Default)]
struct EngineState {
    shadow: Option<Arc<Flat>>,
    shown_tree: Option<Arc<BookmarkTree>>,
    synced_tree: Option<Arc<BookmarkTree>>,
    rejected_urls: HashMap<String, String>,
    apply_failures: u8,
    busy: bool,
    need_read: bool,
    need_push: bool,
    started: bool,
}

#[derive(Default)]
pub struct BookmarkSync {
    engines: HashMap<String, EngineState>,
}

impl BookmarkSync {
    pub(crate) fn forget_engine(&mut self, key: &str) {
        if let Some(entry) = self.engines.get_mut(key) {
            entry.started = false;
            entry.apply_failures = 0;
        }
    }
}

static READ: Mutex<Option<HashSet<String>>> = Mutex::new(None);

pub fn engine_read(engine: &str) -> bool {
    READ.lock()
        .as_ref()
        .is_some_and(|read| read.contains(engine))
}

fn mark_read(engine: &str) {
    READ.lock()
        .get_or_insert_with(HashSet::new)
        .insert(engine.to_owned());
}

fn opt_arc_ptr_eq<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => Arc::ptr_eq(x, y),
        (None, None) => true,
        _ => false,
    }
}

fn normalize_non_uuid_ids(tree: &BookmarkTree, known: Option<&Flat>) -> Option<BookmarkTree> {
    let (bar, other) = roots_for(&tree.engine_profile);
    let mut needs = false;
    for node in tree.nodes() {
        let id = node.id().as_str();
        if id != bar
            && id != other
            && !is_bookmark_uuid(id)
            && known.is_none_or(|f| !f.nodes.contains_key(id))
        {
            needs = true;
            break;
        }
    }
    if !needs {
        return None;
    }
    let mut used: HashSet<String> = tree
        .nodes()
        .filter(|n| {
            let id = n.id().as_str();
            id == bar
                || id == other
                || is_bookmark_uuid(id)
                || known.is_some_and(|f| f.nodes.contains_key(id))
        })
        .map(|n| n.id().as_str().to_owned())
        .collect();
    let mut remap: HashMap<String, String> = HashMap::new();
    for node in tree.nodes() {
        let id = node.id().as_str();
        if id == bar
            || id == other
            || is_bookmark_uuid(id)
            || known.is_some_and(|f| f.nodes.contains_key(id))
        {
            continue;
        }
        let mut candidate = bookmark_uuid_for(id);
        let mut salt = 1u64;
        while !used.insert(candidate.clone()) {
            candidate = bookmark_uuid_for(&format!("{id}#{salt}"));
            salt += 1;
        }
        remap.insert(id.to_owned(), candidate);
    }
    let map_id = |id: &BookmarkId| -> BookmarkId {
        remap
            .get(id.as_str())
            .map_or_else(|| id.clone(), |mapped| BookmarkId::new(mapped.as_str()))
    };
    let mut nodes = Vec::with_capacity(tree.len());
    for node in tree.nodes() {
        let old = node.id().as_str();
        let renamed = remap.contains_key(old);
        match node {
            BookmarkNode::Url {
                id,
                parent_id,
                title,
                url,
                favicon,
                added_at,
                sync_key,
            } => {
                nodes.push(BookmarkNode::Url {
                    id: map_id(id),
                    parent_id: map_id(parent_id),
                    title: title.clone(),
                    url: url.clone(),
                    favicon: favicon.clone(),
                    added_at: *added_at,
                    sync_key: sync_key.clone().or_else(|| renamed.then(|| old.to_owned())),
                });
            }
            BookmarkNode::Folder {
                id,
                parent_id,
                title,
                children,
                added_at,
                sync_key,
            } => {
                nodes.push(BookmarkNode::Folder {
                    id: map_id(id),
                    parent_id: parent_id.as_ref().map(&map_id),
                    title: title.clone(),
                    children: children.iter().map(&map_id).collect(),
                    added_at: *added_at,
                    sync_key: sync_key.clone().or_else(|| renamed.then(|| old.to_owned())),
                });
            }
        }
    }
    Some(BookmarkTree::from_nodes(
        &tree.engine_profile,
        nodes,
        ardia_state::store::now_ms(),
    ))
}

fn filter_rejected_ops(
    ops: Vec<Value>,
    desired: &Flat,
    rejected_urls: &HashMap<String, String>,
) -> Vec<Value> {
    if rejected_urls.is_empty() {
        return ops;
    }
    let mut out = Vec::with_capacity(ops.len());
    for mut op in ops {
        let kind = op.get("op").and_then(Value::as_str).unwrap_or_default();
        let id = op.get("id").and_then(Value::as_str).unwrap_or_default();
        let Some(bad_url) = rejected_urls.get(id) else {
            out.push(op);
            continue;
        };
        let op_url = op
            .get("u")
            .and_then(Value::as_str)
            .or_else(|| desired.nodes.get(id).and_then(|n| n.url.as_deref()));
        if op_url != Some(bad_url.as_str()) {
            out.push(op);
            continue;
        }
        if kind == "add" {
            continue;
        }
        if kind == "update"
            && let Some(obj) = op.as_object_mut()
        {
            obj.remove("u");
            out.push(op);
            continue;
        }
        out.push(op);
    }
    out
}

fn prune_rejected_urls(rejected_urls: &mut HashMap<String, String>, tree: &BookmarkTree) {
    if rejected_urls.is_empty() {
        return;
    }
    rejected_urls.retain(|id, bad_url| {
        matches!(
            tree.get(id),
            Some(BookmarkNode::Url { url, .. }) if url == bad_url
        )
    });
}

async fn run_off_main<T: Send + 'static>(
    coordinator: &AppCoordinator,
    job: impl FnOnce() -> T + Send + 'static,
) -> T {
    if !coordinator.has_spawner() {
        return job();
    }
    let (tx, rx) = futures::channel::oneshot::channel();
    let wake = coordinator.weak();
    let slot = Arc::new(Mutex::new(Some(job)));
    let worker_slot = Arc::clone(&slot);
    let started =
        crate::counted::thread_under("ardia-bookmarks", crate::counted::token(), move || {
            if let Some(work) = worker_slot.lock().take() {
                let out = work();
                let _ = tx.send(out);
                if let Some(coordinator) = wake.upgrade() {
                    coordinator.wake();
                }
            }
        });
    if started.is_err()
        && let Some(work) = slot.lock().take()
    {
        return work();
    }
    match rx.await {
        Ok(out) => out,
        Err(_) => slot
            .lock()
            .take()
            .expect("bookmark offload worker dropped without producing output")(),
    }
}

enum ReadWork {
    Unchanged,
    Apply {
        fetched: Arc<Flat>,
        merged: Arc<Flat>,
        next_tree: Arc<BookmarkTree>,
        tree_changed: bool,
        to_send: Vec<Value>,
    },
}

struct ReadInputs {
    engine: String,
    answer: Value,
    shadow: Option<Arc<Flat>>,
    shown_tree: Option<Arc<BookmarkTree>>,
    synced_tree: Option<Arc<BookmarkTree>>,
    current_tree: Option<Arc<BookmarkTree>>,
    rejected_urls: HashMap<String, String>,
    now: i64,
}

fn prepare_read_work(inputs: ReadInputs) -> Option<ReadWork> {
    let ReadInputs {
        engine,
        answer,
        shadow,
        shown_tree,
        synced_tree,
        current_tree,
        rejected_urls,
        now,
    } = inputs;
    let fetched = Arc::new(flat_from_engine(&answer, &engine)?);
    let unchanged_local = if shadow.is_some() {
        opt_arc_ptr_eq(&current_tree, &synced_tree)
    } else {
        opt_arc_ptr_eq(&current_tree, &shown_tree)
    };
    let edits = if unchanged_local {
        Vec::new()
    } else {
        let shown_flat = if shadow.is_some() {
            None
        } else {
            shown_tree.as_deref().map(flat_from_tree)
        };
        let base = shadow.as_deref().or(shown_flat.as_ref());
        let desired_normalized = current_tree
            .as_deref()
            .and_then(|t| normalize_non_uuid_ids(t, shadow.as_deref().or(Some(fetched.as_ref()))));
        let desired = desired_normalized
            .as_ref()
            .or(current_tree.as_deref())
            .map(flat_from_tree);
        match (base, desired) {
            (Some(base), Some(desired)) => {
                let raw = bookmark_ops(base, &desired, &engine);
                filter_rejected_ops(raw, &desired, &rejected_urls)
            }
            _ => Vec::new(),
        }
    };
    if edits.is_empty()
        && shadow.as_deref() == Some(fetched.as_ref())
        && opt_arc_ptr_eq(&current_tree, &synced_tree)
        && current_tree.is_some()
    {
        return Some(ReadWork::Unchanged);
    }
    let merged = if edits.is_empty() {
        Arc::clone(&fetched)
    } else {
        Arc::new(apply_ops(&fetched, &edits, &engine))
    };
    let to_send = if edits.is_empty() {
        Vec::new()
    } else {
        filter_rejected_ops(
            bookmark_ops(&fetched, &merged, &engine),
            &merged,
            &rejected_urls,
        )
    };
    let next_tree = Arc::new(tree_from_flat(
        &merged,
        &engine,
        current_tree.as_deref(),
        now,
    ));
    let tree_changed = current_tree.as_deref() != Some(next_tree.as_ref());
    Some(ReadWork::Apply {
        fetched,
        merged,
        next_tree,
        tree_changed,
        to_send,
    })
}

struct PushWork {
    normalized: Option<Arc<BookmarkTree>>,
    desired_flat: Arc<Flat>,
    ops: Vec<Value>,
    diff_ms: u64,
}

fn prepare_push_work(
    shadow: &Flat,
    desired_tree: &BookmarkTree,
    engine: &str,
    rejected_urls: &HashMap<String, String>,
) -> PushWork {
    let normalized = normalize_non_uuid_ids(desired_tree, Some(shadow)).map(Arc::new);
    let effective = normalized.as_deref().unwrap_or(desired_tree);
    let desired_flat = Arc::new(flat_from_tree(effective));
    let diff_started = std::time::Instant::now();
    let ops = filter_rejected_ops(
        bookmark_ops(shadow, &desired_flat, engine),
        &desired_flat,
        rejected_urls,
    );
    let diff_ms = diff_started.elapsed().as_millis() as u64;
    PushWork {
        normalized,
        desired_flat,
        ops,
        diff_ms,
    }
}

impl AppCoordinator {
    fn loaded_bookmark_profile(&self, state: &BrowserState, engine: &str) -> Option<ProfileId> {
        let canonical = crate::reconcile::chromium_profile_folder(engine);
        state
            .profile_order
            .iter()
            .find(|p| {
                !p.is_incognito()
                    && crate::reconcile::canonical_profile_folder(state, p) == canonical
                    && self.engine_profile(p).is_some()
            })
            .cloned()
    }

    pub(crate) fn bookmarks_need_push(&self, state: &BrowserState) -> bool {
        let bridge = self.bridge.lock();
        bridge.bookmark_sync.engines.iter().any(|(engine, entry)| {
            entry.shadow.is_some()
                && state.bookmarks.get(engine).is_some_and(|tree| {
                    !entry
                        .synced_tree
                        .as_ref()
                        .is_some_and(|synced| Arc::ptr_eq(synced, tree))
                })
        })
    }

    pub(crate) fn engine_bookmarks_read(&self, engine: &str) -> bool {
        self.bridge
            .lock()
            .bookmark_sync
            .engines
            .get(engine)
            .is_some_and(|e| e.shadow.is_some())
    }

    pub(crate) fn load_engine_bookmarks(&self) {
        let state = self.store.snapshot();
        for profile in state.profile_order.iter() {
            if profile.is_incognito() || self.engine_profile(profile).is_none() {
                continue;
            }
            let engine = state.engine_profile(profile);
            let start = {
                let mut bridge = self.bridge.lock();
                let entry = bridge
                    .bookmark_sync
                    .engines
                    .entry(engine.clone())
                    .or_default();
                let first = !std::mem::replace(&mut entry.started, true);
                if first && entry.shadow.is_none() {
                    entry.shown_tree = state.bookmarks.get(&engine).cloned();
                }
                first
            };
            if start {
                self.read_engine_bookmarks(&engine);
            }
        }
    }

    pub(crate) fn engine_bookmarks_changed(&self, event: &ardia_engine::ServiceEvent) {
        let canonical = crate::reconcile::chromium_profile_folder(
            crate::history_sync::event_profile_folder(event),
        );
        let engines: Vec<String> = {
            let mut bridge = self.bridge.lock();
            bridge
                .bookmark_sync
                .engines
                .iter_mut()
                .filter(|(key, entry)| {
                    entry.shadow.is_some()
                        && crate::reconcile::chromium_profile_folder(key) == canonical
                })
                .map(|(key, entry)| {
                    entry.apply_failures = 0;
                    key.clone()
                })
                .collect()
        };
        for engine in engines {
            self.read_engine_bookmarks(&engine);
        }
    }

    pub(crate) fn push_engine_bookmarks(&self) {
        let state = self.store.snapshot();
        let engines: Vec<String> = {
            let mut bridge = self.bridge.lock();
            bridge
                .bookmark_sync
                .engines
                .iter_mut()
                .filter(|(engine, entry)| {
                    entry.shadow.is_some()
                        && state.bookmarks.get(engine.as_str()).is_some_and(|tree| {
                            !entry
                                .synced_tree
                                .as_ref()
                                .is_some_and(|synced| Arc::ptr_eq(synced, tree))
                        })
                })
                .map(|(engine, entry)| {
                    entry.apply_failures = 0;
                    entry.need_push = true;
                    engine.clone()
                })
                .collect()
        };
        for engine in engines {
            self.work_engine_bookmarks(&engine);
        }
    }

    fn read_engine_bookmarks(&self, engine: &str) {
        self.bridge
            .lock()
            .bookmark_sync
            .engines
            .entry(engine.to_owned())
            .or_default()
            .need_read = true;
        self.work_engine_bookmarks(engine);
    }

    fn install_bookmarks_tree(
        &self,
        engine: &str,
        expected: Option<&Arc<BookmarkTree>>,
        next_tree: &Arc<BookmarkTree>,
    ) -> bool {
        let previous_synced = {
            let mut bridge = self.bridge.lock();
            bridge
                .bookmark_sync
                .engines
                .get_mut(engine)
                .and_then(|entry| entry.synced_tree.replace(Arc::clone(next_tree)))
        };
        match self
            .store
            .replace_bookmarks_if_current(engine, expected, Arc::clone(next_tree))
        {
            Ok(_) => true,
            Err(_) => {
                if let Some(entry) = self.bridge.lock().bookmark_sync.engines.get_mut(engine) {
                    entry.synced_tree = previous_synced;
                }
                false
            }
        }
    }

    fn handle_apply_reply(
        &self,
        engine: &str,
        reply: Result<Value, ardia_engine::EngineError>,
        applied_flat: Arc<Flat>,
        applied_tree: Arc<BookmarkTree>,
    ) {
        let latest_tree = self.store.snapshot().bookmarks.get(engine).cloned();
        let mut bridge = self.bridge.lock();
        let Some(entry) = bridge.bookmark_sync.engines.get_mut(engine) else {
            drop(bridge);
            self.finish_bookmark_work(engine, false);
            return;
        };
        match reply {
            Ok(value) => {
                let skipped = value.get("skipped").and_then(Value::as_u64).unwrap_or(0);
                let invalid: Vec<String> = value
                    .get("invalid")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                if !invalid.is_empty() {
                    for id in &invalid {
                        if let Some(url) =
                            applied_flat.nodes.get(id).and_then(|node| node.url.clone())
                        {
                            entry.rejected_urls.insert(id.clone(), url);
                        }
                    }
                    log::warn!(
                        "[bookmarks] Chrome rejected {} invalid bookmark URL(s) in {engine}",
                        invalid.len()
                    );
                }
                if skipped == 0 && invalid.is_empty() {
                    entry.shadow = Some(applied_flat);
                    entry.synced_tree = Some(applied_tree);
                    entry.apply_failures = 0;
                } else {
                    entry.apply_failures = entry.apply_failures.saturating_add(1);
                    if entry.apply_failures <= MAX_APPLY_RETRIES {
                        entry.synced_tree = None;
                        entry.need_read = true;
                    } else {
                        log::warn!(
                            "[bookmarks] stopping bookmark sync retries for {engine} after {} failed apply attempts (skipped={skipped}, invalid={})",
                            entry.apply_failures,
                            invalid.len()
                        );
                        entry.synced_tree = latest_tree;
                    }
                }
            }
            Err(problem) => {
                log::warn!("[bookmarks] couldn't save {engine}'s bookmarks to Chrome: {problem}");
                entry.apply_failures = entry.apply_failures.saturating_add(1);
                if entry.apply_failures <= MAX_APPLY_RETRIES {
                    entry.synced_tree = None;
                    entry.need_read = true;
                } else {
                    log::warn!(
                        "[bookmarks] stopping bookmark sync retries for {engine} after {} errors",
                        entry.apply_failures
                    );
                    entry.synced_tree = latest_tree;
                }
            }
        }
        drop(bridge);
        self.finish_bookmark_work(engine, false);
    }

    fn work_engine_bookmarks(&self, engine: &str) {
        let take = {
            let mut bridge = self.bridge.lock();
            let state = bridge
                .bookmark_sync
                .engines
                .entry(engine.to_owned())
                .or_default();
            if state.busy || !(state.need_read || state.need_push) {
                None
            } else {
                state.busy = true;
                let read = state.need_read;
                if read {
                    state.need_read = false;
                    state.need_push = false;
                } else {
                    state.need_push = false;
                }
                Some(read)
            }
        };
        let Some(read) = take else { return };
        let Some(profile) = self.loaded_bookmark_profile(&self.store.snapshot(), engine) else {
            if read && let Some(entry) = self.bridge.lock().bookmark_sync.engines.get_mut(engine) {
                entry.started = false;
            }
            self.finish_bookmark_work(engine, false);
            return;
        };
        let (Some(core), Some(dir)) = (self.engine(), self.service_profile_dir(&profile)) else {
            if read && let Some(entry) = self.bridge.lock().bookmark_sync.engines.get_mut(engine) {
                entry.started = false;
            }
            self.finish_bookmark_work(engine, false);
            return;
        };
        let me = self.weak();
        let engine = engine.to_owned();
        if read {
            let watch = Services::new(core.as_ref(), &dir).bookmarks().watch();
            let tree = Services::new(core.as_ref(), &dir).bookmarks().tree();
            let apply_core = core.clone();
            self.spawn(async move {
                let _ = watch.await;
                let answer = tree.await;
                let Some(me) = me.upgrade() else { return };
                let Ok(answer) = answer else {
                    log::warn!("[bookmarks] couldn't read {engine}'s bookmarks from Chrome");
                    me.finish_bookmark_work(&engine, false);
                    return;
                };
                let current_tree = me.store.snapshot().bookmarks.get(&engine).cloned();
                let (shadow, shown_tree, synced_tree, rejected_urls) = {
                    let mut bridge = me.bridge.lock();
                    let entry = bridge
                        .bookmark_sync
                        .engines
                        .entry(engine.clone())
                        .or_default();
                    if let Some(tree) = current_tree.as_deref() {
                        prune_rejected_urls(&mut entry.rejected_urls, tree);
                    }
                    (
                        entry.shadow.clone(),
                        entry.shown_tree.clone(),
                        entry.synced_tree.clone(),
                        entry.rejected_urls.clone(),
                    )
                };
                let work_engine = engine.clone();
                let work_current = current_tree.clone();
                let now = ardia_state::store::now_ms();
                let prepared = run_off_main(&me, move || {
                    prepare_read_work(ReadInputs {
                        engine: work_engine,
                        answer,
                        shadow,
                        shown_tree,
                        synced_tree,
                        current_tree: work_current,
                        rejected_urls,
                        now,
                    })
                })
                .await;
                let Some(prepared) = prepared else {
                    log::warn!("[bookmarks] couldn't parse {engine}'s bookmarks from Chrome");
                    me.finish_bookmark_work(&engine, false);
                    return;
                };
                match prepared {
                    ReadWork::Unchanged => {
                        let latest_tree = me.store.snapshot().bookmarks.get(&engine).cloned();
                        if let Some(entry) = me.bridge.lock().bookmark_sync.engines.get_mut(&engine)
                        {
                            entry.apply_failures = 0;
                            if !opt_arc_ptr_eq(&latest_tree, &current_tree) {
                                entry.need_push = true;
                            }
                        }
                        mark_read(&engine);
                        me.finish_bookmark_work(&engine, false);
                    }
                    ReadWork::Apply {
                        fetched,
                        merged,
                        next_tree,
                        tree_changed,
                        to_send,
                    } => {
                        if let Some(entry) = me.bridge.lock().bookmark_sync.engines.get_mut(&engine)
                        {
                            entry.shadow = Some(Arc::clone(&fetched));
                            entry.shown_tree = None;
                        }
                        let adopted_tree = if tree_changed {
                            if !me.install_bookmarks_tree(
                                &engine,
                                current_tree.as_ref(),
                                &next_tree,
                            ) {
                                if let Some(entry) =
                                    me.bridge.lock().bookmark_sync.engines.get_mut(&engine)
                                {
                                    entry.need_read = true;
                                }
                                mark_read(&engine);
                                me.finish_bookmark_work(&engine, false);
                                return;
                            }
                            Arc::clone(&next_tree)
                        } else {
                            let latest_tree = me.store.snapshot().bookmarks.get(&engine).cloned();
                            if !opt_arc_ptr_eq(&latest_tree, &current_tree) {
                                if let Some(entry) =
                                    me.bridge.lock().bookmark_sync.engines.get_mut(&engine)
                                {
                                    entry.need_read = true;
                                }
                                mark_read(&engine);
                                me.finish_bookmark_work(&engine, false);
                                return;
                            }
                            let kept = current_tree
                                .clone()
                                .unwrap_or_else(|| Arc::clone(&next_tree));
                            if let Some(entry) =
                                me.bridge.lock().bookmark_sync.engines.get_mut(&engine)
                            {
                                entry.synced_tree = Some(Arc::clone(&kept));
                            }
                            kept
                        };
                        mark_read(&engine);
                        if to_send.is_empty() {
                            if let Some(entry) =
                                me.bridge.lock().bookmark_sync.engines.get_mut(&engine)
                            {
                                entry.apply_failures = 0;
                            }
                            me.finish_bookmark_work(&engine, false);
                            return;
                        }
                        let reply = Services::new(apply_core.as_ref(), &dir)
                            .bookmarks()
                            .apply(Value::Array(to_send))
                            .await;
                        me.handle_apply_reply(&engine, reply, merged, adopted_tree);
                    }
                }
            });
            return;
        }
        let current_tree = self.store.snapshot().bookmarks.get(&engine).cloned();
        let Some(desired_tree) = current_tree else {
            self.finish_bookmark_work(&engine, false);
            return;
        };
        let (shadow, rejected_urls) = {
            let mut bridge = self.bridge.lock();
            let Some(entry) = bridge.bookmark_sync.engines.get_mut(&engine) else {
                drop(bridge);
                self.finish_bookmark_work(&engine, false);
                return;
            };
            if entry
                .synced_tree
                .as_ref()
                .is_some_and(|synced| Arc::ptr_eq(synced, &desired_tree))
            {
                drop(bridge);
                self.finish_bookmark_work(&engine, false);
                return;
            }
            let Some(shadow) = entry.shadow.clone() else {
                drop(bridge);
                self.finish_bookmark_work(&engine, false);
                return;
            };
            prune_rejected_urls(&mut entry.rejected_urls, &desired_tree);
            (shadow, entry.rejected_urls.clone())
        };
        self.spawn(async move {
            let Some(me) = me.upgrade() else { return };
            let work_engine = engine.clone();
            let work_tree = Arc::clone(&desired_tree);
            let work = run_off_main(&me, move || {
                prepare_push_work(&shadow, &work_tree, &work_engine, &rejected_urls)
            })
            .await;
            ardia_telemetry::counts::raise("bookmark_sync_diff_ms_max", work.diff_ms);
            let target_tree = if let Some(normalized) = work.normalized {
                if !me.install_bookmarks_tree(&engine, Some(&desired_tree), &normalized) {
                    if let Some(entry) = me.bridge.lock().bookmark_sync.engines.get_mut(&engine) {
                        entry.need_push = true;
                    }
                    me.finish_bookmark_work(&engine, false);
                    return;
                }
                normalized
            } else {
                Arc::clone(&desired_tree)
            };
            if work.ops.is_empty() {
                if let Some(entry) = me.bridge.lock().bookmark_sync.engines.get_mut(&engine) {
                    entry.synced_tree = Some(target_tree);
                    entry.apply_failures = 0;
                }
                me.finish_bookmark_work(&engine, false);
                return;
            }
            let reply = Services::new(core.as_ref(), &dir)
                .bookmarks()
                .apply(Value::Array(work.ops))
                .await;
            me.handle_apply_reply(&engine, reply, work.desired_flat, target_tree);
        });
    }

    fn finish_bookmark_work(&self, engine: &str, _failed: bool) {
        let again = {
            let mut bridge = self.bridge.lock();
            let state = bridge
                .bookmark_sync
                .engines
                .entry(engine.to_owned())
                .or_default();
            state.busy = false;
            state.need_read || state.need_push
        };
        if again {
            let me = self.weak();
            let engine = engine.to_owned();
            self.post(move |_| {
                if let Some(me) = me.upgrade() {
                    me.work_engine_bookmarks(&engine);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> ardia_state::IdGen {
        ardia_state::IdGen::with_launch("bm")
    }

    fn tree() -> BookmarkTree {
        let ids = ids();
        let mut tree = BookmarkTree::new("", 1);
        let bar = tree.bar();
        let folder = tree.add_folder(&ids, &bar, None, "Work", 2).unwrap();
        tree.add_url(&ids, &folder, None, "Docs", "https://docs.example/", 3)
            .unwrap();
        tree.add_url(&ids, &bar, None, "A", "https://a.example/", 4)
            .unwrap();
        let other = tree.other();
        tree.add_url(&ids, &other, None, "O", "https://o.example/", 5)
            .unwrap();
        tree
    }

    fn engine_json(flat: &Flat, id: &str) -> Value {
        let node = &flat.nodes[id];
        let mut value = json!({ "id": id, "k": if node.folder { "f" } else { "u" }, "t": node.title, "a": node.added_at });
        if let Some(url) = &node.url {
            value["u"] = url.clone().into();
        }
        if node.folder {
            value["c"] = Value::Array(
                flat.children[id]
                    .iter()
                    .map(|c| engine_json(flat, c))
                    .collect(),
            );
        }
        value
    }

    #[test]
    fn a_store_tree_round_trips_through_the_engine_shape() {
        let flat = flat_from_tree(&tree());
        let (bar, other) = roots_for("");
        let engine =
            json!({ "bar": engine_json(&flat, &bar), "other": engine_json(&flat, &other) });
        let back = flat_from_engine(&engine, "").unwrap();
        assert_eq!(back.children, flat.children);
        assert_eq!(back.nodes.len(), flat.nodes.len());
        let rebuilt = tree_from_flat(&back, "", None, 9);
        assert_eq!(flat_from_tree(&rebuilt).children, flat.children);
    }

    #[test]
    fn ops_turn_the_old_tree_into_the_new_one_like_flat_bookmarks() {
        let before = tree();
        let mut after = before.clone();
        let bar = after.bar();
        let ids: Vec<BookmarkId> = after.children(bar.as_str()).to_vec();
        after.move_node(ids[1].as_str(), &bar, Some(0)).unwrap();
        after.rename(ids[0].as_str(), "Work 2").unwrap();
        let other = after.other();
        let added = after
            .add_url(
                &ardia_state::IdGen::with_launch("bm2"),
                &other,
                None,
                "New",
                "https://new.example/",
                7,
            )
            .unwrap();
        let docs = after.children(ids[0].as_str()).to_vec();
        after.remove(docs[0].as_str()).unwrap();
        let from = flat_from_tree(&before);
        let to = flat_from_tree(&after);
        let ops = bookmark_ops(&from, &to, "");
        let kinds: Vec<&str> = ops.iter().map(|o| o["op"].as_str().unwrap()).collect();
        assert_eq!(kinds, vec!["move", "update", "add", "remove"]);
        assert_eq!(ops[2]["id"], json!(added.as_str()));
        assert_eq!(ops[2]["parent"], json!("other"));
        let applied = apply_ops(&from, &ops, "");
        assert_eq!(applied.children, to.children);
        assert_eq!(
            applied.nodes.keys().collect::<HashSet<_>>(),
            to.nodes.keys().collect::<HashSet<_>>()
        );
        assert!(bookmark_ops(&to, &to, "").is_empty());
        assert!(!keeps_url("javascript"));
        assert!(keeps_url("https://x"));
    }

    #[test]
    fn forgetting_a_released_engine_preserves_bookmark_shadow_for_unloaded_edits() {
        use ardia_state::actions::Action;
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let window = app.store().snapshot().window_order[0].clone();
        let work = app
            .dispatch_action(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .expect("work profile");
        let key = app.store().snapshot().engine_profile(&work);
        let (bar, other) = roots_for(&key);
        let initial = json!({
            "bar": { "id": bar, "k": "f", "t": "Bookmarks Bar", "a": 1, "c": [
                { "id": "bm-1", "k": "u", "t": "Initial", "u": "https://initial.example/", "a": 2 }
            ] },
            "other": { "id": other, "k": "f", "t": "Other Bookmarks", "a": 1, "c": [] }
        });
        let applied_ops = std::sync::Arc::new(Mutex::new(Vec::<Value>::new()));
        let applied_capture = applied_ops.clone();
        world
            .engine
            .set_service_handler("ac_bookmarks_watch", |_, _| Ok(json!({ "ok": true })));
        world
            .engine
            .set_service_handler("ac_bookmarks_tree", move |_, _| Ok(initial.clone()));
        world
            .engine
            .set_service_handler("ac_bookmarks_apply", move |_, args| {
                if let Some(ops) = args.get("ops").and_then(Value::as_array) {
                    applied_capture.lock().extend(ops.iter().cloned());
                }
                Ok(json!({ "ok": true, "failed": [] }))
            });

        app.dispatch_action(Action::SwitchProfile {
            window: window.clone(),
            profile: work.clone(),
        })
        .unwrap();
        world.pump();
        assert!(app.engine_bookmarks_read(&key));

        app.dispatch_action(Action::SwitchProfile {
            window: window.clone(),
            profile: ProfileId::default_profile(),
        })
        .unwrap();
        world.pump();

        let work_engine = app.engine_profile(&work).expect("work loaded");
        app.forget_engine_profile(work_engine);
        assert!(app.engine_profile(&work).is_none());

        let bar_id = BookmarkId::new(roots_for(&key).0.as_str());
        app.dispatch_action(Action::AddBookmark {
            profile: work.clone(),
            parent: Some(bar_id),
            title: "Offline Edit".into(),
            url: "https://offline.example/".into(),
        })
        .unwrap();
        world.pump();
        assert!(
            app.engine_profile(&work).is_none(),
            "unloaded space must stay unloaded until reopened"
        );
        assert!(
            applied_ops.lock().is_empty(),
            "edits made while unloaded cannot push until the space reloads"
        );

        app.dispatch_action(Action::SwitchProfile {
            window,
            profile: work,
        })
        .unwrap();
        world.pump();

        let tree = app
            .store()
            .snapshot()
            .bookmarks
            .get(&key)
            .cloned()
            .expect("bookmark tree");
        let has_offline = flat_from_tree(&tree)
            .nodes
            .values()
            .any(|node| node.url.as_deref() == Some("https://offline.example/"));
        assert!(
            has_offline,
            "bookmark edits made while a space was unloaded must survive reload"
        );
        assert!(
            applied_ops
                .lock()
                .iter()
                .any(|op| op.get("u").and_then(Value::as_str) == Some("https://offline.example/")),
            "unloaded bookmark edits must be pushed to Chrome after reload"
        );
    }

    #[test]
    fn bookmark_sync_resumes_when_only_a_sharing_sibling_reopens() {
        use ardia_state::actions::Action;
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let window = app.store().snapshot().window_order[0].clone();
        let work = app
            .dispatch_action(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .expect("work profile");
        let side = app
            .dispatch_action(Action::CreateProfile {
                name: "Side".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .expect("side profile");
        app.dispatch_action(Action::ShareProfileData {
            profile: side.clone(),
            with: work.clone(),
        })
        .unwrap();

        let key = app.store().snapshot().engine_profile(&work);
        let (bar, other) = roots_for(&key);
        let initial = json!({
            "bar": { "id": bar, "k": "f", "t": "Bookmarks Bar", "a": 1, "c": [
                { "id": "bm-1", "k": "u", "t": "Initial", "u": "https://initial.example/", "a": 2 }
            ] },
            "other": { "id": other, "k": "f", "t": "Other Bookmarks", "a": 1, "c": [] }
        });
        let applied_ops = std::sync::Arc::new(Mutex::new(Vec::<Value>::new()));
        let applied_capture = applied_ops.clone();
        world
            .engine
            .set_service_handler("ac_bookmarks_watch", |_, _| Ok(json!({ "ok": true })));
        world
            .engine
            .set_service_handler("ac_bookmarks_tree", move |_, _| Ok(initial.clone()));
        world
            .engine
            .set_service_handler("ac_bookmarks_apply", move |_, args| {
                if let Some(ops) = args.get("ops").and_then(Value::as_array) {
                    applied_capture.lock().extend(ops.iter().cloned());
                }
                Ok(json!({ "ok": true, "failed": [] }))
            });

        app.dispatch_action(Action::SwitchProfile {
            window: window.clone(),
            profile: work.clone(),
        })
        .unwrap();
        world.pump();
        assert!(app.engine_bookmarks_read(&key));

        app.dispatch_action(Action::SwitchProfile {
            window: window.clone(),
            profile: ProfileId::default_profile(),
        })
        .unwrap();
        world.pump();
        let shared_engine = app.engine_profile(&work).expect("work loaded");
        app.forget_engine_profile(shared_engine);
        assert!(app.engine_profile(&work).is_none());
        assert!(app.engine_profile(&side).is_none());

        let bar_id = BookmarkId::new(roots_for(&key).0.as_str());
        app.dispatch_action(Action::AddBookmark {
            profile: side.clone(),
            parent: Some(bar_id),
            title: "Sibling Edit".into(),
            url: "https://sibling.example/".into(),
        })
        .unwrap();
        world.pump();

        app.dispatch_action(Action::SwitchProfile {
            window,
            profile: side.clone(),
        })
        .unwrap();
        world.pump();
        assert!(app.engine_profile(&work).is_none());
        assert!(app.engine_profile(&side).is_some());
        assert!(
            applied_ops
                .lock()
                .iter()
                .any(|op| op.get("u").and_then(Value::as_str) == Some("https://sibling.example/")),
            "reopening only a sharing sibling must sync unloaded bookmark edits to Chrome"
        );
    }

    fn synthetic_large_engine_tree(total_urls: usize) -> Value {
        let mut idx = 0usize;
        let make_url = |n: usize| {
            let url_idx = if n.is_multiple_of(17) { n / 17 } else { n };
            json!({
                "id": bookmark_uuid_for(&format!("chrome-u-{n}")),
                "k": "u",
                "t": format!("Bookmark Item {n}"),
                "u": format!("https://example-{url_idx}.test/item/{url_idx}?n={}", n % 25),
                "a": 1_795_000_000_000i64 + n as i64,
            })
        };
        let mut bar_children = Vec::new();
        for f in 0..40 {
            let mut subfolders = Vec::new();
            for sf in 0..4 {
                let mut items = Vec::new();
                for _ in 0..50 {
                    if idx >= total_urls {
                        break;
                    }
                    items.push(make_url(idx));
                    idx += 1;
                }
                subfolders.push(json!({
                    "id": bookmark_uuid_for(&format!("chrome-sf-{f}-{sf}")),
                    "k": "f",
                    "t": format!("Sub-{f}-{sf}"),
                    "a": 1_795_000_000_000i64,
                    "c": items,
                }));
            }
            bar_children.push(json!({
                "id": bookmark_uuid_for(&format!("chrome-bf-{f}")),
                "k": "f",
                "t": format!("BarFolder-{f}"),
                "a": 1_795_000_000_000i64,
                "c": subfolders,
            }));
        }
        bar_children.push(json!({
            "id": bookmark_uuid_for("chrome-empty-folder"),
            "k": "f",
            "t": "EmptyFolder",
            "a": 1_795_000_000_000i64,
            "c": [],
        }));
        let mut other_children = Vec::new();
        let mut of = 0usize;
        while idx < total_urls {
            let mut items = Vec::new();
            for _ in 0..80 {
                if idx >= total_urls {
                    break;
                }
                items.push(make_url(idx));
                idx += 1;
            }
            other_children.push(json!({
                "id": bookmark_uuid_for(&format!("chrome-of-{of}")),
                "k": "f",
                "t": format!("OtherFolder-{of}"),
                "a": 1_795_000_000_000i64,
                "c": items,
            }));
            of += 1;
        }
        json!({
            "bar": {
                "id": "0bc5d13f-2cba-5d74-951f-3f233fe6c908",
                "k": "f",
                "t": "Bookmarks Bar",
                "a": 1_795_000_000_000i64,
                "c": bar_children,
            },
            "other": {
                "id": "82b081ec-3dd3-529c-8475-ab6c344590dd",
                "k": "f",
                "t": "Other Bookmarks",
                "a": 1_795_000_000_000i64,
                "c": other_children,
            },
            "synced": {
                "id": "4cf2e351-0e85-532b-bb37-df045d8f8d0f",
                "k": "f",
                "t": "Mobile Bookmarks",
                "a": 1_795_000_000_000i64,
                "c": [],
            },
        })
    }

    fn strict_chrome_apply(tree: &mut Flat, ops: &[Value], engine: &str) -> Value {
        let mut applied = 0usize;
        let mut invalid = Vec::new();
        for op in ops {
            let Some(id) = op.get("id").and_then(Value::as_str) else {
                break;
            };
            let kind = op.get("op").and_then(Value::as_str).unwrap_or_default();
            if !is_bookmark_uuid(id) {
                break;
            }
            if kind == "add" {
                let folder = op.get("k").and_then(Value::as_str) != Some("u");
                if !folder {
                    let url = op.get("u").and_then(Value::as_str).unwrap_or_default();
                    let valid = url.starts_with("https://")
                        && url.len() > "https://".len()
                        && !url.contains('[')
                        && !url.contains(' ');
                    if !valid {
                        invalid.push(Value::String(id.to_owned()));
                        continue;
                    }
                }
            }
            *tree = apply_ops(tree, std::slice::from_ref(op), engine);
            applied += 1;
        }
        let skipped = ops.len().saturating_sub(applied + invalid.len());
        json!({ "applied": applied, "skipped": skipped, "invalid": invalid })
    }

    fn engine_tree_from_flat(flat: &Flat, engine: &str) -> Value {
        let (bar, other) = roots_for(engine);
        json!({
            "bar": engine_json(flat, &bar),
            "other": engine_json(flat, &other),
        })
    }

    #[test]
    fn large_tree_adding_bookmark_converges_with_valid_uuid_and_quiesces() {
        use ardia_state::actions::Action;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let initial = synthetic_large_engine_tree(13_200);
        let chrome = Arc::new(Mutex::new(flat_from_engine(&initial, "").unwrap()));
        let tree_calls = Arc::new(AtomicUsize::new(0));
        let apply_calls = Arc::new(AtomicUsize::new(0));

        let chrome_read = Arc::clone(&chrome);
        let tree_count = Arc::clone(&tree_calls);
        world
            .engine
            .set_service_handler("ac_bookmarks_watch", |_, _| Ok(json!({ "ok": true })));
        world
            .engine
            .set_service_handler("ac_bookmarks_tree", move |_, _| {
                tree_count.fetch_add(1, Ordering::Relaxed);
                Ok(engine_tree_from_flat(&chrome_read.lock(), ""))
            });
        let chrome_write = Arc::clone(&chrome);
        let apply_count = Arc::clone(&apply_calls);
        world
            .engine
            .set_service_handler("ac_bookmarks_apply", move |_, args| {
                apply_count.fetch_add(1, Ordering::Relaxed);
                let ops = args
                    .get("ops")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut guard = chrome_write.lock();
                Ok(strict_chrome_apply(&mut guard, &ops, ""))
            });

        app.bridge.lock().bookmark_sync.engines.clear();
        world.pump();
        assert!(app.engine_bookmarks_read(""));
        assert_eq!(tree_calls.load(Ordering::Relaxed), 1);
        assert_eq!(apply_calls.load(Ordering::Relaxed), 0);

        let bar = BookmarkId::new(roots_for("").0.as_str());
        let added = app
            .dispatch_action(Action::AddBookmarkAt {
                profile: ProfileId::default_profile(),
                parent: Some(bar),
                index: Some(0),
                title: "Added Live".into(),
                url: "https://added-live.example/".into(),
            })
            .unwrap()
            .bookmark
            .expect("bookmark id");
        assert!(is_bookmark_uuid(added.as_str()));
        world.pump();

        assert_eq!(tree_calls.load(Ordering::Relaxed), 1);
        assert_eq!(apply_calls.load(Ordering::Relaxed), 1);
        assert!(chrome.lock().nodes.contains_key(added.as_str()));

        for _ in 0..10 {
            let state = (*app.store().snapshot()).clone();
            app.store().replace(state);
            world.pump();
        }
        assert_eq!(tree_calls.load(Ordering::Relaxed), 1);
        assert_eq!(apply_calls.load(Ordering::Relaxed), 1);
        assert!(!app.bookmarks_need_push(&app.store().snapshot()));
    }

    #[test]
    fn legacy_non_uuid_bookmarks_heal_and_quiesce_without_looping() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let initial = synthetic_large_engine_tree(500);
        let chrome = Arc::new(Mutex::new(flat_from_engine(&initial, "").unwrap()));
        let tree_calls = Arc::new(AtomicUsize::new(0));
        let apply_calls = Arc::new(AtomicUsize::new(0));

        let chrome_read = Arc::clone(&chrome);
        let tree_count = Arc::clone(&tree_calls);
        world
            .engine
            .set_service_handler("ac_bookmarks_watch", |_, _| Ok(json!({ "ok": true })));
        world
            .engine
            .set_service_handler("ac_bookmarks_tree", move |_, _| {
                tree_count.fetch_add(1, Ordering::Relaxed);
                Ok(engine_tree_from_flat(&chrome_read.lock(), ""))
            });
        let chrome_write = Arc::clone(&chrome);
        let apply_count = Arc::clone(&apply_calls);
        world
            .engine
            .set_service_handler("ac_bookmarks_apply", move |_, args| {
                apply_count.fetch_add(1, Ordering::Relaxed);
                let ops = args
                    .get("ops")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut guard = chrome_write.lock();
                Ok(strict_chrome_apply(&mut guard, &ops, ""))
            });

        app.bridge.lock().bookmark_sync.engines.clear();
        world.pump();

        let state = app.store().snapshot();
        let current = state.bookmarks.get("").unwrap();
        let mut nodes: Vec<BookmarkNode> = current.nodes().cloned().collect();
        let bar = current.bar();
        let legacy_id = BookmarkId::new("bm-legacy-non-uuid-1");
        for node in &mut nodes {
            if let BookmarkNode::Folder { id, children, .. } = node
                && *id == bar
            {
                children.push(legacy_id.clone());
            }
        }
        nodes.push(BookmarkNode::Url {
            id: legacy_id,
            parent_id: bar,
            title: "Legacy Saved".into(),
            url: "https://legacy-saved.example/".into(),
            favicon: None,
            added_at: 10,
            sync_key: None,
        });
        let poisoned = BookmarkTree::from_nodes("", nodes, 11);
        let mut next = (*state).clone();
        Arc::make_mut(&mut next.bookmarks).insert("".into(), Arc::new(poisoned));
        app.store().replace(next);
        world.pump();

        let healed = bookmark_uuid_for("bm-legacy-non-uuid-1");
        assert!(is_bookmark_uuid(&healed));
        assert!(chrome.lock().nodes.contains_key(&healed));
        assert_eq!(tree_calls.load(Ordering::Relaxed), 1);
        assert_eq!(apply_calls.load(Ordering::Relaxed), 1);
        let stored = app.store().snapshot().bookmarks.get("").unwrap().clone();
        assert!(matches!(
            stored.get(&healed),
            Some(BookmarkNode::Url { sync_key: Some(key), .. }) if key == "bm-legacy-non-uuid-1"
        ));
    }

    #[test]
    fn invalid_url_and_persistent_apply_failures_quiesce_bounded() {
        use ardia_state::actions::Action;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let initial = synthetic_large_engine_tree(200);
        let chrome = Arc::new(Mutex::new(flat_from_engine(&initial, "").unwrap()));
        let tree_calls = Arc::new(AtomicUsize::new(0));
        let apply_calls = Arc::new(AtomicUsize::new(0));
        let fail_all = Arc::new(AtomicBool::new(false));

        let chrome_read = Arc::clone(&chrome);
        let tree_count = Arc::clone(&tree_calls);
        world
            .engine
            .set_service_handler("ac_bookmarks_watch", |_, _| Ok(json!({ "ok": true })));
        world
            .engine
            .set_service_handler("ac_bookmarks_tree", move |_, _| {
                tree_count.fetch_add(1, Ordering::Relaxed);
                Ok(engine_tree_from_flat(&chrome_read.lock(), ""))
            });
        let chrome_write = Arc::clone(&chrome);
        let apply_count = Arc::clone(&apply_calls);
        let fail_flag = Arc::clone(&fail_all);
        world
            .engine
            .set_service_handler("ac_bookmarks_apply", move |_, args| {
                apply_count.fetch_add(1, Ordering::Relaxed);
                if fail_flag.load(Ordering::Relaxed) {
                    return Ok(json!({ "applied": 0, "skipped": 1, "invalid": [] }));
                }
                let ops = args
                    .get("ops")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut guard = chrome_write.lock();
                Ok(strict_chrome_apply(&mut guard, &ops, ""))
            });

        app.bridge.lock().bookmark_sync.engines.clear();
        world.pump();

        let bar = BookmarkId::new(roots_for("").0.as_str());
        app.dispatch_action(Action::AddBookmarkAt {
            profile: ProfileId::default_profile(),
            parent: Some(bar.clone()),
            index: None,
            title: "Bad URL".into(),
            url: "https://[bad".into(),
        })
        .unwrap();
        app.dispatch_action(Action::AddBookmarkAt {
            profile: ProfileId::default_profile(),
            parent: Some(bar.clone()),
            index: None,
            title: "Good URL".into(),
            url: "https://good-sibling.example/".into(),
        })
        .unwrap();
        world.pump();
        let reads_after_invalid = tree_calls.load(Ordering::Relaxed);
        let applies_after_invalid = apply_calls.load(Ordering::Relaxed);
        assert!(
            reads_after_invalid <= 3,
            "invalid URL must quiesce, saw {reads_after_invalid} reads"
        );
        assert!(
            applies_after_invalid <= 2,
            "invalid URL must not loop apply, saw {applies_after_invalid} applies"
        );
        assert!(
            chrome
                .lock()
                .nodes
                .values()
                .any(|n| n.url.as_deref() == Some("https://good-sibling.example/"))
        );

        fail_all.store(true, Ordering::Relaxed);
        let reads_before = tree_calls.load(Ordering::Relaxed);
        let applies_before = apply_calls.load(Ordering::Relaxed);
        app.dispatch_action(Action::AddBookmarkAt {
            profile: ProfileId::default_profile(),
            parent: Some(bar),
            index: None,
            title: "Failing Push".into(),
            url: "https://failing.example/".into(),
        })
        .unwrap();
        for _ in 0..20 {
            world.pump();
        }
        let reads_spent = tree_calls.load(Ordering::Relaxed) - reads_before;
        let applies_spent = apply_calls.load(Ordering::Relaxed) - applies_before;
        assert_eq!(reads_spent, usize::from(MAX_APPLY_RETRIES));
        assert_eq!(applies_spent, usize::from(MAX_APPLY_RETRIES) + 1);
        assert!(!app.bookmarks_need_push(&app.store().snapshot()));
    }

    #[test]
    fn self_echo_bookmarks_changed_and_deep_folders_quiesce() {
        use ardia_state::actions::Action;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let mut deep_over = json!({
            "id": bookmark_uuid_for("deep-leaf"),
            "k": "u",
            "t": "Leaf",
            "u": "https://deep-leaf.example/",
            "a": 1,
        });
        for d in (0..=ardia_state::bookmarks::MAX_BOOKMARK_DEPTH + 3).rev() {
            deep_over = json!({
                "id": bookmark_uuid_for(&format!("deep-folder-{d}")),
                "k": "f",
                "t": format!("Depth-{d}"),
                "a": 1,
                "c": [deep_over],
            });
        }
        let over_tree = json!({
            "bar": {
                "id": "0bc5d13f-2cba-5d74-951f-3f233fe6c908",
                "k": "f",
                "t": "Bookmarks Bar",
                "a": 1,
                "c": [deep_over],
            },
            "other": {
                "id": "82b081ec-3dd3-529c-8475-ab6c344590dd",
                "k": "f",
                "t": "Other Bookmarks",
                "a": 1,
                "c": [],
            },
        });
        let over_flat = flat_from_engine(&over_tree, "").unwrap();
        for kids in over_flat.children.values() {
            for kid in kids {
                assert!(
                    over_flat.nodes.contains_key(kid),
                    "engine_node must never leave dangling children beyond max depth"
                );
            }
        }

        let mut deep = json!({
            "id": bookmark_uuid_for("deep-echo-leaf"),
            "k": "u",
            "t": "Echo Leaf",
            "u": "https://deep-echo-leaf.example/",
            "a": 1,
        });
        for d in (0..30).rev() {
            deep = json!({
                "id": bookmark_uuid_for(&format!("deep-echo-folder-{d}")),
                "k": "f",
                "t": format!("EchoDepth-{d}"),
                "a": 1,
                "c": [deep],
            });
        }
        let initial = json!({
            "bar": {
                "id": "0bc5d13f-2cba-5d74-951f-3f233fe6c908",
                "k": "f",
                "t": "Bookmarks Bar",
                "a": 1,
                "c": [deep],
            },
            "other": {
                "id": "82b081ec-3dd3-529c-8475-ab6c344590dd",
                "k": "f",
                "t": "Other Bookmarks",
                "a": 1,
                "c": [],
            },
        });
        let flat = flat_from_engine(&initial, "").unwrap();

        let chrome = Arc::new(Mutex::new(flat));
        let tree_calls = Arc::new(AtomicUsize::new(0));
        let apply_calls = Arc::new(AtomicUsize::new(0));

        let chrome_read = Arc::clone(&chrome);
        let tree_count = Arc::clone(&tree_calls);
        world
            .engine
            .set_service_handler("ac_bookmarks_watch", |_, _| Ok(json!({ "ok": true })));
        world
            .engine
            .set_service_handler("ac_bookmarks_tree", move |_, _| {
                tree_count.fetch_add(1, Ordering::Relaxed);
                Ok(engine_tree_from_flat(&chrome_read.lock(), ""))
            });
        let chrome_write = Arc::clone(&chrome);
        let apply_count = Arc::clone(&apply_calls);
        world
            .engine
            .set_service_handler("ac_bookmarks_apply", move |_, args| {
                apply_count.fetch_add(1, Ordering::Relaxed);
                let ops = args
                    .get("ops")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut guard = chrome_write.lock();
                Ok(strict_chrome_apply(&mut guard, &ops, ""))
            });

        app.bridge.lock().bookmark_sync.engines.clear();
        world.pump();
        assert!(app.engine_bookmarks_read(""));
        assert_eq!(tree_calls.load(Ordering::Relaxed), 1);

        let bar = BookmarkId::new(roots_for("").0.as_str());
        app.dispatch_action(Action::AddBookmarkAt {
            profile: ProfileId::default_profile(),
            parent: Some(bar),
            index: None,
            title: "Echo Test".into(),
            url: "https://echo-test.example/".into(),
        })
        .unwrap();
        world.pump();
        assert_eq!(apply_calls.load(Ordering::Relaxed), 1);

        let echo = ardia_engine::ServiceEvent {
            topic: "bookmarks.changed".into(),
            profile: Some("/mock/Default".into()),
            off_the_record: false,
            payload: json!({ "profile": "/mock/Default" }),
        };
        app.engine_bookmarks_changed(&echo);
        world.pump();
        assert_eq!(tree_calls.load(Ordering::Relaxed), 2);
        assert_eq!(apply_calls.load(Ordering::Relaxed), 1);
        assert!(!app.bookmarks_need_push(&app.store().snapshot()));
    }

    #[test]
    fn off_main_thread_worker_handles_13200_bookmarks_without_blocking_main() {
        use ardia_state::actions::Action;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::task::{Context, Poll, Wake, Waker};

        struct FlagWake(std::sync::atomic::AtomicBool);
        impl Wake for FlagWake {
            fn wake(self: Arc<Self>) {
                self.0.store(true, Ordering::Release);
            }
        }

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let initial = synthetic_large_engine_tree(13_200);
        let chrome = Arc::new(Mutex::new(flat_from_engine(&initial, "").unwrap()));
        let apply_calls = Arc::new(AtomicUsize::new(0));

        let chrome_read = Arc::clone(&chrome);
        world
            .engine
            .set_service_handler("ac_bookmarks_watch", |_, _| Ok(json!({ "ok": true })));
        world
            .engine
            .set_service_handler("ac_bookmarks_tree", move |_, _| {
                Ok(engine_tree_from_flat(&chrome_read.lock(), ""))
            });
        let chrome_write = Arc::clone(&chrome);
        let apply_count = Arc::clone(&apply_calls);
        world
            .engine
            .set_service_handler("ac_bookmarks_apply", move |_, args| {
                apply_count.fetch_add(1, Ordering::Relaxed);
                let ops = args
                    .get("ops")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut guard = chrome_write.lock();
                Ok(strict_chrome_apply(&mut guard, &ops, ""))
            });

        let tasks: std::rc::Rc<std::cell::RefCell<Vec<crate::coordinator::LocalTask>>> =
            std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = std::rc::Rc::clone(&tasks);
        app.attach_spawner(move |task| sink.borrow_mut().push(task));
        assert!(app.has_spawner());

        let flag = Arc::new(FlagWake(std::sync::atomic::AtomicBool::new(false)));
        let waker = Waker::from(Arc::clone(&flag));
        let drain_until = |app: &AppCoordinator, ready: &dyn Fn() -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while std::time::Instant::now() < deadline {
                app.pump();
                let mut pending = std::mem::take(&mut *tasks.borrow_mut());
                let mut still = Vec::new();
                let mut cx = Context::from_waker(&waker);
                for mut task in pending.drain(..) {
                    if matches!(task.as_mut().poll(&mut cx), Poll::Pending) {
                        still.push(task);
                    }
                }
                tasks.borrow_mut().extend(still);
                let busy = app
                    .bridge
                    .lock()
                    .bookmark_sync
                    .engines
                    .get("")
                    .is_some_and(|e| e.busy || e.need_read || e.need_push);
                if !busy && ready() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            panic!("bookmark off-main-thread worker did not settle in time");
        };

        app.bridge.lock().bookmark_sync.engines.clear();
        drain_until(app, &|| app.engine_bookmarks_read(""));
        assert!(app.engine_bookmarks_read(""));

        let bar = BookmarkId::new(roots_for("").0.as_str());
        let added = app
            .dispatch_action(Action::AddBookmarkAt {
                profile: ProfileId::default_profile(),
                parent: Some(bar),
                index: Some(0),
                title: "Off Main".into(),
                url: "https://off-main.example/".into(),
            })
            .unwrap()
            .bookmark
            .expect("id");
        let dispatch_started = std::time::Instant::now();
        app.pump();
        let main_kickoff = dispatch_started.elapsed();
        drain_until(app, &|| chrome.lock().nodes.contains_key(added.as_str()));

        assert!(chrome.lock().nodes.contains_key(added.as_str()));
        assert_eq!(apply_calls.load(Ordering::Relaxed), 1);
        assert!(
            main_kickoff < std::time::Duration::from_millis(50),
            "main-thread push kickoff should not diff 13.2k bookmarks inline: {main_kickoff:?}"
        );

        let idle_started = std::time::Instant::now();
        for _ in 0..20 {
            app.push_engine_bookmarks();
        }
        let idle_elapsed = idle_started.elapsed();
        assert!(
            idle_elapsed < std::time::Duration::from_millis(5),
            "20 idle push checks should short-circuit in O(1): {idle_elapsed:?}"
        );
    }
}
