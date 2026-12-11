use crate::i18n::{Lang, messages};
use crate::api::{
    self, ApiError, Outcome, Snapshot, Undo,
    time::*,
};
use chrono::{TimeDelta, Utc};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone)]
pub struct MockTime {
    pub settings: TimeSettings,
    pub preferences: TimePreferences,
    pub clients: Vec<ClientRecord>,
    pub entries: Vec<TimeEntry>,
    pub favourites: Vec<FavouriteRecord>,
    pub absences: Vec<AbsenceRecord>,
    pub dismissed_suggestions: HashSet<(String, String)>,
    pub kept_runaways: HashSet<String>,
    pub weeks: HashMap<(String, String), WeekApproval>,
    pub templates: HashMap<(String, String), Vec<(Option<String>, Option<u32>)>>,
    pub next_id: u32,
    /// Hand-offs that hold entries for an invoice task.
    pub claims: Vec<MockClaim>,
    /// Tests only: the n-th add of a batch commits, but its reply is lost.
    pub lose_add_reply: Option<usize>,
    /// Suggestion fingerprints already booked: a repeat returns the entry, like the server.
    pub booked_suggestions: HashSet<String>,
    undo: Vec<MockTimeUndo>,
}

#[derive(Clone, Debug)]
pub struct MockClaim {
    pub id: String,
    pub num: u32,
    pub title: String,
    pub ids: Vec<String>,
}

#[derive(Clone)]
struct MockTimeUndo {
    settings: TimeSettings,
    preferences: TimePreferences,
    clients: Vec<ClientRecord>,
    entries: Vec<TimeEntry>,
    favourites: Vec<FavouriteRecord>,
    absences: Vec<AbsenceRecord>,
    weeks: HashMap<(String, String), WeekApproval>,
    templates: HashMap<(String, String), Vec<(Option<String>, Option<u32>)>>,
    claims: Vec<MockClaim>,
}

impl MockTime {
    pub fn seed(data: &mut Snapshot) -> Self {
        let now = Utc::now();
        let zone = DEFAULT_ZONE;
        let today = local_date_utc(now, zone);
        let this_week = monday(&today);
        let prev_week = plus_days(&this_week, -7);

        let pottery_client = ClientRecord {
            id: "client-flockentakt".into(),
            name: "Töpferei Flockentakt".into(), // i18n-ignore: fixture identifier, proper name, or wire value
            note: Some(messages::desktop_mock_time_client_services().into()),
            address: Some("Glutbogenweg A\nDEMO-01 Demodorf".into()), // i18n-ignore: fixture identifier, proper name, or wire value
            rounding_minutes: Some(15),
            archived_at: None,
        };
        let theatre_client = ClientRecord {
            id: "client-flimmerhut".into(),
            name: "Bühne Flimmerhut".into(), // i18n-ignore: fixture identifier, proper name, or wire value
            note: Some(messages::desktop_mock_time_client_pilot().into()),
            address: Some("Flimmerhutweg B\nDEMO-02 Demobühne".into()), // i18n-ignore: fixture identifier, proper name, or wire value
            rounding_minutes: None,
            archived_at: None,
        };
        let clients = vec![pottery_client.clone(), theatre_client.clone()];

        // Enrich mock projects and actors with realistic rates & budgets
        for actor in &mut data.actors {
            actor.signed_in = true;
            if actor.kind == "human" {
                actor.hourly_rate_cents = Some(match actor.handle.as_str() {
                    "toni" => 15000,
                    "jonas" => 13500,
                    "mara" => 12500,
                    _ => 11500,
                });
                actor.cost_rate_cents = Some(7500);
                // No weekly target by default for Toni; Jonas has explicit target hours
                actor.daily_capacity_minutes = if actor.handle == "jonas" { Some(480) } else { None };
            }
        }
        for project in &mut data.projects {
            match project.slug.as_str() {
                "flockentakt" | "flockentakt-brennplan" => {
                    project.billable = true;
                    project.hourly_rate_cents = Some(14500);
                    project.budget_minutes = Some(2400);
                    project.budget_cents = None;
                    project.budget_monthly = false;
                    project.client_id = Some(pottery_client.id.clone());
                    project.client = Some(ProjectClient {
                        id: pottery_client.id.clone(),
                        name: pottery_client.name.clone(),
                    });
                }
                "farnquadrat" => {
                    project.billable = true;
                    project.hourly_rate_cents = Some(13000);
                    project.budget_minutes = Some(3600);
                    project.budget_cents = Some(400_000);
                    project.budget_monthly = true;
                    project.client_id = Some(theatre_client.id.clone());
                    project.client = Some(ProjectClient {
                        id: theatre_client.id.clone(),
                        name: theatre_client.name.clone(),
                    });
                }
                _ => {
                    project.billable = false;
                }
            }
        }

        let settings = TimeSettings {
            currency: "EUR".into(), // i18n-ignore: fixture identifier, proper name, or wire value
            default_rate_cents: Some(12000),
            rounding_minutes: 6,
            rounding_mode: "up".into(),
            daily_capacity_minutes: 480,
            workdays: vec![1, 2, 3, 4, 5],
            week_start: 1,
            require_project: false,
            require_description: false,
            locked_until: None,
            company_name: Some("Papierrondell Demowerkstatt".into()), // i18n-ignore: fixture identifier, proper name, or wire value
            company_address: Some("Faltbogenplatz C\nDEMO-03 Kulissendorf".into()), // i18n-ignore: fixture identifier, proper name, or wire value
            timezone: zone.into(),
            holiday_state: Some("BE".into()), // i18n-ignore: fixture identifier, proper name, or wire value
        };
        let preferences = TimePreferences {
            actor: data.me.handle.clone(),
            workspace_holiday_state: Some("BE".into()), // i18n-ignore: fixture identifier, proper name, or wire value
            reminder_enabled: true,
            work_start: "09:00".into(),
            work_end: "18:00".into(),
            reminder_after_minutes: 45,
            reminder_max_per_day: 3,
            cutoff_time: Some("19:00".into()),
            long_run_minutes: 600,
            holiday_state: None,
            effective_holiday_state: "BE".into(), // i18n-ignore: fixture identifier, proper name, or wire value
            target_minutes: None,
        };

        let make_iso = |day: &str, hh: &str| {
            date_time_iso(&format!("{day}T{hh}"), zone, false, true)
                .unwrap_or_else(|_| now.to_rfc3339())
        };
        let entry = |id: &str,
                     person_handle: &str,
                     project_slug: Option<&str>,
                     task_num: Option<u32>,
                     desc: &str,
                     start: String,
                     end: Option<String>,
                     billable: bool,
                     invoice_ref: Option<&str>| {
            build_entry(
                data,
                &clients,
                &settings,
                id.into(),
                person_handle,
                project_slug,
                task_num,
                desc.into(),
                start,
                end,
                billable,
                invoice_ref.map(Into::into),
                invoice_ref.map(|_| now.to_rfc3339()),
                "manual",
            )
        };

        // Always put entries on days <= today so cell edits & calendar look right
        let d0 = today.clone();
        let d1 = if weekday(&today) > 1 {
            plus_days(&today, -1)
        } else {
            plus_days(&today, -3)
        };
        let d2 = plus_days(&this_week, 0);
        let p_mon = prev_week.clone();
        let p_tue = plus_days(&prev_week, 1);

        let mara_start = (now - TimeDelta::minutes(47)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

        let entries = vec![
            entry(
                "te-1",
                "toni",
                Some("farnquadrat"),
                Some(48),
                messages::desktop_mock_time_prepare_pilot(),
                make_iso(&d0, "08:30"),
                Some(make_iso(&d0, "10:15")),
                true,
                None,
            ),
            entry(
                "te-2",
                "toni",
                Some("flockentakt"),
                Some(51),
                messages::desktop_mock_time_handover_notes(),
                make_iso(&d0, "10:30"),
                Some(make_iso(&d0, "12:00")),
                true,
                None,
            ),
            entry(
                "te-3",
                "toni",
                Some("firma"),
                None,
                messages::desktop_mock_time_week_planning(),
                make_iso(&d1, "09:00"),
                Some(make_iso(&d1, "10:30")),
                false,
                None,
            ),
            entry(
                "te-4",
                "toni",
                Some("flockentakt"),
                Some(55),
                messages::desktop_mock_time_portal_proposal(),
                make_iso(&d1, "11:00"),
                Some(make_iso(&d1, "13:30")),
                true,
                None,
            ),
            entry(
                "te-5",
                "jonas",
                Some("flockentakt"),
                Some(55),
                messages::desktop_mock_time_scope_and_pricing(),
                make_iso(&d2, "09:00"),
                Some(make_iso(&d2, "12:00")),
                true,
                None,
            ),
            entry(
                "te-6",
                "mara",
                Some("flockentakt-brennplan"),
                Some(39),
                messages::desktop_mock_time_privacy_review(),
                mara_start,
                None,
                true,
                None,
            ),
            entry(
                "te-7",
                "lea",
                Some("glutbogen"),
                Some(46),
                messages::desktop_mock_time_csv_parser(),
                make_iso(&d2, "10:00"),
                Some(make_iso(&d2, "12:30")),
                false,
                None,
            ),
            entry(
                "te-8",
                "toni",
                Some("flockentakt"),
                Some(51),
                messages::desktop_mock_time_architecture_workshop(),
                make_iso(&p_mon, "09:00"),
                Some(make_iso(&p_mon, "13:00")),
                true,
                Some("RE-2026-041"),
            ),
            entry(
                "te-9",
                "jonas",
                Some("farnquadrat"),
                Some(48),
                messages::desktop_mock_time_pilot_launch(),
                make_iso(&p_tue, "13:00"),
                Some(make_iso(&p_tue, "16:30")),
                true,
                None,
            ),
        ];

        let mut weeks = HashMap::new();
        weeks.insert(
            ("jonas".into(), prev_week.clone()),
            WeekApproval {
                id: "tw-jonas-prev".into(),
                week: prev_week,
                state: "submitted".into(),
                note: None,
                submitted_at: Some((now - TimeDelta::hours(6)).to_rfc3339()),
                decided_at: None,
            },
        );

        let favourites = vec![FavouriteRecord {
            id: "fav-1".into(),
            label: Some(messages::desktop_mock_time_proposal_favourite().into()),
            description: messages::desktop_mock_time_portal_proposal_short().into(),
            billable: Some(true),
            tags: Vec::new(),
            sort: 0,
            project: data.projects.iter().find(|p| p.slug == "flockentakt").map(|p| FavProject {
                id: p.id.clone(),
                slug: p.slug.clone(),
                name: p.name.clone(),
                billable: p.billable,
                tier: None,
                client: p.client.as_ref().map(|c| EntryClient {
                    id: c.id.clone(),
                    name: c.name.clone(),
                    address: None,
                }),
            }),
            task: data.tasks.iter().find(|t| t.num == 55).map(|t| FavTask {
                id: t.id.clone(),
                num: t.num,
                title: t.title.clone(),
            }),
        }];

        let mock = Self {
            settings,
            preferences,
            clients,
            entries,
            favourites,
            absences: Vec::new(),
            dismissed_suggestions: HashSet::new(),
            kept_runaways: HashSet::new(),
            weeks,
            templates: HashMap::new(),
            next_id: 20,
            claims: Vec::new(),
            lose_add_reply: None,
            booked_suggestions: HashSet::new(),
            undo: Vec::new(),
        };
        mock.sync_task_summaries(data);
        mock
    }

    fn snapshot_undo(&mut self) {
        self.undo.push(MockTimeUndo {
            settings: self.settings.clone(),
            preferences: self.preferences.clone(),
            clients: self.clients.clone(),
            entries: self.entries.clone(),
            favourites: self.favourites.clone(),
            absences: self.absences.clone(),
            weeks: self.weeks.clone(),
            templates: self.templates.clone(),
            claims: self.claims.clone(),
        });
    }

    pub fn undo(&mut self, data: &mut Snapshot) -> api::Result<()> {
        let Some(prev) = self.undo.pop() else {
            return Err(ApiError::local(messages::desktop_api_undo_unavailable()));
        };
        self.settings = prev.settings;
        self.preferences = prev.preferences;
        self.clients = prev.clients;
        self.entries = prev.entries;
        self.favourites = prev.favourites;
        self.absences = prev.absences;
        self.weeks = prev.weeks;
        self.templates = prev.templates;
        self.claims = prev.claims;
        self.sync_task_summaries(data);
        Ok(())
    }

    pub fn sync_task_summaries(&self, data: &mut Snapshot) {
        for task in data.tasks.iter_mut().chain(&mut data.done) {
            let mut total = 0i64;
            let mut by_actor: HashMap<String, i64> = HashMap::new();
            let mut timing = Vec::new();
            let mut running = Vec::new();
            for entry in &self.entries {
                if entry.task.as_ref().is_some_and(|t| t.num == task.num) {
                    if entry.ended_at.is_some() {
                        total += entry.seconds;
                        *by_actor.entry(entry.person.handle.clone()).or_insert(0) += entry.seconds;
                    } else {
                        timing.push(entry.person.handle.clone());
                        running.push(TaskRunningTimer {
                            actor: entry.person.handle.clone(),
                            started_at: entry.started_at.clone(),
                        });
                    }
                }
            }
            task.tracked_seconds = total;
            task.timing = timing;
            task.time = Some(TaskTimeSummary {
                seconds: total,
                by_actor,
                running,
            });
        }
    }

    fn owner(&self, data: &Snapshot) -> bool {
        data.me.role == "owner"
    }

    fn require_owner(&self, data: &Snapshot) -> api::Result<()> {
        if self.owner(data) {
            Ok(())
        } else {
            Err(ApiError::local(messages::desktop_mock_time_owner_only()))
        }
    }

    pub fn load(&self, data: &Snapshot, page: &TimePage) -> api::Result<TimeLoaded> {
        let now = Utc::now();
        let money = self.owner(data);
        Ok(match page {
            TimePage::Status => {
                let active = self
                    .entries
                    .iter()
                    .find(|e| e.person.handle == data.me.handle && e.ended_at.is_none())
                    .cloned()
                    .map(|e| strip_money(e, money));
                let runaway = active.as_ref().and_then(|e| {
                    if self.kept_runaways.contains(&e.id) {
                        return None;
                    }
                    let start = api::parse_time(&e.started_at)?;
                    let elapsed_min = (now.timestamp() - start.timestamp()) / 60;
                    if elapsed_min >= self.preferences.long_run_minutes {
                        let start_day = local_date(&e.started_at, &self.settings.timezone);
                        let suggested = iso_time_with_clock(
                            &start_day,
                            &self.preferences.work_end,
                            &self.settings.timezone,
                        )
                        .unwrap_or_else(|_| now.to_rfc3339());
                        Some(RunawayState {
                            reason: "long_run".into(),
                            cutoff_at: None,
                            suggested_end_at: suggested,
                            elapsed_minutes: elapsed_min,
                            long_run_minutes: self.preferences.long_run_minutes,
                            cutoff_time: self.preferences.cutoff_time.clone(),
                        })
                    } else {
                        None
                    }
                });
                TimeLoaded::Status(TimerStatus {
                    entry: active,
                    server_now: now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                    runaway,
                })
            }
            TimePage::Active => TimeLoaded::Active(
                self.entries
                    .iter()
                    .filter(|e| e.ended_at.is_none())
                    .cloned()
                    .map(|e| strip_money(e, money))
                    .collect(),
            ),
            TimePage::Settings => {
                let mut s = self.settings.clone();
                if !money {
                    s.default_rate_cents = None;
                }
                TimeLoaded::Settings(s)
            }
            TimePage::Clients => {
                let mut list = self.clients.clone();
                if !money {
                    for c in &mut list {
                        c.rounding_minutes = None;
                    }
                }
                list.sort_by(|a, b| a.name.cmp(&b.name));
                TimeLoaded::Clients(list)
            }
            TimePage::DayEntries { actor, week } => {
                let to = plus_days(week, 6);
                let q = ListQuery {
                    actor: Some(actor.clone()),
                    from: Some(week.clone()),
                    to: Some(to),
                    limit: 500,
                    ..Default::default()
                };
                TimeLoaded::Entries(self.query_list(data, &q, money))
            }
            TimePage::Week { actor, week } => {
                let handle = actor.as_deref().unwrap_or(&data.me.handle);
                TimeLoaded::Week(self.build_week(data, handle, week))
            }
            TimePage::ReviewWeek { actor, week }
            | TimePage::CardWeek { actor, week }
            | TimePage::InboxWeek { actor, week } => {
                TimeLoaded::Week(self.build_week(data, actor, week))
            }
            TimePage::TodayWeek { actor, week } => {
                TimeLoaded::Week(self.build_week(data, actor, week))
            }
            TimePage::HandInWeek(week) => {
                let me = data.me.handle.clone();
                TimeLoaded::Week(self.build_week(data, &me, week))
            }
            TimePage::Audit { actor, from, to } => {
                TimeLoaded::Audit(self.build_audit(data, actor.as_deref(), from, to))
            }
            TimePage::ReviewAudit { actor, week } | TimePage::StackAudit { actor, week } => {
                let to = plus_days(week, 6);
                TimeLoaded::Audit(self.build_audit(data, Some(actor), week, &to))
            }
            TimePage::Report(query) | TimePage::ReportChart(query) | TimePage::OpenByClient(query) => {
                TimeLoaded::Report(self.build_report(query, money))
            }
            TimePage::ReportDrill(query) | TimePage::BillingOpen(query) | TimePage::LastWeekDay(query) => {
                TimeLoaded::Entries(self.query_list(data, query, money))
            }
            TimePage::Overview { from, to } => {
                self.require_owner(data)?;
                TimeLoaded::Overview(self.build_overview(data, from, to))
            }
            TimePage::TeamTasks { from, to } => {
                let q = ReportQuery {
                    from: from.clone(),
                    to: to.clone(),
                    group_by: vec!["task".into()],
                    person: None,
                    project: None,
                    client: None,
                    task: None,
                    billable: None,
                    invoiced: None,
                };
                TimeLoaded::Report(self.build_report(&q, money))
            }
            TimePage::FindingEntries(ids) => {
                let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
                let entries = self
                    .entries
                    .iter()
                    .filter(|e| set.contains(e.id.as_str()))
                    .cloned()
                    .map(|e| strip_money(e, money))
                    .collect();
                TimeLoaded::Entries(TimeListPage { entries, before: None })
            }
            TimePage::Invoices => {
                self.require_owner(data)?;
                let mut by_ref: BTreeMap<String, (String, i64)> = BTreeMap::new();
                for e in &self.entries {
                    if let Some(ref inv) = e.invoice_ref {
                        let entry = by_ref
                            .entry(inv.clone())
                            .or_insert_with(|| (e.invoiced_at.clone().unwrap_or_else(|| now.to_rfc3339()), 0));
                        entry.1 += e.amount_cents.unwrap_or(0);
                    }
                }
                let list = by_ref
                    .into_iter()
                    .map(|(r, (at, cents))| InvoiceSummary {
                        r#ref: r,
                        invoiced_at: at,
                        amount_cents: cents,
                    })
                    .collect();
                TimeLoaded::Invoices(list)
            }
            TimePage::TaskEntries(num) => {
                let q = ListQuery {
                    actor: Some("*".into()),
                    task: Some(*num),
                    limit: 25,
                    ..Default::default()
                };
                TimeLoaded::Entries(self.query_list(data, &q, money))
            }
            TimePage::ProjectReport(slug, today) => {
                let q = ReportQuery {
                    from: "2000-01-01".into(),
                    to: today.clone(),
                    group_by: vec!["project".into()],
                    person: None,
                    project: Some(slug.clone()),
                    client: None,
                    task: None,
                    billable: None,
                    invoiced: None,
                };
                TimeLoaded::Report(self.build_report(&q, money))
            }
            TimePage::TaskSearch(query) => {
                let q = query.to_lowercase();
                let hits = data
                    .tasks
                    .iter()
                    .filter(|t| {
                        t.title.to_lowercase().contains(&q)
                            || t.reference().to_lowercase().contains(&q)
                            || t.num.to_string() == q
                    })
                    .take(6)
                    .map(|t| api::TaskHit {
                        num: t.num,
                        title: t.title.clone(),
                        status: t.status,
                    })
                    .collect();
                TimeLoaded::TaskHits(hits)
            }
            TimePage::Preferences => {
                let mut pref = self.preferences.clone();
                pref.actor = data.me.handle.clone();
                pref.workspace_holiday_state = self.settings.holiday_state.clone();
                pref.effective_holiday_state = pref
                    .holiday_state
                    .clone()
                    .or_else(|| self.settings.holiday_state.clone())
                    .unwrap_or_else(|| "BE".into()); // i18n-ignore: fixture identifier, proper name, or wire value
                TimeLoaded::Preferences(pref)
            }
            TimePage::Favourites => {
                let mut seen: HashSet<String> = HashSet::new();
                for f in &self.favourites {
                    seen.insert(format!(
                        "{}:{}:{}",
                        f.project.as_ref().map(|p| p.slug.as_str()).unwrap_or(""),
                        f.task.as_ref().map(|t| t.num.to_string()).unwrap_or_default(),
                        f.description.trim()
                    ));
                }
                let mut recents = Vec::new();
                for e in self.entries.iter().filter(|e| e.person.handle == data.me.handle) {
                    if recents.len() >= 6 {
                        break;
                    }
                    let key = format!(
                        "{}:{}:{}",
                        e.project.as_ref().map(|p| p.slug.as_str()).unwrap_or(""),
                        e.task.as_ref().map(|t| t.num.to_string()).unwrap_or_default(),
                        e.description.trim()
                    );
                    if !seen.insert(key) {
                        continue;
                    }
                    recents.push(RecentRecord {
                        entry_id: e.id.clone(),
                        description: e.description.clone(),
                        billable: e.billable,
                        tags: e.tags.clone(),
                        last_used_at: e.started_at.clone(),
                        project: e.project.as_ref().map(|p| FavProject {
                            id: p.id.clone(),
                            slug: p.slug.clone(),
                            name: p.name.clone(),
                            billable: e.billable,
                            tier: None,
                            client: e.client.clone(),
                        }),
                        task: e.task.as_ref().map(|t| FavTask {
                            id: t.id.clone(),
                            num: t.num,
                            title: t.title.clone(),
                        }),
                    });
                }
                let mut seen_proj = std::collections::HashSet::new();
                let mut recent_projects = Vec::new();
                for e in self.entries.iter().filter(|e| e.person.handle == data.me.handle) {
                    if recent_projects.len() >= 4 {
                        break;
                    }
                    if let Some(p) = &e.project {
                        if seen_proj.insert(p.slug.clone()) {
                            recent_projects.push(FavProject {
                                id: p.id.clone(),
                                slug: p.slug.clone(),
                                name: p.name.clone(),
                                billable: e.billable,
                                tier: None,
                                client: e.client.clone(),
                            });
                        }
                    }
                }
                TimeLoaded::Favourites(FavouritesResult {
                    actor: data.me.handle.clone(),
                    favourites: self.favourites.clone(),
                    recents,
                    projects: recent_projects,
                })
            }
            TimePage::Holidays(year) => {
                let state = self
                    .preferences
                    .holiday_state
                    .clone()
                    .or_else(|| self.settings.holiday_state.clone())
                    .unwrap_or_else(|| "BE".into()); // i18n-ignore: fixture identifier, proper name, or wire value
                let holidays = vec![
                    PublicHoliday { date: format!("{year}-01-01"), name: messages::desktop_time_holidays_new_year_in(Lang::De).into() },
                    PublicHoliday { date: format!("{year}-05-01"), name: messages::desktop_time_holidays_labour_day_in(Lang::De).into() },
                    PublicHoliday { date: format!("{year}-10-03"), name: messages::desktop_time_holidays_unity_day_in(Lang::De).into() },
                    PublicHoliday { date: format!("{year}-12-25"), name: messages::desktop_time_holidays_christmas_in(Lang::De).into() },
                    PublicHoliday { date: format!("{year}-12-26"), name: messages::desktop_time_holidays_boxing_day_in(Lang::De).into() },
                ];
                TimeLoaded::Holidays(HolidayResult {
                    year: *year,
                    state_name: german_state_name(&state).into(),
                    state,
                    holidays,
                })
            }
            TimePage::Absences { from, to, actor } => {
                let list = self
                    .absences
                    .iter()
                    .filter(|a| {
                        let actor_ok = match actor.as_deref() {
                            Some("*") => true,
                            Some(h) => a.person.handle == h,
                            None => a.person.handle == data.me.handle,
                        };
                        actor_ok && a.to_date >= *from && a.from_date <= *to
                    })
                    .cloned()
                    .collect();
                TimeLoaded::Absences(list)
            }
            TimePage::Balance { from, to, actor } => {
                let zone = self.settings.timezone.as_str();
                let state = self
                    .preferences
                    .holiday_state
                    .clone()
                    .or_else(|| self.settings.holiday_state.clone())
                    .unwrap_or_else(|| "BE".into()); // i18n-ignore: fixture identifier, proper name, or wire value
                let targets: Vec<&crate::api::Actor> = match actor.as_deref() {
                    Some("*") => data.actors.iter().filter(|a| a.kind == "human").collect(),
                    Some(h) => data.actors.iter().filter(|a| a.handle == h).collect(),
                    None => vec![&data.me],
                };
                let people = targets
                    .into_iter()
                    .map(|p| {
                        let tracked: i64 = self
                            .entries
                            .iter()
                            .filter(|e| {
                                e.person.handle == p.handle && {
                                    let d = local_date(&e.started_at, zone);
                                    d >= *from && d <= *to
                                }
                            })
                            .map(|e| e.seconds)
                            .sum();
                        let cap_min = p.daily_capacity_minutes.unwrap_or(self.settings.daily_capacity_minutes);
                        // Only the mock's own person can have target hours (own preferences).
                        let own_target = (p.handle == data.me.handle)
                            .then_some(self.preferences.target_minutes)
                            .flatten();
                        let target = own_target.unwrap_or(cap_min) * 60 * 5;
                        PersonBalance {
                            id: p.id.clone(),
                            handle: p.handle.clone(),
                            name: p.name.clone(),
                            state: state.clone(),
                            state_name: german_state_name(&state).into(),
                            daily_capacity_minutes: cap_min,
                            workdays: 5.0,
                            holiday_days: 0.0,
                            vacation_days: 0.0,
                            sick_days: 0.0,
                            other_absence_days: 0.0,
                            target_seconds: target,
                            tracked_seconds: tracked,
                            balance_seconds: tracked - target,
                            target: Some(own_target.is_some()),
                            holidays: Vec::new(),
                        }
                    })
                    .collect();
                TimeLoaded::Balance(BalanceResult {
                    from: from.clone(),
                    to: to.clone(),
                    timezone: zone.into(),
                    people,
                })
            }
            TimePage::Budgets => {
                let month = local_date_utc(now, &self.settings.timezone)
                    .get(..7)
                    .unwrap_or("2026-12")
                    .to_string();
                let mut projects = Vec::new();
                for p in &data.projects {
                    if p.budget_minutes.is_none() && p.budget_cents.is_none() {
                        continue;
                    }
                    let used_secs: i64 = self
                        .entries
                        .iter()
                        .filter(|e| e.project.as_ref().is_some_and(|ep| ep.slug == p.slug))
                        .map(|e| e.seconds)
                        .sum();
                    let used_cents: i64 = self
                        .entries
                        .iter()
                        .filter(|e| e.project.as_ref().is_some_and(|ep| ep.slug == p.slug))
                        .map(|e| e.amount_cents.unwrap_or(0))
                        .sum();
                    let h_pct = p.budget_minutes.filter(|m| *m > 0).map(|m| (used_secs as f64 / (m as f64 * 60.0)) * 100.0);
                    let m_pct = p.budget_cents.filter(|c| *c > 0).map(|c| (used_cents as f64 / c as f64) * 100.0);
                    let max_p = h_pct.unwrap_or(0.0).max(if money { m_pct.unwrap_or(0.0) } else { 0.0 });
                    let status = if max_p >= 100.0 {
                        "exceeded"
                    } else if max_p >= 90.0 {
                        "critical"
                    } else if max_p >= 75.0 {
                        "warning"
                    } else {
                        "ok"
                    };
                    projects.push(ProjectBudget {
                        id: p.id.clone(),
                        slug: p.slug.clone(),
                        name: p.name.clone(),
                        client_name: p.client.as_ref().map(|c| c.name.clone()),
                        monthly: p.budget_monthly,
                        period: if p.budget_monthly { month.clone() } else { "total".into() },
                        budget_minutes: p.budget_minutes,
                        used_seconds: used_secs,
                        hours_percent: h_pct,
                        status: status.into(),
                        alerts: Vec::new(),
                        budget_cents: money.then_some(p.budget_cents).flatten(),
                        used_cents: money.then_some(used_cents),
                        money_percent: money.then_some(m_pct).flatten(),
                        currency: money.then(|| self.settings.currency.clone()),
                    });
                }
                TimeLoaded::Budgets(BudgetsResult { month, projects })
            }
            TimePage::TodayEntries { actor, day } => {
                let q = ListQuery {
                    actor: Some(actor.clone()),
                    from: Some(day.clone()),
                    to: Some(day.clone()),
                    limit: 200,
                    ..Default::default()
                };
                TimeLoaded::Entries(self.query_list(data, &q, money))
            }
            TimePage::Parse { text, day, .. } => TimeLoaded::Parse(self.mock_parse(data, text, day)),
            TimePage::InvoiceDraft(client) => {
                self.require_owner(data)?;
                TimeLoaded::InvoiceDraft(self.mock_invoice_draft(client)?)
            }
            TimePage::SelectionDraft(ids) => {
                self.require_owner(data)?;
                TimeLoaded::InvoiceDraft(self.mock_selection_draft(ids)?)
            }
            TimePage::SuggestDay(date) => {
                let today = local_date_utc(now, &self.settings.timezone);
                let mut suggestions = Vec::new();
                if *date == today {
                    let fp = format!("task-48-{date}");
                    if !self.dismissed_suggestions.contains(&(date.clone(), fp.clone())) {
                        let start = iso_time_with_clock(date, "14:00", &self.settings.timezone)
                            .unwrap_or_else(|_| now.to_rfc3339());
                        let end = iso_time_with_clock(date, "15:00", &self.settings.timezone)
                            .unwrap_or_else(|_| now.to_rfc3339());
                        suggestions.push(DaySuggestion {
                            fingerprint: fp,
                            source_kind: "task_activity".into(),
                            title: messages::desktop_mock_time_pilot_invite_task().into(),
                            evidence: messages::desktop_mock_time_task_started().into(),
                            started_at: start,
                            ended_at: end,
                            seconds: 3600,
                            description: messages::desktop_mock_time_pilot_invite().into(),
                            billable: true,
                            project: data.projects.iter().find(|p| p.slug == "farnquadrat").map(|p| FavProject {
                                id: p.id.clone(),
                                slug: p.slug.clone(),
                                name: p.name.clone(),
                                billable: p.billable,
                                tier: None,
                                client: p.client.as_ref().map(|c| EntryClient {
                                    id: c.id.clone(),
                                    name: c.name.clone(),
                                    address: None,
                                }),
                            }),
                            task: data.tasks.iter().find(|t| t.num == 48).map(|t| FavTask {
                                id: t.id.clone(),
                                num: t.num,
                                title: t.title.clone(),
                            }),
                            dismissed: false,
                        });
                    }
                }
                TimeLoaded::Suggestions(DaySuggestionsResult {
                    date: date.clone(),
                    actor: data.me.handle.clone(),
                    providers: vec!["task_activity".into()],
                    suggestions,
                })
            }
        })
    }

    pub fn edit(&mut self, data: &mut Snapshot, edit: TimeEdit) -> api::Result<Outcome> {
        let now = Utc::now();
        let now_iso = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let zone = self.settings.timezone.clone();
        match edit {
            TimeEdit::Start {
                task,
                project,
                description,
                billable,
                at,
                from,
                favourite,
                previous_id,
                stop_description,
            } => {
                self.snapshot_undo();
                let started_at = at.unwrap_or_else(|| now_iso.clone());
                let current_id = self
                    .entries
                    .iter()
                    .find(|e| e.person.handle == data.me.handle && e.ended_at.is_none())
                    .map(|e| e.id.clone());
                if let Some(expected) = previous_id {
                    if expected != current_id {
                        return Err(ApiError::local(
                            messages::desktop_mock_time_refresh_changed_timer(),
                        ));
                    }
                }
                if let Some(running) = self
                    .entries
                    .iter_mut()
                    .find(|e| e.person.handle == data.me.handle && e.ended_at.is_none())
                {
                    if let Some(desc) = stop_description {
                        running.description = desc;
                    }
                    running.ended_at = Some(started_at.clone());
                    recalc_entry(running, &self.clients, &self.settings);
                }
                let fav = favourite
                    .as_deref()
                    .and_then(|id| self.favourites.iter().find(|f| f.id == id).cloned());
                let base = from.as_deref().and_then(|id| {
                    self.entries.iter().find(|e| e.id == id).cloned()
                });
                let resolved_task = task
                    .or_else(|| base.as_ref().and_then(|b| b.task.as_ref().map(|t| t.num)))
                    .or_else(|| fav.as_ref().and_then(|f| f.task.as_ref().map(|t| t.num)));
                let resolved_project = project
                    .or_else(|| {
                        resolved_task.and_then(|num| {
                            data.tasks
                                .iter()
                                .find(|t| t.num == num)
                                .and_then(|t| t.project.clone())
                        })
                    })
                    .or_else(|| base.as_ref().and_then(|b| b.project.as_ref().map(|p| p.slug.clone())))
                    .or_else(|| fav.as_ref().and_then(|f| f.project.as_ref().map(|p| p.slug.clone())));
                let default_billable = resolved_project
                    .as_deref()
                    .and_then(|slug| data.projects.iter().find(|p| p.slug == slug))
                    .map(|p| p.billable)
                    .unwrap_or(false);
                let resolved_billable = billable
                    .or_else(|| base.as_ref().map(|b| b.billable))
                    .or_else(|| fav.as_ref().and_then(|f| f.billable))
                    .unwrap_or(default_billable);
                let resolved_desc = description
                    .or_else(|| base.as_ref().map(|b| b.description.clone()))
                    .or_else(|| fav.as_ref().map(|f| f.description.clone()))
                    .unwrap_or_default();
                let id = format!("te-{}", self.next_id);
                self.next_id += 1;
                let created = build_entry(
                    data,
                    &self.clients,
                    &self.settings,
                    id,
                    &data.me.handle,
                    resolved_project.as_deref(),
                    resolved_task,
                    resolved_desc,
                    started_at,
                    None,
                    resolved_billable,
                    None,
                    None,
                    "timer",
                );
                self.entries.insert(0, created);
                self.sync_task_summaries(data);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::Stop { id, at, description } => {
                self.snapshot_undo();
                let running = self
                    .entries
                    .iter_mut()
                    .find(|e| e.person.handle == data.me.handle && e.ended_at.is_none())
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_time_timer_missing()))?;
                if let Some(expected) = id {
                    if running.id != expected {
                        return Err(ApiError::local(messages::desktop_mock_time_timer_changed()));
                    }
                }
                if let Some(desc) = description {
                    running.description = desc;
                }
                if self.settings.require_description && running.description.trim().is_empty() {
                    return Err(ApiError::local(messages::desktop_time_description_required()));
                }
                running.ended_at = Some(at.unwrap_or(now_iso));
                recalc_entry(running, &self.clients, &self.settings);
                self.sync_task_summaries(data);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::AddRaw(body) => {
                let text = |k: &str| body.get(k).and_then(Value::as_str).map(str::to_string);
                let suggestion = text("suggestion");
                if suggestion.as_ref().is_some_and(|fp| self.booked_suggestions.contains(fp)) {
                    return Ok(Outcome::default());
                }
                let project = text("project");
                let billable = body.get("billable").and_then(Value::as_bool).unwrap_or_else(|| {
                    project
                        .as_deref()
                        .and_then(|slug| data.projects.iter().find(|p| p.slug == slug))
                        .is_some_and(|p| p.billable)
                });
                self.edit(
                    data,
                    TimeEdit::Add {
                        project,
                        task: body.get("task").and_then(Value::as_u64).map(|n| n as u32),
                        description: text("description").unwrap_or_default(),
                        billable,
                        date: text("date"),
                        duration: text("duration"),
                        start: text("start"),
                        end: text("end"),
                        actor: text("actor"),
                    },
                )
                .inspect(|_| {
                    if let Some(fp) = suggestion {
                        self.booked_suggestions.insert(fp);
                    }
                })
            }
            TimeEdit::Add {
                project,
                task,
                description,
                billable,
                date,
                duration,
                start,
                end,
                actor,
            } => {
                self.snapshot_undo();
                let (started_at, ended_at) = if let (Some(s), Some(e)) = (start, end) {
                    (s, e)
                } else if let (Some(d), Some(dur)) = (date, duration) {
                    let secs = preview_duration(&dur)
                        .filter(|s| *s > 0)
                        .ok_or_else(|| ApiError::local(messages::desktop_mock_time_valid_duration_required()))?;
                    let today = local_date_utc(now, &zone);
                    if d == today {
                        let e = now;
                        let s = e - TimeDelta::seconds(secs);
                        (
                            s.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                            e.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                        )
                    } else {
                        let s_ms = midnight_ms(&d, &zone) + 9 * 3600_000;
                        (ms_to_iso(s_ms), ms_to_iso(s_ms + secs * 1000))
                    }
                } else {
                    return Err(ApiError::local(messages::desktop_mock_time_date_duration_required()));
                };
                if self.settings.require_project && project.is_none() && task.is_none() {
                    return Err(ApiError::local(messages::desktop_time_project_required()));
                }
                if self.settings.require_description && description.trim().is_empty() {
                    return Err(ApiError::local(messages::desktop_time_description_required()));
                }
                let handle = actor.as_deref().unwrap_or(&data.me.handle);
                let id = format!("te-{}", self.next_id);
                self.next_id += 1;
                let created = build_entry(
                    data,
                    &self.clients,
                    &self.settings,
                    id,
                    handle,
                    project.as_deref(),
                    task,
                    description,
                    started_at,
                    Some(ended_at),
                    billable,
                    None,
                    None,
                    "manual",
                );
                self.entries.insert(0, created);
                self.sync_task_summaries(data);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::Update {
                id,
                project,
                task,
                description,
                billable,
                start,
                end,
            } => {
                self.snapshot_undo();
                let idx = self
                    .entries
                    .iter()
                    .position(|e| e.id == id)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_time_entry_missing()))?;
                let mut e = self.entries[idx].clone();
                if let Some(proj) = project {
                    e.project = proj.and_then(|slug| {
                        data.projects.iter().find(|p| p.slug == slug).map(|p| EntryProject {
                            id: p.id.clone(),
                            slug: p.slug.clone(),
                            name: p.name.clone(),
                            archived_at: None,
                            budget_minutes: p.budget_minutes,
                        })
                    });
                    e.client = e.project.as_ref().and_then(|ep| {
                        data.projects
                            .iter()
                            .find(|p| p.id == ep.id)
                            .and_then(|p| p.client_id.as_ref())
                            .and_then(|cid| self.clients.iter().find(|c| &c.id == cid))
                            .map(|c| EntryClient {
                                id: c.id.clone(),
                                name: c.name.clone(),
                                address: c.address.clone(),
                            })
                    });
                }
                if let Some(t) = task {
                    e.task = t.and_then(|num| {
                        data.tasks.iter().chain(&data.done).find(|tk| tk.num == num).map(|tk| {
                            EntryTask {
                                id: tk.id.clone(),
                                num: tk.num,
                                title: tk.title.clone(),
                                weight: tk.weight.clone(),
                                done_at: None,
                                trashed_at: tk.trashed_at.clone(),
                            }
                        })
                    });
                }
                if let Some(desc) = description {
                    e.description = desc;
                }
                if let Some(b) = billable {
                    e.billable = b;
                }
                if let Some(s) = start {
                    e.started_at = s;
                }
                if let Some(en) = end {
                    e.ended_at = Some(en);
                }
                recalc_entry(&mut e, &self.clients, &self.settings);
                self.entries[idx] = e;
                self.sync_task_summaries(data);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::Delete(id) => {
                self.snapshot_undo();
                self.entries.retain(|e| e.id != id);
                self.sync_task_summaries(data);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::Split { id, at } => {
                self.snapshot_undo();
                let idx = self
                    .entries
                    .iter()
                    .position(|e| e.id == id)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_time_entry_missing()))?;
                let orig = self.entries[idx].clone();
                let s = api::parse_time(&orig.started_at)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_time_invalid_start()))?;
                let e = orig
                    .ended_at
                    .as_deref()
                    .and_then(api::parse_time)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_time_split_running()))?;
                let m = api::parse_time(&at)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_time_invalid_clock()))?;
                if m <= s || m >= e {
                    return Err(ApiError::local(
                        messages::desktop_mock_time_split_outside_entry(),
                    ));
                }
                let mut first = orig.clone();
                first.ended_at = Some(at.clone());
                recalc_entry(&mut first, &self.clients, &self.settings);
                let mut second = orig;
                second.id = format!("te-{}", self.next_id);
                self.next_id += 1;
                second.started_at = at;
                recalc_entry(&mut second, &self.clients, &self.settings);
                self.entries[idx] = first;
                self.entries.insert(idx + 1, second);
                self.sync_task_summaries(data);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::SetCell {
                actor,
                date,
                project,
                task,
                duration,
            } => {
                self.snapshot_undo();
                let handle = actor.as_deref().unwrap_or(&data.me.handle);
                let desired = preview_duration(&duration)
                    .ok_or_else(|| ApiError::local(messages::desktop_time_duration_required()))?;
                // Replace manual entries matching (actor, date, project, task)
                self.entries.retain(|e| {
                    !(e.person.handle == handle
                        && local_date(&e.started_at, &zone) == date
                        && e.project.as_ref().map(|p| p.slug.as_str()) == project.as_deref()
                        && e.task.as_ref().map(|t| t.num) == task
                        && e.ended_at.is_some()
                        && e.invoice_ref.is_none())
                });
                if desired > 0 {
                    let start_ms = midnight_ms(&date, &zone) + 9 * 3600_000;
                    let end_ms = start_ms + desired * 1000;
                    let billable = project
                        .as_deref()
                        .and_then(|slug| data.projects.iter().find(|p| p.slug == slug))
                        .map(|p| p.billable)
                        .unwrap_or(false);
                    let id = format!("te-{}", self.next_id);
                    self.next_id += 1;
                    let created = build_entry(
                        data,
                        &self.clients,
                        &self.settings,
                        id,
                        handle,
                        project.as_deref(),
                        task,
                        String::new(),
                        ms_to_iso(start_ms),
                        Some(ms_to_iso(end_ms)),
                        billable,
                        None,
                        None,
                        "manual",
                    );
                    self.entries.insert(0, created);
                }
                self.sync_task_summaries(data);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::CopyWeek { from, to, with_time } => {
                self.snapshot_undo();
                let handle = data.me.handle.clone();
                let src = self.build_week(data, &handle, &from);
                let list = self
                    .templates
                    .entry((handle.clone(), to.clone()))
                    .or_default();
                for row in &src.rows {
                    let pair = (
                        row.project.as_ref().map(|p| p.slug.clone()),
                        row.task.as_ref().map(|t| t.num),
                    );
                    if !list.contains(&pair) {
                        list.push(pair);
                    }
                    if with_time {
                        for (idx, &secs) in row.seconds.iter().enumerate() {
                            if secs > 0 {
                                let day = plus_days(&to, idx as i64);
                                let start_ms = midnight_ms(&day, &zone) + 9 * 3600_000;
                                let id = format!("te-{}", self.next_id);
                                self.next_id += 1;
                                let created = build_entry(
                                    data,
                                    &self.clients,
                                    &self.settings,
                                    id,
                                    &handle,
                                    row.project.as_ref().map(|p| p.slug.as_str()),
                                    row.task.as_ref().map(|t| t.num),
                                    String::new(),
                                    ms_to_iso(start_ms),
                                    Some(ms_to_iso(start_ms + secs * 1000)),
                                    false,
                                    None,
                                    None,
                                    "manual",
                                );
                                self.entries.insert(0, created);
                            }
                        }
                    }
                }
                self.sync_task_summaries(data);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::SubmitWeek(week) => {
                self.snapshot_undo();
                let handle = data.me.handle.clone();
                let id = format!("tw-{handle}-{week}");
                self.weeks.insert(
                    (handle, week.clone()),
                    WeekApproval {
                        id,
                        week,
                        state: "submitted".into(),
                        note: None,
                        submitted_at: Some(now_iso),
                        decided_at: None,
                    },
                );
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::ApproveWeek { actor, week, revision } => {
                self.require_owner(data)?;
                if revision.is_some_and(|seen| seen != self.week_revision(&actor, &week)) {
                    return Err(ApiError::local(messages::desktop_mock_time_refresh_changed_week()));
                }
                self.snapshot_undo();
                let key = (actor.clone(), week.clone());
                let entry = self.weeks.entry(key).or_insert_with(|| WeekApproval {
                    id: format!("tw-{actor}-{week}"),
                    week: week.clone(),
                    state: "submitted".into(),
                    note: None,
                    submitted_at: Some(now_iso.clone()),
                    decided_at: None,
                });
                entry.state = "approved".into();
                entry.decided_at = Some(now_iso);
                entry.note = None;
                data.inbox.retain(|i| !(i.week.as_deref() == Some(week.as_str()) && i.week_actor.as_deref() == Some(actor.as_str())));
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::RejectWeek { actor, week, note } => {
                self.require_owner(data)?;
                self.snapshot_undo();
                let key = (actor.clone(), week.clone());
                let entry = self.weeks.entry(key).or_insert_with(|| WeekApproval {
                    id: format!("tw-{actor}-{week}"),
                    week: week.clone(),
                    state: "submitted".into(),
                    note: None,
                    submitted_at: Some(now_iso.clone()),
                    decided_at: None,
                });
                entry.state = "rejected".into();
                entry.note = Some(note);
                entry.decided_at = Some(now_iso);
                data.inbox.retain(|i| !(i.week.as_deref() == Some(week.as_str()) && i.week_actor.as_deref() == Some(actor.as_str())));
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::ReopenWeek { actor, week } => {
                self.require_owner(data)?;
                self.snapshot_undo();
                if let Some(entry) = self.weeks.get_mut(&(actor, week)) {
                    entry.state = "open".into();
                    entry.decided_at = None;
                    entry.submitted_at = None;
                    entry.note = None;
                }
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::Invoice { r#ref, ids, revision } => {
                self.require_owner(data)?;
                if self.mock_selection_draft(&ids)?.revision != revision {
                    return Err(changed_since());
                }
                self.snapshot_undo();
                let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
                for e in &mut self.entries {
                    if wanted.contains(e.id.as_str()) {
                        e.invoice_ref = Some(r#ref.clone());
                        e.invoiced_at = Some(now_iso.clone());
                    }
                }
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::Uninvoice(r#ref) => {
                self.require_owner(data)?;
                self.snapshot_undo();
                for e in &mut self.entries {
                    if e.invoice_ref.as_deref() == Some(r#ref.as_str()) {
                        e.invoice_ref = None;
                        e.invoiced_at = None;
                    }
                }
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::ApproveMany(weeks) => {
                let mark = self.undo.len();
                let items = weeks
                    .into_iter()
                    .map(|w| (w.label, (w.actor, w.week, w.revision)))
                    .collect();
                let (report, _) = run_batch(items, |(actor, week, revision)| {
                    self.edit(data, TimeEdit::ApproveWeek { actor, week, revision }).map(|_| Vec::new())
                });
                // One step, one undo: keep only the state before the first approval.
                self.undo.truncate(mark + 1);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    time_batch: Some(report),
                    ..Outcome::default()
                })
            }
            TimeEdit::AddMany(items) => {
                let mark = self.undo.len();
                let mut sent = 0;
                let (report, _) = run_batch(items, |body| {
                    sent += 1;
                    let result = self.edit(data, TimeEdit::AddRaw(body)).map(|_| Vec::new());
                    // A test can lose the reply of the n-th add after it committed.
                    if result.is_ok() && self.lose_add_reply == Some(sent) {
                        return Err(ApiError::offline());
                    }
                    result
                });
                self.undo.truncate(mark + 1);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    time_batch: Some(report),
                    ..Outcome::default()
                })
            }
            TimeEdit::InvoiceDraft(body) => {
                self.require_owner(data)?;
                let r#ref = body["ref"].as_str().unwrap_or_default().trim().to_string();
                if r#ref.is_empty() || r#ref.starts_with('<') {
                    return Err(ApiError::local(messages::desktop_time_invoice_ref_required()));
                }
                let ids: Vec<String> = match body["claim"].as_str() {
                    Some(claim) => self
                        .claims
                        .iter()
                        .find(|c| c.id == claim || format!("Z-{}", c.num) == claim)
                        .map(|c| c.ids.clone())
                        .ok_or_else(|| ApiError::local(messages::desktop_mock_time_handover_gone()))?,
                    None => serde_json::from_value(body["ids"].clone()).unwrap_or_default(),
                };
                if self.mock_selection_draft(&ids)?.revision != body["revision"].as_str().unwrap_or_default() {
                    return Err(changed_since());
                }
                self.snapshot_undo();
                self.claims.retain(|c| !c.ids.iter().any(|id| ids.contains(id)));
                for e in &mut self.entries {
                    if ids.contains(&e.id) {
                        e.invoice_ref = Some(r#ref.clone());
                        e.invoiced_at = Some(now_iso.clone());
                    }
                }
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::Release(claim) => {
                self.require_owner(data)?;
                self.snapshot_undo();
                self.claims.retain(|c| c.id != claim && format!("Z-{}", c.num) != claim);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::UpdateSettings(payload) => {
                self.require_owner(data)?;
                self.snapshot_undo();
                if let Some(v) = payload.get("currency").and_then(Value::as_str) {
                    self.settings.currency = v.into();
                }
                if let Some(v) = payload.get("defaultRateCents") {
                    self.settings.default_rate_cents = v.as_i64();
                }
                if let Some(v) = payload.get("dailyCapacityMinutes").and_then(Value::as_i64) {
                    self.settings.daily_capacity_minutes = v;
                }
                if let Some(arr) = payload.get("workdays").and_then(Value::as_array) {
                    self.settings.workdays = arr
                        .iter()
                        .filter_map(|v| v.as_u64().map(|n| n as u8))
                        .collect();
                }
                if let Some(v) = payload.get("roundingMinutes").and_then(Value::as_i64) {
                    self.settings.rounding_minutes = v;
                }
                if let Some(v) = payload.get("roundingMode").and_then(Value::as_str) {
                    self.settings.rounding_mode = v.into();
                }
                if let Some(v) = payload.get("lockedUntil") {
                    self.settings.locked_until = v.as_str().map(Into::into);
                }
                if let Some(v) = payload.get("requireProject").and_then(Value::as_bool) {
                    self.settings.require_project = v;
                }
                if let Some(v) = payload.get("requireDescription").and_then(Value::as_bool) {
                    self.settings.require_description = v;
                }
                if let Some(v) = payload.get("companyName") {
                    self.settings.company_name = v.as_str().map(Into::into);
                }
                if let Some(v) = payload.get("holidayState") {
                    self.settings.holiday_state = v.as_str().map(Into::into);
                }
                if let Some(v) = payload.get("companyAddress") {
                    self.settings.company_address = v.as_str().map(Into::into);
                }
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::CreateClient {
                name,
                address,
                rounding_minutes,
            } => {
                self.require_owner(data)?;
                self.snapshot_undo();
                let id = format!("client-{}", self.next_id);
                self.next_id += 1;
                self.clients.push(ClientRecord {
                    id,
                    name,
                    note: None,
                    address,
                    rounding_minutes,
                    archived_at: None,
                });
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::UpdateClient {
                client,
                name,
                address,
                rounding_minutes,
            } => {
                self.require_owner(data)?;
                self.snapshot_undo();
                let row = self
                    .clients
                    .iter_mut()
                    .find(|c| c.id == client)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_time_client_missing()))?;
                row.name = name;
                row.address = address;
                row.rounding_minutes = rounding_minutes;
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::ArchiveClient { client, archived } => {
                self.require_owner(data)?;
                self.snapshot_undo();
                let row = self
                    .clients
                    .iter_mut()
                    .find(|c| c.id == client)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_time_client_missing()))?;
                row.archived_at = archived.then_some(now_iso);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::UpdatePersonTime {
                handle,
                hourly_rate_cents,
                cost_rate_cents,
                daily_capacity_minutes,
            } => {
                self.require_owner(data)?;
                if let Some(actor) = data.actors.iter_mut().find(|a| a.handle == handle) {
                    actor.hourly_rate_cents = hourly_rate_cents;
                    actor.cost_rate_cents = cost_rate_cents;
                    actor.daily_capacity_minutes = daily_capacity_minutes;
                }
                if data.me.handle == handle {
                    data.me.hourly_rate_cents = hourly_rate_cents;
                    data.me.cost_rate_cents = cost_rate_cents;
                    data.me.daily_capacity_minutes = daily_capacity_minutes;
                }
                Ok(Outcome::default())
            }
            TimeEdit::UpdateProjectTime {
                slug,
                client,
                billable,
                hourly_rate_cents,
                budget_minutes,
                budget_cents,
                budget_monthly,
            } => {
                if let Some(project) = data.projects.iter_mut().find(|p| p.slug == slug) {
                    project.billable = billable;
                    project.budget_minutes = budget_minutes;
                    if let Some(cents) = budget_cents {
                        project.budget_cents = cents;
                    }
                    if let Some(monthly) = budget_monthly {
                        project.budget_monthly = monthly;
                    }
                    if let Some(rate) = hourly_rate_cents {
                        project.hourly_rate_cents = rate;
                    }
                    project.client_id = client.clone();
                    project.client = client.as_ref().and_then(|cid| {
                        self.clients.iter().find(|c| &c.id == cid).map(|c| ProjectClient {
                            id: c.id.clone(),
                            name: c.name.clone(),
                        })
                    });
                }
                Ok(Outcome::default())
            }
            TimeEdit::ClearInbox(id) => {
                data.inbox.retain(|i| i.id != id);
                Ok(Outcome::default())
            }
            TimeEdit::Export(payload) => {
                let kind = payload.get("kind").and_then(Value::as_str).unwrap_or("summary");
                let format = payload.get("format").and_then(Value::as_str).unwrap_or("csv");
                let name = format!("{kind}-export.{format}");
                let text = messages::desktop_mock_time_csv_sample().to_string();
                Ok(Outcome {
                    time_export: Some(ExportFile {
                        file_id: "mock-export-1".into(),
                        name,
                        mime: match format {
                            "pdf" => "application/pdf",
                            "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                            _ => "text/csv; charset=utf-8", // i18n-ignore: fixture identifier, proper name, or wire value
                        }
                        .into(),
                        size: text.len(),
                        path: "/api/v1/files/mock-export-1".into(),
                        text: Some(text),
                    }),
                    ..Outcome::default()
                })
            }
            TimeEdit::UpdatePreferences(payload) => {
                self.snapshot_undo();
                if let Some(v) = payload.get("reminderEnabled").and_then(Value::as_bool) {
                    self.preferences.reminder_enabled = v;
                }
                if let Some(v) = payload.get("workStart").and_then(Value::as_str) {
                    self.preferences.work_start = v.into();
                }
                if let Some(v) = payload.get("workEnd").and_then(Value::as_str) {
                    self.preferences.work_end = v.into();
                }
                if let Some(v) = payload.get("reminderAfterMinutes").and_then(Value::as_i64) {
                    self.preferences.reminder_after_minutes = v;
                }
                if let Some(v) = payload.get("reminderMaxPerDay").and_then(Value::as_i64) {
                    self.preferences.reminder_max_per_day = v;
                }
                if let Some(v) = payload.get("cutoffTime") {
                    self.preferences.cutoff_time = v.as_str().map(String::from);
                }
                if let Some(v) = payload.get("longRunMinutes").and_then(Value::as_i64) {
                    self.preferences.long_run_minutes = v;
                }
                if let Some(v) = payload.get("holidayState") {
                    self.preferences.holiday_state = v.as_str().map(String::from);
                }
                if let Some(v) = payload.get("targetMinutes") {
                    self.preferences.target_minutes = v.as_i64();
                }
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::ResolveRunaway {
                id,
                decision,
                end,
                description,
            } => {
                self.snapshot_undo();
                let idx = self
                    .entries
                    .iter()
                    .position(|e| {
                        e.ended_at.is_none()
                            && id
                                .as_deref()
                                .map_or(e.person.handle == data.me.handle, |eid| e.id == eid)
                    })
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_time_timer_missing()))?;
                match decision.as_str() {
                    "keep" => {
                        self.kept_runaways.insert(self.entries[idx].id.clone());
                    }
                    "discard" => {
                        self.entries.remove(idx);
                    }
                    _ => {
                        let e = &mut self.entries[idx];
                        if let Some(d) = description {
                            e.description = d;
                        }
                        e.ended_at = Some(end.unwrap_or(now_iso));
                        recalc_entry(e, &self.clients, &self.settings);
                    }
                }
                self.sync_task_summaries(data);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::SaveFavourite {
                from,
                task,
                project,
                description,
                label,
            } => {
                self.snapshot_undo();
                let base = from
                    .as_deref()
                    .and_then(|id| self.entries.iter().find(|e| e.id == id).cloned());
                let resolved_task = task.or_else(|| base.as_ref().and_then(|b| b.task.as_ref().map(|t| t.num)));
                let resolved_proj = project
                    .or_else(|| {
                        resolved_task.and_then(|num| {
                            data.tasks
                                .iter()
                                .find(|t| t.num == num)
                                .and_then(|t| t.project.clone())
                        })
                    })
                    .or_else(|| base.as_ref().and_then(|b| b.project.as_ref().map(|p| p.slug.clone())));
                let desc = description
                    .or_else(|| base.as_ref().map(|b| b.description.clone()))
                    .unwrap_or_default();
                let id = format!("fav-{}", self.next_id);
                self.next_id += 1;
                self.favourites.push(FavouriteRecord {
                    id,
                    label,
                    description: desc,
                    billable: base.as_ref().map(|b| b.billable),
                    tags: Vec::new(),
                    sort: self.favourites.len() as i64,
                    project: resolved_proj.as_deref().and_then(|slug| {
                        data.projects.iter().find(|p| p.slug == slug).map(|p| FavProject {
                            id: p.id.clone(),
                            slug: p.slug.clone(),
                            name: p.name.clone(),
                            billable: p.billable,
                            tier: None,
                            client: p.client.as_ref().map(|c| EntryClient {
                                id: c.id.clone(),
                                name: c.name.clone(),
                                address: None,
                            }),
                        })
                    }),
                    task: resolved_task.and_then(|num| {
                        data.tasks.iter().find(|t| t.num == num).map(|t| FavTask {
                            id: t.id.clone(),
                            num: t.num,
                            title: t.title.clone(),
                        })
                    }),
                });
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::DeleteFavourite(id) => {
                self.snapshot_undo();
                self.favourites.retain(|f| f.id != id);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::BulkUpdate {
                ids,
                project,
                task,
                billable,
                description,
            } => {
                self.snapshot_undo();
                let id_set: HashSet<&str> = ids.iter().map(String::as_str).collect();
                for e in &mut self.entries {
                    if !id_set.contains(e.id.as_str()) {
                        continue;
                    }
                    if let Some(proj) = &project {
                        e.project = proj.as_deref().and_then(|slug| {
                            data.projects.iter().find(|p| p.slug == slug).map(|p| EntryProject {
                                id: p.id.clone(),
                                slug: p.slug.clone(),
                                name: p.name.clone(),
                                archived_at: None,
                                budget_minutes: p.budget_minutes,
                            })
                        });
                        e.client = proj.as_deref().and_then(|slug| {
                            data.projects
                                .iter()
                                .find(|p| p.slug == slug)
                                .and_then(|p| p.client.as_ref())
                                .map(|c| EntryClient {
                                    id: c.id.clone(),
                                    name: c.name.clone(),
                                    address: None,
                                })
                        });
                    }
                    if let Some(t) = task {
                        e.task = t.and_then(|num| {
                            data.tasks.iter().find(|tk| tk.num == num).map(|tk| EntryTask {
                                id: tk.id.clone(),
                                num: tk.num,
                                title: tk.title.clone(),
                                ..Default::default()
                            })
                        });
                    }
                    if let Some(b) = billable {
                        e.billable = b;
                    }
                    if let Some(d) = &description {
                        e.description = d.clone();
                    }
                    recalc_entry(e, &self.clients, &self.settings);
                }
                self.sync_task_summaries(data);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::BulkDelete(ids) => {
                self.snapshot_undo();
                let id_set: HashSet<&str> = ids.iter().map(String::as_str).collect();
                self.entries.retain(|e| !id_set.contains(e.id.as_str()));
                self.sync_task_summaries(data);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::AddAbsence {
                kind,
                from,
                to,
                half_day,
                note,
            } => {
                if to < from {
                    return Err(ApiError::local(messages::desktop_mock_time_invalid_end_date()));
                }
                self.snapshot_undo();
                let id = format!("abs-{}", self.next_id);
                self.next_id += 1;
                self.absences.push(AbsenceRecord {
                    id,
                    kind,
                    from_date: from,
                    to_date: to,
                    half_day,
                    note,
                    person: AbsencePerson {
                        id: data.me.id.clone(),
                        handle: data.me.handle.clone(),
                        name: data.me.name.clone(),
                    },
                    working_days: if half_day { 0.5 } else { 1.0 },
                });
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::DeleteAbsence(id) => {
                self.snapshot_undo();
                self.absences.retain(|a| a.id != id);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::DismissSuggestion { date, fingerprint } => {
                self.dismissed_suggestions.insert((date, fingerprint));
                Ok(Outcome::default())
            }
            TimeEdit::Rerate { from, to, project } => {
                self.snapshot_undo();
                let zone = self.settings.timezone.clone();
                for e in &mut self.entries {
                    if e.ended_at.is_none() || e.invoiced_at.is_some() {
                        continue;
                    }
                    let d = local_date(&e.started_at, &zone);
                    if d.as_str() < from.as_str() || d.as_str() > to.as_str() {
                        continue;
                    }
                    if let Some(slug) = &project {
                        if e.project.as_ref().map(|p| p.slug.as_str()) != Some(slug.as_str()) {
                            continue;
                        }
                    }
                    if let Some(slug) = e.project.as_ref().map(|p| p.slug.as_str()) {
                        if let Some(p) = data.projects.iter().find(|p| p.slug == slug) {
                            if let Some(rate) = p.hourly_rate_cents {
                                e.rate_cents = Some(rate);
                                e.amount_cents = Some((e.rounded_seconds * rate) / 3600);
                            }
                        }
                    }
                }
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    ..Outcome::default()
                })
            }
            TimeEdit::InvoiceToAgent {
                client_id,
                agent_handle,
                revision,
            } => {
                self.require_owner(data)?;
                let draft = self.mock_invoice_draft(&client_id)?;
                if draft.claim.is_none() && draft.revision != revision {
                    return Err(changed_since());
                }
                // Like the server: a second hand-off finds the first.
                if draft.claim.is_none() {
                    if draft.entry_ids.is_empty() {
                        return Err(ApiError::local(messages::desktop_time_client_all_invoiced(&draft.client.name)));
                    }
                    if !draft.missing.is_empty() {
                        let parts: Vec<String> = draft
                            .missing
                            .iter()
                            .map(|item| match item.strip_prefix("rate:") {
                                Some(name) => messages::desktop_mock_time_missing_rate(name),
                                None => messages::desktop_mock_time_missing_address().into(),
                            })
                            .collect();
                        return Err(ApiError::local(messages::desktop_mock_time_add_missing_details(parts.join(messages::desktop_mock_time_and()))));
                    }
                    let agent = data
                        .actors
                        .iter()
                        .find(|a| a.handle == agent_handle && a.kind == "agent")
                        .ok_or_else(|| ApiError::local(messages::desktop_mock_time_agent_gone()))?;
                    let owner = agent.owner_id.as_deref().and_then(|id| data.actors.iter().find(|a| a.id == id));
                    if owner.is_none_or(|o| o.role != "owner") {
                        return Err(ApiError::local(messages::desktop_mock_time_invoice_owner_agent()));
                    }
                    self.snapshot_undo();
                    let num = data.tasks.iter().map(|t| t.num).max().unwrap_or(100) + 1;
                    data.tasks.push(crate::api::Task {
                        id: format!("t-inv-{num}"),
                        num,
                        title: draft.title.clone(),
                        assignee_id: Some(agent.id.clone()),
                        assignee: Some(agent_handle),
                        assignee_kind: Some("agent".into()),
                        creator_id: Some(data.me.id.clone()),
                        creator: Some(data.me.handle.clone()),
                        creator_kind: Some("human".into()),
                        ..crate::api::Task::default()
                    });
                    self.claims.push(MockClaim {
                        id: format!("t-inv-{num}"),
                        num,
                        title: draft.title,
                        ids: draft.entry_ids,
                    });
                }
                let created = self.claims.iter().find(|c| draft.claim.as_ref().is_none_or(|d| d.id == c.id)).map(|c| c.num);
                Ok(Outcome {
                    undo: Some(Undo::TimeMock),
                    created: if draft.claim.is_none() { self.claims.last().map(|c| c.num) } else { created },
                    ..Outcome::default()
                })
            }
        }
    }

    /// The mock reading of the line: the local parser plus name matches as choices.
    fn mock_parse(&self, data: &Snapshot, text: &str, day: &str) -> TimeParse {
        let Some(parsed) = parse_zeit_line(text, &data.tasks, &data.projects, &self.clients, day) else {
            return TimeParse {
                summary: messages::desktop_mock_time_work_missing().into(),
                missing: vec![messages::desktop_time_text().into()],
                ..TimeParse::default()
            };
        };
        let zone = self.settings.timezone.clone();
        let mut fields = json!({});
        if let Some(num) = parsed.task {
            fields["task"] = json!(num);
        } else if let Some(slug) = &parsed.project {
            fields["project"] = json!(slug);
        }
        if !parsed.description.is_empty() {
            fields["description"] = json!(parsed.description);
        }
        let hm = |(h, m): (u32, u32)| format!("{h:02}:{m:02}");
        let (action, timer, entry) = match &parsed.action {
            ParsedAction::Start { at_hm, date } => {
                let mut timer = fields.clone();
                if let Some(at) = at_hm.and_then(|t| iso_time_with_clock(date, &hm(t), &zone).ok()) {
                    timer["at"] = json!(at);
                }
                ("start", Some(timer), None)
            }
            ParsedAction::AddInterval { date, start_hm, end_hm, .. } => {
                let mut entry = fields.clone();
                entry["start"] = json!(iso_time_with_clock(date, &hm(*start_hm), &zone).unwrap_or_default());
                entry["end"] = json!(iso_time_with_clock(date, &hm(*end_hm), &zone).unwrap_or_default());
                ("add", None, Some(entry))
            }
            ParsedAction::AddDuration { date, duration_text, .. } => {
                let mut entry = fields.clone();
                entry["date"] = json!(date);
                entry["duration"] = json!(duration_text);
                ("add", None, Some(entry))
            }
        };
        let words: Vec<String> = parsed
            .description
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let mut choices = Vec::new();
        if !words.is_empty() {
            for p in &data.projects {
                let client = p.client.as_ref().map(|c| c.name.as_str()).unwrap_or("");
                let hay = format!("{} {} {client}", p.name, p.slug).to_lowercase();
                if parsed.project.as_deref() != Some(p.slug.as_str()) && words.iter().all(|w| hay.contains(w.as_str())) {
                    let mut input = json!({ "project": p.slug });
                    if let Some(t) = timer.as_ref().and_then(|t| t.get("at")) {
                        input["at"] = t.clone();
                    }
                    choices.push(ParseChoice {
                        kind: "project".into(),
                        label: p.name.clone(),
                        detail: [client, if p.billable { "abrechenbar" } else { "intern" }]
                            .into_iter()
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(" · "),
                        input,
                    });
                }
            }
            for t in &data.tasks {
                let hay = format!("{} {}", t.reference(), t.title).to_lowercase();
                if parsed.task != Some(t.num) && words.iter().all(|w| hay.contains(w.as_str())) {
                    choices.push(ParseChoice {
                        kind: "task".into(),
                        label: format!("{} {}", t.reference(), t.title),
                        detail: t.project.clone().unwrap_or_else(|| messages::desktop_time_no_project().into()),
                        input: json!({ "task": t.num }),
                    });
                }
            }
        }
        choices.truncate(5);
        TimeParse {
            action: Some(action.into()),
            summary: parsed.summary.clone(),
            missing: Vec::new(),
            timer,
            entry,
            choices,
        }
    }

    fn mock_invoice_draft(&self, client: &str) -> api::Result<InvoiceDraft> {
        let rec = self
            .clients
            .iter()
            .find(|c| c.id == client || c.name == client)
            .ok_or_else(|| ApiError::local(messages::desktop_mock_time_client_missing()))?;
        let of_client = |e: &&TimeEntry| e.client.as_ref().is_some_and(|c| c.id == rec.id);
        // The entries a hand-off holds, or else the open ones nobody holds.
        let claim = self.claims.iter().find(|c| {
            self.entries.iter().filter(of_client).any(|e| e.invoiced_at.is_none() && c.ids.contains(&e.id))
        });
        let open: Vec<&TimeEntry> = self
            .entries
            .iter()
            .filter(of_client)
            .filter(|e| match claim {
                Some(c) => c.ids.contains(&e.id),
                None => {
                    e.ended_at.is_some()
                        && e.billable
                        && e.invoiced_at.is_none()
                        && !self.claims.iter().any(|c| c.ids.contains(&e.id))
                }
            })
            .collect();
        let zone = &self.settings.timezone;
        let today = local_date_utc(Utc::now(), zone);
        let from = open.iter().map(|e| local_date(&e.started_at, zone)).min().unwrap_or_else(|| today.clone());
        let to = if open.is_empty() { today } else { open.iter().map(|e| local_date(&e.started_at, zone)).max().unwrap_or_default() };
        let (positions, totals) = mock_figures(&open);
        let mut missing = Vec::new();
        if rec.address.as_deref().map(str::trim).unwrap_or("").is_empty() {
            missing.push("address".to_string());
        }
        for p in &positions {
            if p.rate_cents.is_none() {
                let key = format!("rate:{}", p.project.as_ref().map(|p| p.slug.as_str()).unwrap_or("ohne-projekt"));
                if !missing.contains(&key) {
                    missing.push(key);
                }
            }
        }
        let entry_ids: Vec<String> = open.iter().map(|e| e.id.clone()).collect();
        let revision = mock_revision(&open);
        Ok(InvoiceDraft {
            client: DraftClient { id: rec.id.clone(), name: rec.name.clone(), address: rec.address.clone() },
            title: messages::desktop_mock_time_draft_title(&rec.name, &from, &to),
            afterwards: DraftCall {
                input: match claim {
                    Some(c) => json!({ "ref": "<Rechnungsnummer>", "claim": format!("Z-{}", c.num), "revision": revision }),
                    None => json!({ "ref": "<Rechnungsnummer>", "ids": entry_ids, "amountCents": totals.amount_cents, "revision": revision }),
                },
            },
            claim: claim.map(|c| DraftClaim {
                id: c.id.clone(),
                task: Some(ClaimTask { num: c.num, title: c.title.clone() }),
            }),
            remaining: 0,
            from,
            to,
            currency: self.settings.currency.clone(),
            positions,
            totals,
            export: DraftCall {
                input: json!({ "kind": "leistungsnachweis", "format": "pdf", "ids": entry_ids }),
            },
            entry_ids,
            missing,
            revision,
        })
    }

    /// `time.invoice_draft` with `ids`: the server's figures for exactly that selection.
    fn mock_selection_draft(&self, ids: &[String]) -> api::Result<InvoiceDraft> {
        let mut open = Vec::new();
        for id in ids {
            open.push(
                self.entries
                    .iter()
                    .find(|e| e.id == *id)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_time_entry_gone()))?,
            );
        }
        let (positions, totals) = mock_figures(&open);
        let client = open.first().and_then(|e| e.client.as_ref());
        let zone = &self.settings.timezone;
        let days: Vec<String> = open.iter().map(|e| local_date(&e.started_at, zone)).collect();
        let revision = mock_revision(&open);
        Ok(InvoiceDraft {
            client: DraftClient {
                id: client.map(|c| c.id.clone()).unwrap_or_default(),
                name: client.map(|c| c.name.clone()).unwrap_or_default(),
                address: None,
            },
            from: days.iter().min().cloned().unwrap_or_default(),
            to: days.iter().max().cloned().unwrap_or_default(),
            currency: self.settings.currency.clone(),
            afterwards: DraftCall { input: json!({ "ref": "<Rechnungsnummer>", "ids": ids, "revision": revision }) },
            entry_ids: ids.to_vec(),
            positions,
            totals,
            revision,
            ..InvoiceDraft::default()
        })
    }

    fn query_list(&self, data: &Snapshot, q: &ListQuery, money: bool) -> TimeListPage {
        let zone = self.settings.timezone.as_str();
        let actor_filter = q.actor.as_deref().unwrap_or(&data.me.handle);
        let id_set: Option<HashSet<&str>> = q
            .ids
            .as_ref()
            .map(|ids| ids.iter().map(String::as_str).collect());
        let mut entries: Vec<TimeEntry> = self
            .entries
            .iter()
            .filter(|e| {
                if actor_filter != "*" && e.person.handle != actor_filter {
                    return false;
                }
                if let Some(set) = &id_set {
                    if !set.contains(e.id.as_str()) {
                        return false;
                    }
                }
                // By overlap, as the server's `queryEntries`: an entry from Sunday
                // 23:30 to Monday 00:30 belongs to both days.
                let start = api::parse_time(&e.started_at).map(|t| t.timestamp_millis()).unwrap_or(0);
                let end = e
                    .ended_at
                    .as_deref()
                    .and_then(api::parse_time)
                    .map(|t| t.timestamp_millis())
                    .unwrap_or(i64::MAX);
                if let Some(from) = &q.from {
                    if end <= midnight_ms(from, zone) {
                        return false;
                    }
                }
                if let Some(to) = &q.to {
                    if start >= midnight_ms(&plus_days(to, 1), zone) {
                        return false;
                    }
                }
                if let Some(proj) = &q.project {
                    if e.project.as_ref().map(|p| p.slug.as_str()) != Some(proj.as_str()) {
                        return false;
                    }
                }
                if let Some(client) = &q.client {
                    if e.client.as_ref().map(|c| c.id.as_str()) != Some(client.as_str()) {
                        return false;
                    }
                }
                if let Some(task) = q.task {
                    if e.task.as_ref().map(|t| t.num) != Some(task) {
                        return false;
                    }
                }
                if let Some(b) = q.billable {
                    if e.billable != b {
                        return false;
                    }
                }
                if let Some(inv) = q.invoiced {
                    if e.invoice_ref.is_some() != inv {
                        return false;
                    }
                }
                if q.finished_only && e.ended_at.is_none() {
                    return false;
                }
                if let Some(tag) = &q.tag {
                    if !e.tags.contains(tag) {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .map(|e| strip_money(e, money))
            .collect();
        entries.sort_by(|a, b| b.started_at.cmp(&a.started_at).then_with(|| b.id.cmp(&a.id)));
        let before = if entries.len() > q.limit as usize {
            entries.truncate(q.limit as usize);
            entries.last().map(|e| e.id.clone())
        } else {
            None
        };
        TimeListPage { entries, before }
    }

    fn build_week(&self, data: &Snapshot, handle: &str, week: &str) -> Timesheet {
        let zone = self.settings.timezone.as_str();
        let days: Vec<String> = (0..7).map(|i| plus_days(week, i)).collect();
        let mut rows: BTreeMap<String, WeekRow> = BTreeMap::new();
        let mut day_totals = vec![0i64; 7];

        if let Some(saved) = self.templates.get(&(handle.to_string(), week.to_string())) {
            for (proj_slug, task_num) in saved {
                let project = proj_slug.as_deref().and_then(|slug| {
                    data.projects.iter().find(|p| p.slug == slug).map(|p| WeekProject {
                        id: p.id.clone(),
                        slug: p.slug.clone(),
                        name: p.name.clone(),
                    })
                });
                let task = task_num.and_then(|num| {
                    data.tasks.iter().chain(&data.done).find(|t| t.num == num).map(|t| WeekTask {
                        id: t.id.clone(),
                        num: t.num,
                        title: t.title.clone(),
                    })
                });
                let key = format!(
                    "{}:{}",
                    project.as_ref().map(|p| p.id.as_str()).unwrap_or("none"),
                    task.as_ref().map(|t| t.id.as_str()).unwrap_or("none"),
                );
                rows.entry(key).or_insert_with(|| WeekRow {
                    project_id: project.as_ref().map(|p| p.id.clone()),
                    task_id: task.as_ref().map(|t| t.id.clone()),
                    project,
                    task,
                    seconds: vec![0; 7],
                });
            }
        }

        for e in &self.entries {
            if e.person.handle != handle {
                continue;
            }
            let day = local_date(&e.started_at, zone);
            let Some(col) = days.iter().position(|d| d == &day) else {
                continue;
            };
            let key = format!(
                "{}:{}",
                e.project.as_ref().map(|p| p.id.as_str()).unwrap_or("none"),
                e.task.as_ref().map(|t| t.id.as_str()).unwrap_or("none"),
            );
            let row = rows.entry(key).or_insert_with(|| WeekRow {
                project_id: e.project.as_ref().map(|p| p.id.clone()),
                task_id: e.task.as_ref().map(|t| t.id.clone()),
                project: e.project.as_ref().map(|p| WeekProject {
                    id: p.id.clone(),
                    slug: p.slug.clone(),
                    name: p.name.clone(),
                }),
                task: e.task.as_ref().map(|t| WeekTask {
                    id: t.id.clone(),
                    num: t.num,
                    title: t.title.clone(),
                }),
                seconds: vec![0; 7],
            });
            let secs = if e.ended_at.is_some() {
                e.seconds
            } else {
                api::parse_time(&e.started_at)
                    .map(|s| (Utc::now() - s).num_seconds().max(0))
                    .unwrap_or(0)
            };
            row.seconds[col] += secs;
            day_totals[col] += secs;
        }
        let daily_cap = data
            .actors
            .iter()
            .find(|a| a.handle == handle)
            .and_then(|a| a.daily_capacity_minutes)
            .unwrap_or(self.settings.daily_capacity_minutes)
            * 60;
        let capacity_seconds: Vec<i64> = days
            .iter()
            .map(|d| {
                if self.settings.workdays.contains(&weekday(d)) {
                    daily_cap
                } else {
                    0
                }
            })
            .collect();
        let approval = self.weeks.get(&(handle.to_string(), week.to_string())).cloned();
        let state = approval
            .as_ref()
            .map(|a| a.state.clone())
            .unwrap_or_else(|| "open".into());
        let total_seconds = day_totals.iter().sum();
        let target = if handle == data.me.handle {
            self.preferences.target_minutes.map(|m| {
                days.iter()
                    .enumerate()
                    .map(|(i, _)| if i < 5 { m * 60 } else { 0 })
                    .collect()
            })
        } else {
            None
        };
        Timesheet {
            actor: handle.into(),
            week: week.into(),
            state,
            approval,
            days,
            rows: rows.into_values().collect(),
            day_totals,
            capacity_seconds,
            target,
            total_seconds,
            revision: Some(self.week_revision(handle, week)),
        }
    }

    /// What `time.week` and `time.audit` name as the week's version: it changes with any entry.
    fn week_revision(&self, handle: &str, week: &str) -> String {
        use std::hash::{Hash, Hasher};
        let zone = self.settings.timezone.as_str();
        let to = plus_days(week, 6);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for e in self.entries.iter().filter(|e| e.person.handle == handle) {
            let day = local_date(&e.started_at, zone);
            if day.as_str() >= week && day.as_str() <= to.as_str() {
                (&e.id, e.seconds, &e.description, &e.ended_at, &e.started_at).hash(&mut hasher);
            }
        }
        format!("{:x}", hasher.finish())
    }

    fn build_audit(&self, data: &Snapshot, actor: Option<&str>, from: &str, to: &str) -> AuditResult {
        let zone = self.settings.timezone.as_str();
        let mut findings = Vec::new();
        for e in &self.entries {
            if let Some(handle) = actor {
                if e.person.handle != handle {
                    continue;
                }
            }
            let day = local_date(&e.started_at, zone);
            if day.as_str() < from || day.as_str() > to {
                continue;
            }
            if e.billable && e.description.trim().is_empty() && e.ended_at.is_some() {
                findings.push(Finding {
                    kind: "billable_without_description".into(),
                    severity: "warning".into(),
                    people: vec![e.person.handle.clone()],
                    entries: vec![e.id.clone()],
                    tasks: e.task.as_ref().map(|t| vec![t.num]).unwrap_or_default(),
                    date: Some(day.clone()),
                    numbers: HashMap::new(),
                });
            }
            if e.seconds > 10 * 3600 {
                findings.push(Finding {
                    kind: "long_entry".into(),
                    severity: "warning".into(),
                    people: vec![e.person.handle.clone()],
                    entries: vec![e.id.clone()],
                    tasks: e.task.as_ref().map(|t| vec![t.num]).unwrap_or_default(),
                    date: Some(day.clone()),
                    numbers: HashMap::from([("seconds".into(), json!(e.seconds))]),
                });
            }
        }
        // Include one realistic low_capacity / missing_day demo finding for Lea when viewing full team
        if actor.is_none() || actor == Some("lea") {
            let lea_day = plus_days(from, 1);
            if lea_day.as_str() <= to && data.actors.iter().any(|a| a.handle == "lea") {
                findings.push(Finding {
                    kind: "low_capacity".into(),
                    severity: "warning".into(),
                    people: vec!["lea".into()],
                    entries: vec!["te-7".into()],
                    tasks: vec![46],
                    date: Some(lea_day),
                    numbers: HashMap::from([
                        ("seconds".into(), json!(9000)),
                        ("capacitySeconds".into(), json!(28800)),
                    ]),
                });
            }
        }
        AuditResult {
            from: from.into(),
            to: to.into(),
            timezone: zone.into(),
            findings,
            revision: actor.map(|handle| self.week_revision(handle, from)),
        }
    }

    fn build_report(&self, q: &ReportQuery, money: bool) -> ReportResult {
        let zone = self.settings.timezone.as_str();
        let matching: Vec<&TimeEntry> = self
            .entries
            .iter()
            .filter(|e| {
                if e.ended_at.is_none() {
                    return false;
                }
                let day = local_date(&e.started_at, zone);
                if day < q.from || day > q.to {
                    return false;
                }
                if let Some(p) = &q.person {
                    if &e.person.handle != p {
                        return false;
                    }
                }
                if let Some(p) = &q.project {
                    if e.project.as_ref().map(|pr| &pr.slug) != Some(p) {
                        return false;
                    }
                }
                if let Some(c) = &q.client {
                    if e.client.as_ref().map(|cl| &cl.id) != Some(c) {
                        return false;
                    }
                }
                if let Some(t) = q.task {
                    if e.task.as_ref().map(|tk| tk.num) != Some(t) {
                        return false;
                    }
                }
                if let Some(b) = q.billable {
                    if e.billable != b {
                        return false;
                    }
                }
                if let Some(inv) = q.invoiced {
                    if e.invoice_ref.is_some() != inv {
                        return false;
                    }
                }
                true
            })
            .collect();

        let currency = money.then(|| self.settings.currency.clone());
        let rows = group_entries(&matching, &q.group_by, 0, zone, currency.as_deref());
        let mut totals = ReportTotals::default();
        totals.entry_count = matching.len();
        for e in &matching {
            totals.seconds += e.seconds;
            if e.billable {
                totals.billable_seconds += e.seconds;
            }
            totals.rounded_seconds += e.rounded_seconds;
        }
        if let Some(curr) = currency {
            totals.amount_cents = Some(matching.iter().map(|e| e.amount_cents.unwrap_or(0)).sum());
            totals.cost_cents = Some(matching.iter().map(|e| e.cost_cents.unwrap_or(0)).sum());
            totals.currency = Some(curr);
        }
        ReportResult {
            group_by: q.group_by.clone(),
            rows,
            totals,
        }
    }

    fn build_overview(&self, data: &Snapshot, from: &str, to: &str) -> OverviewResult {
        let zone = self.settings.timezone.as_str();
        let audit = self.build_audit(data, None, from, to);
        let people: Vec<OverviewPerson> = data
            .actors
            .iter()
            .filter(|a| !a.agent() && a.disabled_at.is_none())
            .map(|a| {
                let mut secs = 0i64;
                let mut bill = 0i64;
                let mut amt = 0i64;
                let mut last: Option<String> = None;
                let mut current_timer = None;
                for e in &self.entries {
                    if e.person.handle != a.handle {
                        continue;
                    }
                    if e.ended_at.is_none() {
                        current_timer = Some(e.clone());
                    }
                    if last.as_ref().is_none_or(|l| e.started_at > *l) {
                        last = Some(e.started_at.clone());
                    }
                    let day = local_date(&e.started_at, zone);
                    if day.as_str() >= from && day.as_str() <= to && e.ended_at.is_some() {
                        secs += e.seconds;
                        if e.billable {
                            bill += e.seconds;
                        }
                        amt += e.amount_cents.unwrap_or(0);
                    }
                }
                let cap_per_day = a
                    .daily_capacity_minutes
                    .unwrap_or(self.settings.daily_capacity_minutes)
                    * 60;
                let mut workdays = 0i64;
                let mut day = from.to_string();
                let mut guard = 0;
                while day.as_str() <= to && guard < 366 {
                    if self.settings.workdays.contains(&weekday(&day)) {
                        workdays += 1;
                    }
                    day = plus_days(&day, 1);
                    guard += 1;
                }
                OverviewPerson {
                    id: a.id.clone(),
                    handle: a.handle.clone(),
                    name: a.name.clone(),
                    seconds: secs,
                    billable_seconds: bill,
                    amount_cents: amt,
                    billable_share: if secs > 0 { bill as f64 / secs as f64 } else { 0.0 },
                    capacity_seconds: workdays * cap_per_day,
                    days_without_time: if a.handle == "lea" {
                        vec![Some(from.to_string())]
                    } else {
                        Vec::new()
                    },
                    current_timer,
                    last_activity: last,
                }
            })
            .collect();
        let pending_weeks: Vec<PendingWeek> = self
            .weeks
            .iter()
            .filter(|(_, w)| w.state == "submitted")
            .map(|((handle, _), w)| PendingWeek {
                id: w.id.clone(),
                week: w.week.clone(),
                submitted_at: w.submitted_at.clone(),
                person: Some(handle.clone()),
            })
            .collect();
        OverviewResult {
            from: from.into(),
            to: to.into(),
            currency: self.settings.currency.clone(),
            people,
            open_findings: audit.findings.len(),
            weeks_awaiting_approval: pending_weeks.len(),
            pending_weeks,
        }
    }
}

fn strip_money(mut e: TimeEntry, money: bool) -> TimeEntry {
    if !money {
        e.rate_cents = None;
        e.cost_rate_cents = None;
        e.amount_cents = None;
        e.cost_cents = None;
        e.currency = None;
    }
    e
}

#[allow(clippy::too_many_arguments)]
fn build_entry(
    data: &Snapshot,
    clients: &[ClientRecord],
    settings: &TimeSettings,
    id: String,
    person_handle: &str,
    project_slug: Option<&str>,
    task_num: Option<u32>,
    description: String,
    started_at: String,
    ended_at: Option<String>,
    billable: bool,
    invoice_ref: Option<String>,
    invoiced_at: Option<String>,
    source: &str,
) -> TimeEntry {
    let actor = data
        .actors
        .iter()
        .find(|a| a.handle == person_handle)
        .cloned()
        .unwrap_or_else(|| data.me.clone());
    let project = project_slug
        .and_then(|slug| data.projects.iter().find(|p| p.slug == slug))
        .cloned();
    let client = project
        .as_ref()
        .and_then(|p| p.client_id.as_ref())
        .and_then(|cid| clients.iter().find(|c| &c.id == cid))
        .cloned();
    let task = task_num
        .and_then(|num| data.tasks.iter().chain(&data.done).find(|t| t.num == num))
        .cloned();
    let rate = project
        .as_ref()
        .and_then(|p| p.hourly_rate_cents)
        .or(actor.hourly_rate_cents)
        .or(settings.default_rate_cents)
        .unwrap_or(0);
    let cost_rate = actor.cost_rate_cents.unwrap_or(0);
    let mut e = TimeEntry {
        id,
        started_at,
        ended_at,
        description,
        billable,
        tags: Vec::new(),
        source: source.into(),
        invoice_ref,
        invoiced_at,
        person: EntryPerson {
            id: actor.id,
            handle: actor.handle,
            name: actor.name,
            removed_at: None,
            daily_capacity_minutes: actor.daily_capacity_minutes,
        },
        project: project.map(|p| EntryProject {
            id: p.id,
            slug: p.slug,
            name: p.name,
            archived_at: None,
            budget_minutes: p.budget_minutes,
        }),
        client: client.map(|c| EntryClient {
            id: c.id,
            name: c.name,
            address: c.address,
        }),
        task: task.map(|t| EntryTask {
            id: t.id,
            num: t.num,
            title: t.title,
            weight: t.weight,
            done_at: None,
            trashed_at: t.trashed_at,
        }),
        week: None,
        seconds: 0,
        rounded_seconds: 0,
        rate_cents: Some(rate),
        cost_rate_cents: Some(cost_rate),
        amount_cents: Some(0),
        cost_cents: Some(0),
        currency: Some(settings.currency.clone()),
    };
    recalc_entry(&mut e, clients, settings);
    e
}

fn recalc_entry(e: &mut TimeEntry, clients: &[ClientRecord], settings: &TimeSettings) {
    let secs = match (
        api::parse_time(&e.started_at),
        e.ended_at.as_deref().and_then(api::parse_time),
    ) {
        (Some(s), Some(end)) => (end - s).num_seconds().max(0),
        (Some(s), None) => (Utc::now() - s).num_seconds().max(0),
        _ => 0,
    };
    let step = e
        .client
        .as_ref()
        .and_then(|c| clients.iter().find(|cl| cl.id == c.id))
        .and_then(|c| c.rounding_minutes)
        .unwrap_or(settings.rounding_minutes);
    let rounded = round_seconds(secs, step, &settings.rounding_mode);
    let rate = e.rate_cents.unwrap_or(0);
    let cost_rate = e.cost_rate_cents.unwrap_or(0);
    e.seconds = secs;
    e.rounded_seconds = rounded;
    e.amount_cents = Some(if e.billable { (rounded * rate + 1800) / 3600 } else { 0 });
    e.cost_cents = Some((secs * cost_rate + 1800) / 3600);
}

fn dim_key_label(e: &TimeEntry, dim: &str, zone: &str) -> (Option<String>, String) {
    let day = local_date(&e.started_at, zone);
    match dim {
        "client" => e
            .client
            .as_ref()
            .map(|c| (Some(c.id.clone()), c.name.clone()))
            .unwrap_or((None, messages::desktop_time_no_billing_client().into())),
        "project" => e
            .project
            .as_ref()
            .map(|p| (Some(p.slug.clone()), p.name.clone()))
            .unwrap_or((None, messages::desktop_time_no_project().into())),
        "person" => (Some(e.person.handle.clone()), e.person.name.clone()),
        "task" => e
            .task
            .as_ref()
            .map(|t| (Some(format!("Z-{}", t.num)), t.title.clone()))
            .unwrap_or((None, messages::desktop_mock_time_no_task().into())),
        "day" => (Some(day.clone()), day),
        "week" => {
            let m = monday(&day);
            let label = messages::desktop_time_week_number(week_number(&m));
            (Some(m), label)
        }
        "month" => {
            let ym = day.get(..7).unwrap_or(&day).to_string();
            (Some(ym.clone()), ym)
        }
        "tag" => e
            .tags
            .first()
            .map(|t| (Some(t.clone()), t.clone()))
            .unwrap_or((None, messages::desktop_mock_time_no_tag().into())),
        "billable" => {
            if e.billable {
                (Some("true".into()), messages::desktop_time_billable().into())
            } else {
                (Some("false".into()), messages::desktop_time_not_billable().into())
            }
        }
        "description" => {
            if e.description.is_empty() {
                (None, messages::desktop_mock_time_no_description().into())
            } else {
                (Some(e.description.clone()), e.description.clone())
            }
        }
        _ => (None, messages::desktop_time_other().into()),
    }
}

fn group_entries(
    entries: &[&TimeEntry],
    dims: &[String],
    depth: usize,
    zone: &str,
    currency: Option<&str>,
) -> Vec<ReportRow> {
    let Some(dim) = dims.get(depth) else {
        return Vec::new();
    };
    let mut buckets: BTreeMap<(Option<String>, String), Vec<&TimeEntry>> = BTreeMap::new();
    for &e in entries {
        let kl = dim_key_label(e, dim, zone);
        buckets.entry(kl).or_default().push(e);
    }
    let mut rows: Vec<ReportRow> = buckets
        .into_iter()
        .map(|((key, label), items)| {
            let seconds: i64 = items.iter().map(|e| e.seconds).sum();
            let billable_seconds: i64 = items.iter().filter(|e| e.billable).map(|e| e.seconds).sum();
            let rounded_seconds: i64 = items.iter().map(|e| e.rounded_seconds).sum();
            let children = group_entries(&items, dims, depth + 1, zone, currency);
            ReportRow {
                group_by: Some(dim.clone()),
                key,
                label,
                seconds,
                billable_seconds,
                rounded_seconds,
                entry_count: items.len(),
                amount_cents: currency.map(|_| items.iter().map(|e| e.amount_cents.unwrap_or(0)).sum()),
                cost_cents: currency.map(|_| items.iter().map(|e| e.cost_cents.unwrap_or(0)).sum()),
                currency: currency.map(Into::into),
                rows: children,
            }
        })
        .collect();
    rows.sort_by(|a, b| a.label.cmp(&b.label));
    rows
}

/// Positions per project and rate, and their totals, as the draft figures them.
fn mock_figures(open: &[&TimeEntry]) -> (Vec<DraftPosition>, DraftTotals) {
    let mut positions: Vec<DraftPosition> = Vec::new();
    for e in open {
        let slug = e.project.as_ref().map(|p| p.slug.clone());
        let pos = match positions
            .iter_mut()
            .find(|p| p.project.as_ref().map(|p| p.slug.clone()) == slug && p.rate_cents == e.rate_cents)
        {
            Some(pos) => pos,
            None => {
                positions.push(DraftPosition {
                    project: e.project.as_ref().map(|p| DraftProject { slug: p.slug.clone(), name: p.name.clone() }),
                    rate_cents: e.rate_cents,
                    ..DraftPosition::default()
                });
                positions.last_mut().unwrap()
            }
        };
        pos.rounded_seconds += e.rounded_seconds;
        pos.hours = pos.rounded_seconds as f64 / 3600.0;
        pos.amount_cents += e.amount_cents.unwrap_or(0);
    }
    positions.sort_by(|a, b| {
        let name = |p: &DraftPosition| p.project.as_ref().map(|p| p.name.clone()).unwrap_or_default();
        name(a).cmp(&name(b))
    });
    let totals = DraftTotals {
        hours: positions.iter().map(|p| p.rounded_seconds).sum::<i64>() as f64 / 3600.0,
        rounded_seconds: positions.iter().map(|p| p.rounded_seconds).sum(),
        amount_cents: positions.iter().map(|p| p.amount_cents).sum(),
    };
    (positions, totals)
}

/// Like the server's revision: it changes when an entry joins, leaves, or changes
/// what it records or is billed at.
pub fn mock_revision(open: &[&TimeEntry]) -> String {
    use std::hash::{Hash, Hasher};
    let mut rows: Vec<_> = open
        .iter()
        .map(|e| (&e.id, &e.started_at, &e.ended_at, e.rounded_seconds, e.rate_cents, e.amount_cents, e.billable))
        .collect();
    rows.sort();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    rows.hash(&mut hasher);
    format!("rev-{:x}", hasher.finish())
}

/// The server's refusal when a hand-off or marking names figures that changed since.
fn changed_since() -> ApiError {
    ApiError {
        code: "conflict".into(),
        message: messages::desktop_mock_time_revision_conflict().into(),
        hint: None,
    }
}
