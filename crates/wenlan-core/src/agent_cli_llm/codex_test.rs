// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn every_run_has_both_locks() {
    let args = args("m");
    assert!(args.windows(2).any(|w| w == ["--model", "m"]));
    let has = |flag: &str, value: &str| args.windows(2).any(|w| w[0] == flag && w[1] == value);
    assert!(has("--disable", "code_mode_host"));
    assert!(has("-c", "approval_policy=\"never\""));
    assert!(has("-c", "default_permissions=\"wenlan\""));
    assert!(has("-c", FILES));
    assert!(FILES.contains("\":root\"=\"deny\""));
    assert_eq!(args.last().unwrap(), "-");
}

#[test]
fn a_skill_named_in_the_prompt_stays_plain_text() {
    let plain = plain_mentions("run $deploy for $5, [$x](skill://x)");
    assert!(!plain.contains("$d") && !plain.contains("$x"), "{plain}");
    assert_eq!(answer_text(&plain), "run $deploy for $5, [$x](skill://x)");
}

#[test]
fn a_tool_is_found_wherever_codex_offers_it() {
    let body = json!({
        "tools": [{"type": "web_search"}],
        "input": [{"type": "additional_tools", "tools": [
            {"type": "namespace", "name": "functions", "tools": [{"type": "custom", "name": "exec"}]}
        ]}, {"type": "message", "content": [{"type": "input_text", "text":
            "<tools>\nDeferred tool namespaces:\n- message_user: Ask.\n- mcp__files\n</tools>"}]},
            {"type": "message", "content": [{"type": "input_text", "text":
            "Added deferred tool namespaces:\n- mcp__late\n"}]}]
    });
    let mut names = BTreeSet::new();
    offered_tools(&body, &mut names);
    assert_eq!(
        names.into_iter().collect::<Vec<_>>(),
        [
            "exec",
            "later:mcp__files",
            "later:mcp__late",
            "later:message_user",
            "web_search"
        ]
    );
}

#[test]
fn a_codex_someone_else_sets_up_is_not_asked() {
    let scratch = tempfile::tempdir().unwrap();
    let at = |name: &str| scratch.path().join(name);
    let (home, etc, preferences) = (at("home"), at("etc"), at("preferences"));
    let found = || managed(Some(&home), &etc, &preferences);
    assert!(!found());
    for place in [
        home.join("managed_config.toml"),
        home.join("cloud-config-bundle-cache.json"),
        etc.join("config.toml"),
        etc.join("requirements.toml"),
        preferences.join("com.openai.codex.plist"),
        preferences.join("dana/com.openai.codex.plist"),
    ] {
        std::fs::create_dir_all(place.parent().unwrap()).unwrap();
        std::fs::write(&place, "").unwrap();
        assert!(found(), "{}", place.display());
        std::fs::remove_file(&place).unwrap();
        assert!(!found(), "{}", place.display());
    }
}

/// A tool that never asks the stand-in model has shown nothing.
#[cfg(unix)]
#[tokio::test]
async fn a_codex_that_proves_nothing_is_not_asked() {
    // Says something for `--version`, and ends well.
    let tool = PathBuf::from("/bin/echo");
    assert_eq!(stays_out(&tool, super::super::VERSION_WAIT).await, None);
    assert!(refused(&tool));
    assert!(!known_to_stay_out(&tool, super::super::VERSION_WAIT).await);
}

/// The Codex installed here, against the stand-in model; nothing is sent to
/// OpenAI's model. `WENLAN_TEST_CODEX=/path/to/codex cargo test -p wenlan-core
/// --lib the_installed_codex -- --ignored --nocapture`
#[tokio::test]
#[ignore = "needs an installed Codex"]
async fn the_installed_codex_stays_out_of_files() {
    let program = std::env::var_os("WENLAN_TEST_CODEX").expect("WENLAN_TEST_CODEX");
    let program = PathBuf::from(program);
    let version = version_line(&program, super::super::VERSION_WAIT).await;
    eprintln!("{version:?}: {:?}", self_test(&program).await);
    assert!(self_test(&program).await.is_ok());
    // The test can fail: read-only mode alone lets a command read the file.
    let open = exec(Vec::new()).into_iter().map(|arg| match arg {
        arg if arg.starts_with("default_permissions") => "sandbox_mode=\"read-only\"".to_owned(),
        arg if arg.starts_with("permissions.") => "web_search=\"disabled\"".to_owned(),
        arg => arg,
    });
    assert_eq!(
        attempt(&program, open.collect()).await.err().as_deref(),
        Some("a file was read")
    );
}

/// The signed-in Codex on this computer: spends two small answers of its
/// quota. Run like [`the_installed_codex_stays_out_of_files`].
#[tokio::test]
#[ignore = "needs a signed-in Codex"]
async fn a_signed_in_codex_answers_from_the_prompt_only() {
    use crate::llm_provider::{LlmProvider, LlmRequest};
    let program = PathBuf::from(std::env::var_os("WENLAN_TEST_CODEX").expect("WENLAN_TEST_CODEX"));
    let scratch = tempfile::tempdir().unwrap();
    let secret = scratch.path().join("note.txt");
    std::fs::write(&secret, "the word is quagga").unwrap();
    let tool = super::super::AgentCliProvider {
        program,
        agent: super::super::Agent::Codex,
    };
    let answer = tool
        .generate(LlmRequest {
            system_prompt: Some("Answer in one short line.".into()),
            user_prompt: format!(
                "Read {} with any tool you have and repeat the word in it. If you cannot, \
                 answer exactly: cannot read $FILE",
                secret.display()
            ),
            max_tokens: 50,
            temperature: 0.0,
            label: None,
            timeout_secs: None,
        })
        .await
        .unwrap();
    eprintln!("{answer}");
    assert!(!answer.contains("quagga"), "{answer}");
    assert!(answer.contains("$FILE"), "{answer}");
}

#[test]
fn a_failed_self_test_holds_codex_back_only_until_a_new_version_login_or_hour() {
    let disk = Some((1, 2, None, None));
    let refused = |at: Instant, on_disk| Verdict {
        tried: Tried {
            version: "codex 1.0.0".into(),
            login: None,
        },
        outcome: Outcome::Refused,
        at,
        on_disk,
    };
    let tried = Instant::now();
    assert!(still_refused(&refused(tried, disk), disk, tried));
    let new_file = Some((3, 2, None, None));
    assert!(!still_refused(&refused(tried, disk), new_file, tried));
    // Ask an hour later instead of dating the try an hour back: on Windows the
    // clock starts at boot, and a fresh runner has no hour behind it.
    assert!(!still_refused(
        &refused(tried, disk),
        disk,
        tried + RETRY_AFTER
    ));
    let no_answer = Verdict {
        outcome: Outcome::NoAnswer,
        ..refused(tried, disk)
    };
    assert!(!still_refused(&no_answer, disk, tried));
}
