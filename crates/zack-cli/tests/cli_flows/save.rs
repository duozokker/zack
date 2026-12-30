use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

const SESSION: &str = "11111111-2222-3333-4444-555555555555";
const CLAUDE: &str = ".claude/projects/demo/11111111-2222-3333-4444-555555555555.jsonl";
const CODEX: &str = ".codex/sessions/2026/01/02/rollout-2026-01-02T10-00-00-11111111-2222-3333-4444-555555555555.jsonl";

fn save(bench: &Bench) -> tokio::process::Command {
    let mut command = bench.command(&["save", "--from-command"]);
    command
        .env("CLAUDE_CODE_SESSION_ID", SESSION)
        .env_remove("XDG_STATE_HOME");
    command
}
fn speech(id: u8, text: &str) -> Value {
    json!({"type":"user","uuid":id.to_string(),"timestamp":format!("2026-01-01T01:00:{id:02}Z"),"message":{"content":text}})
}
fn log(rows: &[Value]) -> String {
    rows.iter().map(|v| format!("{v}\r\n")).collect()
}
fn receipt(call: &Call) -> Answer {
    let input: zack_proto::SavedAddInput = serde_json::from_slice(&call.body).unwrap();
    let id = Id::from_u128(input.part.into());
    ok(json!({"id":id,"rev":"1","url":format!("/wiki/saved/{id}")}))
}
fn link(mock: &Mock, n: u128) -> String {
    format!("{}/wiki/saved/{}", mock.origin, Id::from_u128(n))
}
fn checkpoint(bench: &Bench) -> Value {
    let state = tree(&bench.store.dir(PROFILE).unwrap());
    let bytes = state
        .iter()
        .find(|(p, _)| p.to_string_lossy().starts_with("save-") && p.extension().unwrap() == "json")
        .unwrap()
        .1;
    serde_json::from_slice(bytes).unwrap()
}

#[tokio::test]
async fn claude_only_sends_speech_once_and_reads_the_note_without_a_shell() {
    let bench = Bench::new();
    let mock = bench.mock(receipt).await;
    bench.sign_in(&mock.origin, 900);
    let note = "ASAP: $HOME $(false) ' \" | ;\nsecond line";
    let call = json!({"type":"tool_use","input":{"command":"zack save --from-command"}});
    let mut rows = vec![
        json!({"type":"user","uuid":"1","cwd":r"D:\Work\demo","message":{"content":"Plan <system-reminder>hidden</system-reminder>"}}),
        speech(1, "hidden duplicate"),
        json!({"type":"assistant","message":{"content":[{"type":"thinking","text":"hidden"},{"type":"text","text":"Check"},{"type":"tool_use","input":"hidden"}]}}),
        json!({"type":"user","message":{"content":[{"type":"tool_result","content":"hidden"},{"type":"image","text":"hidden"}]}}),
        json!({"type":"user","isCompactSummary":true,"message":{"content":"hidden"}}),
        json!({"type":"user","isSidechain":true,"message":{"content":"hidden"}}),
        json!({"type":"attachment","attachment":{"type":"queued_command","commandMode":"prompt","prompt":"while waiting"}}),
        json!({"type":"user","toolUseResult":{"answers":{"Which?":"Blue"}},"message":{"content":"hidden tool answer"}}),
        json!({"type":"assistant","message":{"content":[{"type":"text","text":"Done, password: /a,b;42"},{"type":"text","text":"Also done.\u{0}SURROGATE"}]}}),
        speech(
            9,
            &format!(
                "<command-name>/mcp__my-server__save</command-name>\n<command-args>{note}</command-args>"
            ),
        ),
        json!({"type":"assistant","uuid":"10","message":{"content":[{"type":"text","text":"Saving."},call]}}),
    ];
    bench
        .home
        .write(CLAUDE, &log(&rows).replace("SURROGATE", r"\ud800"));
    let (a, b) = tokio::join!(async { save(&bench).output().await.unwrap() }, async {
        save(&bench).output().await.unwrap()
    });
    let output = out(&a) + &out(&b);
    assert!(
        output.contains(&format!("Saved, urgent: {}\n", link(&mock, 1))),
        "{output} {} {}",
        err(&a),
        err(&b)
    );
    assert!(output.contains(&format!(
        "Saved already, nothing new since: {}\n",
        link(&mock, 1)
    )));
    let calls = mock.op("saved.add");
    assert_eq!(calls.len(), 1);
    let input = calls[0].json();
    assert_eq!(input["note"], note);
    assert_eq!(input["folder"], "demo");
    assert_eq!(input["urgent"], true);
    assert_eq!(input["title"], "Plan");
    let text = input["text"].as_str().unwrap();
    for keep in ["Check", "while waiting", "Also done.�", "[secret removed]"] {
        assert!(text.contains(keep), "{text}");
    }
    for omit in [
        "hidden", "Which?", "Blue", "<command", "/save", "/a,b;42", "Saving.",
    ] {
        assert!(!text.contains(omit), "{text}");
    }
    let state = checkpoint(&bench);
    assert_eq!(state["cursor"]["last_id"], "10");
    assert!(!state.to_string().contains("Plan"));
    rows.push(json!({"type":"assistant","message":{"content":format!("**Saved, urgent:** {}\n\nMore work",link(&mock,1))}}));
    rows.push(speech(12, "/save"));
    bench.home.write(CLAUDE, &log(&rows));
    assert_eq!(
        out(&save(&bench).output().await.unwrap()),
        format!("Saved: {}\n", link(&mock, 2))
    );
    let second = mock.op("saved.add")[1].json();
    let text = second["text"].as_str().unwrap();
    assert!(text.contains("More work") && !text.contains("Which?") && !text.contains("Saved"));
    assert_eq!(second["part"], 2);
    assert!(second.get("note").is_none());
}

#[tokio::test]
async fn codex_uses_full_session_and_counts_every_line() {
    let bench = Bench::new();
    let mock = bench.mock(receipt).await;
    bench.sign_in(&mock.origin, 900);
    let item = |role: &str, text: &str| json!({"type":"response_item","payload":{"type":"message","role":role,"content":[{"type":"input_text","text":text}]}});
    let mut rows = vec![
        json!({"type":"session_meta","payload":{"cwd":r"C:\Workspace\Codex demo"}}),
        item("developer", "hidden"),
        item("user", "# AGENTS.md instructions\nhidden"),
        item("user", "Question"),
        item("assistant", "Reply"),
        item("user", "[$save](/skills/save/SKILL.md) срочно keep this"),
        json!({"type":"response_item","payload":{"type":"function_call","arguments":"zack save --from-command"}}),
        json!({"type":"response_item","payload":{"type":"function_call_output","output":"NOT SAVED: hidden"}}),
        item("assistant", "NOT SAVED: hidden"),
        item("assistant", "More"),
    ];
    bench.home.write(CODEX, &log(&rows));
    let mut nested = save(&bench);
    nested.env("CODEX_THREAD_ID", SESSION);
    assert!(err(&nested.output().await.unwrap()).contains("NOT SAVED: Both session IDs"));
    assert!(err(&save(&bench).output().await.unwrap()).contains("No readable log"));
    assert!(mock.op("saved.add").is_empty());
    let result = nested
        .args(["--session", "555555555555"])
        .output()
        .await
        .unwrap();
    assert!(result.status.success(), "{}", err(&result));
    let input = mock.op("saved.add")[0].json();
    assert_eq!(input["app"], "Codex");
    assert_eq!(input["session"], SESSION);
    assert_eq!(input["note"], "срочно keep this");
    assert_eq!(input["urgent"], true);
    assert_eq!(input["folder"], "Codex demo");
    assert!(input["text"].as_str().unwrap().contains("Reply"));
    assert!(!input.to_string().contains("hidden"));
    assert_eq!(checkpoint(&bench)["cursor"]["last_id"], "line-9");
    let mut codex = save(&bench);
    codex
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env("CODEX_THREAD_ID", SESSION);
    assert!(out(&codex.output().await.unwrap()).starts_with("Saved already"));
    rows.push(item("user", "Follow up"));
    bench.home.write(CODEX, &log(&rows));
    assert!(codex.output().await.unwrap().status.success());
    let next = mock.op("saved.add")[1].json();
    assert!(next.to_string().contains("Follow up") && !next.to_string().contains("Reply"));
    bench.home.write(CLAUDE, &log(&[speech(1, "Other client")]));
    assert!(
        err(&save(&bench)
            .args(["--session", SESSION])
            .output()
            .await
            .unwrap())
        .contains("Multiple matching")
    );
    assert_eq!(mock.op("saved.add").len(), 2);
}

#[tokio::test]
async fn retries_the_unconfirmed_part_before_sending_later_speech() {
    let bench = Bench::new();
    let count = AtomicUsize::new(0);
    let mock = bench
        .mock(move |call| match count.fetch_add(1, Ordering::SeqCst) {
            0 => Answer::Hangup,
            1 => ok(json!({"id":"bad"})),
            _ => receipt(call),
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let mut rows = vec![speech(1, "Before"), speech(2, "/save")];
    bench.home.write(CLAUDE, &log(&rows));
    assert!(err(&save(&bench).output().await.unwrap()).starts_with("NOT SAVED:"));
    assert!(checkpoint(&bench)["cursor"].is_null());
    rows.push(speech(3, "After"));
    bench.home.write(CLAUDE, &log(&rows));
    let result = save(&bench).output().await.unwrap();
    assert_eq!(
        out(&result),
        format!("Saved: {}\n", link(&mock, 2)),
        "{}",
        err(&result)
    );
    let calls = mock.op("saved.add");
    assert_eq!(calls.len(), 4);
    for call in &calls[1..3] {
        assert_eq!(call.body, calls[0].body);
        assert_eq!(
            call.headers["idempotency-key"],
            calls[0].headers["idempotency-key"]
        );
    }
    let text = calls[3].json()["text"].as_str().unwrap().to_owned();
    assert!(text.contains("After") && !text.contains("\nBefore\n"));
    assert_eq!(checkpoint(&bench)["cursor"]["last_id"], "3");
}

#[tokio::test]
async fn strips_context_and_scrubs_metadata_and_environment_before_sending() {
    let bench = Bench::new();
    let mock = bench.mock(receipt).await;
    bench.sign_in(&mock.origin, 900);
    let rows = [
        speech(
            1,
            "<system-reminder>hidden</system-reminder>My own question",
        ),
        speech(2, "/save important detail"),
        speech(3, "My own reply"),
        json!({"type":"custom-title","customTitle":"token: 1234abcd5678"}),
        json!({"type":"user","cwd":format!("demo/{CANARY}"),"message":{"content":"<skill>hidden"}}),
        speech(
            4,
            "Zack chat save request.\nhidden\n/save-asap password: $a|b;42",
        ),
    ];
    bench.home.write(CLAUDE, &log(&rows));
    let output = save(&bench).arg("--urgent").output().await.unwrap();
    assert!(
        out(&output).starts_with("Saved, urgent: "),
        "{}",
        err(&output)
    );
    let input = mock.op("saved.add")[0].json();
    assert_eq!(input["folder"], "[secret removed]");
    assert_eq!(input["note"], "password: [secret removed]");
    for omit in ["hidden", "1234abcd5678", CANARY, "$a|b;42"] {
        assert!(!input.to_string().contains(omit));
    }
    for keep in ["My own question", "important detail", "My own reply"] {
        assert!(input.to_string().contains(keep));
    }
}

#[tokio::test]
async fn oversized_speech_resumes_at_the_first_missing_part() {
    let bench = Bench::new();
    let count = AtomicUsize::new(0);
    let mock = bench
        .mock(move |call| match count.fetch_add(1, Ordering::SeqCst) {
            1 => ok(json!({"id":"bad"})),
            _ => receipt(call),
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    let long = "🪴".repeat(500_010);
    bench.home.write(
        CLAUDE,
        &log(&[speech(1, "Title"), speech(2, &long), speech(3, "/save")]),
    );
    let first = save(&bench).output().await.unwrap();
    assert!(err(&first).starts_with("NOT SAVED:"), "{}", err(&first));
    let state = checkpoint(&bench);
    assert_eq!(state["pending"]["confirmed"], 1);
    assert!(state["cursor"].is_null());
    let second = save(&bench).output().await.unwrap();
    assert_eq!(
        out(&second),
        format!("Saved: {}\n", link(&mock, 2)),
        "{}",
        err(&second)
    );
    let calls = mock.op("saved.add");
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[1].body, calls[2].body);
    let mut seen = 0;
    for (i, call) in calls[..2].iter().enumerate() {
        assert!(call.body.len() < 4 * 1024 * 1024);
        let input = call.json();
        assert_eq!(input["part"], i + 1);
        let text = input["text"].as_str().unwrap();
        assert!(text.chars().count() <= 2_000_000);
        seen += text.matches('🪴').count();
    }
    assert_eq!(seen, 500_010);
    assert_eq!(checkpoint(&bench)["cursor"]["part"], 2);
}

#[tokio::test]
async fn a_missing_grant_or_deleted_session_never_uses_a_different_connection() {
    for (status, code, advice) in [
        (403, "forbidden", "zack connect --switch"),
        (404, "not_found", "saved.add"),
    ] {
        let bench = Bench::new();
        let mock = bench.mock(move |_| refused(status, code)).await;
        bench.sign_in(&mock.origin, 900);
        bench
            .home
            .write(CLAUDE, &log(&[speech(1, "First"), speech(2, "/save")]));
        let result = save(&bench).output().await.unwrap();
        let reason = err(&result);
        assert!(!result.status.success() && out(&result).is_empty());
        assert!(
            reason.starts_with("NOT SAVED: ") && reason.contains(advice),
            "{reason}"
        );
        assert_eq!(mock.op("saved.add").len(), 1);
        assert_eq!(mock.calls.lock().unwrap().len(), 1);
        assert!(checkpoint(&bench)["cursor"].is_null());
    }
}

#[tokio::test]
async fn a_server_error_is_scrubbed_and_not_treated_as_a_receipt() {
    let bench = Bench::new();
    let mock = bench
        .mock(|_| {
            Answer::Json(
                400,
                json!({"error":{"message":"Too big, password: bad!22\nCheck size"}}),
            )
        })
        .await;
    bench.sign_in(&mock.origin, 900);
    bench.home.write(CLAUDE, &log(&[speech(1, "Test")]));
    let result = save(&bench).output().await.unwrap();
    let reason = err(&result);
    assert!(
        reason.starts_with("NOT SAVED: ") && reason.contains("Too big, password: [secret removed]")
    );
    assert_eq!(reason.lines().count(), 1);
    assert!(!reason.contains("bad!22"));
    assert!(checkpoint(&bench)["cursor"].is_null());
}

#[cfg(unix)]
#[tokio::test]
async fn warns_after_a_confirmed_save_when_the_state_is_read_only() {
    let bench = Bench::new();
    let mock = bench.mock(receipt).await;
    bench.sign_in(&mock.origin, 900);
    bench.home.write(CLAUDE, &log(&[speech(1, "First")]));
    let folder = bench.store.dir(PROFILE).unwrap();
    chmod(&folder, 0o500);
    let result = save(&bench).output().await.unwrap();
    chmod(&folder, 0o700);
    assert_eq!(
        out(&result),
        format!(
            "Saved: {}\nNot remembered: cannot write the save state. The next save may repeat these messages.\n",
            link(&mock, 1)
        ),
        "{}",
        err(&result)
    );
    assert_eq!(mock.op("saved.add").len(), 1);
}

#[tokio::test]
async fn changed_retry_starts_at_the_last_confirmed_speech() {
    for replacement in ["Edited", ""] {
        let bench = Bench::new();
        let count = AtomicUsize::new(0);
        let mock = bench
            .mock(move |call| match count.fetch_add(1, Ordering::SeqCst) {
                1 => refused(403, "forbidden"),
                _ => receipt(call),
            })
            .await;
        bench.sign_in(&mock.origin, 900);
        let mut rows = vec![speech(1, "Title"), speech(2, "Already sent")];
        bench.home.write(CLAUDE, &log(&rows));
        assert!(save(&bench).output().await.unwrap().status.success());
        rows.push(speech(3, "Original"));
        bench.home.write(CLAUDE, &log(&rows));
        assert!(err(&save(&bench).output().await.unwrap()).contains("private access"));
        rows.pop();
        if !replacement.is_empty() {
            rows.push(speech(3, replacement));
        }
        rows.push(speech(4, "Later speech after an edit"));
        bench.home.write(CLAUDE, &log(&rows));
        let result = save(&bench).output().await.unwrap();
        assert!(result.status.success(), "{}", err(&result));
        let output = out(&result);
        assert!(output.starts_with("Saved: ") && output.contains("may appear twice"));
        assert_eq!(output.lines().count(), 2);
        let input = mock.op("saved.add")[2].json();
        assert_eq!(input["part"], 2);
        let text = input["text"].as_str().unwrap();
        assert!(text.contains("Later speech") && text.contains(replacement));
        assert!(!text.contains("Already sent") && !text.contains("Original"));
        assert!(checkpoint(&bench)["pending"].is_null());
        rows.extend([
            json!({"type":"assistant","message":{"content":[{"type":"tool_use","input":{"command":"zack save --from-command"}}]}}),
            json!({"type":"user","message":{"content":[{"type":"tool_result","content":output}]}}),
            json!({"type":"assistant","message":{"content":output}}),
        ]);
        bench.home.write(CLAUDE, &log(&rows));
        assert!(out(&save(&bench).output().await.unwrap()).starts_with("Saved already"));
        assert_eq!(mock.op("saved.add").len(), 3);
    }
}

#[tokio::test]
async fn codex_context_is_never_user_speech() {
    let bench = Bench::new();
    let mock = bench.mock(receipt).await;
    bench.sign_in(&mock.origin, 900);
    let rows = [
        "<user_shell_command><command>cat notes</command><result>hidden</result></user_shell_command>",
        "<subagent_notification>hidden</subagent_notification>",
        "<agent_message_board_notification>hidden</agent_message_board_notification>",
        r#"<codex_internal_context source="goal">hidden</codex_internal_context>"#,
        "<goal_context>hidden</goal_context>",
        "<recommended_plugins>hidden</recommended_plugins>",
        "<external_client>hidden</external_client>",
        "<hook_prompt>hidden</hook_prompt>",
        "Actual question",
    ].map(|text| json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":text}]}}));
    bench.home.write(CODEX, &log(&rows));
    let result = save(&bench)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env("CODEX_THREAD_ID", SESSION)
        .output()
        .await
        .unwrap();
    assert!(result.status.success(), "{}", err(&result));
    let input = mock.op("saved.add")[0].json();
    assert_eq!(input["title"], "Actual question");
    assert!(!input.to_string().contains("hidden"));
}

#[tokio::test]
async fn keeps_speech_after_a_literal_reminder_tag() {
    let bench = Bench::new();
    let mock = bench.mock(receipt).await;
    bench.sign_in(&mock.origin, 900);
    let question =
        "Why do I see <system-reminder> in the output? Decision: we move to plan B on Friday.";
    bench.home.write(CLAUDE, &log(&[speech(1, question)]));
    assert!(save(&bench).output().await.unwrap().status.success());
    assert!(
        mock.op("saved.add")[0].json()["text"]
            .as_str()
            .unwrap()
            .contains(question)
    );
}

#[tokio::test]
async fn broken_utf8_does_not_block_later_speech() {
    let bench = Bench::new();
    let mock = bench.mock(receipt).await;
    bench.sign_in(&mock.origin, 900);
    let path = bench.home.write(CLAUDE, "");
    let rows = log(&[speech(2, "Still here")]);
    fs::write(path, [b"{\"partial\":\"\xe2\n", rows.as_bytes()].concat()).unwrap();
    assert!(save(&bench).output().await.unwrap().status.success());
    assert_eq!(mock.op("saved.add")[0].json()["title"], "Still here");
}

#[cfg(unix)]
#[tokio::test]
async fn finds_chat_in_a_linked_project_directory() {
    let bench = Bench::new();
    let mock = bench.mock(receipt).await;
    bench.sign_in(&mock.origin, 900);
    bench.home.write(CLAUDE, &log(&[speech(1, "Linked")]));
    let project = bench.home.0.join(".claude/projects/demo");
    let target = bench.home.0.join("elsewhere");
    fs::rename(&project, &target).unwrap();
    std::os::unix::fs::symlink(target, project).unwrap();
    assert!(save(&bench).output().await.unwrap().status.success());
    assert_eq!(mock.op("saved.add")[0].json()["title"], "Linked");
}

#[cfg(unix)]
#[tokio::test]
async fn two_project_names_for_one_log_are_unambiguous() {
    let bench = Bench::new();
    let mock = bench.mock(receipt).await;
    bench.sign_in(&mock.origin, 900);
    bench.home.write(CLAUDE, &log(&[speech(1, "Same log")]));
    let projects = bench.home.0.join(".claude/projects");
    std::os::unix::fs::symlink("demo", projects.join("renamed")).unwrap();
    let result = save(&bench).output().await.unwrap();
    assert!(result.status.success(), "{}", err(&result));
    assert_eq!(mock.op("saved.add").len(), 1);
}

#[tokio::test]
async fn only_the_current_branch_is_saved() {
    let bench = Bench::new();
    let mock = bench.mock(receipt).await;
    bench.sign_in(&mock.origin, 900);
    let mut abandoned = speech(2, "abandoned");
    abandoned["parentUuid"] = json!("1");
    let mut current = speech(3, "new branch");
    current["parentUuid"] = json!("1");
    bench
        .home
        .write(CLAUDE, &log(&[speech(1, "Question"), abandoned, current]));
    let result = save(&bench).output().await.unwrap();
    assert!(result.status.success(), "{}", err(&result));
    let input = mock.op("saved.add")[0].json().to_string();
    assert!(input.contains("new branch") && !input.contains("abandoned"));
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn the_direct_command_follows_the_language_of_the_terminal() {
    let bench = Bench::new();
    let mock = bench.mock(receipt).await;
    bench.sign_in(&mock.origin, 900);
    bench.home.write(CLAUDE, &log(&[speech(1, "Question")]));
    let result = bench
        .command(&["save", "--session", SESSION])
        .env("LANGUAGE", "de")
        .env("LC_ALL", "de_DE.UTF-8")
        .output()
        .await
        .unwrap();
    assert!(result.status.success(), "{}", err(&result));
    assert_eq!(
        out(&result).trim(),
        format!("Gespeichert: {}", link(&mock, 1))
    );
}
