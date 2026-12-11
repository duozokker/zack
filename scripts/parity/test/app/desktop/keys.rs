pub const KEYS: &[Binding] = &[
    Binding { id: "undo", keys: &["z"], label: "Rückgängig", group: Group::Allgemein, scope: Scope::Keys },
    Binding { id: "nav.heute", keys: &["g h"], label: "Heute", group: Group::Navigation, scope: Scope::Keys },
];

pub fn nav_screen(id: &str) -> Option<Screen> {
    match id {
        "nav.heute" => Some(Screen::Today),
        _ => None,
    }
}
