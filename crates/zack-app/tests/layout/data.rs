//! The demo workspace, and the same workspace as bad as real data gets.
use zack_app::model::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Data {
    /// The demo workspace.
    Normal,
    /// 200-character titles, unbreakable mail addresses, Arabic, emoji, 40 projects.
    Long,
    /// Every name is one letter.
    Short,
    /// You, and nothing else.
    Empty,
}
impl Data {
    pub const ALL: [Data; 4] = [Data::Normal, Data::Long, Data::Short, Data::Empty];
    pub fn name(self) -> &'static str {
        match self {
            Data::Normal => "demo data",
            Data::Long => "long data",
            Data::Short => "one-letter names",
            Data::Empty => "no items",
        }
    }
}

const TITLES: [&str; 5] = [
    "Keep the original file name, upload time and uploader on every import so that support can trace a wrong row back to the exact source file, the person who sent it and the hour in which it arrived here",
    "Forward support+invoices.and-reminders.for-the-billing-team@accounts.example-company-with-a-long-name.example to the shared inbox and answer maximiliane.von-hohenstein-lichtenberg@subsidiary.example",
    "Donaudampfschifffahrtsgesellschaftskapitänskajütenschlüssel und Rindfleischetikettierungsüberwachungsaufgabenübertragungsgesetz prüfen, bevor die Steuerberatungsgesellschaftsunterlagen rausgehen 2027",
    "إصلاح خطأ في صفحة الدفع حيث لا يظهر المبلغ الإجمالي للعملاء الذين يستخدمون أكثر من عملة واحدة في نفس الطلب ثم إرسال تقرير مفصل إلى فريق المحاسبة قبل نهاية الأسبوع القادم حتى لا يتكرر الخطأ مرة أخرى",
    "🚀🔥 Ship the new onboarding 🎉✨ with 👩‍💻👨‍💻 pairing, 🧪 tests, 📦 packaging, 🔐 keys, 💳 payments, 📬 mail and 🗺️ roadmap 🚧 before 🎄 so nobody 🙈 has to 🧯 firefight 🌙 at night 😴 or on 🏖️ holiday 🥲",
];
const NAMES: [&str; 5] = [
    "Maximiliane-Theodora von Hohenstein-Lichtenberg",
    "maximiliane.hohenstein@accounts.example-company.example",
    "claude-opus-frontend-refactoring-mac-studio-berlin-02",
    "عبد الرحمن بن عبد العزيز الإسكندراني",
    "Zoë 🚀 Fitzgerald-Ramanathan 🎉",
];
const PROJECTS: [&str; 4] = [
    "Customer onboarding and self-service billing migration 2027",
    "Steuerberatungsgesellschaftsschnittstellenmodernisierung",
    "بوابة العملاء الجديدة والمدفوعات الإلكترونية",
    "🚀 Launch week: website, film and newsletter 🎉",
];

fn long<const N: usize>(from: [&str; N], n: usize) -> String {
    from[n % N].into()
}
/// One letter, the same for the same kind of thing. None of them is a word or a key in the app.
fn letter(c: char) -> String {
    c.into()
}

pub fn apply(db: &mut Db, data: Data) {
    match data {
        Data::Normal => return,
        Data::Empty => {
            let months = std::mem::take(&mut db.timeline.months);
            let me = db.me.clone();
            let who = db.who.iter().filter(|w| w.id == me).cloned().collect();
            *db = Db::empty();
            (db.me, db.who, db.timeline.months) = (me, who, months);
        }
        Data::Long | Data::Short => rename(db, data == Data::Long),
    }
    db.derive();
}

fn rename(db: &mut Db, wide: bool) {
    let title = |n| if wide { long(TITLES, n) } else { letter('ø') };
    let name = |n| if wide { long(NAMES, n) } else { letter('þ') };
    let project = |n| {
        if wide {
            long(PROJECTS, n)
        } else {
            letter('ð')
        }
    };
    let words = |n| {
        if wide {
            long(TITLES, n + 1)
        } else {
            letter('æ')
        }
    };
    let label = |n| {
        if wide {
            long(PROJECTS, n + 1)
        } else {
            letter('ł')
        }
    };

    for (n, w) in db.who.iter_mut().enumerate() {
        w.name = name(n);
    }
    for (n, i) in db.issues.iter_mut().enumerate() {
        i.title = title(n);
        i.desc = words(n);
        for (k, l) in i.labels.iter_mut().enumerate() {
            *l = label(n + k);
        }
        for (k, a) in i.act.iter_mut().enumerate() {
            a.text = words(n + k);
        }
        if let Some(s) = &mut i.stand {
            (s.done, s.next, s.needs) = (words(n), words(n + 1), words(n + 2));
            (s.goal, s.at_place) = (words(n + 3), label(n));
        }
    }
    if wide && !db.projects.is_empty() {
        let few = db.projects.clone();
        for n in few.len()..40 {
            let mut p = few[n % few.len()].clone();
            p.id = format!("{}-{n}", p.id);
            db.projects.push(p);
        }
    }
    for (n, p) in db.projects.iter_mut().enumerate() {
        p.name = project(n);
        p.goal = words(n);
        for m in &mut p.ms {
            m.name = label(n);
        }
    }
    for a in &mut db.agents {
        if wide {
            a.machine = "build-runner-mac-studio.office.example-company.internal".into();
            a.wake = words(0);
            a.access = words(1);
        } else {
            (a.machine, a.wake, a.access) = (letter('đ'), letter('ħ'), letter('ŋ'));
        }
    }
    for (n, a) in db.inbox.iter_mut().chain(&mut db.snoozed).enumerate() {
        a.q = words(n);
        a.cx = words(n + 1);
        for (k, o) in a.opts.iter_mut().enumerate() {
            (o.label, o.note) = (label(k), words(n + k));
        }
        for (k, key) in a.keys.iter_mut().enumerate() {
            key.right = words(n + k);
        }
    }
    for (n, q) in db.quiet.iter_mut().enumerate() {
        (q.q, q.text) = (words(n), words(n + 2));
    }
    for (n, v) in db.views.iter_mut().enumerate() {
        (v.name, v.caption) = (label(n), words(n));
    }
    for (n, c) in db.vault.iter_mut().enumerate() {
        c.name = label(n);
        c.last = words(n);
        for (key, use_) in &mut c.keys {
            if wide {
                *key = format!("{key}_FOR_THE_PRODUCTION_BILLING_WEBHOOK_EU_CENTRAL");
                *use_ = words(n);
            } else {
                (*key, *use_) = (letter('œ'), letter('ß'));
            }
        }
    }
    for (n, l) in db.leases.iter_mut().enumerate() {
        l.machine = label(n);
    }
    for (n, p) in db.pages.iter_mut().enumerate() {
        p.name = label(n);
        for (k, b) in p.body.iter_mut().enumerate() {
            match b {
                Block::P(s) => *s = words(n + k),
                Block::H(s) => *s = label(n + k),
                Block::Ul(list) => {
                    for (j, s) in list.iter_mut().enumerate() {
                        *s = words(n + k + j);
                    }
                }
                Block::Issues(_) | Block::Mermaid(_) => {}
            }
        }
        for (k, f) in p.facts.iter_mut().enumerate() {
            (f.text, f.source) = (words(n + k), label(n + k));
        }
    }
}

/// Everything in the workspace a view may print, with what kind of thing it is. A finding names
/// the kind, so the same cause reads the same with every data set.
pub fn names(db: &Db) -> Vec<(String, &'static str)> {
    let mut out: Vec<(String, &'static str)> = vec![];
    let mut add = |s: &str, kind: &'static str| {
        if !s.is_empty() {
            out.push((s.to_string(), kind));
        }
    };
    for w in &db.who {
        add(&w.name, "«name»");
        add(&w.id, "«name»");
    }
    for i in &db.issues {
        add(&i.title, "«title»");
        add(&i.desc, "«text»");
        i.labels.iter().for_each(|l| add(l, "«label»"));
        i.act.iter().for_each(|a| add(&a.text, "«text»"));
        if let Some(s) = &i.stand {
            for x in [&s.done, &s.next, &s.needs, &s.goal, &s.at_place] {
                add(x, "«text»");
            }
        }
    }
    for p in &db.projects {
        add(&p.name, "«project»");
        add(&p.goal, "«text»");
        p.ms.iter().for_each(|m| add(&m.name, "«milestone»"));
    }
    for a in &db.agents {
        add(&a.id, "«name»");
        add(&a.machine, "«machine»");
        add(&a.wake, "«text»");
        add(&a.access, "«text»");
    }
    for a in db.inbox.iter().chain(&db.snoozed) {
        add(&a.q, "«question»");
        add(&a.cx, "«text»");
        for o in &a.opts {
            add(&o.label, "«option»");
            add(&o.note, "«text»");
        }
        for k in &a.keys {
            add(&k.name, "«key»");
            add(&k.right, "«text»");
        }
    }
    for q in &db.quiet {
        add(&q.q, "«question»");
        add(&q.text, "«text»");
    }
    for v in &db.views {
        add(&v.name, "«view»");
        add(&v.caption, "«text»");
    }
    for c in &db.vault {
        add(&c.name, "«collection»");
        add(&c.last, "«text»");
        for (key, use_) in &c.keys {
            add(key, "«key»");
            add(use_, "«text»");
        }
    }
    for p in &db.pages {
        add(&p.name, "«page»");
        for b in &p.body {
            match b {
                Block::P(s) => add(s, "«text»"),
                Block::H(s) => add(s, "«heading»"),
                Block::Ul(l) => l.iter().for_each(|s| add(s, "«text»")),
                Block::Issues(_) | Block::Mermaid(_) => {}
            }
        }
        for f in &p.facts {
            add(&f.text, "«text»");
            add(&f.source, "«source»");
        }
    }
    // The longest first, so a name never cuts a longer one apart.
    out.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
    out.dedup_by(|a, b| a.0 == b.0);
    out
}
