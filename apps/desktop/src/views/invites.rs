//! Invitations on the team page, for the owner, as on the web
//! (`apps/web/src/access/Invitations.tsx`): invite an address with an optional
//! name and the mail's language, list open invitations, resend, withdraw.
use crate::i18n::messages;
use super::*;
use crate::{
    Submitted,
    api::{Edit, Page, Result, agents::*},
};

pub struct InviteForm {
    pub email: TextEdit,
    pub name: TextEdit,
    pub language: String,
}

#[derive(Default)]
pub struct Invites {
    pub list: Option<Result<Invitations>>,
    pub form: Option<InviteForm>,
    pub error: Option<String>,
}

fn owner(state: &State) -> bool {
    state.model.data.as_ref().is_some_and(|data| data.me.role == "owner")
}

impl State {
    pub fn load_team(&mut self) {
        if owner(self) {
            self.load(Page::Agents(AgentsPage::Invitations));
        }
    }

    fn open_invite(&mut self, tx: &mut Tx) {
        let language = match &self.agents.invites.list {
            Some(Ok(list)) if !list.language.is_empty() => list.language.clone(),
            _ => "de".into(),
        };
        self.agents.invites.form = Some(InviteForm {
            email: TextEdit::default(),
            name: TextEdit::default(),
            language,
        });
        self.agents.invites.error = None;
        tx.focus("invite-email", true);
    }

    fn send_invite(&mut self, tx: &mut Tx) {
        if self.pending.is_some() {
            return;
        }
        let Some(form) = &self.agents.invites.form else { return };
        let email = form.email.text.trim().to_owned();
        if !email.contains('@') {
            self.agents.invites.error = Some(messages::desktop_invites_email_required().into());
            return;
        }
        let name = form.name.text.trim();
        let edit = AgentsEdit::Invite {
            email: email.clone(),
            name: (!name.is_empty()).then(|| name.to_owned()),
            language: form.language.clone(),
        };
        self.agents.invites.error = None;
        self.submit(
            Edit::Agents(edit),
            Submitted::Agents(super::agents::Action::Invited(email)),
            tx,
        );
    }

    fn invitation_write(&mut self, edit: AgentsEdit, notice: String, tx: &mut Tx) {
        if self.pending.is_some() {
            return;
        }
        self.submit(
            Edit::Agents(edit),
            Submitted::Agents(super::agents::Action::Saved {
                notice: Some(notice),
                reload: vec![AgentsPage::Invitations],
            }),
            tx,
        );
    }

    pub(super) fn invited(&mut self, email: &str) {
        self.agents.invites.form = None;
        self.notice(messages::desktop_invites_sent(email), false);
        self.load(Page::Agents(AgentsPage::Invitations));
    }
}

fn status(invitation: &Invitation) -> Option<(&'static str, Color)> {
    match invitation.delivery.as_str() {
        "sending" => Some((messages::desktop_invites_sending(), text_2())),
        "failed" => Some((messages::desktop_invites_undelivered(), glut())),
        "sent" if invitation.expired => Some((messages::desktop_invites_expired(), text_3())),
        _ => None,
    }
}

fn form(state: &State, form: &InviteForm) -> El {
    let languages = [("de", messages::settings_german()), ("en", messages::desktop_invites_english())]
        .into_iter()
        .map(|(code, caption)| {
            super::agents_connect::segment(
                &format!("invite-language-{code}"),
                caption,
                messages::desktop_invites_email_language(),
                form.language == code,
                move |s, _| {
                    if let Some(form) = &mut s.agents.invites.form {
                        form.language = code.into();
                    }
                },
            )
        })
        .collect();
    tile(col().w_full().padding(16.0).gap(8.0).radius(18.0))
        .key("invite-form")
        .child(label(messages::desktop_invites_invite_someone(), TITLE, text_1()))
        .child(label(messages::desktop_invites_email_hint(), META, text_2()).wrap())
        .child(label(messages::desktop_invites_email(), META_STRONG, text_2()))
        .child(
            input(&form.email, "invite-email", messages::desktop_invites_email(), "name@example.com")
                .on_edit(|s: &mut State| &mut s.agents.invites.form.as_mut().unwrap().email)
                .on_submit(State::send_invite),
        )
        .child(label(messages::desktop_invites_optional_name(), META_STRONG, text_2()))
        .child(
            input(&form.name, "invite-name", messages::desktop_invites_optional_name(), "")
                .max_len(crate::text_limits::DISPLAY_NAME)
                .on_edit(|s: &mut State| &mut s.agents.invites.form.as_mut().unwrap().name)
                .on_submit(State::send_invite),
        )
        .child(label(messages::desktop_invites_email_language(), META_STRONG, text_2()))
        .child(super::agents_connect::segments(languages))
        .children(state.agents.invites.error.as_deref().map(|error| label(error, META, glut()).wrap().role("status")))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(ghost("invite-cancel", messages::desktop_invites_cancel(), None, |s, tx| {
                    s.agents.invites.form = None;
                    tx.focus("invite-open", true);
                }))
                .child(
                    ghost("invite-send", messages::desktop_invites_send_invite(), None, State::send_invite)
                        .disabled(state.pending.is_some() || !form.email.text.contains('@')),
                ),
        )
}

/// "Einladungen" on the team page; the owner only.
pub fn section(state: &State) -> Option<El> {
    if !owner(state) {
        return None;
    }
    let invites = &state.agents.invites;
    let mut section = col().key("invitations").w_full().gap(8.0).px(8.0).child(
        row()
            .w_full()
            .center_y()
            .child(label(messages::desktop_invites_invites(), TITLE, text_1()).grow(1.0))
            .child(
                ghost("invite-open", messages::desktop_invites_invite(), Some(&icons::PLUS), State::open_invite)
                    .disabled(invites.form.is_some()),
            ),
    );
    if let Some(open) = &invites.form {
        section = section.child(form(state, open));
    }
    let list = match &invites.list {
        Some(Ok(list)) => &list.invitations,
        Some(Err(error)) => return Some(section.child(label(error.one_line(), META, glut()).wrap())),
        None => return Some(section),
    };
    for invitation in list {
        let (resend, withdraw) = (invitation.email.clone(), invitation.email.clone());
        let meta = format!(
            "{}{}",
            invitation.invited_by.as_ref().map_or(String::new(), |by| messages::desktop_invites_invited_by(by)),
            super::agents_connect::short_date(&invitation.issued_at)
        );
        section = section.child(
            tile(row().w_full().padding(12.0).gap(10.0).center_y().radius(14.0))
                .key(format!("invitation-{}", invitation.id))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
label(&invitation.email, META_STRONG, text_1()).wrap(),
                        )
                        .child(label(meta, META, text_2()))
                        .children(status(invitation).map(|(text, color)| label(text, META, color))),
                )
                .child(
                    ghost(&format!("invite-resend-{}", invitation.id), messages::desktop_invites_resend(), None, move |s, tx| {
                        s.invitation_write(
                            AgentsEdit::InviteResend(resend.clone()),
                            messages::desktop_invites_resent(&resend),
                            tx,
                        )
                    })
                    .disabled(state.pending.is_some()),
                )
                .child(
                    ghost(&format!("invite-withdraw-{}", invitation.id), messages::desktop_invites_withdraw(), None, move |s, tx| {
                        s.invitation_write(
                            AgentsEdit::InviteWithdraw(withdraw.clone()),
                            messages::desktop_invites_withdrawn(&withdraw),
                            tx,
                        )
                    })
                    .disabled(state.pending.is_some()),
                ),
        );
    }
    Some(section)
}
