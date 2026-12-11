use crate::i18n::messages;
use crate::api::{InboxAction, InboxItem, InboxKind, Priority, Project, Snapshot, Status, Task};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Screen {
    #[default]
    Today,
    Pinnwand,
    Inbox,
    Backlog,
    Project,
    Alle,
    Team,
    Verlauf,
    Wiki,
    Agents,
    Keys,
    Meetings,
    Projects,
    Zeit,
    Ideen,
    Asse,
}

impl Screen {
    pub const NAV: [Screen; 5] = [Screen::Today, Screen::Pinnwand, Screen::Inbox, Screen::Backlog, Screen::Zeit];
    pub const MORE: [Screen; 9] = [Screen::Alle, Screen::Team, Screen::Verlauf, Screen::Wiki, Screen::Agents, Screen::Keys, Screen::Projects, Screen::Ideen, Screen::Asse];
    // Meetings has no rail entry and no palette command, as on the web: it opens from Settings
    // (Workspace, for owners), a meeting's Inbox card, a link and a pasted transcript.

    pub fn area(self) -> Option<&'static str> {
        match self {
            Self::Wiki => Some("wiki"),
            Self::Zeit => Some("time"),
            Self::Keys => Some("keys"),
            Self::Meetings => Some("meetings"),
            Self::Ideen => Some("ideas"),
            Self::Asse => Some("asse"),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Today => crate::i18n::messages::nav_today(),
            Self::Pinnwand => crate::i18n::messages::nav_pinboard(),
            Self::Inbox => crate::i18n::messages::nav_inbox(),
            Self::Backlog => crate::i18n::messages::nav_backlog(),
            Self::Project => crate::i18n::messages::rail_project(),
            Self::Alle => crate::i18n::messages::rail_all_tasks(),
            Self::Team => crate::i18n::messages::nav_team(),
            Self::Verlauf => crate::i18n::messages::nav_history(),
            Self::Wiki => crate::i18n::messages::nav_wiki(),
            Self::Agents => crate::i18n::messages::nav_agents(),
            Self::Keys => crate::i18n::messages::nav_keys(),
            Self::Meetings => crate::i18n::messages::nav_meetings(),
            Self::Projects => crate::i18n::messages::nav_projects(),
            Self::Ideen => crate::i18n::messages::nav_ideas(),
            Self::Zeit => crate::i18n::messages::nav_time(),
            Self::Asse => crate::i18n::messages::nav_aces(),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Today => "today",
            Self::Pinnwand => "pinnwand",
            Self::Inbox => "inbox",
            Self::Backlog => "backlog",
            Self::Project => "project",
            Self::Alle => "alle",
            Self::Team => "team",
            Self::Verlauf => "verlauf",
            Self::Wiki => "wiki",
            Self::Agents => "agents",
            Self::Keys => "schluessel",
            Self::Meetings => "meetings",
            Self::Projects => "projekte",
            Self::Ideen => "ideen",
            Self::Zeit => "zeit",
            Self::Asse => "asse",
        }
    }

    /// The matching page of the web app, for "Im Browser öffnen".
    pub fn path(self) -> &'static str {
        match self {
            Self::Today => "/",
            Self::Pinnwand => "/pinnwand",
            Self::Inbox => "/inbox",
            Self::Backlog => "/backlog",
            Self::Project => "/projekte",
            Self::Alle => "/alle",
            Self::Team => "/team",
            Self::Verlauf => "/verlauf",
            Self::Wiki => "/wiki",
            Self::Agents => "/agents",
            Self::Keys => "/schluessel",
            Self::Meetings => "/meetings",
            Self::Projects => "/projekte",
            Self::Ideen => "/ideen",
            Self::Zeit => "/zeit",
            Self::Asse => "/asse",
        }
    }

    /// Screens whose content is a selectable task list.
    pub fn lists_tasks(self) -> bool {
        matches!(
            self,
            Self::Today | Self::Pinnwand | Self::Backlog | Self::Project | Self::Alle
        )
    }
}

/// The filters of "Alle Aufgaben". `None` shows everything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub person: Option<String>,
    pub project: Option<String>,
    pub weight: Option<&'static str>,
    pub priority: Option<Priority>,
    pub tag: Option<String>,
    pub status: Option<Status>,
    pub show_done: bool,
    pub tier: Option<String>,
}

impl Filter {
    pub fn active(&self) -> bool {
        *self != Self::default()
    }
}

#[derive(Default)]
pub struct Model {
    pub data: Option<Snapshot>,
    pub screen: Screen,
    pub selected: usize,
    /// The project whose list `Screen::Project` shows.
    pub project: Option<String>,
    pub filter: Filter,
    pub board: bool,
    pub graph: bool,
    /// Inbox cards put back with "Später", in the order they were skipped.
    pub skipped: Vec<String>,
    /// The pile's order as last shown, so a refresh never reorders the cards a person sees.
    pub pile_order: Vec<String>,
    /// Cards that joined the pile after its first order: the only ones the waiting line names.
    pub late: Vec<String>,
    pub table: bool,
    pub sort: Option<(crate::list_tools::Column, bool)>,
    pub all_done: Vec<Task>,
}

impl Model {
    pub fn tasks(&self) -> Vec<&Task> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let project_ids = self.project_family(data);
        let mut tasks: Vec<_> = data
            .tasks
            .iter()
            .chain(self.all_done.iter().filter(|_| self.screen == Screen::Alle && !self.board
                && (self.filter.show_done || self.filter.status == Some(Status::Done))))
            .filter(|task| match self.screen {
                Screen::Today => {
                    data.mine(task)
                        && matches!(
                            task.status,
                            Status::Todo | Status::Doing | Status::Draft | Status::Review
                        )
                }
                // Like the web Backlog: the whole team's, unassigned work included.
                Screen::Backlog => task.status == Status::Backlog,
                Screen::Pinnwand => {
                    task.assignee.is_none()
                        && task.assignee_id.is_none()
                        && matches!(task.status, Status::Todo | Status::Backlog | Status::Doing)
                }
                Screen::Project => data
                    .project(task)
                    .is_some_and(|p| project_ids.contains(&p.id.as_str())),
                Screen::Alle => self.matches(data, task),
                _ => false,
            })
            .collect();
        if self.screen == Screen::Backlog {
            // As the web Backlog: soonest to expire first, then tasks with a deadline, by date.
            tasks.sort_by_key(|task| (self.group(task), task.due_on.clone(), task.expires_at, task.num));
        } else {
            tasks.sort_by_key(|task| (self.group(task), std::cmp::Reverse(task.priority), task.num));
        }
        if self.screen == Screen::Alle && self.table {
            if let Some(sort) = self.sort {
                tasks.sort_by(|a, b| crate::list_tools::compare(data, a, b, sort));
            }
        }
        tasks
    }

    /// Heute lists work first, then what waits for approval, then drafts. The Backlog lists
    /// expiring tasks first, then those with a deadline.
    pub fn group(&self, task: &Task) -> u8 {
        match (self.screen, task.status) {
            (Screen::Backlog, _) if task.due_on.is_some() => 1,
            (Screen::Today, Status::Review) => 1,
            (Screen::Today, Status::Draft) => 2,
            _ => 0,
        }
    }

    /// The heading above a group of [`Self::group`].
    pub fn group_title(&self, group: u8) -> &'static str {
        match (self.screen, group) {
            (Screen::Backlog, _) => messages::desktop_app_due_group(),
            (_, 1) => messages::labels_status_review(),
            _ => messages::desktop_app_draft_group(),
        }
    }

    fn matches(&self, data: &Snapshot, task: &Task) -> bool {
        let f = &self.filter;
        (self.board || f.status.is_none_or(|status| task.status == status))
        && f.tier.as_ref().is_none_or(|tier| data.project(task).is_some_and(|p| p.tier.as_ref() == Some(tier)))
        && f.person.as_ref().is_none_or(|handle| {
            if handle == "__none" { return task.assignee_id.is_none() && task.assignee.is_none(); }
            data.actor(task.assignee_id.as_deref(), task.assignee.as_deref())
                .is_some_and(|a| &a.handle == handle)
        }) && f.project.as_ref().is_none_or(|slug| {
            data.project(task).is_some_and(|p| {
                &p.slug == slug
                    || p.parent_id.as_ref().is_some_and(|parent| {
                        data.projects.iter().any(|q| &q.id == parent && &q.slug == slug)
                    })
            })
        }) && f
            .weight
            .is_none_or(|w| task.weight.as_deref().unwrap_or("easy") == w)
            && f.priority.is_none_or(|p| task.priority == p)
            && f.tag.as_ref().is_none_or(|tag| {
                task.tags.as_ref().is_some_and(|tags| tags.contains(tag))
            })
    }

    /// The current project and its subprojects.
    fn project_family<'a>(&self, data: &'a Snapshot) -> Vec<&'a str> {
        let Some(slug) = &self.project else {
            return Vec::new();
        };
        let Some(root) = data.projects.iter().find(|p| &p.slug == slug) else {
            return Vec::new();
        };
        std::iter::once(root.id.as_str())
            .chain(
                data.projects
                    .iter()
                    .filter(|p| p.parent_id.as_deref() == Some(root.id.as_str()))
                    .map(|p| p.id.as_str()),
            )
            .collect()
    }

    pub fn current_project(&self) -> Option<&Project> {
        let slug = self.project.as_ref()?;
        self.data.as_ref()?.projects.iter().find(|p| &p.slug == slug)
    }

    pub fn selected_task(&self) -> Option<Task> {
        self.tasks().get(self.selected).map(|t| (*t).clone())
    }

    /// The inbox in display order: skipped cards wait at the back.
    /// Whether "Neue Aufgabe" floats over the content: on task lists, not on the board.
    pub fn floats_pill(&self) -> bool {
        self.screen.lists_tasks() && !(self.screen == Screen::Alle && self.board)
    }

    /// The pile: the cards the server says wait for this person (`role`), in the order a person
    /// is working in (`pile_order`), cards that arrived since behind them in the shared order,
    /// skipped cards at the back. A submitted week is drawn by the time area above the pile.
    pub fn inbox(&self) -> Vec<&InboxItem> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let place = |item: &InboxItem| {
            self.pile_order.iter().position(|id| *id == item.id).unwrap_or(usize::MAX)
        };
        let pile = |item: &&InboxItem| !item.is_record() && !item.kind.is_time_kind();
        let mut cards: Vec<_> = data
            .items()
            .filter(pile)
            .filter(|item| !self.skipped.contains(&item.id))
            .collect();
        cards.sort_by(|a, b| {
            place(a).cmp(&place(b)).then_with(|| crate::requests::compare(a, b, data))
        });
        cards.extend(
            self.skipped
                .iter()
                .filter_map(|id| data.items().filter(pile).find(|item| &item.id == id)),
        );
        cards
    }

    /// An open request an agent waits on that arrived after the pile's first order (`late`) and
    /// sits behind a card it would sort before: behind one nobody waits on, or behind one with a
    /// later deadline. The quiet line above the pile names it and F brings it forward; nothing moves by
    /// itself. Not the card on top, not one put back with "Später". The earliest deadline first,
    /// as the web's `waitingBehind`.
    pub fn waiting_behind(&self) -> Option<&InboxItem> {
        let data = self.data.as_ref()?;
        let cards = self.inbox();
        cards
            .iter()
            .enumerate()
            .filter(|(index, card)| {
                crate::requests::waiting(card)
                    && self.late.contains(&card.id)
                    && !self.skipped.contains(&card.id)
                    && cards[..*index].iter().any(|ahead| crate::requests::compare(ahead, card, data).is_gt())
            })
            .map(|(_, card)| *card)
            .min_by(|a, b| crate::requests::compare(a, b, data))
    }

    /// Harvests, one row each under Notiert ("N Vorschläge aus der Ernte"): the source and its
    /// noted drafts, as the web's `batch`. Records, never in the pile or the count.
    pub fn harvests(&self) -> Vec<(String, Vec<&InboxItem>)> {
        let Some(data) = &self.data else { return Vec::new() };
        let mut rows: Vec<(String, Vec<&InboxItem>)> = Vec::new();
        for item in data.inbox.iter().filter(|item| item.is_record()) {
            let Some(source) = crate::requests::harvest(item) else { continue };
            match rows.iter_mut().find(|(s, _)| *s == source) {
                Some((_, items)) => items.push(item),
                None => rows.push((source, vec![item])),
            }
        }
        rows
    }

    /// How many cards wait for the person: what the rail, the Dock badge and the header count.
    /// The server's answer for every row (`waitingCards` in `inbox-cards.ts`): the cards whose
    /// role is `blocker`, a submitted week included, plus those past the server's limit
    /// (`waitingCount`), exactly what the web, push and `prime` count.
    pub fn waiting(&self) -> usize {
        self.data.as_ref().map_or(0, |data| {
            data.inbox.iter().filter(|item| !item.is_record()).count() + data.waiting_left
        })
    }

    /// What blocks nobody ("Notiert"): grouped by sender, then project, oldest first. Time
    /// records are listed by the time area, harvests as one row each.
    pub fn records(&self) -> Vec<&InboxItem> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let mut records: Vec<_> = data
            .inbox
            .iter()
            .filter(|item| {
                item.is_record() && !item.kind.is_time_kind() && crate::requests::harvest(item).is_none()
            })
            .collect();
        records.sort_by(|a, b| {
            let group = |item: &InboxItem| {
                (
                    crate::requests::sender(item, data).name().to_string(),
                    item.task.as_ref().and_then(|t| t.project.clone()).unwrap_or_default(),
                )
            };
            group(a).cmp(&group(b)).then_with(|| a.created_at.cmp(&b.created_at)).then_with(|| a.id.cmp(&b.id))
        });
        records
    }

    pub fn unskip(&mut self, id: &str) {
        self.skipped.retain(|other| other != id);
    }

    pub fn skip(&mut self, id: &str) {
        self.skipped.retain(|other| other != id);
        self.skipped.push(id.into());
    }

    pub fn select(&mut self, delta: isize) {
        self.selected = self.selected.saturating_add_signed(delta);
        self.clamp_selection();
    }

    pub fn clamp_selection(&mut self) {
        self.selected = self.selected.min(self.tasks().len().saturating_sub(1));
    }

    pub fn show(&mut self, screen: Screen) {
        if self.screen != screen {
            self.screen = screen;
            self.selected = 0;
        }
    }

    pub fn show_project(&mut self, slug: &str) {
        self.project = Some(slug.into());
        self.screen = Screen::Project;
        self.selected = 0;
    }

    pub fn replace(&mut self, mut snapshot: Snapshot) {
        if let Some(previous) = &self.data {
            let cached: std::collections::HashMap<_, _> = previous
                .tasks
                .iter()
                .filter(|task| task.body.is_some())
                .map(|task| (&task.id, task))
                .collect();
            for task in &mut snapshot.tasks {
                if task.body.is_none() {
                    if let Some(old) = cached
                        .get(&task.id)
                        .filter(|old| old.updated_at == task.updated_at)
                    {
                        task.body.clone_from(&old.body);
                    }
                }
            }
        }
        // A burst keeps the key it was first seen with while its drafts are taken (the server
        // anchors a stream on its oldest draft), so it never jumps in the pile.
        if let Some(previous) = &self.data {
            for card in snapshot.inbox.iter_mut().filter(|card| card.is_burst()) {
                if let Some(old) = previous.inbox.iter().find(|old| {
                    old.is_burst() && old.rows.iter().any(|row| card.rows.iter().any(|new| new.id == row.id))
                }) {
                    card.id.clone_from(&old.id);
                }
            }
        }
        // A request a link opened (`link_card`) stays until it is listed, or until its by-id
        // read after this refresh (`State::snapshot`) finds it settled or gone.
        snapshot.linked = self
            .data
            .as_ref()
            .and_then(|previous| previous.linked.clone())
            .filter(|linked| !snapshot.inbox.iter().any(|new| new.card == linked.card));
        self.skipped.retain(|id| snapshot.items().any(|item| &item.id == id));
        self.restore(Some(snapshot));
        // Nothing moves under the hands: cards keep their place, new ones join the end. A card
        // that left keeps its place too, so one brought back by undo is on top again.
        let fresh: Vec<String> = self
            .inbox()
            .iter()
            .map(|item| item.id.clone())
            .filter(|id| !self.pile_order.contains(id))
            .collect();
        if !self.pile_order.is_empty() {
            self.late.extend(fresh.iter().cloned());
            self.late.retain(|id| self.data.as_ref().is_some_and(|d| d.inbox.iter().any(|item| &item.id == id)));
        }
        self.pile_order.extend(fresh);
        if self.pile_order.len() > 2000 {
            self.pile_order.drain(..self.pile_order.len() - 2000);
        }
    }

    /// Swaps the data (a rollback, say) and keeps the selected task selected by id.
    pub fn restore(&mut self, data: Option<Snapshot>) {
        self.keeping_selection(|model| model.data = data);
    }

    /// Runs `change` and keeps the same task selected even when rows above it come or go. When
    /// the selected task itself leaves the list, the row that takes its place is selected.
    fn keeping_selection(&mut self, change: impl FnOnce(&mut Self)) {
        let selected = self.tasks().get(self.selected).map(|t| t.id.clone());
        change(self);
        if let Some(index) =
            selected.and_then(|id| self.tasks().iter().position(|task| task.id == id))
        {
            self.selected = index;
        }
        self.clamp_selection();
    }

    /// The workspace and project lists have independent limits. Keep project rows
    /// absent from the workspace snapshot available to the same selection and edit paths.
    pub fn include_project_tasks(&mut self, tasks: Vec<Task>) {
        self.keeping_selection(|model| {
            if let Some(data) = &mut model.data {
                let known: std::collections::HashSet<_> = data.tasks.iter().map(|task| task.id.clone()).collect();
                data.tasks.extend(tasks.into_iter().filter(|task| !known.contains(&task.id)));
            }
        });
    }

    pub fn update_task(&mut self, id: &str, change: impl FnOnce(&mut Task)) {
        self.keeping_selection(|model| {
            if let Some(task) = model
                .data
                .as_mut()
                .and_then(|d| d.tasks.iter_mut().find(|t| t.id == id))
            {
                change(task);
            }
        });
    }

    pub fn move_task(&mut self, id: &str, status: Status) {
        self.update_task(id, |task| task.status = status);
    }

    /// A request a link opened that waits but is not among the loaded cards (past the server's
    /// limit, say): the ordinary card, answered like any other. Returns its card id.
    pub fn link_card(&mut self, request: crate::requests::Request) -> String {
        let id = format!("link:{}", request.id);
        let item = InboxItem {
            id: id.clone(),
            kind: crate::api::InboxKind::Request,
            card: format!("request:{}", request.id),
            kind_name: "request".into(),
            from: request.from.clone(),
            from_kind: Some("agent".into()),
            created_at: Some(request.created_at.clone()),
            request: Some(Box::new(request)),
            ..InboxItem::default()
        };
        if let Some(data) = &mut self.data {
            data.linked = Some(item);
        }
        id
    }

    pub fn remove_card(&mut self, id: &str) {
        if let Some(data) = &mut self.data {
            data.inbox.retain(|item| item.id != id);
            data.linked = data.linked.take().filter(|item| item.id != id);
        }
        self.skipped.retain(|other| other != id);
    }

    /// A digest line settled in place: it shows as done at once, and the digest leaves the
    /// pile when no line is open any more (the server says so on the next refresh).
    pub fn settle_digest_line(&mut self, row: &str, line: &str) {
        let Some(data) = &mut self.data else { return };
        if let Some(digest) = data.inbox.iter_mut().find(|item| item.id == row).and_then(|item| item.digest.as_mut()) {
            if let Some(line) = digest.lines.iter_mut().find(|l| l.id == line) {
                line.resolved = true;
                line.resolution = Some(line.settled_as().into());
            }
        }
    }

    /// Some drafts of a burst were decided: they leave the card, which stays with the rest
    /// (and leaves when none is left).
    pub fn remove_rows(&mut self, card: &str, rows: &[String]) {
        let Some(data) = &mut self.data else { return };
        if let Some(item) = data.inbox.iter_mut().find(|item| item.id == card) {
            item.rows.retain(|row| !rows.contains(&row.id));
            if let Some(first) = item.rows.first().cloned() {
                item.task = first.task;
                item.from = first.from;
                return;
            }
        }
        self.remove_card(card);
    }
}

pub fn eyebrow(kind: InboxKind) -> &'static str {
    match kind {
        InboxKind::Assigned => messages::web_inbox_eyebrow_assigned(),
        InboxKind::Answer => messages::web_inbox_eyebrow_ask(),
        InboxKind::Draft => messages::web_inbox_eyebrow_draft(),
        InboxKind::Approval => messages::web_inbox_eyebrow_approval(),
        InboxKind::Expiry => messages::web_inbox_eyebrow_expiry(),
        InboxKind::Suggestion => messages::web_inbox_eyebrow_suggestion(),
        InboxKind::Mention => messages::web_inbox_eyebrow_mention(),
        InboxKind::TimeSubmitted => messages::web_inbox_week_eyebrow(),
        InboxKind::TimeRejected => messages::web_inbox_week_returned(),
        InboxKind::TimeReminder => messages::web_inbox_reminder_eyebrow(),
        InboxKind::TimeRunaway => messages::web_inbox_runaway_eyebrow(),
        InboxKind::TimeBudget => messages::web_inbox_budget_eyebrow(),
        InboxKind::Unknown | InboxKind::Notice => messages::web_inbox_notice_eyebrow(),
        InboxKind::Request => messages::inbox_link_eyebrow(),
        InboxKind::MemoryDigest => messages::web_inbox_memory_eyebrow(),
        InboxKind::KeyEnded => messages::web_inbox_key_ended_eyebrow(),
        InboxKind::AgentConnected => messages::web_inbox_agent_eyebrow(),
        InboxKind::DocChange => messages::web_inbox_doc_eyebrow(),
        InboxKind::Meeting => messages::web_inbox_meeting_eyebrow(),
        InboxKind::ExperimentDue => messages::web_inbox_eyebrow_experiment(),
        InboxKind::IdeaRevisit => messages::web_inbox_eyebrow_idea_revisit(),
        InboxKind::IdeaDraft | InboxKind::IdeaSuggestion => messages::web_inbox_eyebrow_idea_suggestion(),
    }
}

/// The status a card's action moves its task to, for the optimistic update.
pub fn inbox_status(kind: InboxKind, action: &InboxAction) -> Option<Status> {
    use InboxAction::{Accept, Drop, Later};
    use InboxKind::*;
    Some(match (kind, action) {
        (Draft, Accept) | (Approval, Drop) => Status::Todo,
        (Approval, Accept) => Status::Done,
        (Assigned | InboxKind::Answer, Later) => Status::Backlog,
        (Expiry | Draft, Drop) => Status::Trash,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(num: u32, status: Status, priority: Priority) -> Task {
        Task {
            id: num.to_string(),
            num,
            status,
            priority,
            assignee_id: Some("me".into()),
            ..Task::default()
        }
    }

    fn snapshot(tasks: Vec<Task>) -> Snapshot {
        Snapshot {
            me: crate::api::Actor {
                id: "me".into(),
                handle: "me".into(),
                ..Default::default()
            },
            tasks,
            ..Snapshot::default()
        }
    }

    #[test]
    fn priority_selection_and_rollback() {
        let snapshot = snapshot(vec![
            task(1, Status::Todo, Priority::Mid),
            task(2, Status::Doing, Priority::High),
            task(3, Status::Backlog, Priority::High),
            task(4, Status::Todo, Priority::Low),
        ]);
        let mut model = Model::default();
        model.replace(snapshot.clone());
        assert_eq!(
            model.tasks().iter().map(|t| t.num).collect::<Vec<_>>(),
            vec![2, 1, 4]
        );
        model.select(1);
        model.move_task("1", Status::Done);
        assert_eq!(model.selected, 1);
        model.replace(snapshot);
        assert_eq!(model.tasks().len(), 3);
        model.show(Screen::Backlog);
        assert_eq!(model.tasks()[0].num, 3);
    }

    #[test]
    fn pinnwand_shows_unassigned_open_tasks_only() {
        let mut free = task(5, Status::Todo, Priority::Mid);
        free.assignee_id = None;
        let mut done = task(6, Status::Done, Priority::Mid);
        done.assignee_id = None;
        let mut model = Model::default();
        model.replace(snapshot(vec![free, done, task(7, Status::Todo, Priority::Mid)]));
        model.show(Screen::Pinnwand);
        assert_eq!(model.tasks().iter().map(|t| t.num).collect::<Vec<_>>(), vec![5]);
    }

    #[test]
    fn skipped_cards_move_to_the_back() {
        let card = |id: &str| InboxItem {
            id: id.into(),
            kind: InboxKind::Draft,
            task: None,
            comment_id: None,
            from: None,
            from_kind: None,
            comment: None,
            patch: None,
            created_at: None,
            also: Vec::new(),
            title: None,
            time_week_id: None,
            week: None,
            week_actor: None,
            time_entry_id: None,
            request: None,
            ..Default::default()
        };
        let mut model = Model::default();
        let mut data = snapshot(vec![]);
        data.inbox = vec![card("a"), card("b"), card("c")];
        model.replace(data);
        model.skip("a");
        assert_eq!(
            model.inbox().iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            vec!["b", "c", "a"]
        );
    }

}
