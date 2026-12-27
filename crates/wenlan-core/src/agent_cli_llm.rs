// SPDX-License-Identifier: Apache-2.0
//! The person's own Claude Code as a model Wenlan can ask, for work Wenlan's
//! own models do poorly. It runs non-interactively, with no tools, outside
//! any project, keeps no conversation of its own, and spends that tool's
//! own quota.
//!
//! Without Claude Code, Codex is asked, once a self-test on this computer
//! saw that its version stays out of the person's files (see [`codex`]).

mod codex;

use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::AsyncWriteExt;

use crate::llm_provider::{LlmBackend, LlmError, LlmProvider, LlmRequest};
use wenlan_types::repo_wiki::RepoWikiAgent;

/// Longest one answer may take before the tool is stopped.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// Longest the tool may take to say its version before work starts.
pub const VERSION_WAIT: Duration = Duration::from_secs(30);

/// [`VERSION_WAIT`] for a status check, which runs every few seconds: a
/// tool that takes longer reads as not ready.
pub const STATUS_VERSION_WAIT: Duration = Duration::from_secs(3);

/// The first Claude Code that keeps `@path` in the prompt as plain text when
/// `CLAUDE_CODE_DISABLE_FILE_MENTIONS` is set; an older one is not asked.
const CLAUDE_PLAIN_MENTIONS_SINCE: Version = (2, 1, 299, true);

/// Major, minor, patch, and whether it is a release: a prerelease such as
/// `2.1.299-beta.1` comes before `2.1.299`.
type Version = (u32, u32, u32, bool);

/// Claude Code (`claude -p`, its small model), or Codex.
pub struct AgentCliProvider {
    program: PathBuf,
    agent: Agent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Agent {
    Claude,
    Codex,
}

impl AgentCliProvider {
    /// Claude Code, when one new enough to be asked is installed on this
    /// computer: an older one counts as missing, as every call would refuse
    /// it. Its version is read within `version_wait`.
    pub async fn find_claude_code(version_wait: Duration) -> Option<Self> {
        let program = crate::repo_wiki::find_agent(RepoWikiAgent::Claude)?;
        let agent = Agent::Claude;
        new_enough(&program, version_wait)
            .await
            .then_some(Self { program, agent })
    }

    /// The tool for background work: Claude Code, or, only where it was never
    /// used, Codex, when it passed the self-test. A Claude Code that is old or
    /// slow to answer never sends the person's text to another company. On
    /// Windows Codex was not tried yet, so it is not offered there.
    /// `version_wait` is [`VERSION_WAIT`] before work and
    /// [`STATUS_VERSION_WAIT`] for a status check, which also never waits for
    /// a self-test. Work that names Claude Code to the person uses
    /// [`Self::find_claude_code`].
    pub async fn find(version_wait: Duration) -> Option<Self> {
        if Self::tool_to_ask()? == "claude-code" {
            return Self::find_claude_code(version_wait).await;
        }
        let program = crate::repo_wiki::find_agent(RepoWikiAgent::Codex)?;
        let stays_out = if version_wait <= STATUS_VERSION_WAIT {
            codex::known_to_stay_out(&program, version_wait).await
        } else {
            codex::stays_out(&program, version_wait).await.is_some()
        };
        let agent = Agent::Codex;
        stays_out.then_some(Self { program, agent })
    }

    /// The tool [`Self::find`] would try, by its Wenlan name (`claude-code`
    /// or `codex`), found without asking it anything: no version read and no
    /// self-test. A caller can check it is not turned off before that runs.
    pub fn tool_to_ask() -> Option<&'static str> {
        let find = crate::repo_wiki::find_agent;
        if find(RepoWikiAgent::Claude).is_some() {
            return Some("claude-code");
        }
        if cfg!(windows) || uses_claude_code() {
            return None;
        }
        find(RepoWikiAgent::Codex).map(|_| "codex")
    }

    /// Whether Codex is installed but Wenlan does not use it on this system
    /// (Windows, where it was not tried yet).
    pub fn codex_not_tried_here() -> bool {
        cfg!(windows)
            && crate::repo_wiki::find_agent(RepoWikiAgent::Claude).is_none()
            && crate::repo_wiki::find_agent(RepoWikiAgent::Codex).is_some()
    }

    /// Whether an installed Codex is held back because Wenlan could not see it
    /// stay out of the person's files. Said beside "no AI is set up", so the person knows
    /// why the Codex they have is not used.
    pub fn codex_refused() -> bool {
        let find = crate::repo_wiki::find_agent;
        !cfg!(windows)
            && find(RepoWikiAgent::Claude).is_none()
            && !uses_claude_code()
            && find(RepoWikiAgent::Codex).is_some_and(|program| codex::refused(&program))
    }

    /// Claude Code's arguments; the prompt goes on standard input.
    fn args() -> Vec<String> {
        vec![
            "-p".into(),
            "--model".into(),
            "haiku".into(),
            "--no-session-persistence".into(),
            // No tools, no MCP servers, no settings (and so no hooks): the
            // model only answers from the prompt.
            "--tools".into(),
            String::new(),
            "--strict-mcp-config".into(),
            "--setting-sources".into(),
            String::new(),
            // With mentions off (see `run_agent`), a second stop: no file on
            // this computer is opened for the prompt.
            "--disallowedTools".into(),
            "Read(//**)".into(),
            // A prompt that starts with `/name` is not run as a skill or
            // command.
            "--disable-slash-commands".into(),
            "--output-format".into(),
            "text".into(),
        ]
    }
}

/// Whether Claude Code was ever used on this computer. The daemon does not see
/// every folder it can be installed in (nvm, a custom npm prefix), and an
/// update can leave it missing for a moment; the sessions it keeps stay. Not
/// `~/.claude.json`: Wenlan's own MCP sync can create that one.
fn uses_claude_code() -> bool {
    dirs::home_dir().is_some_and(|home| used_in(&home))
}

fn used_in(home: &Path) -> bool {
    home.join(".claude/projects").exists()
}

#[async_trait]
impl LlmProvider for AgentCliProvider {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        run_agent(self, &request, &|| true).await
    }

    /// Asked again once the tool has said its version, which can take a
    /// while: if `go_on` says no by then, the answer is not asked for.
    async fn generate_while(
        &self,
        request: LlmRequest,
        go_on: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<String, LlmError> {
        if !go_on() {
            return Err(LlmError::BackgroundAiOff);
        }
        run_agent(self, &request, go_on).await
    }

    fn is_available(&self) -> bool {
        self.program.is_file()
    }

    fn name(&self) -> &str {
        match self.agent {
            Agent::Claude => "claude-code",
            Agent::Codex => "codex",
        }
    }

    fn backend(&self) -> LlmBackend {
        LlmBackend::Api
    }

    fn corrects_sentences(&self) -> bool {
        true
    }
}

/// One answer from the tool, asked for only if `go_on` still says yes once
/// its version is read.
async fn run_agent(
    tool: &AgentCliProvider,
    request: &LlmRequest,
    go_on: &(dyn Fn() -> bool + Send + Sync),
) -> Result<String, LlmError> {
    run_agent_within(tool, request, ANSWER_TIMEOUT, go_on).await
}

/// A new empty folder, removed when dropped.
fn private_folder() -> std::io::Result<tempfile::TempDir> {
    private_folder_in(&std::env::temp_dir())
}

/// [`private_folder`], in `parent`.
fn private_folder_in(parent: &Path) -> std::io::Result<tempfile::TempDir> {
    let mut folder = tempfile::Builder::new();
    // Only this user may look in, whatever the umask.
    #[cfg(unix)]
    folder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
    folder.tempdir_in(parent)
}

/// [`run_agent`], stopped after `timeout`. The tool runs in a new empty
/// folder, removed when the answer is in.
async fn run_agent_within(
    tool: &AgentCliProvider,
    request: &LlmRequest,
    timeout: Duration,
    go_on: &(dyn Fn() -> bool + Send + Sync),
) -> Result<String, LlmError> {
    let program = &tool.program;
    let dir =
        private_folder().map_err(|e| LlmError::InferenceFailed(format!("agent temp dir: {e}")))?;
    let prompt = match &request.system_prompt {
        Some(system) => format!("{system}\n\n{}", request.user_prompt),
        None => request.user_prompt.clone(),
    };
    let codex_model =
        match tool.agent {
            Agent::Claude => {
                claude_answers_only(program).await?;
                None
            }
            // Asked again on every call: Codex can be updated while Wenlan runs.
            Agent::Codex => Some(codex::stays_out(program, VERSION_WAIT).await.ok_or_else(
                || LlmError::InferenceFailed("Codex did not pass Wenlan's self-test".into()),
            )?),
        };
    // Background AI went off while the version was read: the answer is
    // not asked for.
    if !go_on() {
        return Err(LlmError::BackgroundAiOff);
    }
    let mut command = tokio::process::Command::new(program);
    command
        .current_dir(dir.path())
        .env("WENLAN_NO_AUTOSTART", "1");
    let (name, prompt) = match &codex_model {
        None => {
            command
                .args(AgentCliProvider::args())
                // Claude Code reads `@path` in the prompt as a file to
                // attach: the prompt's mentions stay plain text.
                .env("CLAUDE_CODE_DISABLE_FILE_MENTIONS", "1");
            ("Claude", prompt)
        }
        Some(model) => {
            command.args(codex::args(model));
            ("Codex", codex::plain_mentions(&prompt))
        }
    };
    let output = match run_in_group(&mut command, prompt.as_bytes(), timeout).await {
        Ok(Some(output)) => output,
        Ok(None) => return Err(LlmError::Timeout),
        Err(step) => return Err(LlmError::InferenceFailed(format!("{name} {step}"))),
    };
    if !output.status.success() {
        return Err(LlmError::InferenceFailed(format!(
            "{name} exited {}: {}",
            output.status,
            failure_text(&output.stderr, &output.stdout)
        )));
    }
    // Whitespace around the answer is trimmed, as it always was.
    let answer = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok(match tool.agent {
        Agent::Claude => answer,
        Agent::Codex => codex::answer_text(&answer),
    })
}

/// `Err` when the Claude Code at `program` is not one a call asks.
async fn claude_answers_only(program: &std::path::Path) -> Result<(), LlmError> {
    match claude_version(program).await {
        Some(version) if version >= CLAUDE_PLAIN_MENTIONS_SINCE => Ok(()),
        Some((major, minor, patch, release)) => {
            let pre = if release { "" } else { " (a prerelease)" };
            Err(LlmError::InferenceFailed(format!(
                "Claude Code {major}.{minor}.{patch}{pre} is older than 2.1.299, the first \
                 that keeps mentions in the prompt as plain text: update it"
            )))
        }
        None => Err(LlmError::InferenceFailed(
            "Claude Code did not say its version".into(),
        )),
    }
}

/// Run `command` in a process group of its own, `input` on its standard
/// input while its output is read, all within `timeout`. `Ok(None)` when
/// the time ran out: the group is stopped then, unless the tool had already
/// ended. `Err` names the step that failed, never the tool's output.
async fn run_in_group(
    command: &mut tokio::process::Command,
    input: &[u8],
    timeout: Duration,
) -> Result<Option<std::process::Output>, String> {
    use tokio::io::AsyncReadExt;
    command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn().map_err(|e| format!("spawn: {e}"))?;
    // The group was made with the tool's own id.
    let group = child.id();
    let stdin = child.stdin.take();
    let write = async move {
        if let Some(mut stdin) = stdin {
            stdin.write_all(input).await?;
            stdin.flush().await?;
            stdin.shutdown().await?;
        }
        Ok::<(), std::io::Error>(())
    };
    async fn read_all(pipe: Option<impl tokio::io::AsyncRead + Unpin>) -> std::io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            pipe.read_to_end(&mut bytes).await?;
        }
        Ok(bytes)
    }
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let ran = tokio::time::timeout(timeout, async {
        tokio::join!(write, read_all(stdout), read_all(stderr), child.wait())
    })
    .await;
    let Ok((written, stdout, stderr, status)) = ran else {
        // Also when the tool itself already ended: what it left in its group
        // still holds the answer open. While any of them lives, no other
        // process can be given the group's id.
        stop_group(group);
        let _ = child.start_kill();
        let _ = child.wait().await;
        return Ok(None);
    };
    let status = status.map_err(|e| format!("wait: {e}"))?;
    let output = std::process::Output {
        status,
        stdout: stdout.map_err(|e| format!("wait: {e}"))?,
        stderr: stderr.map_err(|e| format!("wait: {e}"))?,
    };
    // A tool that failed may have stopped reading: its exit says more.
    if output.status.success() {
        written.map_err(|e| format!("stdin: {e}"))?;
    }
    Ok(Some(output))
}

/// The version `program --version` prints, read on every call: the tool
/// can be updated while Wenlan runs.
async fn claude_version(program: &std::path::Path) -> Option<Version> {
    claude_version_within(program, VERSION_WAIT).await
}

/// Whether the Claude Code at `program` is one a call asks (see
/// [`CLAUDE_PLAIN_MENTIONS_SINCE`]), its version read within `version_wait`.
async fn new_enough(program: &std::path::Path, version_wait: Duration) -> bool {
    claude_version_within(program, version_wait)
        .await
        .is_some_and(|version| version >= CLAUDE_PLAIN_MENTIONS_SINCE)
}

/// [`claude_version`], given up after `timeout`.
async fn claude_version_within(program: &std::path::Path, timeout: Duration) -> Option<Version> {
    parse_version(&version_line(program, timeout).await?)
}

/// What `program --version` prints, given up after `timeout`.
async fn version_line(program: &std::path::Path, timeout: Duration) -> Option<String> {
    let mut command = tokio::process::Command::new(program);
    command
        .arg("--version")
        .current_dir(std::env::temp_dir())
        .env("WENLAN_NO_AUTOSTART", "1");
    let output = run_in_group(&mut command, b"", timeout).await.ok()??;
    output.status.success().then_some(())?;
    let line = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!line.is_empty()).then_some(line)
}

/// `2.1.332` from `2.1.332 (Claude Code)`, or the prerelease
/// `v2.1.300-beta.1`.
fn parse_version(text: &str) -> Option<Version> {
    static LINE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^\s*v?(\d+)\.(\d+)\.(\d+)(-[0-9A-Za-z.]+)?(\s|$)").expect("version")
    });
    let found = LINE.captures(text)?;
    let number = |at: usize| found.get(at)?.as_str().parse::<u32>().ok();
    let release = found.get(4).is_none();
    Some((number(1)?, number(2)?, number(3)?, release))
}

/// Stop every process in the tool's group (on Windows only the tool itself
/// is stopped).
fn stop_group(group: Option<u32>) {
    #[cfg(unix)]
    if let Some(group) = group.and_then(|group| libc::pid_t::try_from(group).ok()) {
        // SAFETY: killpg only sends a signal. The group is the tool's own,
        // made at spawn; while any process in it lives, its id is not given
        // to another process.
        unsafe {
            libc::killpg(group, libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    let _ = group;
}

/// Why a tool failed, in fixed words: its output can repeat the prompt, so
/// none of it is passed on. Claude Code prints a sign-in failure on standard
/// output, so both are looked at for that one case.
fn failure_text(stderr: &[u8], stdout: &[u8]) -> &'static str {
    let asks_sign_in = |text: &[u8]| text.windows(6).any(|w| w == b"/login");
    if asks_sign_in(stderr) || asks_sign_in(stdout) {
        "not signed in"
    } else {
        "no answer"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_failure_printed_on_stdout_is_reported() {
        let text = failure_text(b"", b"Invalid API key \xc2\xb7 Please run /login\n");
        assert_eq!(text, "not signed in");
    }

    #[test]
    fn a_failure_repeats_none_of_the_tool_output() {
        assert_eq!(failure_text(b"Project codename: k", b""), "no answer");
        assert_eq!(failure_text(b"", b"Project codename: k"), "no answer");
    }

    #[test]
    fn claude_code_is_asked_without_the_person_setup() {
        let args = AgentCliProvider::args();
        let at = args.iter().position(|a| a == "--disallowedTools").unwrap();
        assert_eq!(args[at + 1], "Read(//**)");
        let at = args.iter().position(|a| a == "--tools").unwrap();
        assert_eq!(args[at + 1], "");
        assert!(args.iter().any(|a| a == "--disable-slash-commands"));
    }

    fn request(user: &str) -> LlmRequest {
        LlmRequest {
            system_prompt: Some("Answer.".into()),
            user_prompt: user.into(),
            max_tokens: 10,
            temperature: 0.0,
            label: None,
            timeout_secs: None,
        }
    }

    fn claude(program: &std::path::Path) -> AgentCliProvider {
        AgentCliProvider {
            program: program.to_path_buf(),
            agent: Agent::Claude,
        }
    }

    /// A stand-in tool that says it is Claude Code 2.1.332, then runs `body`.
    #[cfg(unix)]
    fn fake_tool(dir: &std::path::Path, body: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let tool = dir.join("tool");
        let version = "[ \"$1\" = --version ] && { echo '2.1.332 (Claude Code)'; exit 0; }";
        std::fs::write(&tool, format!("#!/bin/sh\n{version}\n{body}\n")).unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        tool
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_tool_gets_an_empty_folder_and_mentions_as_plain_text() {
        let scratch = tempfile::tempdir().unwrap();
        let report = scratch.path().join("report");
        let tool = fake_tool(
            scratch.path(),
            &format!(
                "r='{}'\ncat > \"$r.stdin\"\npwd > \"$r.pwd\"\nls -A > \"$r.ls\"\nls -ld . > \"$r.mode\"\n\
                 printf %s \"$CLAUDE_CODE_DISABLE_FILE_MENTIONS\" > \"$r.env\"\ncat \"$r.stdin\"",
                report.display()
            ),
        );
        let user = "see @/tmp/x, a@b.com, $HOME and $5 \u{1F469}\u{200D}\u{1F4BB}";
        let read =
            |end: &str| std::fs::read_to_string(format!("{}.{end}", report.display())).unwrap();
        let answer = run_agent_within(
            &claude(&tool),
            &request(user),
            Duration::from_secs(20),
            &|| true,
        )
        .await
        .unwrap();
        assert_eq!(answer, format!("Answer.\n\n{user}"));
        assert_eq!(read("stdin"), format!("Answer.\n\n{user}"));
        assert_eq!(read("ls"), "", "the folder starts empty");
        assert!(read("mode").starts_with("drwx------"), "{}", read("mode"));
        assert_eq!(read("env"), "1");
        let folder = read("pwd");
        assert!(!std::path::Path::new(folder.trim()).exists(), "{folder}");
    }

    #[test]
    fn versions_are_read_from_the_version_line() {
        assert_eq!(
            parse_version("2.1.332 (Claude Code)\n"),
            Some((2, 1, 332, true))
        );
        assert_eq!(parse_version("2.1.299"), Some((2, 1, 299, true)));
        assert_eq!(parse_version("2.1.300-beta.1"), Some((2, 1, 300, false)));
        assert_eq!(
            parse_version("  v2.1.300-beta.1\n"),
            Some((2, 1, 300, false))
        );
        for odd in [
            "Claude Code",
            "Claude Code 2.1.332",
            "2.1",
            "2.1.332x",
            "2..1",
            "",
            "2.1.-3",
            "2.1.299-",
            "2.1.299-beta!",
        ] {
            assert_eq!(parse_version(odd), None, "{odd}");
        }
        assert!(parse_version("2.1.298").unwrap() < CLAUDE_PLAIN_MENTIONS_SINCE);
        assert!(parse_version("2.1.299").unwrap() >= CLAUDE_PLAIN_MENTIONS_SINCE);
        assert!(parse_version("2.1.299-beta.1").unwrap() < CLAUDE_PLAIN_MENTIONS_SINCE);
        assert!(parse_version("2.1.300-beta.1").unwrap() >= CLAUDE_PLAIN_MENTIONS_SINCE);
        assert!(parse_version("2.10.0").unwrap() > CLAUDE_PLAIN_MENTIONS_SINCE);
    }

    #[test]
    fn a_claude_code_the_daemon_cannot_see_still_counts() {
        let home = tempfile::tempdir().unwrap();
        assert!(!used_in(home.path()));
        std::fs::write(home.path().join(".claude.json"), "{}").unwrap();
        assert!(!used_in(home.path()), "Wenlan can write this one");
        std::fs::create_dir_all(home.path().join(".claude/projects")).unwrap();
        assert!(used_in(home.path()));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_older_claude_code_is_not_asked() {
        use std::os::unix::fs::PermissionsExt;
        for old in ["2.1.298", "2.1.299-beta.1"] {
            let scratch = tempfile::tempdir().unwrap();
            let asked = scratch.path().join("asked");
            let tool = scratch.path().join("tool");
            std::fs::write(
                &tool,
                format!(
                    "#!/bin/sh\n[ \"$1\" = --version ] && {{ echo '{old} (Claude Code)'; exit 0; }}\n\
                     cat > '{}'\necho answer\n",
                    asked.display()
                ),
            )
            .unwrap();
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
            let result = run_agent_within(
                &claude(&tool),
                &request("hi"),
                Duration::from_secs(20),
                &|| true,
            )
            .await;
            let Err(LlmError::InferenceFailed(text)) = result else {
                panic!("{old}: {result:?}");
            };
            assert!(text.contains(&old[..7]), "{text}");
            assert!(!asked.exists(), "{old}: the prompt was sent");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn no_answer_is_asked_for_once_told_to_stop_during_the_version_read() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let scratch = tempfile::tempdir().unwrap();
        let asked = scratch.path().join("asked");
        let tool = claude(&fake_tool(
            scratch.path(),
            &format!("cat > '{}'\necho answer", asked.display()),
        ));
        let checks = AtomicUsize::new(0);
        let on_before_the_version_only = || checks.fetch_add(1, Ordering::SeqCst) == 0;
        let answer = tool
            .generate_while(request("hi"), &on_before_the_version_only)
            .await;
        assert!(
            matches!(answer, Err(LlmError::BackgroundAiOff)),
            "{answer:?}"
        );
        assert_eq!(checks.load(Ordering::SeqCst), 2);
        assert!(!asked.exists(), "the prompt was sent");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_older_claude_code_counts_as_missing() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = tempfile::tempdir().unwrap();
        let tool = scratch.path().join("tool");
        for (version, offered) in [
            ("2.1.298", false),
            ("2.1.299-beta.1", false),
            ("2.1.299", true),
        ] {
            std::fs::write(
                &tool,
                format!("#!/bin/sh\necho '{version} (Claude Code)'\n"),
            )
            .unwrap();
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(new_enough(&tool, VERSION_WAIT).await, offered, "{version}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_status_check_gives_up_soon_on_a_hung_tool() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = tempfile::tempdir().unwrap();
        let tool = scratch.path().join("tool");
        std::fs::write(&tool, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let started = std::time::Instant::now();
        assert!(!new_enough(&tool, STATUS_VERSION_WAIT).await);
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_tool_that_never_reads_its_prompt_is_stopped_in_time() {
        let scratch = tempfile::tempdir().unwrap();
        let tool = fake_tool(scratch.path(), "exec sleep 30");
        let long = "a long prompt line\n".repeat(200_000);
        let started = std::time::Instant::now();
        let result = run_agent_within(
            &claude(&tool),
            &request(&long),
            Duration::from_secs(2),
            &|| true,
        )
        .await;
        assert!(matches!(result, Err(LlmError::Timeout)), "{result:?}");
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "{:?}",
            started.elapsed()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_tool_that_answers_before_reading_its_prompt_still_answers() {
        let scratch = tempfile::tempdir().unwrap();
        let tool = fake_tool(
            scratch.path(),
            "head -c 300000 /dev/zero | tr '\\0' a\ncat > /dev/null",
        );
        let long = "a long prompt line\n".repeat(20_000);
        // A stuck write would hang here for good: fail instead.
        let answer = tokio::time::timeout(
            Duration::from_secs(40),
            run_agent_within(
                &claude(&tool),
                &request(&long),
                Duration::from_secs(20),
                &|| true,
            ),
        )
        .await
        .expect("the prompt and the answer did not both go through")
        .unwrap();
        assert_eq!(answer.len(), 300_000);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_timeout_stops_what_the_tool_started() {
        let scratch = tempfile::tempdir().unwrap();
        let pid_file = scratch.path().join("pid");
        let tool = fake_tool(
            scratch.path(),
            &format!("sleep 30 &\necho $! > '{}'\nsleep 30", pid_file.display()),
        );
        let result = run_agent_within(
            &claude(&tool),
            &request("hi"),
            Duration::from_secs(2),
            &|| true,
        )
        .await;
        assert!(matches!(result, Err(LlmError::Timeout)), "{result:?}");
        let pid: libc::pid_t = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let started = std::time::Instant::now();
        // SAFETY: a zero signal only asks whether the process is there.
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "{pid} still runs"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[cfg(unix)]
    async fn gone_within(pid_file: &std::path::Path, limit: Duration) -> bool {
        let pid: libc::pid_t = std::fs::read_to_string(pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let started = std::time::Instant::now();
        // SAFETY: a zero signal only asks whether the process is there.
        while unsafe { libc::kill(pid, 0) } == 0 {
            if started.elapsed() > limit {
                // SAFETY: the test's own stray `sleep`, stopped before it
                // outlives the test.
                unsafe { libc::kill(pid, libc::SIGKILL) };
                return false;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        true
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn what_an_ended_tool_left_is_stopped_at_the_timeout() {
        let scratch = tempfile::tempdir().unwrap();
        let pid_file = scratch.path().join("pid");
        // The tool ends at once; what it left holds the answer pipe open.
        let tool = fake_tool(
            scratch.path(),
            &format!(
                "cat > /dev/null\nsleep 30 &\necho $! > '{}'\nexit 0",
                pid_file.display()
            ),
        );
        let result = run_agent_within(
            &claude(&tool),
            &request("hi"),
            Duration::from_secs(2),
            &|| true,
        )
        .await;
        assert!(matches!(result, Err(LlmError::Timeout)), "{result:?}");
        assert!(gone_within(&pid_file, Duration::from_secs(5)).await);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_version_check_that_hangs_is_stopped_with_what_it_started() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = tempfile::tempdir().unwrap();
        let pid_file = scratch.path().join("pid");
        let tool = scratch.path().join("tool");
        std::fs::write(
            &tool,
            format!(
                "#!/bin/sh\nsleep 30 &\necho $! > '{}'\nsleep 30\n",
                pid_file.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            claude_version_within(&tool, Duration::from_secs(2)).await,
            None
        );
        assert!(
            gone_within(&pid_file, Duration::from_secs(5)).await,
            "still runs"
        );
    }
}
