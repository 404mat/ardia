use std::path::Path;

use serde_json::{Map, Value, json};

use super::bridge_shim::{self, BridgeConfig};
use super::contributions::{
    Contributions, MAX_MATCHES, MAX_SCRIPTS, MAX_STYLES, RunAt, World, valid_item_id, valid_match,
};

pub const MAX_SOURCE_BYTES: u64 = 1024 * 1024;
pub const MAX_TOTAL_BYTES: usize = 8 * 1024 * 1024;
pub const SCRIPTS_VERSION: &str = "1.0.0";
pub const WEBKIT_STYLE_MARK: &str = "data-ardia-plugin-style";
pub const WEBKIT_STYLE_ID: &str = "data-ardia-plugin-style-id";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rule {
    pub matches: Vec<String>,
    pub exclude_matches: Vec<String>,
    pub all_frames: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveScript {
    pub id: String,
    pub rule: Rule,
    pub run_at: RunAt,
    pub world: World,
    pub code: Vec<String>,
    pub runtime: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveStyle {
    pub id: String,
    pub rule: Rule,
    pub css: String,
    pub runtime: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScriptSet {
    pub scripts: Vec<LiveScript>,
    pub styles: Vec<LiveStyle>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebKitScript {
    pub source: String,
    pub at_start: bool,
    pub main_world: bool,
    pub all_frames: bool,
    pub style: bool,
}

pub fn allowed(pattern: &str, declared: Option<&[String]>) -> bool {
    valid_match(pattern)
        && declared.is_some_and(|declared| {
            declared.is_empty() || declared.iter().any(|known| known == pattern)
        })
}

fn patterns(
    given: Option<&Value>,
    key: &str,
    required: bool,
    declared: Option<&[String]>,
) -> Result<Vec<String>, String> {
    let list: Option<Vec<String>> = match given {
        None | Some(Value::Null) if !required => Some(Vec::new()),
        Some(Value::Array(items))
            if items.len() <= MAX_MATCHES && (!required || !items.is_empty()) =>
        {
            items
                .iter()
                .map(|item| {
                    item.as_str()
                        .filter(|text| valid_match(text))
                        .map(str::to_owned)
                })
                .collect()
        }
        _ => None,
    };
    let list = list.ok_or_else(|| {
        format!("{key} must be a list of at most {MAX_MATCHES} http(s) match patterns like https://*.example.com/*")
    })?;
    if key == "matches"
        && let Some(outside) = list.iter().find(|pattern| !allowed(pattern, declared))
    {
        return Err(format!(
            "{outside} isn't one of the sites listed in capabilities.scripts"
        ));
    }
    Ok(list)
}

fn rule_of(spec: &Map<String, Value>, declared: Option<&[String]>) -> Result<Rule, String> {
    let all_frames = match spec.get("allFrames") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err("allFrames must be true or false".into()),
    };
    Ok(Rule {
        matches: patterns(spec.get("matches"), "matches", true, declared)?,
        exclude_matches: patterns(
            spec.get("excludeMatches"),
            "excludeMatches",
            false,
            declared,
        )?,
        all_frames,
    })
}

fn id_of(spec: &Map<String, Value>, fallback: String) -> Result<String, String> {
    match spec.get("id") {
        None | Some(Value::Null) => Ok(fallback),
        Some(Value::String(id)) if valid_item_id(id) => Ok(id.clone()),
        Some(_) => Err("id must be 1 to 64 letters, digits, dashes or underscores".into()),
    }
}

fn text_of(spec: &Map<String, Value>, key: &str) -> Result<String, String> {
    spec.get(key)
        .and_then(Value::as_str)
        .filter(|text| text.len() as u64 <= MAX_SOURCE_BYTES)
        .map(str::to_owned)
        .ok_or_else(|| {
            format!(
                "{key} must be text of at most {} KB",
                MAX_SOURCE_BYTES / 1024
            )
        })
}

pub fn parse_script(
    spec: &Value,
    declared: Option<&[String]>,
    fallback: String,
) -> Result<LiveScript, String> {
    let spec = spec.as_object().ok_or("the script must be an object")?;
    let run_at = match spec.get("runAt") {
        None | Some(Value::Null) => RunAt::DocumentIdle,
        Some(value) => value
            .as_str()
            .and_then(RunAt::parse)
            .ok_or("runAt must be document_start, document_end or document_idle")?,
    };
    let world = match spec.get("world") {
        None | Some(Value::Null) => World::Isolated,
        Some(value) => value
            .as_str()
            .and_then(World::parse)
            .ok_or("world must be ISOLATED or MAIN")?,
    };
    Ok(LiveScript {
        id: id_of(spec, fallback)?,
        rule: rule_of(spec, declared)?,
        run_at,
        world,
        code: vec![text_of(spec, "code")?],
        runtime: true,
    })
}

pub fn parse_style(
    spec: &Value,
    declared: Option<&[String]>,
    fallback: String,
) -> Result<LiveStyle, String> {
    let spec = spec.as_object().ok_or("the style must be an object")?;
    Ok(LiveStyle {
        id: id_of(spec, fallback)?,
        rule: rule_of(spec, declared)?,
        css: text_of(spec, "css")?,
        runtime: true,
    })
}

impl ScriptSet {
    pub fn is_empty(&self) -> bool {
        self.scripts.is_empty() && self.styles.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.scripts
            .iter()
            .flat_map(|script| script.code.iter())
            .map(String::len)
            .chain(self.styles.iter().map(|style| style.css.len()))
            .sum()
    }

    pub fn from_contributions(
        dir: &Path,
        contributions: &Contributions,
    ) -> Result<ScriptSet, Vec<String>> {
        let mut problems = Vec::new();
        let mut read = |relative: &str| {
            super::staging::read_plugin_file(dir, relative, MAX_SOURCE_BYTES)
                .map_err(|problem| problems.push(problem))
                .unwrap_or_default()
        };
        let scripts = contributions
            .scripts
            .iter()
            .map(|decl| LiveScript {
                id: decl.id.clone(),
                rule: Rule {
                    matches: decl.matches.clone(),
                    exclude_matches: decl.exclude_matches.clone(),
                    all_frames: decl.all_frames,
                },
                run_at: decl.run_at,
                world: decl.world,
                code: decl.js.iter().map(|path| read(path.as_str())).collect(),
                runtime: false,
            })
            .collect();
        let styles = contributions
            .styles
            .iter()
            .map(|decl| LiveStyle {
                id: decl.id.clone(),
                rule: Rule {
                    matches: decl.matches.clone(),
                    exclude_matches: decl.exclude_matches.clone(),
                    all_frames: decl.all_frames,
                },
                css: decl
                    .css
                    .iter()
                    .map(|path| read(path.as_str()))
                    .collect::<Vec<_>>()
                    .join("\n"),
                runtime: false,
            })
            .collect();
        let set = ScriptSet { scripts, styles };
        if set.bytes() > MAX_TOTAL_BYTES {
            problems.push(format!(
                "scripts and styles hold at most {} MB",
                MAX_TOTAL_BYTES / 1024 / 1024
            ));
        }
        if problems.is_empty() {
            Ok(set)
        } else {
            Err(problems)
        }
    }

    fn fits(&self) -> Result<(), String> {
        if self.scripts.len() > MAX_SCRIPTS {
            return Err(format!("a plugin keeps at most {MAX_SCRIPTS} scripts"));
        }
        if self.styles.len() > MAX_STYLES {
            return Err(format!("a plugin keeps at most {MAX_STYLES} styles"));
        }
        if self.bytes() > MAX_TOTAL_BYTES {
            return Err(format!(
                "scripts and styles hold at most {} MB",
                MAX_TOTAL_BYTES / 1024 / 1024
            ));
        }
        Ok(())
    }

    pub fn put_script(&mut self, script: LiveScript) -> Result<(), String> {
        let mut next = self.clone();
        next.scripts.retain(|known| known.id != script.id);
        next.scripts.push(script);
        next.fits()?;
        *self = next;
        Ok(())
    }

    pub fn put_style(&mut self, style: LiveStyle) -> Result<(), String> {
        let mut next = self.clone();
        next.styles.retain(|known| known.id != style.id);
        next.styles.push(style);
        next.fits()?;
        *self = next;
        Ok(())
    }

    pub fn update_style(&mut self, id: &str, css: String) -> Result<(), String> {
        if css.len() as u64 > MAX_SOURCE_BYTES {
            return Err(format!(
                "css must be at most {} KB",
                MAX_SOURCE_BYTES / 1024
            ));
        }
        let mut next = self.clone();
        let style = next
            .styles
            .iter_mut()
            .find(|style| style.id == id)
            .ok_or_else(|| format!("there's no style {id}"))?;
        style.css = css;
        next.fits()?;
        *self = next;
        Ok(())
    }

    pub fn remove_script(&mut self, id: &str) -> bool {
        let before = self.scripts.len();
        self.scripts.retain(|script| script.id != id);
        before != self.scripts.len()
    }

    pub fn remove_style(&mut self, id: &str) -> bool {
        let before = self.styles.len();
        self.styles.retain(|style| style.id != id);
        before != self.styles.len()
    }

    pub fn list(&self) -> Value {
        let rule = |rule: &Rule| json!({ "matches": rule.matches, "excludeMatches": rule.exclude_matches, "allFrames": rule.all_frames });
        json!({
            "scripts": self.scripts.iter().map(|script| {
                let mut out = rule(&script.rule);
                out["id"] = json!(script.id);
                out["runAt"] = json!(script.run_at.as_str());
                out["world"] = json!(script.world.as_str());
                out["runtime"] = json!(script.runtime);
                out
            }).collect::<Vec<_>>(),
            "styles": self.styles.iter().map(|style| {
                let mut out = rule(&style.rule);
                out["id"] = json!(style.id);
                out["bytes"] = json!(style.css.len());
                out["runtime"] = json!(style.runtime);
                out
            }).collect::<Vec<_>>(),
        })
    }

    pub fn synthesize(&self, name: &str, bridge: Option<&BridgeConfig>) -> Vec<(String, String)> {
        let mut files = Vec::new();
        let mut entries = Vec::new();
        for style in &self.styles {
            let file = format!("css/{}.css", style.id);
            files.push((file.clone(), style.css.clone()));
            entries.push(json!({
                "matches": style.rule.matches,
                "exclude_matches": style.rule.exclude_matches,
                "css": [file],
                "run_at": "document_start",
                "all_frames": style.rule.all_frames,
            }));
        }
        for script in &self.scripts {
            let mut js = Vec::new();
            if bridge.is_some() {
                js.push(
                    match script.world {
                        World::Isolated => bridge_shim::CONTENT_FILE,
                        World::Main => bridge_shim::MAIN_FILE,
                    }
                    .to_owned(),
                );
            }
            for (index, code) in script.code.iter().enumerate() {
                let file = format!("js/{}/{index}.js", script.id);
                files.push((file.clone(), code.clone()));
                js.push(file);
            }
            entries.push(json!({
                "matches": script.rule.matches,
                "exclude_matches": script.rule.exclude_matches,
                "js": js,
                "run_at": script.run_at.as_str(),
                "world": script.world.as_str(),
                "all_frames": script.rule.all_frames,
            }));
            if bridge.is_some() && script.world == World::Main {
                entries.push(json!({
                    "matches": script.rule.matches,
                    "exclude_matches": script.rule.exclude_matches,
                    "js": [bridge_shim::RELAY_FILE],
                    "run_at": "document_start",
                    "all_frames": script.rule.all_frames,
                }));
            }
        }
        let mut manifest = json!({
            "manifest_version": 3,
            "name": format!("{name} page scripts"),
            "version": SCRIPTS_VERSION,
            "description": "Scripts and styles from an Ardia plugin.",
            "content_scripts": entries,
        });
        if let Some(config) = bridge {
            manifest["background"] = json!({ "service_worker": bridge_shim::BACKGROUND_FILE });
            files.push((
                bridge_shim::BACKGROUND_FILE.to_owned(),
                bridge_shim::background_js(config),
            ));
            files.extend(bridge_shim::shim_files(&config.plugin_id));
        }
        let manifest = serde_json::to_string_pretty(&manifest).unwrap_or_default();
        files.push(("manifest.json".to_owned(), manifest));
        files
    }

    pub fn webkit(&self, owner: &str, bridge_plugin: Option<&str>) -> Vec<WebKitScript> {
        let mut out = Vec::new();
        let isolated = self
            .scripts
            .iter()
            .any(|script| script.world == World::Isolated);
        if let Some(plugin) = bridge_plugin.filter(|_| isolated) {
            out.push(super::webkit_bridge::shim_script(plugin));
        }
        let owner = serde_json::to_string(owner).unwrap_or_default();
        for style in &self.styles {
            let css = serde_json::to_string(&style.css).unwrap_or_default();
            let id = serde_json::to_string(&style.id).unwrap_or_default();
            let body = format!(
                "const style = document.createElement(\"style\");\nstyle.setAttribute(\"{WEBKIT_STYLE_MARK}\", {owner});\nstyle.setAttribute(\"{WEBKIT_STYLE_ID}\", {id});\nstyle.textContent = {css};\n(document.head || document.documentElement).appendChild(style);"
            );
            out.push(WebKitScript {
                source: guarded(&style.rule, &body),
                at_start: true,
                main_world: false,
                all_frames: style.rule.all_frames,
                style: true,
            });
        }
        for script in &self.scripts {
            out.push(WebKitScript {
                source: guarded(&script.rule, &script.code.join("\n;\n")),
                at_start: script.run_at == RunAt::DocumentStart,
                main_world: script.world == World::Main,
                all_frames: script.rule.all_frames,
                style: false,
            });
        }
        out
    }
}

fn escape_regex(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '*' => out.push_str(".*"),
            '.' | '+' | '?' | '^' | '$' | '{' | '}' | '(' | ')' | '|' | '[' | ']' | '\\' | '/' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

pub fn match_regex(pattern: &str) -> Option<String> {
    if !valid_match(pattern) {
        return None;
    }
    let (scheme, rest) = pattern.split_once("://")?;
    let slash = rest.find('/')?;
    let (authority, path) = rest.split_at(slash);
    let scheme = match scheme {
        "*" => "https?",
        other => other,
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, "*")) => (host, "(:\\d+)?".to_owned()),
        Some((host, port)) => (host, format!(":{port}")),
        None => (authority, "(:\\d+)?".to_owned()),
    };
    let host = if host == "*" {
        "[^/:]+".to_owned()
    } else if let Some(domain) = host.strip_prefix("*.") {
        format!("([^/:]+\\.)?{}", escape_regex(domain))
    } else {
        escape_regex(host)
    };
    Some(format!(
        "^{scheme}:\\/\\/{host}{port}{}$",
        escape_regex(path)
    ))
}

fn regex_list(patterns: &[String]) -> String {
    let parts: Vec<String> = patterns
        .iter()
        .filter_map(|pattern| match_regex(pattern))
        .map(|regex| {
            format!(
                "new RegExp({})",
                serde_json::to_string(&regex).unwrap_or_default()
            )
        })
        .collect();
    format!("[{}]", parts.join(", "))
}

pub fn guarded(rule: &Rule, body: &str) -> String {
    format!(
        "if ((() => {{\n  const href = String(location.href).split(\"#\")[0];\n  const include = {};\n  const exclude = {};\n  return include.some((r) => r.test(href)) && !exclude.some((r) => r.test(href));\n}})()) {{\n{body}\n}}\n",
        regex_list(&rule.matches),
        regex_list(&rule.exclude_matches),
    )
}
