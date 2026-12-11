use super::projects::*;
use super::*;
use crate::{
    Submitted,
    api::{
        Edit, Project,
        projects::{ProjectEdit, ProjectPatch},
    },
    i18n::messages,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Position {
    Before,
    Inside,
    After,
}

impl Position {
    fn at(point: rune::PointerEvent) -> Self {
        let fraction = point.y / point.h;
        if fraction < 0.3 {
            Self::Before
        } else if fraction > 0.7 {
            Self::After
        } else {
            Self::Inside
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Before => messages::web_projects_before(),
            Self::Inside => messages::web_projects_inside(),
            Self::After => messages::web_projects_after(),
        }
    }
}

fn plan(
    list: &[Project],
    source: &str,
    target: Option<&str>,
    position: Position,
) -> Option<ProjectPatch> {
    let source = list.iter().find(|p| p.slug == source)?;
    let Some(target) = target else {
        return source.parent_id.is_some().then(|| ProjectPatch {
            parent: Some(None),
            ..Default::default()
        });
    };
    let target = list.iter().find(|p| p.slug == target)?;
    let parent = if position == Position::Inside {
        Some(target)
    } else if let Some(id) = &target.parent_id {
        Some(list.iter().find(|p| &p.id == id)?)
    } else {
        None
    };
    if source.id == target.id
        || parent.is_some_and(|p| {
            p.id == source.id
                || p.parent_id.is_some()
                || list
                    .iter()
                    .any(|c| c.parent_id.as_ref() == Some(&source.id))
        })
    {
        return None;
    }
    let anchor = if position == Position::Inside {
        list.iter()
            .rev()
            .find(|p| p.parent_id.as_ref() == Some(&target.id) && p.tier == target.tier && p.id != source.id)
    } else {
        Some(target)
    };
    let mut patch = ProjectPatch {
        parent: Some(parent.map(|p| p.slug.clone())),
        tier: target.tier.clone(),
        focus: (source.focus.is_some() && target.tier.as_deref() != Some("produkt"))
            .then_some(None),
        ..Default::default()
    };
    match anchor {
        Some(p) if position == Position::Before => patch.before = Some(p.slug.clone()),
        Some(p) => patch.after = Some(p.slug.clone()),
        None => patch.sort = Some(0),
    }
    Some(patch)
}

#[derive(Clone)]
struct Payload(String);

fn place(state: &mut State, source: &str, target: Option<&str>, position: Position, tx: &mut Tx) {
    if state.pending.is_some() {
        return;
    }
    let Some(data) = &state.model.data else {
        return;
    };
    let Some(patch) = plan(&data.projects, source, target, position) else {
        return;
    };
    state.projects.moving = None;
    state.submit(
        Edit::Project(ProjectEdit::Move {
            slug: source.into(),
            patch,
        }),
        Submitted::Project(Action::Moved),
        tx,
    );
}

pub(super) fn row(mut element: El, state: &State, slug: &str) -> El {
    if let Some((target, pos)) = &state.projects.over
        && target == slug
    {
        element = match pos {
            Position::Before => element.border_sides([3., 0., 0., 0.], strom()),
            Position::After => element.border_sides([0., 0., 3., 0.], strom()),
            Position::Inside => element.border(2., strom()),
        };
    }
    let source = slug.to_owned();
    let hover = source.clone();
    let target = source.clone();
    element
        .on_drag_payload(move |s: &State| {
            s.pending
                .is_none()
                .then(|| rune::DragPayload::new(Payload(source.clone())))
        })
        .on_payload_hover(move |s: &mut State, event, _| {
            if let Some(point) = event.point() {
                let pos = Position::at(point);
                s.projects.over = event.payload().downcast_ref::<Payload>().and_then(|p| {
                    plan(&s.model.data.as_ref()?.projects, &p.0, Some(&hover), pos)
                        .map(|_| (hover.clone(), pos))
                });
            } else if s
                .projects
                .over
                .as_ref()
                .is_some_and(|(slug, _)| slug == &hover)
            {
                s.projects.over = None;
            }
        })
        .on_payload_drag_end(|s: &mut State, _, _| s.projects.over = None)
        .on_payload_drop_as(move |s: &mut State, p: &Payload, point, tx| {
            place(s, &p.0, Some(&target), Position::at(point), tx)
        })
}

pub(super) struct MoveForm {
    source: String,
    position: Position,
}
pub(super) fn open(s: &mut State, slug: &str, tx: &mut Tx) {
    if s.pending.is_some() { return; }
    s.projects.moving = Some(MoveForm {
        source: slug.into(),
        position: Position::Before,
    });
    s.projects.menu = None;
    tx.focus("place-before", true);
}

pub(super) fn dialog(state: &State, look: Look) -> Option<El> {
    let form = state.projects.moving.as_ref()?;
    let data = state.model.data.as_ref()?;
    let mut positions = super::row().gap(6.);
    for (key, pos) in [
        ("before", Position::Before),
        ("inside", Position::Inside),
        ("after", Position::After),
    ] {
        positions = positions.child(selected_button(
            ghost(&format!("place-{key}"), pos.label(), None, move |s, _| {
                if let Some(form) = &mut s.projects.moving {
                    form.position = pos;
                }
            }),
            form.position == pos,
        ));
    }
    let mut list = col().w_full().gap(4.).scroll(rune::ScrollSpec {
        stick_bottom: false,
    });
    for target in std::iter::once(None).chain(
        data.projects
            .iter()
            .filter(|p| p.slug != form.source)
            .map(Some),
    ) {
        let slug = target.map(|p| p.slug.clone());
        let enabled = plan(&data.projects, &form.source, slug.as_deref(), form.position).is_some();
        let source = form.source.clone();
        let pos = form.position;
        list = list.child(
            ghost(
                &slug.as_ref().map_or_else(
                    || "place-top-level".to_owned(),
                    |slug| format!("place-target-{slug}"),
                ),
                target.map_or(messages::web_projects_top_level(), |p| &p.name),
                None,
                move |s, tx| place(s, &source, slug.as_deref(), pos, tx),
            )
            .disabled(!enabled || state.pending.is_some()),
        );
    }
    Some(project_dialog(
        col().gap(8.).min_h(0.).child(positions).child(list),
        messages::web_projects_move(),
        "project-move-dialog",
        look,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Api;
    use crate::{Pending, api::ApiError, mock::Mock};

    #[test]
    fn destinations_and_atomic_focus() {
        let list = Mock::new().snapshot().unwrap().projects;
        let patch = |target, pos| plan(&list, "farnquadrat", Some(target), pos).unwrap();
        assert_eq!(
            patch("firma", Position::Before).before.as_deref(),
            Some("firma")
        );
        assert_eq!(
            patch("firma", Position::After).after.as_deref(),
            Some("firma")
        );
        let inside = patch("firma", Position::Inside);
        assert_eq!(inside.parent, Some(Some("firma".into())));
        assert_eq!(inside.focus, Some(None));
        assert_eq!(inside.sort, Some(0));
        assert_eq!(
            patch("flockentakt", Position::Inside).after.as_deref(),
            Some("flockentakt-brennplan")
        );
        assert!(
            plan(
                &list,
                "flockentakt",
                Some("flockentakt-brennplan"),
                Position::Inside
            )
            .is_none()
        );
        assert!(plan(&list, "firma", Some("firma"), Position::After).is_none());
        assert_eq!(
            plan(&list, "flockentakt-brennplan", None, Position::Before)
                .unwrap()
                .parent,
            Some(None)
        );
    }

    #[test]
    fn inside_ignores_a_legacy_child_in_another_tier() {
        let mut list = Mock::new().snapshot().unwrap().projects;
        let mut legacy = list
            .iter()
            .find(|p| p.slug == "flockentakt-brennplan")
            .unwrap()
            .clone();
        legacy.id = "legacy".into();
        legacy.slug = "legacy".into();
        legacy.tier = Some("produkt".into());
        list.push(legacy);
        assert_eq!(
            plan(&list, "farnquadrat", Some("flockentakt"), Position::Inside)
                .unwrap()
                .after
                .as_deref(),
            Some("flockentakt-brennplan")
        );
    }

    #[test]
    fn move_undo_and_refused_second_write() {
        let mut state = State::new();
        let mut mock = Mock::new();
        state.model.data = mock.snapshot().ok();
        state.mock = Some(mock);
        let mut tx = Tx::default();
        let project = |s: &State| {
            s.model
                .data
                .as_ref()
                .unwrap()
                .projects
                .iter()
                .find(|p| p.slug == "farnquadrat")
                .unwrap()
                .clone()
        };
        let original = project(&state);
        place(
            &mut state,
            "farnquadrat",
            Some("firma"),
            Position::Inside,
            &mut tx,
        );
        assert_eq!(project(&state).parent_id.as_deref(), Some("firma"));
        assert_eq!(project(&state).focus, None);
        state.undo_last(&mut tx);
        assert_eq!(project(&state).focus, original.focus);
        assert_eq!(project(&state).sort, original.sort);
        assert_eq!(project(&state).parent_id, None);
        state.pending = Some(Pending {
            before: state.model.data.clone(),
            submitted: Submitted::Project(Action::Moved),
            caption: None,
            finish_sound: None,
        });
        place(
            &mut state,
            "farnquadrat",
            Some("firma"),
            Position::Inside,
            &mut tx,
        );
        assert_eq!(project(&state).parent_id, None);
        open(&mut state, "firma", &mut tx);
        assert!(state.projects.moving.is_none());
        state.undo_last(&mut tx);
        assert!(state.projects.undo_move);
        state.model.data.as_mut().unwrap().projects.clear();
        let error = || ApiError::local("Write failed");
        state.finish(Err(error()), Err(error()), &mut tx);
        assert_eq!(project(&state).focus, original.focus);
        assert!(!state.projects.undo_move);
        assert!(state.pending.is_none());
    }
}

#[test]
fn tied_ranks_are_respaced_only_in_the_destination_family() {
    use crate::{
        api::{Api, projects::apply_move},
        mock::Mock,
    };
    let mut mock = Mock::new();
    let data = &mut mock.data;
    for p in &mut data.projects {
        p.sort = 0;
    }
    let mut dormant = data
        .projects
        .iter()
        .find(|p| p.slug == "farnquadrat")
        .unwrap()
        .clone();
    dormant.id = "dormant".into();
    dormant.slug = "dormant".into();
    dormant.dormant_at = Some("2025-01-01".into());
    data.projects.push(dormant);
    data.projects.sort_by(|a, b| a.name.cmp(&b.name));
    let patch = plan(
        &data.projects,
        "glutbogen",
        Some("farnquadrat"),
        Position::Before,
    )
    .unwrap();
    apply_move(data, "glutbogen", &patch).unwrap();
    let siblings: Vec<_> = data
        .projects
        .iter()
        .filter(|p| p.tier.as_deref() == Some("produkt") && p.dormant_at.is_none())
        .map(|p| p.slug.as_str())
        .collect();
    assert_eq!(
        data.projects.iter().find(|p| p.slug == "dormant").unwrap().sort,
        0
    );
    assert_eq!(siblings, ["glutbogen", "farnquadrat", "tonregal"]);
    assert!(
        data.projects
            .iter()
            .filter(|p| p.tier.as_deref() != Some("produkt"))
            .all(|p| p.sort == 0)
    );
    assert!(mock.snapshot().unwrap().projects.iter().all(|p| p.slug != "dormant"));
}
