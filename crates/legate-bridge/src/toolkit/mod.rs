//! `legate-tools`: a job's own MCP server for reading code by item instead of whole files.
//! It opens only the job's folder: its worktree, or the project for a read-only job.

pub mod symbols;

use std::path::{Component, Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::{BridgeTool, ToolError};

/// The server's name in each CLI's MCP config.
pub const SERVER: &str = "legate-tools";

/// Files bigger than this are skipped when searching the whole folder.
const SCAN_MAX_BYTES: u64 = 4 * 1024 * 1024;
/// A single file the agent names may be this big.
const READ_MAX_BYTES: u64 = 32 * 1024 * 1024;
const FIND_MAX: usize = 50;
const REFERENCES_MAX: usize = 200;
const LINE_MAX_CHARS: usize = 200;

/// The four tools, opening only `root`.
pub fn toolkit_tools(root: PathBuf) -> Vec<BridgeTool> {
    let path = json!({ "type": "string", "description": "File path, relative to the folder." });
    let name = json!({
        "type": "string",
        "description": "An item's name, such as parse_args, or with its holder: Store::load or Store.load."
    });
    let outline_root = root.clone();
    let read_root = root.clone();
    let find_root = root.clone();
    vec![
        BridgeTool::new(
            "outline",
            "List the functions, types and methods in a file with their line ranges, without the bodies. Use it before reading a big file.",
            json!({ "type": "object", "properties": { "path": path }, "required": ["path"] }),
            move |args| {
                let root = outline_root.clone();
                async move { blocking(move || outline_text(&root, &text_arg(&args, "path")?)).await }
            },
        ),
        BridgeTool::new(
            "read_symbol",
            "Read one function, type or method from a file, not the file around it.",
            json!({
                "type": "object",
                "properties": { "path": path, "name": name },
                "required": ["path", "name"]
            }),
            move |args| {
                let root = read_root.clone();
                async move {
                    blocking(move || {
                        read_symbol_text(
                            &root,
                            &text_arg(&args, "path")?,
                            &text_arg(&args, "name")?,
                        )
                    })
                    .await
                }
            },
        ),
        BridgeTool::new(
            "find_symbol",
            "Find where a function, type or method is defined anywhere in the folder.",
            json!({ "type": "object", "properties": { "name": name }, "required": ["name"] }),
            move |args| {
                let root = find_root.clone();
                async move {
                    let name = text_arg(&args, "name")?;
                    let files = list_files(&root).await?;
                    blocking(move || Ok(find_symbol_text(&root, &files, &name))).await
                }
            },
        ),
        BridgeTool::new(
            "references",
            "Find every line in the folder that uses a name, as path:line: text.",
            json!({ "type": "object", "properties": { "name": name }, "required": ["name"] }),
            move |args| {
                let root = root.clone();
                async move {
                    let name = text_arg(&args, "name")?;
                    let files = list_files(&root).await?;
                    blocking(move || Ok(references_text(&root, &files, &name))).await
                }
            },
        ),
    ]
}

fn text_arg(args: &Map<String, Value>, key: &str) -> Result<String, ToolError> {
    match args.get(key).and_then(Value::as_str).map(str::trim) {
        Some(text) if !text.is_empty() => Ok(text.to_string()),
        _ => Err(ToolError::new(format!("{key} is required"))),
    }
}

async fn blocking<F>(work: F) -> Result<Value, ToolError>
where
    F: FnOnce() -> Result<String, ToolError> + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|err| ToolError::new(err.to_string()))?
        .map(Value::String)
}

/// The folder's files as git sees them: tracked, plus new ones that are not ignored.
async fn list_files(root: &Path) -> Result<Vec<String>, ToolError> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.args([
        "ls-files",
        "--cached",
        "--others",
        "--exclude-standard",
        "-z",
    ])
    .current_dir(root)
    .stdin(std::process::Stdio::null())
    .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let out = cmd
        .output()
        .await
        .map_err(|err| ToolError::new(format!("git ls-files failed: {err}")))?;
    if !out.status.success() {
        return Err(ToolError::new("this folder is not a git checkout"));
    }
    let mut files: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect();
    files.sort();
    files.dedup();
    Ok(files)
}

/// `path` inside `root`, refusing anything that climbs out of it.
fn inside(root: &Path, path: &str) -> Result<PathBuf, ToolError> {
    let relative = Path::new(path);
    let outside = || ToolError::new("that path is outside this job's folder");
    if relative.is_absolute()
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return Err(outside());
    }
    let full = root.join(relative);
    let real = full
        .canonicalize()
        .map_err(|_| ToolError::new(format!("no file at {path}")))?;
    let real_root = root
        .canonicalize()
        .map_err(|err| ToolError::new(err.to_string()))?;
    if !real.starts_with(&real_root) {
        return Err(outside());
    }
    Ok(real)
}

fn read_text(file: &Path, max: u64) -> Option<String> {
    let size = std::fs::metadata(file).ok()?.len();
    if size > max {
        return None;
    }
    let bytes = std::fs::read(file).ok()?;
    if bytes[..bytes.len().min(8000)].contains(&0) {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn ext(path: &str) -> &str {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
}

fn named_file(root: &Path, path: &str) -> Result<String, ToolError> {
    let file = inside(root, path)?;
    read_text(&file, READ_MAX_BYTES)
        .ok_or_else(|| ToolError::new(format!("{path} is too big or not a text file")))
}

fn outline_text(root: &Path, path: &str) -> Result<String, ToolError> {
    let text = named_file(root, path)?;
    let lines = text.lines().count();
    let items = symbols::outline(&text, ext(path));
    if items.is_empty() {
        return Ok(format!(
            "{path} ({lines} lines): no outline for this kind of file. Read a line range instead."
        ));
    }
    let mut out = vec![format!("{path} ({lines} lines)")];
    out.extend(items.iter().map(|item| {
        format!(
            "{}{}-{} {} {}",
            "  ".repeat(item.depth),
            item.start,
            item.end,
            item.kind,
            item.name
        )
    }));
    Ok(out.join("\n"))
}

fn read_symbol_text(root: &Path, path: &str, name: &str) -> Result<String, ToolError> {
    let text = named_file(root, path)?;
    match symbols::read_symbol(&text, ext(path), name) {
        Some((start, end, body)) => Ok(format!("{path}:{start}-{end}\n{body}")),
        None => {
            let names: Vec<String> = symbols::outline(&text, ext(path))
                .into_iter()
                .take(40)
                .map(|item| item.name)
                .collect();
            Err(ToolError::new(if names.is_empty() {
                format!("no item named {name} in {path}")
            } else {
                format!(
                    "no item named {name} in {path}. It has: {}",
                    names.join(", ")
                )
            }))
        }
    }
}

fn find_symbol_text(root: &Path, files: &[String], name: &str) -> String {
    let child = name.rsplit(['.', ':']).next().unwrap_or(name);
    let mut found = Vec::new();
    for path in files {
        let Some(text) = read_text(&root.join(path), SCAN_MAX_BYTES) else {
            continue;
        };
        if !text.contains(child) {
            continue;
        }
        let items = symbols::outline(&text, ext(path));
        for at in symbols::find(&items, name) {
            let item = &items[at];
            found.push(format!(
                "{path}:{}-{} {} {}",
                item.start, item.end, item.kind, item.name
            ));
        }
        if found.len() >= FIND_MAX {
            break;
        }
    }
    found.truncate(FIND_MAX);
    if found.is_empty() {
        format!("no definition of {name} found")
    } else {
        found.join("\n")
    }
}

fn references_text(root: &Path, files: &[String], name: &str) -> String {
    let mut hits = Vec::new();
    let mut total = 0;
    for path in files {
        let Some(text) = read_text(&root.join(path), SCAN_MAX_BYTES) else {
            continue;
        };
        if !text.contains(name) {
            continue;
        }
        for (index, line) in text.lines().enumerate() {
            if !has_word(line, name) {
                continue;
            }
            total += 1;
            if hits.len() < REFERENCES_MAX {
                let shown: String = line.trim().chars().take(LINE_MAX_CHARS).collect();
                hits.push(format!("{path}:{}: {shown}", index + 1));
            }
        }
    }
    if total == 0 {
        return format!("{name} is not used anywhere in the folder");
    }
    if total > hits.len() {
        hits.push(format!("… {} more", total - hits.len()));
    }
    hits.join("\n")
}

/// `name` appears in `line` as a whole word.
fn has_word(line: &str, name: &str) -> bool {
    let word = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == '$';
    line.match_indices(name).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let after = line[at + name.len()..].chars().next();
        !before.is_some_and(word) && !after.is_some_and(word)
    })
}
