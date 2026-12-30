//! `zack feedback send`: a report about Zack to whoever looks after the server.
use crate::{
    client::{Client, Reply, new_idempotency_key},
    commands,
    error::{Context, Error, Result},
};
use serde_json::{Value, json};
use std::io::{IsTerminal, Write};
use zack_proto::{
    ErrorCode, FeedbackAbout, FeedbackInfo, Surface, feedback, operation, read_reply,
};

const OP: &str = "feedback.send";
pub const HELP: &str = "zack feedback send --kind bug|idea|other --text <what happened> [--agreed]
                    Tell whoever looks after your Zack server about a problem or an idea

  --agreed    Your person has read exactly this text and wants it sent. In a terminal Zack shows
              it and asks instead
  --json <object>|-         The whole input as JSON, or - to read it from stdin
  --idempotency-key <key>   16 to 128 characters. A retry needs the same key and input, --id included.
                            The last operations stay out of a report with a key, unless --json has them

The report stays on your own server. The versions, the system and the last five operations by name
go along, and nothing that was in them. Mail addresses, links, paths and keys are taken out of the
text. Names are not, so leave them out yourself. The full name of a person or a customer in Zack that
you can read is refused. The answer comes to your Inbox, and to your agent in zack prime.

Exact schema: zack ops --name feedback.send";

/// What this program says about itself.
pub fn about(surface: Surface, client: Option<&str>) -> FeedbackAbout {
    let commit = option_env!("ZACK_COMMIT").or(option_env!("GITHUB_SHA"));
    feedback::clean(FeedbackAbout {
        surface,
        version: Some(env!("CARGO_PKG_VERSION").into()),
        commit: commit.map(Into::into),
        os: Some(std::env::consts::OS.into()),
        arch: Some(std::env::consts::ARCH.into()),
        client: client.map(Into::into),
        recent: None,
    })
}
async fn info(client: &Client) -> Result<FeedbackInfo> {
    let bytes = match client.get(feedback::PATH).await {
        Err(e) if e.api_code() == Some(ErrorCode::NotFound) => return Err(older()),
        bytes => bytes?,
    };
    let said: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    read_reply(&said).map_err(|_| Error::Network("The server sent an unreadable reply.".into()))
}
fn older() -> Error {
    Error::invalid(
        "This server is older than zack and takes no feedback yet. Whoever looks after it has to update it first. zack report shows what a report needs, and sends nothing.",
    )
}

/// What leaves this program, whichever way it goes: `zack feedback send`, `zack op` and `zack mcp` all
/// end in [`Client::call_op_body`], and that calls this. The text is cleaned here, so nothing private is
/// on its way to the server first.
pub fn leaving(body: &[u8]) -> Result<Vec<u8>> {
    let mut input: Value = serde_json::from_slice(body)
        .map_err(|_| Error::invalid("The input must be a JSON object."))?;
    match input.get_mut("text") {
        Some(Value::String(text)) => *text = outgoing(text)?,
        // The server names what is missing.
        None => {}
        Some(_) => return Err(Error::invalid("The text of a report is a string.")),
    }
    let about = match input["about"].take() {
        Value::Null => about(Surface::Cli, None),
        given => read_about(given)?,
    };
    input["about"] = json!(about);
    Ok(input.to_string().into_bytes())
}
fn outgoing(text: &str) -> Result<String> {
    let long = |_| Error::invalid(format!("{} {}", feedback::TOO_LONG, feedback::SHORTER));
    feedback::outgoing(text).map_err(long)
}
fn read_about(given: Value) -> Result<FeedbackAbout> {
    let about = serde_json::from_value(given);
    let about = about.map_err(|_| Error::invalid("This is no about of feedback.send."))?;
    Ok(feedback::clean(about))
}

pub async fn run(client: impl AsyncFnOnce() -> Result<Client>, args: &[String]) -> Result<()> {
    if args.iter().any(|arg| commands::asks_help(arg)) {
        return commands::print_line(HELP);
    }
    let op = operation(OP).expect("an operation of this version");
    let (mut input, given) = commands::input_of(op, args)?;
    let text = input["text"].as_str().map(outgoing).transpose()?;
    let Some(text) = text.filter(|t| !t.is_empty() && input["kind"].is_string()) else {
        return Err(Error::invalid(format!(
            "zack feedback send needs --kind and --text.\n\n{HELP}"
        )));
    };
    let client = client().await?;
    let info = info(&client).await?;
    // From here on there is one report. It is shown and sent as it is, and a retry sends it once more.
    input["text"] = text.as_str().into();
    let mut about = match input["about"].take() {
        Value::Null => about(Surface::Cli, None),
        shown => read_about(shown)?,
    };
    about.recent = Some(match about.recent.take() {
        Some(shown) => shown,
        // With a key of its own the same command is the same report, whatever was done since.
        None if given.is_some() => vec![],
        None => feedback::steps(info.recent.clone()),
    });
    input["about"] = json!(about);
    if input["to"].is_null() {
        input["to"] = json!(info.to);
    }
    if input["agreed"] != true {
        if input["to"] != json!(info.to) {
            return Err(Error::invalid(format!(
                "Reports go to {} now. Leave out to and look at it again.",
                info.name
            )));
        }
        let to = match info.you {
            true => "you, because you look after this server",
            false => &info.name,
        };
        let details = feedback::details(Some(&about), &info.server, vec![]);
        let shown = format!("To: {to}\n\n{text}\n\n{details}");
        if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
            let again = match &given {
                Some(key) => format!(" --idempotency-key {key}"),
                None => String::new(),
            };
            return Err(Error::invalid(format!(
                "Nothing was sent. Show your person this text and what goes along.\n\n{shown}\n\nOnce they say yes, give exactly this to zack feedback send --agreed{again} --json - on stdin:\n\n{input}"
            )));
        }
        eprintln!("{shown}\n");
        if !agreed()? {
            return commands::print_line("Nothing was sent.");
        }
        input["agreed"] = true.into();
    }
    let key = given.unwrap_or_else(new_idempotency_key);
    let sent = client.call_op(OP, &input, Some(&key)).await;
    // Nobody knows whether it arrived. The same report has the same key and the same input.
    let again = format!(
        "It is the same report only with zack feedback send --idempotency-key {key} --json - and exactly this on stdin:\n\n{input}"
    );
    let reply: Reply = sent.map_err(|e| match e {
        Error::Network(why) => Error::Network(format!("{why}\n\n{again}")),
        Error::Api(mut e) if e.code == ErrorCode::Unavailable => {
            e.next_step = again;
            Error::Api(e)
        }
        e => e,
    })?;
    commands::print_reply(reply)
}
/// Only a person at the keyboard can say yes.
fn agreed() -> Result<bool> {
    eprint!("Send this? [y/N] ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).at("your answer")?;
    let line = line.trim().to_lowercase();
    Ok(["y", "yes", "j", "ja"].contains(&&*line))
}
