use crate::{
    api::{self, Api, Comment, Edit, Http, Loaded, Outcome, Page, Snapshot, Task},
    config::Config,
};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

const OFFLINE_POLL: Duration = Duration::from_secs(20);
const RECONCILE: Duration = Duration::from_secs(120);
const EVENT_BATCH: Duration = Duration::from_millis(100);

pub enum Request {
    Refresh,
    Detail(Task),
    Edit(Edit, Option<Task>),
    Load(Page),
}

pub enum Response {
    Snapshot(api::Result<Snapshot>),
    Detail(String, api::Result<(Task, Vec<Comment>)>),
    Edited(api::Result<Outcome>, api::Result<Snapshot>),
    Loaded(Page, api::Result<Loaded>),
    OpenNotification(crate::desktop::Target, Option<String>),
}

pub struct Worker {
    commands: Sender<Request>,
    pub responses: Receiver<Response>,
    active: Arc<AtomicBool>,
    idea_reads: Sender<Page>,
}

impl Worker {
    pub fn start(config: Config, waker: rune::Waker, enabled: Arc<AtomicBool>) -> Self {
        let (commands, requests) = mpsc::channel();
        let (responses, replies) = mpsc::channel();
        let (notifications, notify_rx) = mpsc::channel::<(String, (String, String), Option<u32>, Option<String>)>();
        let clicks = responses.clone();
        let click_wake = waker.clone();
        let session = config.id.clone();
        let notification_session = session.clone();
        rune_notify::on_click(move |click| {
            if click.get("session") != Some(session.as_str()) { return; }
            let target = crate::desktop::notification_target(click.get("target"), click.get("task"))
                .or_card(click.get("card"), click.get("request"));
            let token = click.activation_token().map(str::to_string);
            let _ = clicks.send(Response::OpenNotification(target, token));
            click_wake();
        });
        let _ = rune::task::spawn("zack-notifications", move || {
            for (id, (title, body), task, request) in notify_rx {
                if !enabled.load(Ordering::Relaxed) { continue; }
                let mut notification = rune_notify::Notification::new(id.clone(), title)
                    .body(body)
                    .info("session", &notification_session)
                    .info("card", &id);
                if let Some(task) = task {
                    notification = notification.info("task", task.to_string());
                }
                if let Some(request) = request {
                    notification = notification.info("request", request);
                }
                let _ = rune_notify::post(&notification);
            }
        });

        let refresh_queued = Arc::new(AtomicBool::new(false));
        let active = Arc::new(AtomicBool::new(true));
        let stream_active = Arc::clone(&active);
        let streaming = Arc::new(AtomicBool::new(false));
        let stream_status = Arc::clone(&streaming);
        let stream_commands = commands.clone();
        let stream_refresh_queued = Arc::clone(&refresh_queued);
        let stream_config = config.clone();
        let _ = rune::task::spawn("zack-sse", move || {
            stream_loop(&stream_config, &stream_active, &stream_status, || {
                if !stream_refresh_queued.swap(true, Ordering::Relaxed) {
                    let _ = stream_commands.send(Request::Refresh);
                }
            });
        });

        // Idea reads take several requests each; they run here so task opens and writes on
        // `zack-rest` never wait behind them.
        let (idea_reads, idea_pages) = mpsc::channel::<Page>();
        let idea_responses = responses.clone();
        let idea_waker = waker.clone();
        let idea_config = config.clone();
        let _ = rune::task::spawn("zack-ideas", move || {
            let Ok(mut http) = Http::new(idea_config) else { return };
            while let Ok(first) = idea_pages.recv() {
                let mut pages = vec![first];
                for page in idea_pages.try_iter() {
                    if !pages.contains(&page) {
                        pages.push(page);
                    }
                }
                for page in pages {
                    let result = http.load(&page);
                    let _ = idea_responses.send(Response::Loaded(page, result));
                    idea_waker();
                }
            }
        });

        let work_active = Arc::clone(&active);
        let _ = rune::task::spawn("zack-rest", move || {
            let publish = |result| {
                let _ = responses.send(result);
                waker();
            };
            let mut http = match Http::new(config) {
                Ok(http) => http,
                Err(error) => {
                    publish(Response::Snapshot(Err(error)));
                    return;
                }
            };
            let mut seen: Option<HashSet<String>> = None;
            let mut snapshot = |api: &mut Http| {
                let result = api.snapshot();
                if let Ok(data) = &result {
                    let language = crate::i18n::server_language(
                        data.me.language.as_deref(),
                        data.me.workspace_language.as_deref(),
                    );
                    if let Some(seen) = &mut seen {
                        for item in &data.inbox {
                            // Records ("Notiert") never notify: nobody waits for them.
                            if seen.insert(item.id.clone()) && !item.is_record() {
                                // A request is answered on its card, not in its task's sheet.
                                let task = item
                                    .task
                                    .as_ref()
                                    .filter(|_| item.kind != crate::api::InboxKind::Request)
                                    .map(|task| task.num);
                                let text = crate::requests::notification(item, language);
                                let request = item.request.as_ref().map(|r| r.id.clone());
                                let _ = notifications.send((item.id.clone(), text, task, request));
                            }
                        }
                    } else {
                        seen = Some(data.inbox.iter().map(|item| item.id.clone()).collect());
                    }
                }
                result
            };
            let period = || if streaming.load(Ordering::Relaxed) { RECONCILE } else { OFFLINE_POLL };
            let mut due = Instant::now();
            let mut event_due = None::<Instant>;
            while work_active.load(Ordering::Relaxed) {
                let now = Instant::now();
                if now >= due || event_due.is_some_and(|deadline| now >= deadline) {
                    event_due = None;
                    refresh_queued.store(false, Ordering::Relaxed);
                    publish(Response::Snapshot(snapshot(&mut http)));
                    due = Instant::now() + period();
                }
                let timeout = event_due.map_or(due, |event| event.min(due)).saturating_duration_since(Instant::now());
                match requests.recv_timeout(timeout) {
                    Ok(Request::Detail(task)) => {
                        publish(Response::Detail(task.id.clone(), detail(&mut http, &task)));
                    }
                    Ok(Request::Load(page)) => {
                        let result = http.load(&page);
                        publish(Response::Loaded(page, result));
                    }
                    Ok(Request::Edit(edit, panel)) => {
                        let outcome = http.edit(edit);
                        let data = snapshot(&mut http);
                        due = Instant::now() + period();
                        publish(Response::Edited(outcome, data));
                        if let Some(task) = panel {
                            publish(Response::Detail(task.id.clone(), detail(&mut http, &task)));
                        }
                    }
                    Ok(Request::Refresh) => {
                        event_due.get_or_insert_with(|| Instant::now() + EVENT_BATCH);
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        Self {
            commands,
            responses: replies,
            active,
            idea_reads,
        }
    }

    pub fn send(&self, request: Request) -> bool {
        if let Request::Load(page @ Page::Ideas(_)) = request {
            return self.idea_reads.send(page).is_ok();
        }
        self.commands.send(request).is_ok()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Relaxed);
    }
}

pub fn detail(api: &mut impl Api, task: &Task) -> api::Result<(Task, Vec<Comment>)> {
    let task = api.task(task)?;
    let comments = api.comments(&task)?;
    Ok((task, comments))
}

fn stream_loop(config: &Config, active: &AtomicBool, streaming: &AtomicBool, mut refresh: impl FnMut()) {
    let Ok(client) = api::client_builder()
        .timeout(Duration::from_secs(300))
        .build()
    else {
        return;
    };
    let mut delay = Duration::from_secs(1);
    while active.load(Ordering::Relaxed) {
        let response = client
            .get(format!("{}/api/v1/stream", config.url))
            .header("Accept", "text/event-stream") // i18n-ignore: HTTP header
            .bearer_auth(&config.token)
            .send();
        if let Ok(response) = response.and_then(reqwest::blocking::Response::error_for_status) {
            streaming.store(true, Ordering::Relaxed);
            let connected_at = Instant::now();
            refresh();
            let mut saw_data = false;
            for line in BufReader::new(response).lines() {
                if !active.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(line) = line else { break };
                if line.starts_with("data:") {
                    saw_data = true;
                } else if line.is_empty() && saw_data {
                    saw_data = false;
                    refresh();
                }
            }
            streaming.store(false, Ordering::Relaxed);
            refresh();
            if connected_at.elapsed() >= OFFLINE_POLL {
                delay = Duration::from_secs(1);
            }
        }
        thread::sleep(delay);
        delay = (delay * 2).min(Duration::from_secs(30));
    }
}
