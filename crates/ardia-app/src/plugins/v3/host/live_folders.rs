use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak, mpsc};
use std::time::Duration;

use ardia_shell::{HostModule, Signature};
use ardia_state::live::{CompletionState, LiveItem, LiveSourceId, PluginFolderSection};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{PluginCtx, STOPPED, text_arg};
use crate::live::plugins::{PluginFetch, PluginProvider};

pub const MODULE: &str = "ardia/live-folders";
const MAX_RESULT_BYTES: usize = 1024 * 1024;
const REFRESH_TIMEOUT: Duration = Duration::from_secs(30);
type PendingReplies = HashMap<String, crate::counted::Counted<mpsc::Sender<Result<Value, String>>>>;

#[derive(Default)]
pub struct Requests {
    next: AtomicU64,
    pending: Mutex<PendingReplies>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResultSection {
    id: String,
    title: String,
    items: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RefreshResult {
    sections: Vec<ResultSection>,
    #[serde(default)]
    completed: HashMap<String, CompletionState>,
}

fn text(value: &str, max: usize) -> bool {
    value.len() <= max && !value.chars().any(char::is_control)
}

fn image(value: &str) -> bool {
    value.len() <= 8192
        && text(value, 8192)
        && value.starts_with("https://")
        && url::Url::parse(value).is_ok_and(|url| {
            url.host_str().is_some() && url.username().is_empty() && url.password().is_none()
        })
}

pub fn parse_result(value: Value) -> Result<PluginFetch, String> {
    if value.to_string().len() > MAX_RESULT_BYTES {
        return Err("Live folder result exceeds 1 MB".into());
    }
    let result: RefreshResult = serde_json::from_value(value).map_err(|e| e.to_string())?;
    if result.sections.len() > 32 || result.completed.len() > 600 {
        return Err("Live folder result has too many sections or completed items".into());
    }
    let mut section_ids = HashSet::new();
    let mut ids = HashSet::new();
    let mut sections = Vec::new();
    let mut items = Vec::new();
    for section in result.sections {
        if !super::super::manifest::valid_id(&section.id)
            || !section_ids.insert(section.id.clone())
            || !text(&section.title, 128)
        {
            return Err(
                "Live folder sections need unique ids and titles of at most 128 bytes".into(),
            );
        }
        let mut members = Vec::new();
        for mut value in section.items {
            let object = value
                .as_object_mut()
                .ok_or("Live folder items must be objects")?;
            object.insert("source".into(), json!("notion"));
            let mut item: LiveItem = serde_json::from_value(value).map_err(|e| e.to_string())?;
            if items.len() >= 600
                || item.id.is_empty()
                || !text(&item.id, 256)
                || !ids.insert(item.id.clone())
                || item.title.is_empty()
                || !text(&item.title, 1024)
                || !text(&item.subtitle, 2048)
                || item.icon.as_deref().is_some_and(|icon| !image(icon))
            {
                return Err("Live folder items need unique bounded ids, titles and HTTPS icons (at most 600 items)".into());
            }
            item.url = super::browser::plugin_openable_url(&item.url)?;
            if let Some(pr) = &mut item.pr {
                if pr.author_avatar.as_deref().is_some_and(|url| !image(url)) {
                    return Err("Pull request avatars must use HTTPS".into());
                }
                for check in &mut pr.checks {
                    if let Some(url) = &check.url {
                        check.url = Some(super::browser::plugin_openable_url(url)?);
                    }
                }
            }
            item.source = LiveSourceId::Notion;
            members.push(item.id.clone());
            items.push(item);
        }
        sections.push(PluginFolderSection {
            id: section.id,
            title: section.title,
            items: members,
        });
    }
    if result
        .completed
        .keys()
        .any(|id| id.is_empty() || !text(id, 256) || ids.contains(id))
    {
        return Err("Completed items need bounded ids absent from the current items".into());
    }
    Ok(PluginFetch {
        sections,
        items,
        completed: result.completed,
    })
}

pub fn module(ctx: &Arc<PluginCtx>) -> HostModule {
    let respond = Arc::clone(ctx);
    HostModule::new(MODULE)
        .doc("Supply native live-folder sections and items on each refresh. Only types declared in contributes.liveFolders are available.")
        .event("refresh", "{ requestId: string; type: string; folder: string; options: Record<string, boolean> }")
        .sync_fn("respond", Signature::new().param("requestId", "string").param("result", "unknown").returns("boolean"), move |args| {
            if !respond.alive() { return Err(STOPPED.into()); }
            let id = text_arg(&args, 0, "requestId")?;
            let result = args.get(1).cloned().ok_or("result is required")?;
            let sender = respond.live_folders.pending.lock().remove(&id);
            Ok(json!(sender.is_some_and(|sender| sender.run(|sender| sender.send(Ok(result)).is_ok()))))
        })
}

fn icon(ctx: &PluginCtx, path: &str) -> Result<String, String> {
    use base64::Engine as _;
    let bytes = ardia_shell::DirectorySource::new(ctx.dir.clone())
        .read_asset(path, 65_536)
        .ok_or("Live folder icon must be a regular file inside the plugin of at most 64 KB")?;
    let path = std::path::Path::new(path);
    let mime = match path.extension().and_then(|s| s.to_str()) {
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        _ => return Err("Unsupported live folder icon".into()),
    };
    Ok(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

pub fn activate(ctx: &Arc<PluginCtx>) -> Result<(), String> {
    if ctx.manifest.live_folders.is_empty() {
        return Ok(());
    }
    let hub = ctx.env.live_hub().ok_or("Live folders aren't available")?;
    let declarations: Vec<_> = ctx
        .manifest
        .live_folders
        .iter()
        .cloned()
        .map(|mut declaration| {
            declaration.icon = declaration
                .icon
                .as_deref()
                .map(|path| icon(ctx, path))
                .transpose()?;
            Ok(declaration)
        })
        .collect::<Result<_, String>>()?;
    for declaration in declarations {
        let key = format!("{}:{}", ctx.id, declaration.id);
        let weak: Weak<PluginCtx> = Arc::downgrade(ctx);
        let type_id = declaration.id.clone();
        hub.register_plugin(key.clone(), Arc::new(PluginProvider { declaration, refresh: Box::new(move |folder| {
            let ctx = weak.upgrade().filter(|c| c.alive()).ok_or(STOPPED)?;
            let id = ctx.live_folders.next.fetch_add(1, Ordering::Relaxed).to_string();
            let (sender, receiver) = mpsc::channel();
            ctx.live_folders.pending.lock().insert(id.clone(), crate::counted::Counted::new(sender));
            let options = folder.plugin.as_ref().map(|p| &p.options);
            let sent = ctx.emit(MODULE, "refresh", &json!({ "requestId": id, "type": type_id, "folder": folder.id, "options": options }));
            let result = if sent {
                receiver.recv_timeout(REFRESH_TIMEOUT).map_err(|_| "The plugin didn't answer its live folder refresh within 30 seconds".to_owned())
            } else { Err("Couldn't send a refresh to the live folder plugin".into()) };
            ctx.live_folders.pending.lock().remove(&id);
            let result = result??;
            if let Some(error) = result.get("error").and_then(Value::as_str) {
                return Err(if text(error, 512) { error.to_owned() } else { "The plugin couldn't refresh this folder".into() });
            }
            parse_result(result)
        }) }));
        let hub = Arc::clone(&hub);
        ctx.teardown
            .on_close(Box::new(move || hub.unregister_plugin(&key)));
    }
    let requests = Arc::clone(&ctx.live_folders);
    ctx.teardown.on_close(Box::new(move || {
        for (_, sender) in requests.pending.lock().drain() {
            sender.run(|sender| {
                let _ = sender.send(Err(STOPPED.into()));
            });
        }
    }));
    Ok(())
}
