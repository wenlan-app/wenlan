// SPDX-License-Identifier: Apache-2.0
//! The person's own AI tool (Claude Code or Codex) as a model Wenlan can ask,
//! for work Wenlan's own models do poorly. It runs non-interactively, with no
//! tools, outside any project, keeps no conversation of its own, and spends
//! that tool's own quota.

use std::path::PathBuf;
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::AsyncWriteExt;

use crate::llm_provider::{LlmBackend, LlmError, LlmProvider, LlmRequest};
use wenlan_types::repo_wiki::RepoWikiAgent;

/// Longest one answer may take before the tool is stopped.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// The first Claude Code that keeps `@path` in the prompt as plain text when
/// `CLAUDE_CODE_DISABLE_FILE_MENTIONS` is set; an older one is not asked.
const CLAUDE_PLAIN_MENTIONS_SINCE: Version = (2, 1, 299);

/// Major, minor and patch.
type Version = (u32, u32, u32);

/// Claude Code (`claude -p`, its small model) or Codex (`codex exec`).
pub struct AgentCliProvider {
    agent: RepoWikiAgent,
    program: PathBuf,
    /// The other tool, when both are installed: asked once when the first
    /// fails (for example a signed-out Claude Code), so one expired sign-in
    /// does not end the night's work.
    fallback: Option<(RepoWikiAgent, PathBuf)>,
}

impl AgentCliProvider {
    /// The first of Claude Code and Codex installed on this computer, with
    /// the other as its fallback.
    pub fn find() -> Option<Self> {
        let mut found = [RepoWikiAgent::Claude, RepoWikiAgent::Codex]
            .into_iter()
            .filter_map(|agent| {
                crate::repo_wiki::find_agent(agent).map(|program| (agent, program))
            });
        let (agent, program) = found.next()?;
        Some(Self {
            agent,
            program,
            fallback: found.next(),
        })
    }

    /// The program's arguments; the prompt goes on standard input.
    fn args(agent: RepoWikiAgent, answer_file: &std::path::Path) -> Vec<String> {
        match agent {
            // The read-only sandbox keeps Codex from changing anything.
            RepoWikiAgent::Codex => vec![
                "exec".into(),
                "--skip-git-repo-check".into(),
                "--sandbox".into(),
                "read-only".into(),
                // Not the person's own Codex setup (its MCP servers, hooks and
                // plugins); their sign-in still works. Nothing is kept in
                // their Codex history.
                "--ignore-user-config".into(),
                "--ephemeral".into(),
                // No commands, connectors or pictures: the model only answers
                // from the prompt.
                "--disable".into(),
                "shell_tool".into(),
                "--disable".into(),
                "unified_exec".into(),
                "--disable".into(),
                "apps".into(),
                "--disable".into(),
                "view_image".into(),
                "--output-last-message".into(),
                answer_file.to_string_lossy().into_owned(),
                "-".into(),
            ],
            _ => vec![
                "-p".into(),
                "--model".into(),
                "haiku".into(),
                "--no-session-persistence".into(),
                // No tools, no MCP servers, no settings (and so no hooks):
                // the model only answers from the prompt.
                "--tools".into(),
                String::new(),
                "--strict-mcp-config".into(),
                "--setting-sources".into(),
                String::new(),
                // With mentions off (see `run_agent`), a second stop: no file
                // on this computer is opened for the prompt.
                "--disallowedTools".into(),
                "Read(//**)".into(),
                "--output-format".into(),
                "text".into(),
            ],
        }
    }
}

#[async_trait]
impl LlmProvider for AgentCliProvider {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        match run_agent(self.agent, &self.program, &request).await {
            Err(LlmError::InferenceFailed(first)) => match &self.fallback {
                Some((agent, program)) => run_agent(*agent, program, &request)
                    .await
                    .map_err(|second| LlmError::InferenceFailed(format!("{first}; then {second}"))),
                None => Err(LlmError::InferenceFailed(first)),
            },
            other => other,
        }
    }

    fn is_available(&self) -> bool {
        self.program.is_file()
    }

    fn name(&self) -> &str {
        match self.agent {
            RepoWikiAgent::Codex => "codex",
            _ => "claude-code",
        }
    }

    fn backend(&self) -> LlmBackend {
        LlmBackend::Api
    }
}

/// One answer from one tool.
async fn run_agent(
    agent: RepoWikiAgent,
    program: &std::path::Path,
    request: &LlmRequest,
) -> Result<String, LlmError> {
    run_agent_within(agent, program, request, ANSWER_TIMEOUT).await
}

/// [`run_agent`], stopped after `timeout`. The tool runs in a new empty
/// folder, removed when the answer is in.
async fn run_agent_within(
    agent: RepoWikiAgent,
    program: &std::path::Path,
    request: &LlmRequest,
    timeout: Duration,
) -> Result<String, LlmError> {
    let dir = tempfile::tempdir()
        .map_err(|e| LlmError::InferenceFailed(format!("agent temp dir: {e}")))?;
    let answer_file = dir.path().join("answer.txt");
    let prompt = match &request.system_prompt {
        Some(system) => format!("{system}\n\n{}", request.user_prompt),
        None => request.user_prompt.clone(),
    };
    // Codex reads `$name` and `@path` anywhere in the prompt as commands:
    // every `$` and `@` goes as a look-alike and comes back in the answer.
    let (prompt, swaps) = match agent {
        RepoWikiAgent::Codex => mask_signs(&prompt).ok_or_else(|| {
            LlmError::InferenceFailed("codex: the prompt holds every look-alike for a sign".into())
        })?,
        _ => (prompt, Vec::new()),
    };
    if agent == RepoWikiAgent::Claude {
        match claude_version(program).await {
            Some(version) if version >= CLAUDE_PLAIN_MENTIONS_SINCE => {}
            Some((major, minor, patch)) => {
                return Err(LlmError::InferenceFailed(format!(
                    "Claude Code {major}.{minor}.{patch} is older than 2.1.299, the first that \
                     keeps mentions in the prompt as plain text: update it"
                )))
            }
            None => {
                return Err(LlmError::InferenceFailed(
                    "Claude Code did not say its version".into(),
                ))
            }
        }
    }
    let mut command = tokio::process::Command::new(program);
    command
        .args(AgentCliProvider::args(agent, &answer_file))
        .current_dir(dir.path())
        .env("WENLAN_NO_AUTOSTART", "1")
        // Claude Code reads `@path` in the prompt as a file to attach: the
        // prompt's mentions stay plain text.
        .env("CLAUDE_CODE_DISABLE_FILE_MENTIONS", "1");
    let output = match run_in_group(&mut command, prompt.as_bytes(), timeout).await {
        Ok(Some(output)) => output,
        Ok(None) => return Err(LlmError::Timeout),
        Err(step) => return Err(LlmError::InferenceFailed(format!("{:?} {step}", agent))),
    };
    if !output.status.success() {
        return Err(LlmError::InferenceFailed(format!(
            "{:?} exited {}: {}",
            agent,
            output.status,
            failure_text(&output.stderr, &output.stdout)
        )));
    }
    let answer = match agent {
        RepoWikiAgent::Codex => std::fs::read_to_string(&answer_file)
            .map_err(|e| LlmError::InferenceFailed(format!("codex answer: {e}")))?,
        _ => String::from_utf8_lossy(&output.stdout).into_owned(),
    };
    Ok(unmask_signs(answer, &swaps).trim().to_string())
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
        match child.try_wait() {
            // Already ended and reaped: its id may belong to someone else now.
            Ok(Some(_)) => {}
            _ => {
                stop_group(group);
                let _ = child.start_kill();
                let _ = child.wait().await;
            }
        }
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
    claude_version_within(program, Duration::from_secs(30)).await
}

/// [`claude_version`], given up after `timeout`.
async fn claude_version_within(program: &std::path::Path, timeout: Duration) -> Option<Version> {
    let mut command = tokio::process::Command::new(program);
    command
        .arg("--version")
        .current_dir(std::env::temp_dir())
        .env("WENLAN_NO_AUTOSTART", "1");
    let output = run_in_group(&mut command, b"", timeout).await.ok()??;
    output.status.success().then_some(())?;
    parse_version(&String::from_utf8_lossy(&output.stdout))
}

/// `2.1.332` from `2.1.332 (Claude Code)` or `v2.1.300-beta.1`.
fn parse_version(text: &str) -> Option<Version> {
    static LINE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^\s*v?(\d+)\.(\d+)\.(\d+)(-[0-9A-Za-z.]+)?(\s|$)").expect("version")
    });
    let found = LINE.captures(text)?;
    let number = |at: usize| found.get(at)?.as_str().parse::<u32>().ok();
    Some((number(1)?, number(2)?, number(3)?))
}

/// Signs Codex reads as commands anywhere in a prompt (`$skill`, `@path`),
/// each with look-alikes to send in its place.
const CODEX_SIGNS: [(char, [char; 2]); 2] = [
    ('$', ['\u{FF04}', '\u{FE69}']),
    ('@', ['\u{FF20}', '\u{FE6B}']),
];

/// `text` with every sign swapped for its first look-alike the text does
/// not hold already, and the swaps made; `None` when the text holds a sign
/// and every look-alike for it.
fn mask_signs(text: &str) -> Option<(String, Vec<(char, char)>)> {
    let mut text = text.to_owned();
    let mut swaps = Vec::new();
    for (sign, stand_ins) in CODEX_SIGNS {
        if !text.contains(sign) {
            continue;
        }
        let stand_in = stand_ins.into_iter().find(|c| !text.contains(*c))?;
        text = text.replace(sign, &stand_in.to_string());
        swaps.push((sign, stand_in));
    }
    Some((text, swaps))
}

/// `answer` with the swaps of [`mask_signs`] undone; nothing else changes.
fn unmask_signs(answer: String, swaps: &[(char, char)]) -> String {
    swaps.iter().fold(answer, |answer, (sign, stand_in)| {
        answer.replace(*stand_in, &sign.to_string())
    })
}

/// Stop every process in the tool's group (on Windows only the tool itself
/// is stopped).
fn stop_group(group: Option<u32>) {
    #[cfg(unix)]
    if let Some(group) = group.and_then(|group| libc::pid_t::try_from(group).ok()) {
        // SAFETY: killpg only sends a signal; the group is the tool's own,
        // made at spawn, and the tool is not yet reaped, so its id is not
        // reused.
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
    fn every_dollar_and_at_sign_goes_as_a_look_alike_and_comes_back_unchanged() {
        let cases = [
            "write to a@b.com, see @/tmp/x and @../y",
            "@Override and @dataclass",
            "npm i @types/node, ask @amy",
            "cd $HOME then use $skill and $_x",
            "it costs $5, $123, $-x, $:x, or $ 6, or US$",
            "a link [$5](path/SKILL.md)",
            "a family \u{1F469}\u{200D}\u{1F4BB} and a joiner \u{2060}$x@y",
            "line one\n$eli5 at the start\n",
        ];
        for text in cases {
            let (masked, swaps) = mask_signs(text).unwrap();
            assert!(!masked.contains(['$', '@']), "{masked}");
            assert_eq!(unmask_signs(masked, &swaps).as_bytes(), text.as_bytes());
        }
        assert_eq!(
            mask_signs("plain words").unwrap(),
            ("plain words".into(), vec![])
        );
    }

    #[test]
    fn a_look_alike_the_text_already_holds_is_kept_as_it_was() {
        let text = "wide \u{FF04} and \u{FF20}, then $skill @x";
        let (masked, swaps) = mask_signs(text).unwrap();
        assert_eq!(
            masked,
            "wide \u{FF04} and \u{FF20}, then \u{FE69}skill \u{FE6B}x"
        );
        assert_eq!(unmask_signs(masked, &swaps), text);
        assert_eq!(mask_signs("\u{FF04}\u{FE69}$a"), None);
        assert_eq!(mask_signs("\u{FF20}\u{FE6B}@a"), None);
    }

    #[test]
    fn each_tool_is_asked_without_the_person_setup() {
        let file = std::path::Path::new("answer.txt");
        let claude = AgentCliProvider::args(RepoWikiAgent::Claude, file);
        let at = claude
            .iter()
            .position(|a| a == "--disallowedTools")
            .unwrap();
        assert_eq!(claude[at + 1], "Read(//**)");
        let codex = AgentCliProvider::args(RepoWikiAgent::Codex, file);
        assert!(codex.iter().any(|a| a == "--ignore-user-config"));
        assert!(codex.iter().any(|a| a == "--ephemeral"));
        let off: Vec<&str> = codex
            .windows(2)
            .filter(|w| w[0] == "--disable")
            .map(|w| w[1].as_str())
            .collect();
        assert_eq!(off, ["shell_tool", "unified_exec", "apps", "view_image"]);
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

    /// A stand-in tool: writes what it was given beside `report`, then
    /// answers with its prompt (Codex in its answer file).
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
                "out=''\nwhile [ $# -gt 0 ]; do [ \"$1\" = --output-last-message ] && out=\"$2\"; shift; done\n\
                 r='{}'\ncat > \"$r.stdin\"\npwd > \"$r.pwd\"\nls -A > \"$r.ls\"\n\
                 printf %s \"$CLAUDE_CODE_DISABLE_FILE_MENTIONS\" > \"$r.env\"\n\
                 if [ -n \"$out\" ]; then cp \"$r.stdin\" \"$out\"; else cat \"$r.stdin\"; fi",
                report.display()
            ),
        );
        let user = "see @/tmp/x, a@b.com, $HOME and $5 \u{1F469}\u{200D}\u{1F4BB}";
        let read =
            |end: &str| std::fs::read_to_string(format!("{}.{end}", report.display())).unwrap();
        for agent in [RepoWikiAgent::Claude, RepoWikiAgent::Codex] {
            let answer = run_agent_within(agent, &tool, &request(user), Duration::from_secs(20))
                .await
                .unwrap();
            assert_eq!(answer, format!("Answer.\n\n{user}"), "{agent:?}");
            assert_eq!(read("ls"), "", "{agent:?}: the folder starts empty");
            assert_eq!(read("env"), "1");
            let folder = read("pwd");
            assert!(
                !std::path::Path::new(folder.trim()).exists(),
                "{agent:?}: {folder}"
            );
            let given = read("stdin");
            assert_eq!(
                given.contains("$HOME"),
                agent == RepoWikiAgent::Claude,
                "{given}"
            );
            assert_eq!(
                given.contains("$5") && given.contains('@'),
                agent == RepoWikiAgent::Claude,
                "{given}"
            );
        }
    }

    #[test]
    fn versions_are_read_from_the_version_line() {
        assert_eq!(parse_version("2.1.332 (Claude Code)\n"), Some((2, 1, 332)));
        assert_eq!(parse_version("2.1.299"), Some((2, 1, 299)));
        assert_eq!(parse_version("2.1.300-beta.1"), Some((2, 1, 300)));
        assert_eq!(parse_version("  v2.1.300-beta.1\n"), Some((2, 1, 300)));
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
        assert!(parse_version("2.10.0").unwrap() > CLAUDE_PLAIN_MENTIONS_SINCE);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_older_claude_code_is_not_asked() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = tempfile::tempdir().unwrap();
        let asked = scratch.path().join("asked");
        let tool = scratch.path().join("tool");
        std::fs::write(
            &tool,
            format!(
                "#!/bin/sh\n[ \"$1\" = --version ] && {{ echo '2.1.298 (Claude Code)'; exit 0; }}\n\
                 cat > '{}'\necho answer\n",
                asked.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let result = run_agent_within(
            RepoWikiAgent::Claude,
            &tool,
            &request("hi"),
            Duration::from_secs(20),
        )
        .await;
        let Err(LlmError::InferenceFailed(text)) = result else {
            panic!("{result:?}");
        };
        assert!(text.contains("2.1.298"), "{text}");
        assert!(!asked.exists(), "the prompt was sent");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_tool_that_never_reads_its_prompt_is_stopped_in_time() {
        let scratch = tempfile::tempdir().unwrap();
        let tool = fake_tool(scratch.path(), "exec sleep 30");
        let long = "a long prompt line\n".repeat(200_000);
        let started = std::time::Instant::now();
        for agent in [RepoWikiAgent::Claude, RepoWikiAgent::Codex] {
            let result =
                run_agent_within(agent, &tool, &request(&long), Duration::from_secs(2)).await;
            assert!(
                matches!(result, Err(LlmError::Timeout)),
                "{agent:?}: {result:?}"
            );
        }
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
                RepoWikiAgent::Claude,
                &tool,
                &request(&long),
                Duration::from_secs(20),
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
            RepoWikiAgent::Claude,
            &tool,
            &request("hi"),
            Duration::from_secs(2),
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
    #[tokio::test]
    async fn a_look_alike_in_an_answer_is_kept_when_nothing_was_masked() {
        let scratch = tempfile::tempdir().unwrap();
        let tool = fake_tool(
            scratch.path(),
            "while [ $# -gt 0 ]; do [ \"$1\" = --output-last-message ] && out=\"$2\"; shift; done\n\
             cat > /dev/null\nprintf 'it costs \\357\\274\\2045 at \\357\\274\\240noon' > \"$out\"",
        );
        let answer = run_agent_within(
            RepoWikiAgent::Codex,
            &tool,
            &request("no signs here"),
            Duration::from_secs(20),
        )
        .await
        .unwrap();
        assert_eq!(answer, "it costs \u{FF04}5 at \u{FF20}noon");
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
    async fn a_group_whose_tool_already_ended_is_left_alone() {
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
            RepoWikiAgent::Claude,
            &tool,
            &request("hi"),
            Duration::from_secs(2),
        )
        .await;
        assert!(matches!(result, Err(LlmError::Timeout)), "{result:?}");
        assert!(
            !gone_within(&pid_file, Duration::from_secs(1)).await,
            "a group was stopped after its tool had ended"
        );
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
