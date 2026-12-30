//! Every sentence somebody reads in Slack because they made an issue or tied a channel there, and what
//! the page about Slack says of it. They speak the language of the person, see [`crate::lang::follow`].
pub fn stranger() -> &'static str {
    t!("slack.stranger")
}
pub fn not_on() -> &'static str {
    t!("slack.not_on")
}
pub fn apart() -> &'static str {
    t!("slack.apart")
}
pub fn driven() -> &'static str {
    t!("slack.driven")
}
pub fn busy() -> &'static str {
    t!("slack.busy")
}
pub fn again() -> &'static str {
    t!("slack.again")
}
pub fn working() -> &'static str {
    t!("slack.working")
}
pub fn help() -> &'static str {
    t!("slack.help")
}
pub fn no_title() -> &'static str {
    t!("slack.no_title")
}
pub fn long_title() -> &'static str {
    t!("slack.long_title")
}
pub fn owners_tie() -> &'static str {
    t!("slack.owners_tie")
}
pub fn admins_stop() -> &'static str {
    t!("slack.admins_stop")
}
pub fn only_channels() -> &'static str {
    t!("slack.only_channels")
}
pub fn invite() -> &'static str {
    t!("slack.invite")
}
pub fn not_tied() -> &'static str {
    t!("slack.not_tied")
}
pub fn heard() -> &'static str {
    t!("slack.heard")
}
pub fn ended() -> &'static str {
    t!("slack.ended")
}
pub fn form() -> &'static str {
    t!("slack.form")
}
pub fn make() -> &'static str {
    t!("slack.make")
}
pub fn title() -> &'static str {
    t!("slack.title")
}
pub fn project() -> &'static str {
    t!("slack.project")
}
pub fn for_whom() -> &'static str {
    t!("slack.for_whom")
}
pub fn words() -> &'static str {
    t!("slack.words")
}
pub fn open() -> &'static str {
    t!("slack.open")
}
pub fn close() -> &'static str {
    t!("slack.close")
}
pub fn somebody() -> &'static str {
    t!("slack.somebody")
}
pub fn someone() -> &'static str {
    t!("slack.someone")
}
pub fn huddle() -> &'static str {
    t!("slack.huddle")
}
pub fn a_file() -> &'static str {
    t!("slack.a_file")
}
pub fn private_channel() -> &'static str {
    t!("slack.private_channel")
}
pub fn channels() -> &'static str {
    t!("slack.channels")
}
pub fn no_channels() -> &'static str {
    t!("slack.no_channels")
}
pub fn stop() -> &'static str {
    t!("slack.stop")
}
pub fn connect_again() -> &'static str {
    t!("slack.connect_again")
}
pub fn again_why() -> &'static str {
    t!("slack.again_why")
}
pub fn no_project(name: &str) -> String {
    t!("slack.no_project", name = name)
}
pub fn two_projects(name: &str) -> String {
    t!("slack.two_projects", name = name)
}
pub fn no_person(name: &str) -> String {
    t!("slack.no_person", name = name)
}
pub fn your_id(id: &str) -> String {
    t!("slack.your_id", id = id)
}
pub fn two_people(name: &str) -> String {
    t!("slack.two_people", name = name)
}
pub fn tied_already(project: &str) -> String {
    t!("slack.tied_already", project = project)
}
pub fn tied_elsewhere(project: &str) -> String {
    t!("slack.tied_elsewhere", project = project)
}
pub fn asked(who: &str) -> String {
    t!("slack.asked", who = who)
}
pub fn refused(why: &str) -> String {
    t!("slack.refused", why = why)
}
pub fn tied(project: &str) -> String {
    t!("slack.tied", project = project)
}
pub fn untied(project: &str) -> String {
    t!("slack.untied", project = project)
}
pub fn from_slack(author: &str) -> String {
    t!("slack.from_slack", author = author)
}
pub fn also(names: &str) -> String {
    t!("slack.also", names = names)
}
pub fn made(number: &str, who: Option<&str>, project: Option<&str>) -> String {
    match (who, project) {
        (None, None) => t!("slack.made", number = number),
        (Some(who), None) => t!("slack.made_for", number = number, who = who),
        (None, Some(project)) => t!("slack.made_in", number = number, project = project),
        (Some(who), Some(project)) => {
            t!(
                "slack.made_for_in",
                number = number,
                who = who,
                project = project
            )
        }
    }
}
/// `None` for a private channel. Its name is nobody else's business.
pub fn since(channel: Option<&str>, project: &str, day: &str, person: &str) -> String {
    let channel = channel.map_or_else(|| private_channel().to_owned(), |name| format!("#{name}"));
    t!(
        "slack.since",
        channel = channel,
        project = project,
        day = day,
        person = person
    )
}
