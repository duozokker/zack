//! What the Settings show and change. The look, the sounds, the icon and LeStack belong to this
//! computer. The account, the morning mail and the parts are on the server, and the window shows its
//! answer, never a guess.
use super::{Act, Screen, State, ToastAct};
use crate::platform::{command, icon};
use serde_json::{Value, json};
use zack_proto::parts::Part;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    You,
    Look,
    Computer,
    Team,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Show(Page),
    /// The morning mail.
    Digest(bool),
    /// A part of Zack for the whole team.
    Part(Part, bool),
    LeStack(bool),
    /// The question about it is answered with no.
    NoLeStack,
    /// The light icon.
    Light(bool),
    /// Where the system decides about notifications.
    System,
    Report,
    CopyReport,
    HideReport,
}

/// The server's answer about the person who is signed in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    pub name: String,
    pub email: String,
    pub role: String,
    pub digest: bool,
    /// The server can send mail.
    pub mail: bool,
    pub slack: Slack,
    pub server: String,
    pub off: Vec<Part>,
    /// The server can let drafts and backlog stay. One of 1.0 cannot.
    pub expiry: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Slack {
    /// The server has none.
    #[default]
    None,
    /// It does not know who the person is there.
    Unknown,
    Muted,
    On,
}
impl Known {
    fn read(v: &Value) -> Self {
        let text = |key: &str| v[key].as_str().unwrap_or_default().to_string();
        Self {
            name: text("name"),
            email: text("email"),
            role: text("role"),
            digest: v["digest"] == true,
            mail: v["mail"] == true,
            slack: match v["slack"].as_str() {
                Some("on") => Slack::On,
                Some("muted") => Slack::Muted,
                Some("unknown") => Slack::Unknown,
                _ => Slack::None,
            },
            server: text("server"),
            off: off(&v["off"]),
            expiry: v["expiry"].is_boolean(),
        }
    }
    /// Who decides for the team.
    pub fn admin(&self) -> bool {
        matches!(&*self.role, "owner" | "admin")
    }
}
/// The parts in a list of names. A name from a newer server is skipped.
pub(crate) fn off(names: &Value) -> Vec<Part> {
    let names = names.as_array().into_iter().flatten();
    names
        .filter_map(Value::as_str)
        .filter_map(Part::parse)
        .collect()
}

/// LeStack on this computer, as the command says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LeStack {
    /// Nobody said yet, or no agent here reads skills.
    #[default]
    Unknown,
    Off,
    On,
    /// It is being added or taken away.
    Busy,
}

#[derive(Default)]
pub struct Settings {
    pub page: Page,
    pub known: Option<Known>,
    /// Why there is no answer.
    pub failed: Option<String>,
    pub lestack: LeStack,
    /// The question about it had its answer on this computer.
    pub asked: bool,
    looked: bool,
    pub light: bool,
    pub report: Option<String>,
}
impl Settings {
    /// What belongs to this computer and not to a workspace.
    pub(super) fn stays(old: &mut Self) -> Self {
        Self {
            known: None,
            failed: None,
            page: Page::default(),
            ..std::mem::take(old)
        }
    }
}

impl State {
    /// Whether the team has turned this part off.
    pub fn off(&self, part: Part) -> bool {
        self.db.off.contains(&part)
    }
    /// The question that comes once: agents are here, and nobody answered yet.
    pub fn asks_lestack(&self) -> bool {
        let s = &self.settings;
        !s.asked
            && !self.demo
            && s.lestack == LeStack::Off
            // Nobody knows on the first day what it would be for.
            && !self.db.agents.is_empty()
            && !self.db.quiet.is_empty()
            && self.screen == super::Screen::Agents
            && self.welcome.is_none()
            && self.locked.is_none()
    }

    pub(super) fn settings_opened(&mut self) {
        self.settings.failed = None;
        self.look_for_lestack();
        match &mut self.live {
            Some(live) => live.settings(None),
            None => {
                let me = self.db.name(&self.db.me).to_string();
                self.settings.known.get_or_insert_with(|| Known {
                    name: me,
                    email: "you@example.com".into(),
                    role: "owner".into(),
                    mail: true,
                    slack: Slack::On,
                    server: crate::platform::VERSION.into(),
                    expiry: true,
                    ..Known::default()
                });
            }
        }
    }
    /// Asks the command once whether LeStack is here. Snapshots and tests have no command.
    pub fn look_for_lestack(&mut self) {
        if self.settings.looked {
            return;
        }
        let words = &["lestack", "status", "--json"];
        self.settings.looked = command::run(self, words, |s, said| {
            let said = said.ok().and_then(|text| read(&text));
            s.settings.lestack = match said {
                Some(v) if v["on"] == true => LeStack::On,
                Some(v) if v["possible"] == true => LeStack::Off,
                _ => LeStack::Unknown,
            };
        });
    }
    fn lestack(&mut self, on: bool) {
        let before = self.settings.lestack;
        if before == LeStack::Busy {
            return;
        }
        self.settings.asked = true;
        self.save_prefs();
        self.settings.lestack = LeStack::Busy;
        let words: &[&str] = if on {
            &["lestack", "on", "--json"]
        } else {
            &["lestack", "off", "--json"]
        };
        let started = command::run(self, words, move |s, said| {
            let done = said.and_then(|text| read(&text).ok_or(text));
            match done {
                // The command says how it is now, which is not always what was asked.
                Ok(v) => {
                    let is = v["on"] == true;
                    s.settings.lestack = if is { LeStack::On } else { LeStack::Off };
                    match v["stuck"].as_u64().unwrap_or(0) {
                        0 => s.say(told(is, &v), ToastAct::None),
                        n => s.warn(tn!("company.lestack_stuck", n), ToastAct::None),
                    }
                }
                Err(why) => {
                    // Some of it may have happened, so the command says how it is now.
                    s.settings.lestack = before;
                    s.settings.looked = false;
                    s.look_for_lestack();
                    s.warn(why, ToastAct::None);
                }
            }
        });
        if !started && self.live.is_some() {
            self.settings.lestack = before;
            self.warn(t!("company.no_command"), ToastAct::None);
        } else if !started {
            // The sample changes nothing on this computer.
            self.settings.lestack = if on { LeStack::On } else { LeStack::Off };
        }
    }

    pub(super) fn settings_act(&mut self, act: Do) {
        match act {
            Do::Show(page) => {
                if self.screen != Screen::Settings {
                    self.apply(Act::Go(Screen::Settings));
                }
                self.settings.page = page;
                self.settings.report = None;
            }
            Do::LeStack(on) => self.lestack(on),
            Do::NoLeStack => {
                self.settings.asked = true;
                self.save_prefs();
                self.say(t!("company.lestack_later"), ToastAct::None);
            }
            Do::Light(on) => {
                self.settings.light = on;
                self.save_prefs();
                icon::show(on);
            }
            Do::System => {
                if rune_notify::open_settings().is_err() {
                    let text = t!("menu.open_the_notification_settings_of");
                    self.say(text, ToastAct::None);
                }
            }
            Do::Report => {
                let started = command::run(self, &["report"], |s, said| match said {
                    Ok(text) => s.settings.report = Some(text.trim().into()),
                    Err(why) => s.warn(why, ToastAct::None),
                });
                if !started && self.live.is_some() {
                    self.warn(t!("company.no_command"), ToastAct::None);
                } else if !started {
                    let zack = crate::platform::VERSION;
                    self.settings.report = Some(t!("company.report_sample", zack = zack));
                }
            }
            // Copied where the clipboard is at hand.
            Do::CopyReport => self.say(t!("company.report_copied"), ToastAct::None),
            Do::HideReport => self.settings.report = None,
            Do::Digest(on) => {
                let zone = iana_time_zone::get_timezone().ok();
                let mail = json!({"digest": on, "zone": zone, "language": zack_i18n::tag()});
                match &mut self.live {
                    Some(live) => live.settings(Some(mail)),
                    None => self.correct(|k| k.digest = on),
                }
            }
            Do::Part(part, on) => match &mut self.live {
                Some(live) => live.settings(Some(json!({"part": part.name(), "on": on}))),
                None => {
                    self.correct(|k| {
                        k.off.retain(|p| *p != part);
                        if !on {
                            k.off.push(part);
                        }
                    });
                    let mut db = self.db.clone();
                    db.off = self
                        .settings
                        .known
                        .as_ref()
                        .map_or(vec![], |k| k.off.clone());
                    self.replace_db(db);
                }
            },
        }
    }
    /// The morning mail speaks like the window. Whether it comes is not said here: another device
    /// may have switched it off meanwhile.
    pub(super) fn settings_language(&mut self) {
        if let (Some(live), Some(_)) = (&mut self.live, &self.settings.known) {
            live.settings(Some(json!({"language": zack_i18n::tag()})));
        }
    }
    fn correct(&mut self, f: impl FnOnce(&mut Known)) {
        if let Some(known) = &mut self.settings.known {
            f(known);
        }
    }
    /// The server answered a question or a change.
    pub(super) fn settings_told(&mut self, said: Result<Value, String>) {
        match said {
            Ok(v) => {
                self.settings.known = Some(Known::read(&v));
                self.settings.failed = None;
            }
            // What stands there is still what the server said last.
            Err(why) if self.settings.known.is_some() => self.warn(why, ToastAct::None),
            Err(why) => self.settings.failed = Some(why),
        }
    }
    /// After a new list from the server: nobody stays in a part that is gone.
    pub(super) fn leave_what_is_off(&mut self, before: &[Part]) {
        if self.db.off == before {
            return;
        }
        let now = self.db.off.clone();
        self.correct(|k| k.off = now);
        if self.off(Part::Wiki) && self.screen == super::Screen::Wiki {
            self.apply(Act::Go(super::Screen::Inbox));
        }
        if self.off(Part::Contacts) {
            // A field somebody types in waits with the drafts until the part is there again.
            self.contacts.on = false;
        }
        if self.off(Part::Cycles) && self.ptab == super::PTab::Cycles {
            self.ptab = super::PTab::Overview;
        }
    }
}
/// The last line. Whatever a program says before it is for people.
fn read(text: &str) -> Option<Value> {
    serde_json::from_str(text.lines().last()?).ok()
}
fn told(on: bool, v: &Value) -> String {
    let names = |key: &str| {
        let all = v[key].as_array().into_iter().flatten();
        all.filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
    };
    match (on, &*names("agents")) {
        (true, "") => t!("company.lestack_had").into(),
        (true, agents) => {
            t!("company.lestack_on", agents = agents)
        }
        (false, _) => match v["stays"].as_u64().unwrap_or(0) {
            0 => t!("company.lestack_off").into(),
            n => tn!("company.lestack_stays", n),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::super::{PTab, Screen};
    use super::*;
    use crate::model::{CrmKind, RecordId};
    use crate::state::crm::CrmAct;
    use crate::state::crm_record::Do as Rec;

    fn open() -> State {
        let mut s = State::mock();
        s.apply(Act::Go(Screen::Settings));
        s
    }

    #[test]
    fn a_part_that_is_off_is_nowhere_and_comes_back_whole() {
        let mut s = open();
        let names = |s: &State| -> Vec<String> {
            let rows = crate::actions::rows(s, &crate::actions::On::App);
            rows.into_iter().map(|r| r.name).collect()
        };
        let before = names(&s);
        assert!(before.iter().any(|n| n == "Go to Wiki & Memory"));
        s.apply(Act::Settings(Do::Part(Part::Wiki, false)));
        assert!(s.off(Part::Wiki));
        assert!(!names(&s).iter().any(|n| n.contains("Wiki")));
        // A link or an old habit does not lead there either.
        s.apply(Act::Go(Screen::Wiki));
        assert_eq!(s.screen, Screen::Settings);
        s.apply(Act::Settings(Do::Part(Part::Wiki, true)));
        assert_eq!(names(&s), before);
        s.apply(Act::Go(Screen::Wiki));
        assert_eq!(s.screen, Screen::Wiki);
    }
    /// The switch turns the clock off, so no issue says when it leaves the backlog. A server without it
    /// offers nothing.
    #[test]
    fn nothing_says_it_runs_out_while_nothing_expires() {
        let mut s = open();
        let today = s.db.timeline.today;
        let mut i = (*s.db.issues[0]).clone();
        (i.stored, i.draft) = (crate::model::Stored::Backlog, false);
        i.expires = Some(crate::model::Due {
            label: "Tomorrow".into(),
            day: today + 1,
        });
        assert_eq!(s.runs_out(&i), Some(1));
        s.apply(Act::Settings(Do::Part(Part::Expiry, false)));
        assert_eq!(s.runs_out(&i), None);
        assert_eq!(off(&json!(["expiry", "of a newer server"])), [Part::Expiry]);
        assert!(Known::read(&json!({"off": [], "expiry": true})).expiry);
        assert!(!Known::read(&json!({"off": []})).expiry);
    }
    /// The sample is read again in the other language, and the person stays where they picked it.
    #[test]
    fn another_language_keeps_the_settings_open() {
        let mut s = open();
        s.demo = true;
        s.apply(Act::Language(zack_i18n::Choice::English));
        assert_eq!(s.screen, Screen::Settings);
        assert!(s.settings.known.is_some());
    }
    /// Neither Cmd K nor a project shows what a part held.
    #[test]
    fn cmd_k_and_the_project_leave_it_out_too() {
        let mut s = open();
        let (page, contact) = (s.db.pages[0].name.clone(), s.db.contacts[0].name.clone());
        let finds = |s: &mut State, name: &str| {
            s.apply(Act::Palette);
            s.query = rune::TextEdit::new(name);
            let rows = s.results().into_iter().flatten().collect::<Vec<_>>();
            s.apply(Act::CloseOverlay);
            rows.iter()
                .any(|r| r.text.contains(name) && !matches!(r.act, Act::New(_)))
        };
        assert!(finds(&mut s, &page) && finds(&mut s, &contact));
        for part in [Part::Wiki, Part::Contacts] {
            s.apply(Act::Settings(Do::Part(part, false)));
        }
        assert!(!finds(&mut s, &page) && !finds(&mut s, &contact));
        assert!(
            !s.db.pages.is_empty() && !s.db.contacts.is_empty(),
            "nothing is lost"
        );
    }
    #[test]
    fn nobody_stays_in_a_part_that_somebody_turned_off() {
        let mut s = State::mock();
        s.apply(Act::Go(Screen::Wiki));
        let mut db = s.db.clone();
        db.off = vec![Part::Wiki, Part::Cycles];
        s.ptab = PTab::Cycles;
        s.replace_db(db);
        assert_eq!((s.screen, s.ptab), (Screen::Inbox, PTab::Overview));
    }
    /// Somebody else switches the contacts off while this person types a phone number.
    #[test]
    fn a_field_that_was_open_comes_back_with_its_part() {
        let mut s = State::mock();
        let c = s.db.contacts[0].clone();
        let on = RecordId::new(CrmKind::Contact, &*c.id);
        s.apply(Act::Crm(CrmAct::Open(on.clone())));
        s.apply(Rec::Edit(on, "phone".into()).into());
        s.crm.record.text = rune::TextEdit::new("+49 30 1234567");
        s.crm.record.text.focused = true;
        let switch = |s: &mut State, off: Vec<Part>| {
            let mut db = s.db.clone();
            db.off = off;
            s.replace_db(db);
            s.finish_fields();
            s.refresh_drafts();
        };
        switch(&mut s, vec![Part::Contacts]);
        assert!(s.record().is_none());
        assert_eq!(s.db.contact(&c.id).unwrap().phone, c.phone, "not yet");
        assert_eq!(s.drafts()["fields"].as_array().unwrap().len(), 1);
        // Another list from the server changes nothing about it.
        switch(&mut s, vec![Part::Contacts]);
        assert_eq!(s.drafts()["fields"].as_array().unwrap().len(), 1);
        switch(&mut s, vec![]);
        assert_eq!(s.db.contact(&c.id).unwrap().phone, "+49 30 1234567");
        assert_eq!(s.drafts()["fields"], json!([]), "once");
    }
    #[test]
    fn no_link_leads_into_a_part_that_is_off() {
        let mut s = State::mock();
        let (page, contact) = (s.db.pages[0].id.clone(), s.db.contacts[0].id.clone());
        let before = s.view.clone();
        let mut db = s.db.clone();
        db.off = vec![Part::Wiki, Part::Contacts];
        s.replace_db(db);
        s.apply(Act::OpenPage(page));
        assert!(s.view == before, "the wiki stays shut");
        let contact = RecordId::new(CrmKind::Contact, contact);
        s.apply(Act::Crm(CrmAct::Open(contact)));
        assert!(s.record().is_none() && s.view == before);
    }
    #[test]
    fn the_question_about_lestack_comes_once() {
        let file = std::env::temp_dir().join(format!("zack-lestack-{}", uuid::Uuid::new_v4()));
        let mut s = State::mock().with_prefs(file.clone());
        assert!(!s.asks_lestack(), "nothing is known yet");
        s.settings.lestack = LeStack::Off;
        assert!(!s.asks_lestack(), "the Inbox has other questions");
        s.apply(Act::Go(Screen::Agents));
        assert!(s.asks_lestack());
        s.apply(Act::Settings(Do::NoLeStack));
        assert!(!s.asks_lestack());
        let mut again = State::mock().with_prefs(file.clone());
        again.settings.lestack = LeStack::Off;
        again.apply(Act::Go(Screen::Agents));
        assert!(!again.asks_lestack());
        let _ = std::fs::remove_file(file);
    }
    #[test]
    fn what_the_server_said_last_stays_when_a_change_fails() {
        let mut s = open();
        s.settings_told(Ok(
            json!({"name": "Ada", "role": "member", "off": ["wiki", "later"]}),
        ));
        let known = s.settings.known.clone().unwrap();
        assert!(!known.admin() && known.off == [Part::Wiki]);
        s.settings_told(Err("No.".into()));
        assert_eq!(s.settings.known, Some(known));
        assert_eq!(s.toast.as_ref().map(|t| &*t.text), Some("No."));
    }
}
