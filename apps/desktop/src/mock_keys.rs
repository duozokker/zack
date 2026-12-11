//! The demo's key store: invented collections, names and grants. It holds no values at all,
//! so a reveal in the demo is refused and nothing secret can reach a screen or a screenshot.

use crate::i18n::messages;
use super::Mock;
use crate::api::keys::*;
use crate::api::{ApiError, Outcome, Result};
use chrono::{TimeDelta, Utc};
use std::collections::HashMap;

#[derive(Default)]
pub struct MockKeys {
    pub overview: Overview,
    /// Retained versions by (collection, name), newest first.
    versions: HashMap<(String, String), Vec<Version>>,
}

fn who(id: &str, handle: &str, name: &str, kind: &str) -> Who {
    Who { id: id.into(), handle: handle.into(), name: name.into(), kind: kind.into() }
}

fn ago(hours: i64) -> String {
    (Utc::now() - TimeDelta::hours(hours)).to_rfc3339()
}

fn hence(minutes: i64) -> String {
    (Utc::now() + TimeDelta::minutes(minutes)).to_rfc3339()
}

fn row(name: &str, version: u32, hours: i64) -> KeyRow {
    KeyRow { name: name.into(), services: Vec::new(), version, changed_at: (version > 0).then(|| ago(hours)) }
}

impl MockKeys {
    /// Two shared collections, one of them a colleague's, and the person's own keys.
    pub fn seed(me: &crate::api::Actor) -> Self {
        let me = who(&me.id, &me.handle, &me.name, "human");
        let mara = who("mara", "mara", "Mara Lindqvist", "human"); // i18n-ignore: fictional names
        let jonas = who("jonas", "jonas", "Jonas Weber", "human"); // i18n-ignore: fictional names
        let scout = who("scout-toni", "scout-toni", "scout-toni", "agent");
        let mut lantern = Bundle {
            name: "lantern-test".into(),
            purpose: messages::desktop_mock_keys_lantern_environment().into(),
            owner: me.clone(),
            mine: true,
            usable: true,
            access: Access { people: vec![mara.clone()], roles: Vec::new(), groups: vec!["werkstatt".into()] },
            keys: vec![row("LANTERN_TEST_TOKEN", 2, 30), row("LANTERN_WEBHOOK_SECRET", 1, 70), row("LANTERN_REGION", 0, 0)],
            grants: vec![Grant {
                id: "grant-1".into(),
                to: scout,
                person: me.clone(),
                names: vec!["LANTERN_TEST_TOKEN".into()],
                fetched: vec!["LANTERN_TEST_TOKEN".into()],
                until: Some(hence(24)),
                automatic: false,
                ..Grant::default()
            }],
            ..Bundle::default()
        };
        lantern.keys[0].services = vec!["lantern".into()];
        let staging = Bundle {
            name: "werkstatt-staging".into(),
            purpose: messages::desktop_mock_keys_workshop_staging().into(),
            owner: jonas.clone(),
            mine: false,
            usable: false,
            always_ask: true,
            access: Access { people: vec![me.clone()], roles: vec!["member".into()], groups: Vec::new() },
            keys: vec![row("STAGING_DATABASE_URL", 3, 200), row("STAGING_MAIL_PASSWORD", 1, 400)],
            ..Bundle::default()
        };
        let own = Bundle {
            name: "personal".into(),
            personal: true,
            owner: me.clone(),
            mine: true,
            usable: true,
            keys: vec![row("KARTEN_API_KEY", 1, 5)],
            ..Bundle::default()
        };
        let mut versions = HashMap::new();
        versions.insert(
            ("lantern-test".to_string(), "LANTERN_TEST_TOKEN".to_string()),
            vec![Version { version: 2, created_at: ago(30) }, Version { version: 1, created_at: ago(300) }],
        );
        Self {
            overview: Overview {
                people: vec![me, mara, jonas, who("lea", "lea", "Lea Sommer", "human")], // i18n-ignore: fictional names
                groups: vec![Group { name: "werkstatt".into(), members: vec!["mara".into(), "jonas".into()] }],
                bundles: vec![lantern, staging, own],
                ..Overview::default()
            },
            versions,
        }
    }

    /// A large collection fixture for testing search, scrolling and key selection.
    pub fn seed_many(me: &crate::api::Actor) -> Self {
        let me = who(&me.id, &me.handle, &me.name, "human");
        let mara = who("mara", "mara", "Mara Lindqvist", "human"); // i18n-ignore: fictional names
        let jonas = who("jonas", "jonas", "Jonas Weber", "human"); // i18n-ignore: fictional names
        let lea = who("lea", "lea", "Lea Sommer", "human"); // i18n-ignore: fictional names
        let bot = who("claude-toni", "claude-toni", "claude-toni", "agent");
        let projects: &[(&str, &str)] = &[
            ("orchard", messages::desktop_mock_keys_glaze_catalogue()),
            ("workshop", messages::desktop_mock_keys_prop_inventory()),
            ("werkstatt", messages::desktop_mock_keys_workshop_planning()),
            ("lichtpunkt", messages::desktop_mock_keys_lichtpunkt_website()),
            ("hafenblick", messages::desktop_mock_keys_hafenblick_purchasing()),
            ("buecherei", messages::desktop_mock_keys_library_catalogue()),
            ("sternwarte", messages::desktop_mock_keys_observatory_data()),
            ("oelmuehle", messages::desktop_mock_keys_mill_orders()),
            ("ziegelei", messages::desktop_mock_keys_brickworks_warehouse()),
            ("feldweg", messages::desktop_mock_keys_route_planner()),
            ("seilbahn", messages::desktop_mock_keys_cable_car_tickets()),
            ("zwirbelkiste", messages::desktop_mock_keys_zwirbelkiste_billing()),
            ("leuchtturm", messages::desktop_mock_keys_lighthouse_monitoring()),
            ("kornkammer", messages::desktop_mock_keys_granary_inventory()),
            ("wasserwerk", messages::desktop_mock_keys_water_sensors()),
            ("glashaus", messages::desktop_mock_keys_greenhouse_climate()),
            ("uhrmacher", messages::desktop_mock_keys_watch_repairs()),
            ("druckerei", messages::desktop_mock_keys_printer_orders()),
            ("brauhaus", messages::desktop_mock_keys_brewery_shifts()),
            ("seefahrt", messages::desktop_mock_keys_shipping_log()),
            ("seewind", messages::desktop_mock_keys_seewind_telemetry()),
            ("bergbahn", messages::desktop_mock_keys_railway_maintenance()),
            ("waldrand", messages::desktop_mock_keys_waldrand_bookings()),
            ("sonnendeck", messages::desktop_mock_keys_sonnendeck_checkout()),
            ("stadtplan", messages::desktop_mock_keys_city_maps()),
            ("postamt", messages::desktop_mock_keys_postage()),
            ("tischlerei", messages::desktop_mock_keys_woodwork()),
        ];
        let envs: &[(&str, &str)] = &[
            ("dev", messages::desktop_mock_keys_local_dev()),
            ("staging", messages::desktop_mock_keys_staging()),
            ("prod", messages::desktop_mock_keys_production()),
        ];
        let base_keys: &[(&str, Option<&str>)] = &[
            ("DATABASE_URL", Some("db")),
            ("REDIS_URL", None),
            ("APP_SECRET", None),
            ("SESSION_KEY", None),
            ("RESEND_API_KEY", Some("mail")),
            ("S3_ACCESS_KEY", None),
            ("S3_SECRET_KEY", None),
            ("WEBHOOK_SIGNING_SECRET", None),
            ("SENTRY_DSN", None),
            ("SPEECH_API_KEY", Some(messages::desktop_mock_keys_speech())),
            ("SEARCH_API_KEY", Some(messages::desktop_mock_keys_search())),
        ];
        let mut bundles = Vec::with_capacity(83);
        let mut versions = HashMap::new();
        for (pi, (slug, label)) in projects.iter().enumerate() {
            for (ei, (env, env_label)) in envs.iter().enumerate() {
                let idx = pi * envs.len() + ei;
                let name = format!("{slug}-{env}");
                let owner = match idx % 4 {
                    0 | 1 => me.clone(),
                    2 => mara.clone(),
                    _ => jonas.clone(),
                };
                let mine = owner.id == me.id;
                let always_ask = *env == "prod" && pi % 3 == 0;
                let key_count = 12 - (idx % 3); // 12, 11, 10 keys → ~898 keys across 83 collections
                let mut keys: Vec<KeyRow> = base_keys
                    .iter()
                    .take(key_count.min(base_keys.len()))
                    .enumerate()
                    .map(|(ki, (kname, alias))| KeyRow {
                        name: (*kname).into(),
                        services: alias.filter(|_| ki % 2 == 0 || *slug == "orchard").map(|a| vec![a.into()]).unwrap_or_default(),
                        version: if ki == 0 { 2 } else { 1 },
                        changed_at: Some(ago(((idx * 7 + ki * 13) % 720 + 2) as i64)),
                    })
                    .collect();
                if key_count > base_keys.len() {
                    keys.push(KeyRow {
                        name: "STRIPE_SECRET_KEY".into(),
                        services: if *slug == "orchard" || *slug == "workshop" { vec![messages::desktop_mock_keys_payment().into()] } else { Vec::new() },
                        version: 1,
                        changed_at: Some(ago(((idx * 5) % 400 + 4) as i64)),
                    });
                }
                let grants = if name == "orchard-dev" || name == "bergbahn-dev" {
                    vec![Grant {
                        id: format!("grant-many-{idx}"),
                        to: bot.clone(),
                        person: me.clone(),
                        names: vec!["DATABASE_URL".into(), "STRIPE_SECRET_KEY".into()],
                        fetched: vec!["DATABASE_URL".into()],
                        until: Some(hence(25 + (idx as i64 % 20))),
                        automatic: false,
                        ..Grant::default()
                    }]
                } else {
                    Vec::new()
                };
                bundles.push(Bundle {
                    name: name.clone(),
                    personal: false,
                    purpose: format!("{label} · {env_label}"),
                    owner: owner.clone(),
                    mine,
                    usable: mine || !always_ask,
                    always_ask,
                    access: Access {
                        people: if mine { vec![mara.clone()] } else { vec![me.clone()] },
                        roles: if *env != "prod" { vec!["member".into()] } else { Vec::new() },
                        groups: if idx % 5 == 0 { vec!["werkstatt".into()] } else { Vec::new() },
                    },
                    keys,
                    grants,
                });
                if idx == 0 {
                    versions.insert(
                        (name, "DATABASE_URL".to_string()),
                        vec![Version { version: 2, created_at: ago(12) }, Version { version: 1, created_at: ago(200) }],
                    );
                }
            }
        }
        // Plus one extra shared collection and Toni's personal collection -> 83 collections total.
        bundles.push(Bundle {
            name: "shared-analytics".into(),
            purpose: messages::desktop_mock_keys_analytics().into(),
            owner: me.clone(),
            mine: true,
            usable: true,
            access: Access { people: Vec::new(), roles: vec!["member".into()], groups: Vec::new() },
            keys: vec![
                KeyRow { name: "ANALYTICS_WRITE_KEY".into(), services: vec![messages::desktop_mock_keys_metrics().into()], version: 1, changed_at: Some(ago(18)) },
                KeyRow { name: "ANALYTICS_READ_KEY".into(), services: Vec::new(), version: 1, changed_at: Some(ago(18)) },
                KeyRow { name: "EXPORT_WEBHOOK_TOKEN".into(), services: Vec::new(), version: 1, changed_at: Some(ago(48)) },
                KeyRow { name: "ARCHIVE_BUCKET_KEY".into(), services: Vec::new(), version: 1, changed_at: Some(ago(90)) },
                KeyRow { name: "REPORT_SIGNING_KEY".into(), services: Vec::new(), version: 1, changed_at: Some(ago(120)) },
            ],
            ..Bundle::default()
        });
        bundles.push(Bundle {
            name: "personal".into(),
            personal: true,
            owner: me.clone(),
            mine: true,
            usable: true,
            keys: vec![
                KeyRow { name: "KARTEN_API_KEY".into(), services: vec![messages::desktop_mock_keys_maps().into()], version: 1, changed_at: Some(ago(5)) },
                KeyRow { name: "PRIVAT_TEST_TOKEN".into(), services: Vec::new(), version: 1, changed_at: Some(ago(40)) },
            ],
            ..Bundle::default()
        });
        Self {
            overview: Overview {
                people: vec![me, mara, jonas, lea],
                groups: vec![Group { name: "werkstatt".into(), members: vec!["mara".into(), "jonas".into()] }],
                bundles,
                ..Overview::default()
            },
            versions,
        }
    }

    fn bundle(&mut self, name: &str) -> Result<&mut Bundle> {
        self.overview.bundles.iter_mut().find(|b| b.name == name)
            .ok_or_else(|| ApiError::local(&messages::desktop_mock_keys_no_collection(name)))
    }

    fn save(&mut self, bundle: &str, name: &str, overwrite: bool) -> Result<u32> {
        let b = self.bundle(bundle)?;
        let version = match b.keys.iter_mut().find(|k| k.name == name) {
            Some(_) if !overwrite => return Err(ApiError::local(&messages::desktop_mock_keys_key_exists(bundle, name))),
            Some(key) => {
                key.version += 1;
                key.changed_at = Some(Utc::now().to_rfc3339());
                key.version
            }
            None => {
                b.keys.push(KeyRow { name: name.into(), version: 1, changed_at: Some(Utc::now().to_rfc3339()), ..KeyRow::default() });
                1
            }
        };
        self.versions.entry((bundle.into(), name.into())).or_default()
            .insert(0, Version { version, created_at: Utc::now().to_rfc3339() });
        Ok(version)
    }
}

impl Mock {
    pub(super) fn load_keys(&self, page: &KeysPage) -> Result<KeysData> {
        Ok(match page {
            KeysPage::Overview => KeysData::Overview(self.keys.overview.clone()),
            KeysPage::Versions { bundle, name } => {
                KeysData::Versions(self.keys.versions.get(&(bundle.clone(), name.clone())).cloned().unwrap_or_default())
            }
        })
    }

    pub(super) fn edit_keys(&mut self, edit: KeysEdit) -> Result<Outcome> {
        let me = self.data.me.clone();
        let keys = &mut self.keys;
        let mut outcome = Outcome::default();
        match edit {
            KeysEdit::Create { bundle, purpose, variables } => {
                if keys.overview.bundles.iter().any(|b| b.name == bundle) {
                    return Err(ApiError::local(&messages::desktop_mock_keys_collection_exists(bundle)));
                }
                keys.overview.bundles.push(Bundle {
                    name: bundle,
                    purpose,
                    owner: who(&me.id, &me.handle, &me.name, "human"),
                    mine: true,
                    usable: true,
                    keys: variables.into_iter().map(|n| row(&n, 0, 0)).collect(),
                    ..Bundle::default()
                });
            }
            KeysEdit::Set { bundle, name, value } => {
                drop(value);
                let version = keys.save(&bundle, &name, true)?;
                outcome.notice = Some(if version > 1 {
                    messages::desktop_keys_value_saved(&name)
                } else {
                    messages::desktop_keys_key_saved(&name)
                });
            }
            KeysEdit::Import { bundle, entries, overwrite } => {
                let names: Vec<String> = entries.iter().map(|(n, _)| n.clone()).collect();
                drop(entries);
                for name in &names {
                    keys.save(&bundle, name, overwrite)?;
                }
                outcome.notice = Some(messages::desktop_keys_keys_saved(list_names(&names)));
            }
            KeysEdit::Grant { bundle, to } => {
                let person = match &to {
                    Subject::Person(handle) => keys.overview.people.iter().find(|p| &p.handle == handle).cloned(),
                    _ => None,
                };
                let b = keys.bundle(&bundle)?;
                match to {
                    Subject::Person(_) => b.access.people.extend(person),
                    Subject::Role(role) => b.access.roles.push(role),
                    Subject::Group(group) => b.access.groups.push(group),
                }
            }
            KeysEdit::Revoke { bundle, from } => {
                let b = keys.bundle(&bundle)?;
                match &from {
                    Subject::Person(handle) => b.access.people.retain(|p| &p.handle != handle),
                    Subject::Role(role) => b.access.roles.retain(|r| r != role),
                    Subject::Group(group) => b.access.groups.retain(|g| g != group),
                }
                outcome.notice = Some(messages::desktop_keys_access_removed(&bundle, rotate_hint(&[]), ""));
            }
            KeysEdit::Purpose { bundle, purpose } => keys.bundle(&bundle)?.purpose = purpose,
            KeysEdit::AlwaysAsk { bundle, on } => keys.bundle(&bundle)?.always_ask = on,
            KeysEdit::Move { bundle, name, to } => {
                let from = keys.bundle(&bundle)?;
                let at = from.keys.iter().position(|k| k.name == name)
                    .ok_or_else(|| ApiError::local(&messages::desktop_mock_keys_no_key(&bundle, &name)))?;
                let key = from.keys.remove(at);
                keys.bundle(&to)?.keys.push(key);
            }
            KeysEdit::Erase { bundle, name } => {
                keys.bundle(&bundle)?.keys.retain(|k| k.name != name);
                keys.versions.remove(&(bundle, name.clone()));
                outcome.notice = Some(messages::desktop_keys_erased(&name));
            }
            KeysEdit::Restore { bundle, name, version } => {
                keys.save(&bundle, &name, true)?;
                outcome.notice = Some(messages::desktop_keys_restored(&name, version));
            }
            KeysEdit::Extend { .. } => {
                return Err(ApiError::local(crate::i18n::messages::key_extensions_unknown_machine()));
            }
            KeysEdit::End { id } => {
                let mut fetched = Vec::new();
                for b in &mut keys.overview.bundles {
                    if let Some(at) = b.grants.iter().position(|g| g.id == id) {
                        fetched = b.grants.remove(at).fetched;
                    }
                }
                outcome.notice = Some(messages::desktop_keys_approval_ended(rotate_hint(&fetched)));
            }
            KeysEdit::Reveal { .. } => {
                return Err(ApiError::local(messages::desktop_mock_keys_no_value()));
            }
        }
        Ok(outcome)
    }
}
