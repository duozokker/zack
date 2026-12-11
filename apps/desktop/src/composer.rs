use crate::i18n::messages;
use crate::{
    State,
    api::{NewTask, Priority, Status},
};
use rune::{Key, KeyEvent, TextEdit, Tx};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Person,
    Project,
    Side,
    Weight,
    Priority,
    Due,
}

impl Field {
    pub fn label(self) -> &'static str {
        match self {
            Self::Person => messages::labels_field_assignee(),
            Self::Project => messages::labels_field_project(),
            Self::Side => messages::labels_field_side(),
            Self::Weight => messages::labels_field_weight(),
            Self::Priority => messages::labels_field_priority(),
            Self::Due => messages::labels_field_due(),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Person => "compose-person",
            Self::Project => "compose-project",
            Self::Side => "compose-side",
            Self::Weight => "compose-weight",
            Self::Priority => "compose-priority",
            Self::Due => "compose-due",
        }
    }
}

#[derive(Default)]
pub struct Form {
    pub(crate) id: crate::DraftId,
    pub(crate) origin: Option<(crate::Screen, Option<String>, Option<&'static str>)>,
    pub body: TextEdit,
    pub answers: Vec<TextEdit>,
    pub due: TextEdit,
    pub custom_due: bool,
    pub suggest: usize,
    pub suppress: Option<String>,
    person: Option<Option<String>>,
    project: Option<Option<String>>,
    side: Option<String>,
    weight: Option<String>,
    priority: Option<Priority>,
    due_on: Option<String>,
}

#[derive(PartialEq, Eq)]
pub(crate) struct Revision {
    id: crate::DraftId,
    title: String,
    body: String,
    answers: Vec<String>,
    due: String,
    custom_due: bool,
    task: NewTask,
    pub(crate) audio: Option<crate::DraftId>,
    recording: Option<crate::DraftId>,
}

impl Revision {
    pub(crate) fn of(state: &State) -> Self {
        let form = &state.compose;
        Self {
            id: form.id, title: state.title.text.clone(), body: form.body.text.clone(),
            answers: form.answers.iter().map(|field| field.text.clone()).collect(),
            due: form.due.text.clone(), custom_due: form.custom_due, task: effective(state),
            audio: state.voice.attachment.as_ref().map(|file| file.id),
            recording: state.voice.recording.as_ref().map(|recording| recording.id),
        }
    }
}

impl Form {
    pub fn is_empty(&self) -> bool {
        self.body.text.is_empty()
            && self.answers.iter().all(|answer| answer.text.is_empty())
            && !self.custom_due
            && self.due_on.is_none()
            && self.person.is_none()
            && self.project.is_none()
            && self.side.is_none()
            && self.weight.is_none()
            && self.priority.is_none()
    }

    pub fn clear_text(&mut self) {
        self.body.clear();
        self.answers.clear();
        self.suggest = 0;
        self.suppress = None;
    }
}

struct Token {
    field: Field,
    start: usize,
    end: usize,
}

fn token_field(word: &str) -> Option<(Field, &str)> {
    let (sign, word) = word.split_at_checked(1)?;
    if !word.chars().all(|ch| ch.is_alphanumeric() || ch == '-') {
        return None;
    }
    let field = match sign {
        "@" => Field::Person,
        "#" => Field::Project,
        "/" => Field::Side,
        "!" => Field::Priority,
        _ => return None,
    };
    Some((field, word))
}

fn active_token(input: &TextEdit) -> Option<Token> {
    let end = input.focus.min(input.text.len());
    let prefix = input.text.get(..end)?;
    let start = prefix.rfind(char::is_whitespace).map_or(0, |index| {
        index + prefix[index..].chars().next().map_or(0, char::len_utf8)
    });
    let (field, _) = token_field(&prefix[start..])?;
    Some(Token { field, start, end })
}

fn priority(word: &str) -> Option<Priority> {
    Some(match word {
        "hoch" | "high" => Priority::High,
        "mittel" | "mid" => Priority::Mid,
        "niedrig" | "low" => Priority::Low,
        _ => return None,
    })
}

fn side(word: &str) -> Option<&'static str> {
    match word {
        "sales" | "marketing" => Some("sales"),
        "produkt" | "product" => Some("produkt"),
        _ => None,
    }
}

pub fn defaults_project(state: &State) -> Option<String> {
    let (screen, project, _) = origin(state);
    (screen == crate::Screen::Project).then(|| project.cloned()).flatten()
}

fn origin(state: &State) -> (crate::Screen, Option<&String>, Option<&str>) {
    state.compose.origin.as_ref().map_or_else(
        || (state.model.screen, state.model.project.as_ref(), None),
        |(screen, project, side)| (*screen, project.as_ref(), *side),
    )
}

fn product<'a>(state: &'a State, slug: Option<&str>) -> Option<&'a crate::api::Project> {
    let slug = slug?;
    state
        .model
        .data
        .as_ref()?
        .projects
        .iter()
        .find(|project| project.slug == slug && project.tier.as_deref() == Some("produkt"))
}

pub fn is_product(state: &State, slug: Option<&str>) -> bool {
    product(state, slug).is_some()
}

pub fn effective(state: &State) -> NewTask {
    let form = &state.compose;
    let data = state.model.data.as_ref();
    let mut inline_person = None;
    let mut inline_project = None;
    let mut inline_side = None;
    let mut inline_priority = None;
    let title: Vec<_> = state
        .title
        .text
        .split_whitespace()
        .filter(|part| {
            let Some((field, word)) = token_field(part) else {
                return true;
            };
            let word = word.to_lowercase();
            match field {
                Field::Person
                    if data.is_some_and(|d| {
                        d.actors
                            .iter()
                            .any(|a| a.handle == word && a.disabled_at.is_none())
                    }) =>
                {
                    inline_person = Some(word);
                }
                Field::Project
                    if data.is_some_and(|d| d.projects.iter().any(|p| p.slug == word)) =>
                {
                    inline_project = Some(word);
                }
                Field::Side if side(&word).is_some() => {
                    inline_side = side(&word).map(str::to_string)
                }
                Field::Priority if priority(&word).is_some() => inline_priority = priority(&word),
                _ => return true,
            }
            false
        })
        .collect();
    let mut person = form.person.clone().unwrap_or_else(|| {
        inline_person.or_else(|| {
            (origin(state).0 != crate::Screen::Pinnwand)
                .then(|| data.map(|d| d.me.handle.clone()))
                .flatten()
        })
    });
    let weight = form.weight.as_deref().unwrap_or("easy");
    if weight == "hard"
        && data.is_some_and(|d| {
            person.as_ref().is_some_and(|handle| {
                d.actors
                    .iter()
                    .any(|actor| &actor.handle == handle && actor.agent())
            })
        })
    {
        person = data.map(|d| d.me.handle.clone());
    }
    let project = form
        .project
        .clone()
        .unwrap_or_else(|| inline_project.or_else(|| defaults_project(state)));
    let side = product(state, project.as_deref()).map(|product| {
        form.side
            .clone()
            .or(inline_side)
            .or_else(|| {
                let (screen, slug, side) = origin(state);
                (screen == crate::Screen::Project && slug == Some(&product.slug))
                    .then_some(side)
                    .flatten()
                    .map(str::to_owned)
            })
            .or_else(|| product.focus.clone())
            .unwrap_or_else(|| "produkt".into())
    });
    let answers: Vec<_> = form
        .answers
        .iter()
        .map(|field| field.text.trim())
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .collect();
    NewTask {
        title: title.join(" "),
        body: (!form.body.text.trim().is_empty()).then(|| form.body.text.trim().into()),
        unassigned: person.is_none(),
        assignee: person,
        project,
        side,
        priority: Some(form.priority.or(inline_priority).unwrap_or_default()),
        weight: Some(weight.into()),
        due_on: form.due_on.clone(),
        options: (!answers.is_empty()).then_some(answers),
        status: Status::Todo,
    }
}

pub fn options(state: &State, field: Field) -> Vec<(String, Option<String>)> {
    let data = state.model.data.as_ref();
    let entry = |label: &str, value: &str| (label.into(), Some(value.into()));
    match field {
        Field::Person => {
            let hard = effective(state).weight.as_deref() == Some("hard");
            let mut list = vec![(messages::desktop_capture_nobody().into(), None)];
            if let Some(data) = data {
                for agent in [false, true] {
                    list.extend(
                        data.actors
                            .iter()
                            .filter(|a| a.agent() == agent && a.disabled_at.is_none())
                            .map(|a| {
                                if agent && hard {
                                    (
                                        messages::desktop_capture_assignee_hard(a.display()),
                                        Some("__disabled".into()),
                                    )
                                } else if a.id == data.me.id {
                                    (messages::desktop_capture_assign_to_me(a.display()), Some(a.handle.clone()))
                                } else {
                                    (a.display().into(), Some(a.handle.clone()))
                                }
                            }),
                    );
                }
            }
            list
        }
        Field::Project => [(messages::desktop_capture_no_project().into(), None)]
            .into_iter()
            .chain(
                data.into_iter()
                    .flat_map(|d| d.projects.iter())
                    .map(|p| (p.name.clone(), Some(p.slug.clone()))),
            )
            .collect(),
        Field::Side => vec![entry(messages::labels_side_sales(), "sales"), entry(messages::labels_side_product(), "produkt")],
        Field::Weight => vec![
            entry(messages::labels_weight_easy(), "easy"),
            entry(messages::labels_weight_hard(), "hard"),
            entry(messages::labels_weight_big(), "big"),
        ],
        Field::Priority => vec![
            entry(messages::labels_priority_low(), "low"),
            entry(messages::labels_priority_mid(), "mid"),
            entry(messages::labels_priority_high(), "high"),
        ],
        Field::Due => {
            let mut dates = crate::views::due_options();
            dates.push(entry(messages::desktop_capture_enter_date(), "__custom"));
            dates
        }
    }
}

pub fn suggestions(state: &State) -> Vec<(String, String)> {
    if !state.title.focused || state.compose.suppress.as_ref() == Some(&state.title.text) {
        return Vec::new();
    }
    let Some(token) = active_token(&state.title) else {
        return Vec::new();
    };
    let query = state.title.text[token.start + 1..token.end].to_lowercase();
    let aliases = |value: &str| match value {
        "high" => "hoch",
        "mid" => "mittel",
        "low" => "niedrig",
        "produkt" => "product",
        "sales" => "marketing",
        _ => "",
    };
    options(state, token.field)
        .into_iter()
        .filter_map(|(caption, value)| {
            let value = value?;
            (value != "__disabled"
                && (value.contains(&query)
                    || caption.to_lowercase().contains(&query)
                    || aliases(&value).contains(&query)))
            .then_some((caption, value))
        })
        .take(5)
        .collect()
}

impl State {
    pub fn choose_compose_field(&mut self, field: Field, value: Option<String>, tx: &mut Tx) {
        let removing_agent = field == Field::Weight
            && value.as_deref() == Some("hard")
            && effective(self).assignee.as_ref().is_some_and(|handle| {
                self.model.data.as_ref().is_some_and(|data| {
                    data.actors
                        .iter()
                        .any(|actor| &actor.handle == handle && actor.agent())
                })
            });
        let form = &mut self.compose;
        match field {
            Field::Person if value.as_deref() == Some("__disabled") => return,
            Field::Person => form.person = Some(value),
            Field::Project => {
                form.project = Some(value);
                if !is_product(self, effective(self).project.as_deref()) {
                    self.compose.side = None;
                }
            }
            Field::Side => form.side = value,
            Field::Weight => {
                self.compose.weight = value;
                if removing_agent {
                    self.compose.person =
                        Some(self.model.data.as_ref().map(|data| data.me.handle.clone()));
                }
            }
            Field::Priority => form.priority = value.as_deref().and_then(priority),
            Field::Due if value.as_deref() == Some("__custom") => {
                form.custom_due = true;
                form.due
                    .replace_text(form.due_on.as_deref().unwrap_or_default());
                tx.focus("compose-due-input", true);
                return;
            }
            Field::Due => {
                form.custom_due = false;
                form.due_on = value;
            }
        }
        tx.focus(field.key(), true);
    }

    pub fn apply_compose_due(&mut self, tx: &mut Tx) {
        let text = self.compose.due.text.clone();
        self.date_field(crate::api::DateTarget::Compose, &text, tx);
    }

    pub fn accept_compose_token(&mut self, index: usize, tx: &mut Tx) {
        let Some(token) = active_token(&self.title) else {
            return;
        };
        let Some((_, value)) = suggestions(self).into_iter().nth(index) else {
            return;
        };
        self.choose_compose_field(token.field, Some(value), tx);
        let before = self.title.text[..token.start].trim_end();
        let after = self.title.text[token.end..].trim_start();
        let prefix = if before.is_empty() {
            String::new()
        } else {
            format!("{before} ")
        };
        let at = prefix.len();
        self.title.replace_text_recorded(format!("{prefix}{after}"));
        self.title.set_selection(at, at);
        self.compose.suggest = 0;
        tx.focus("composer-input", true);
    }

    pub fn composer_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.picker.is_some() || tx.focused() != Some("composer-input") {
            return false;
        }
        let count = suggestions(self).len();
        if count == 0 {
            return false;
        }
        match event.key {
            Key::Down => self.compose.suggest = (self.compose.suggest + 1) % count,
            Key::Up => self.compose.suggest = (self.compose.suggest + count - 1) % count,
            Key::Enter | Key::Tab if !event.mods.shift => {
                self.accept_compose_token(self.compose.suggest.min(count - 1), tx)
            }
            Key::Escape => self.compose.suppress = Some(self.title.text.clone()),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{api::Api, mock::Mock};

    #[test]
    fn resolves_only_known_tokens_and_defaults_from_the_screen() {
        let mut state = State::new();
        state.model.data = Mock::new().snapshot().ok();
        state.model.show(crate::Screen::Pinnwand);
        state.title.text = "Pilot #farnquadrat /marketing !HIGH @unbekannt".into();
        let task = effective(&state);
        assert_eq!(task.title, "Pilot @unbekannt");
        assert_eq!(task.project.as_deref(), Some("farnquadrat"));
        assert_eq!(task.side.as_deref(), Some("sales"));
        assert_eq!(task.priority, Some(Priority::High));
        assert!(task.unassigned);
        assert!(task.payload()["assignee"].is_null());
    }

    #[test]
    fn keeps_a_persons_long_title_and_details_whole() {
        let mut state = State::new();
        let mut mock = Mock::new();
        state.model.data = mock.snapshot().ok();
        let title = ["Rückruf"; 25].join(" ");
        let body = "Ablauf".repeat(250);
        state.title.text = title.clone();
        state.compose.body.text = body.clone();
        mock.edit(crate::api::Edit::Create(effective(&state))).unwrap();
        let task = mock.data_mut().tasks.iter().find(|task| task.title == title).unwrap();
        assert_eq!(task.title.chars().count(), 199);
        assert_eq!(task.body.as_deref().map(|body| body.chars().count()), Some(1500));
    }
}
