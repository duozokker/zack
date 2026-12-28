//! A window's end of sync with nothing behind it, so that a test can refuse a write and read what
//! the window sends next.
use super::*;

pub(crate) struct Wire {
    news: mpsc::Sender<(u64, News, Frame)>,
    cmds: chan::UnboundedReceiver<Cmd>,
}

pub(crate) fn handle() -> (Handle, Wire) {
    let (tx, cmds) = chan::unbounded_channel();
    let (news, rx) = mpsc::channel();
    let handle = Handle {
        origin: "http://127.0.0.1:1".into(),
        legacy: vec![],
        agents: None,
        tx,
        rx,
        sent: 0,
        hurry: Arc::new(Notify::new()),
        frame: Frame::default(),
        reported_stop: false,
    };
    (handle, Wire { news, cmds })
}

impl Wire {
    /// The server says no. The window hears it at its next poll.
    pub(crate) fn refuse(&self, write: Pending) {
        let news = News::Rejected {
            write,
            text: "Not saved".into(),
            stale: false,
            restored: false,
        };
        assert!(self.news.send((0, news, Frame::default())).is_ok());
    }
    /// The writes handed over since the last look, each with the refused one it takes the place of.
    pub(crate) fn sent(&mut self) -> Vec<(Pending, Option<String>)> {
        std::iter::from_fn(|| self.cmds.try_recv().ok())
            .filter_map(|cmd| match cmd {
                Cmd::Write(write, replaces, _) => Some((write, replaces)),
                _ => None,
            })
            .collect()
    }
}
