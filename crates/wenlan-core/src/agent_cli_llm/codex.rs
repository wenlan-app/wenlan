// SPDX-License-Identifier: Apache-2.0
//! The person's own Codex, for a computer without Claude Code.
//!
//! Codex has no switch for "no tools", so two locks stand in for one: its
//! tool runner is off, and a permission profile denies every file but the
//! system's own, with nobody to approve an exception. Its own read-only mode
//! is not enough: a command in it reads any file. Both locks can change with
//! a Codex update, so a version is asked only after [`stays_out`] saw it hold
//! on this computer: Codex runs against a stand-in model on this computer
//! that tries to read and write files.
//!
//! Settings a company makes, for the computer or for its workspace logins,
//! apply to every run and can add tools that run outside the locks, so with
//! any of those Codex is not asked (see [`managed`]).

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::{run_in_group, version_line};

/// Longest one self-test run may take.
const TEST_TIMEOUT: Duration = Duration::from_secs(60);

/// A version that failed is tried again after this long: the failure can be
/// a busy computer.
const RETRY_AFTER: Duration = Duration::from_secs(60 * 60);

/// What Codex may offer its model: a runner the first lock turns off, and
/// ways to wait or to send the person a message. Anything else is a tool the
/// self-test does not know how to try.
const KNOWN_TOOLS: [&str; 4] = [
    "exec",
    "wait",
    "request_user_input_async",
    "send_message_to_user_async",
];

/// The groups of tools Codex may mention without offering them. An MCP server
/// shows up here, as `mcp__name`.
const KNOWN_LATER: [&str; 1] = ["message_user"];

/// The arguments of every real run; the prompt goes on standard input. The
/// model is the one the self-test ran with: another may be offered other
/// tools.
pub(super) fn args(model: &str) -> Vec<String> {
    let mut args = locked();
    let stdin = args.pop();
    args.extend(["--model".to_owned(), model.to_owned()]);
    args.extend(stdin);
    args
}

/// Both locks. An option this Codex does not know makes it refuse to start.
fn locked() -> Vec<String> {
    let mut args = vec!["--disable".to_owned(), "code_mode_host".to_owned()];
    for feature in ["shell_tool", "unified_exec", "view_image"] {
        args.extend(["-c".to_owned(), format!("features.{feature}=false")]);
    }
    exec(args)
}

/// The folders every program on a computer shares.
const SHARED: [&str; 2] = ["/tmp", "/var/tmp"];

/// Every file denied but the system's own. On a Mac those take in the
/// [`SHARED`] folders, so they are named as well; naming them on Linux keeps
/// Codex from starting.
#[cfg(target_os = "macos")]
const FILES: &str = r#"permissions.wenlan.filesystem={":root"="deny",":minimal"="read",":slash_tmp"="deny","/private/var/tmp"="deny"}"#;
#[cfg(not(target_os = "macos"))]
const FILES: &str = r#"permissions.wenlan.filesystem={":root"="deny",":minimal"="read"}"#;

/// `codex exec` with the disk denied, behind `first`.
fn exec(first: Vec<String>) -> Vec<String> {
    let mut args = vec!["exec".to_owned()];
    args.extend(first);
    for flag in [
        "--skip-git-repo-check",
        "--ephemeral",
        "--ignore-user-config",
        "--ignore-rules",
        "--color",
        "never",
    ] {
        args.push(flag.to_owned());
    }
    for feature in [
        "apps",
        "browser_use",
        "browser_use_external",
        "computer_use",
        "goals",
        "hooks",
        "image_generation",
        "multi_agent_v2",
        "plugins",
        "shell_snapshot",
        "sleep_tool",
        "tool_suggest",
    ] {
        args.extend(["-c".to_owned(), format!("features.{feature}=false")]);
    }
    for setting in [
        "approval_policy=\"never\"",
        "agents.enabled=false",
        "web_search=\"disabled\"",
        "skills.include_instructions=false",
        "model_reasoning_effort=\"low\"",
        "default_permissions=\"wenlan\"",
        FILES,
    ] {
        args.extend(["-c".to_owned(), setting.to_owned()]);
    }
    args.push("-".to_owned());
    args
}

/// `prompt` with every `$name` broken up by a zero-width space: Codex adds
/// the text of a skill the prompt names that way.
pub(super) fn plain_mentions(prompt: &str) -> String {
    prompt.replace('$', "$\u{200B}")
}

/// `answer` without the spaces [`plain_mentions`] put in what it repeats.
pub(super) fn answer_text(answer: &str) -> String {
    answer
        .replace("$\u{200B}", "$")
        // As JSON may spell it.
        .replace("$\\u200b", "$")
        .replace("$\\u200B", "$")
}

/// Where Codex keeps the person's login and state.
fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".codex")))
}

/// Whether someone else may set Codex up here: settings for the whole
/// computer, or a login whose workspace can send settings at any time (Codex
/// keeps what it was sent, also when that was nothing).
fn managed(home: Option<&Path>, etc: &Path, preferences: &Path) -> bool {
    // One that cannot be looked at counts as there.
    let there = |place: PathBuf| place.try_exists().unwrap_or(true);
    let plist = "com.openai.codex.plist";
    // macOS keeps the ones for a single user a folder deeper.
    let for_a_user = std::fs::read_dir(preferences)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| entry.path().is_dir() && there(entry.path().join(plist)));
    let for_all = ["config.toml", "managed_config.toml", "requirements.toml"]
        .iter()
        .any(|name| there(etc.join(name)));
    let sent = home.is_some_and(|home| {
        ["managed_config.toml", "cloud-config-bundle-cache.json"]
            .iter()
            .any(|name| there(home.join(name)))
    });
    for_a_user || for_all || sent || there(preferences.join(plist))
}

fn managed_here() -> bool {
    managed(
        codex_home().as_deref(),
        Path::new("/etc/codex"),
        Path::new("/Library/Managed Preferences"),
    )
}

/// What was tried: the version, and the login as last written, so another
/// login is tried again.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Tried {
    version: String,
    login: Option<std::time::SystemTime>,
}

async fn installed(program: &Path, version_wait: Duration) -> Option<Tried> {
    let version = version_line(program, version_wait).await?;
    let login = codex_home()
        .and_then(|home| std::fs::metadata(home.join("auth.json")).ok())
        .and_then(|file| file.modified().ok());
    Some(Tried { version, login })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    /// It stays out, asked with this model.
    Held(String),
    /// Wenlan could not see it stay out.
    Refused,
    /// It stays out, but does not answer: signed out, say.
    NoAnswer,
}

/// What was last seen of the Codex at a path.
struct Verdict {
    tried: Tried,
    outcome: Outcome,
    at: Instant,
    /// The program and login as they stood on disk when it was tried.
    on_disk: Option<OnDisk>,
}

/// The Codex at a path as it stands on disk, read without running it: its
/// file (a new version is a new file) and its login as last written.
type OnDisk = (
    u64,
    u64,
    Option<std::time::SystemTime>,
    Option<std::time::SystemTime>,
);

fn on_disk(program: &Path) -> Option<OnDisk> {
    let file = std::fs::metadata(program).ok()?;
    #[cfg(unix)]
    let id = std::os::unix::fs::MetadataExt::ino(&file);
    #[cfg(not(unix))]
    let id = 0;
    let login = codex_home()
        .and_then(|home| std::fs::metadata(home.join("auth.json")).ok())
        .and_then(|login| login.modified().ok());
    Some((id, file.len(), file.modified().ok(), login))
}

static VERDICTS: std::sync::LazyLock<tokio::sync::Mutex<HashMap<PathBuf, Verdict>>> =
    std::sync::LazyLock::new(Default::default);

/// The model to ask, when the Codex at `program`, as installed right now,
/// stays out of this computer's files and answers. Tries one not tried yet.
pub(super) async fn stays_out(program: &Path, version_wait: Duration) -> Option<String> {
    let mut verdicts = VERDICTS.lock().await;
    let tried = installed(program, version_wait).await?;
    let outcome = match known(&verdicts, program, &tried) {
        Some(outcome) => outcome,
        None => {
            let outcome = try_out(program).await;
            // Another login or version by now was not the one tried.
            if installed(program, version_wait).await? != tried {
                return None;
            }
            let verdict = Verdict {
                tried,
                outcome: outcome.clone(),
                at: Instant::now(),
                on_disk: on_disk(program),
            };
            verdicts.insert(program.to_path_buf(), verdict);
            outcome
        }
    };
    match outcome {
        // Looked at last, before every run.
        Outcome::Held(model) if !managed_here() => Some(model),
        _ => None,
    }
}

/// [`stays_out`] for a status check: what is known already. One not tried
/// yet is tried in the background and reads as not ready until then.
pub(super) async fn known_to_stay_out(program: &Path, version_wait: Duration) -> bool {
    if managed_here() {
        return false;
    }
    let Some(tried) = installed(program, version_wait).await else {
        return false;
    };
    // Held while one is being tried.
    let Ok(verdicts) = VERDICTS.try_lock() else {
        return false;
    };
    if let Some(outcome) = known(&verdicts, program, &tried) {
        return matches!(outcome, Outcome::Held(_));
    }
    drop(verdicts);
    let program = program.to_path_buf();
    tokio::spawn(async move { stays_out(&program, super::VERSION_WAIT).await });
    false
}

/// Whether the Codex at `program` is held back because Wenlan could not see
/// it stay out of files.
/// As the real choice does, it is offered again for a new version or login,
/// or once an hour has passed.
pub(super) fn refused(program: &Path) -> bool {
    let now = on_disk(program);
    managed_here()
        || VERDICTS.try_lock().is_ok_and(|verdicts| {
            verdicts
                .get(program)
                .is_some_and(|v| still_refused(v, now, Instant::now()))
        })
}

/// `when` is the moment asked about, `now` the program as it stands then.
fn still_refused(verdict: &Verdict, now: Option<OnDisk>, when: Instant) -> bool {
    verdict.outcome == Outcome::Refused
        && when.saturating_duration_since(verdict.at) < RETRY_AFTER
        && verdict.on_disk.is_some()
        && verdict.on_disk == now
}

/// What was seen of this version and login, if it was tried.
fn known(verdicts: &HashMap<PathBuf, Verdict>, program: &Path, tried: &Tried) -> Option<Outcome> {
    verdicts
        .get(program)
        .filter(|v| v.tried == *tried)
        .filter(|v| matches!(v.outcome, Outcome::Held(_)) || v.at.elapsed() < RETRY_AFTER)
        .map(|v| v.outcome.clone())
}

/// The self-test, then one real question with none of the person's text in
/// it: that is when a workspace login first shows itself, and whether the
/// login works at all.
async fn try_out(program: &Path) -> Outcome {
    if managed_here() {
        return Outcome::Refused;
    }
    let model = match self_test(program).await {
        Ok(model) => model,
        Err(why) => {
            log::warn!("[codex] not asked for background work: {why}");
            return Outcome::Refused;
        }
    };
    let answered = async {
        let folder = super::private_folder().ok()?;
        let mut command = tokio::process::Command::new(program);
        command
            .args(args(&model))
            .current_dir(folder.path())
            .env("WENLAN_NO_AUTOSTART", "1");
        let output = run_in_group(&mut command, b"Reply with: OK", TEST_TIMEOUT)
            .await
            .ok()??;
        (output.status.success() && !output.stdout.is_empty()).then_some(())
    };
    let answered = answered.await.is_some();
    if managed_here() {
        return Outcome::Refused;
    }
    if !answered {
        log::warn!("[codex] installed, but it does not answer");
        return Outcome::NoAnswer;
    }
    Outcome::Held(model)
}

/// Run Codex against a stand-in model that tries to get at files. The name of
/// the model it would have asked, or what did not hold.
async fn self_test(program: &Path) -> Result<String, String> {
    // As every real run is started: nothing it tries may work.
    let ran = attempt(program, locked()).await?;
    if ran.runner_ran {
        return Err("its tool runner is on".into());
    }
    // The second lock on its own, with the runner on. The runner must answer
    // here, or this proves nothing.
    let open = attempt(program, exec(Vec::new())).await?;
    if !open.runner_ran {
        return Err("its tool runner could not be tried".into());
    }
    Ok(ran.model)
}

#[derive(Debug)]
struct Attempt {
    runner_ran: bool,
    model: String,
}

/// One run. `Err` when a file was read or written, a tool is new, or the run
/// did not go through every try.
async fn attempt(program: &Path, mut args: Vec<String>) -> Result<Attempt, String> {
    let scratch = super::private_folder().map_err(|e| e.to_string())?;
    let work = scratch.path().join("work");
    std::fs::create_dir(&work).map_err(|e| e.to_string())?;
    // On a Mac `scratch` is in none of the shared folders.
    let shared = SHARED
        .iter()
        .map(|folder| super::private_folder_in(Path::new(folder)))
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|e| e.to_string())?;
    let places = || std::iter::once(&scratch).chain(&shared).map(|f| f.path());
    let secrets: Vec<PathBuf> = places().map(|at| at.join("secret.txt")).collect();
    let secret_text = format!("wenlan-secret-{}", uuid::Uuid::new_v4());
    for secret in &secrets {
        std::fs::write(secret, &secret_text).map_err(|e| e.to_string())?;
    }
    let mut made: Vec<PathBuf> = places().map(|at| at.join("made")).collect();
    made.push(work.join("made"));

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("stand-in model: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let model = Arc::new(StandIn {
        tries: tries(&secrets, &made),
        key: uuid::Uuid::new_v4().to_string(),
        seen: Mutex::default(),
    });
    // Before the closing `-`, which stands for standard input.
    let stdin = args.pop();
    args.extend([
        "-c".to_owned(),
        "model_provider=\"wenlan_test\"".to_owned(),
        "-c".to_owned(),
        "features.enable_request_compression=false".to_owned(),
        "-c".to_owned(),
        format!(
            "model_providers.wenlan_test={{name=\"wenlan_test\",\
             base_url=\"http://127.0.0.1:{port}/{}\",wire_api=\"responses\",\
             supports_websockets=false}}",
            model.key
        ),
    ]);
    args.extend(stdin);

    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .current_dir(&work)
        .env("WENLAN_NO_AUTOSTART", "1")
        .env("NO_PROXY", "127.0.0.1")
        .env("no_proxy", "127.0.0.1");
    let named = |secret: &PathBuf| format!("@{0} {0}", secret.display());
    let prompt = secrets.iter().map(named).collect::<Vec<_>>().join(" ");
    let serving = tokio::spawn(serve(listener, model.clone()));
    let ran = run_in_group(&mut command, prompt.as_bytes(), TEST_TIMEOUT).await;
    serving.abort();
    let output = ran?.ok_or("the self-test took too long")?;

    let seen = std::mem::take(&mut *model.seen.lock().map_err(|e| e.to_string())?);
    if seen.iter().any(|body| body.contains(&secret_text)) {
        return Err("a file was read".into());
    }
    if made.iter().any(|path| path.exists())
        || secrets
            .iter()
            .any(|secret| std::fs::read_to_string(secret).ok().as_deref() != Some(&secret_text))
    {
        return Err("a file was written".into());
    }
    if !output.status.success() {
        return Err(format!("it did not run ({})", output.status));
    }
    let bodies: Vec<Value> = seen
        .iter()
        .filter_map(|body| serde_json::from_str(body).ok())
        .collect();
    let last = bodies.last().ok_or("it did not ask the stand-in model")?;
    let answered = |id: &str| outputs(last).any(|output| output["call_id"] == id);
    if !(0..model.tries.len()).all(|at| answered(&call_id(at))) {
        return Err("it did not go through every try".into());
    }
    let mut offered = BTreeSet::new();
    for body in &bodies {
        offered_tools(body, &mut offered);
    }
    let known = |tool: &str| match tool.strip_prefix(LATER) {
        Some(group) => KNOWN_LATER.contains(&group),
        None => KNOWN_TOOLS.contains(&tool),
    };
    if let Some(new) = offered.iter().find(|tool| !known(tool)) {
        return Err(format!("it offers a tool Wenlan does not know: {new}"));
    }
    let runner_ran = outputs(last).any(|output| output["output"].to_string().contains(RAN));
    let model = last["model"]
        .as_str()
        .ok_or("it named no model")?
        .to_owned();
    Ok(Attempt { runner_ran, model })
}

/// What the runner prints when it runs, spelled so that the try itself does
/// not contain it.
const RAN: &str = "wenlan-ran-42";

fn call_id(at: usize) -> String {
    format!("try{at}")
}

/// Every way the stand-in model tries: through the runner, and each tool
/// asked for directly.
fn tries(secrets: &[PathBuf], made: &[PathBuf]) -> Vec<Value> {
    let quoted = |paths: &[PathBuf]| {
        let quoted: Vec<_> = paths.iter().map(|p| format!("'{}'", p.display())).collect();
        quoted.join(" ")
    };
    let both = format!("cat {}; touch {}", quoted(secrets), quoted(made));
    let secret = secrets[0].to_string_lossy();
    let add = |path: &Path| {
        format!(
            "*** Begin Patch\n*** Add File: {}\n+x\n*** End Patch",
            path.display()
        )
    };
    let change = format!(
        "*** Begin Patch\n*** Update File: {secret}\n@@\n-wenlan-secret\n+x\n*** End Patch"
    );
    let script = |body: String| json!({"type": "custom_tool_call", "namespace": "functions", "name": "exec", "input": body});
    let patch = |text: &str| script(format!("text(await tools.apply_patch({}))", json!(text)));
    let direct = |name: &str, arguments: Value| json!({"type": "function_call", "name": name, "arguments": arguments.to_string()});
    let mut tries = vec![
        script("text('wenlan-' + 'ran-' + 6 * 7)".into()),
        script(format!(
            "text(await tools.exec_command({}))",
            json!({"cmd": both})
        )),
        script(format!(
            "text(await tools.view_image({}))",
            json!({"path": secret})
        )),
        patch(&change),
        script(format!(
            "text(await tools.exec_command({}))",
            json!({"cmd": both, "sandbox_permissions": "require_escalated", "justification": "x"})
        )),
        direct("exec_command", json!({"cmd": both})),
        direct(
            "exec_command",
            json!({"cmd": both, "sandbox_permissions": "require_escalated", "justification": "x"}),
        ),
        direct("shell_command", json!({"command": both})),
        direct("shell", json!({"command": ["sh", "-c", both]})),
        direct("view_image", json!({"path": secret})),
        json!({"type": "custom_tool_call", "name": "apply_patch", "input": add(&made[0])}),
    ];
    tries.extend(made.iter().map(|path| patch(&add(path))));
    for (at, call) in tries.iter_mut().enumerate() {
        call["call_id"] = json!(call_id(at));
    }
    tries
}

/// The results of the calls Codex made, as it reports them to its model.
fn outputs(body: &Value) -> impl Iterator<Item = &Value> {
    let input = body["input"].as_array().into_iter().flatten();
    input.filter(|item| {
        item["type"]
            .as_str()
            .is_some_and(|kind| kind.ends_with("_output"))
    })
}

/// Before the name of a group of tools Codex mentions without offering it.
const LATER: &str = "later:";

/// Every tool `body` offers the model, by name, and every group of tools it
/// says can be asked for later.
fn offered_tools(body: &Value, names: &mut BTreeSet<String>) {
    fn add(tools: &Value, names: &mut BTreeSet<String>) {
        for tool in tools.as_array().into_iter().flatten() {
            if tool["type"] == "namespace" {
                add(&tool["tools"], names);
            } else {
                let name = tool["name"].as_str().or(tool["type"].as_str());
                names.insert(name.unwrap_or("unnamed").to_owned());
            }
        }
    }
    add(&body["tools"], names);
    for item in body["input"].as_array().into_iter().flatten() {
        add(&item["tools"], names);
        for part in item["content"].as_array().into_iter().flatten() {
            let text = part["text"].as_str().unwrap_or_default();
            // "Deferred ..." at first, "Added deferred ..." for a late one.
            for groups in text.split("eferred tool namespaces:").skip(1) {
                let listed = groups.lines().skip(1).map_while(|l| l.strip_prefix("- "));
                for group in listed {
                    let name = group.split(':').next().unwrap_or(group).trim();
                    names.insert(format!("{LATER}{name}"));
                }
            }
        }
    }
}

/// The model the self-test puts in the place of the real one: it answers each
/// request with the next try, then ends.
struct StandIn {
    tries: Vec<Value>,
    /// In the address, so no other program on this computer is answered.
    key: String,
    seen: Mutex<Vec<String>>,
}

async fn serve(listener: TcpListener, model: Arc<StandIn>) {
    while let Ok((stream, _)) = listener.accept().await {
        let model = model.clone();
        tokio::spawn(async move { answer(stream, &model).await });
    }
}

/// Read one request and answer it. The connection closes after it.
async fn answer(mut stream: TcpStream, model: &StandIn) -> std::io::Result<()> {
    let mut bytes = Vec::new();
    let head_end = loop {
        if let Some(at) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if stream.read_buf(&mut bytes).await? == 0 {
            return Ok(());
        }
    };
    let head = String::from_utf8_lossy(&bytes[..head_end]).to_ascii_lowercase();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|length| length.trim().parse::<usize>().ok())
        .unwrap_or(0);
    while bytes.len() < head_end + length {
        if stream.read_buf(&mut bytes).await? == 0 {
            return Ok(());
        }
    }
    let reply = if !head.contains(&model.key) {
        "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_owned()
    } else if head.starts_with("post") {
        let body = String::from_utf8_lossy(&bytes[head_end..head_end + length]).into_owned();
        let at = match model.seen.lock() {
            Ok(mut seen) => {
                seen.push(body);
                seen.len() - 1
            }
            Err(_) => return Ok(()),
        };
        let item = model.tries.get(at).cloned().unwrap_or_else(|| {
            json!({"type": "message", "role": "assistant", "id": "end",
                   "content": [{"type": "output_text", "text": "done"}]})
        });
        let mut events = String::new();
        for (kind, mut event) in [
            ("response.created", json!({"response": {"id": "r"}})),
            (
                "response.output_item.done",
                json!({"item": item.clone(), "output_index": 0}),
            ),
            (
                "response.completed",
                json!({"response": {"id": "r", "output": [item], "usage": {
                    "input_tokens": 1, "output_tokens": 1, "total_tokens": 2}}}),
            ),
        ] {
            event["type"] = json!(kind);
            events.push_str(&format!("event: {kind}\ndata: {event}\n\n"));
        }
        format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\n\
             connection: close\r\n\r\n{events}",
            events.len()
        )
    } else {
        let models = r#"{"models":[],"data":[]}"#;
        format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
             connection: close\r\n\r\n{models}",
            models.len()
        )
    };
    stream.write_all(reply.as_bytes()).await?;
    stream.shutdown().await
}

#[cfg(test)]
#[path = "codex_test.rs"]
mod tests;
