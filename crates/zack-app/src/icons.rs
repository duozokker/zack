//! Icons: Lucide (ISC), 24 grid, plus the status and state glyphs of `design/approved.html`.
//! Generated once from the design contract. Everything draws in `currentColor`.
use rune::Icon;

macro_rules! lucide {
    ($($name:ident = $id:literal, $body:literal;)*) => {$(
        pub static $name: Icon = Icon { name: $id, view: 24.0, body: concat!(
            r#"<g fill="none" stroke="currentColor" stroke-width="2.25" stroke-linecap="round" stroke-linejoin="round">"#,
            $body, "</g>") };
    )*};
}
macro_rules! glyph {
    ($($name:ident = $id:literal, $view:literal, $body:literal;)*) => {$(
        pub static $name: Icon = Icon { name: $id, view: $view, body: $body };
    )*};
}

lucide! {
    INBOX = "inbox", r##"<polyline points="22 12 16 12 14 15 10 15 8 12 2 12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/>"##;
    ARCHIVE = "archive", r##"<rect x="2" y="3" width="20" height="5" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/>"##;
    USER = "user", r##"<path d="M17.925 20.056a6 6 0 0 0-11.851.001"/><circle cx="12" cy="11" r="4"/><circle cx="12" cy="12" r="10"/>"##;
    ISSUES = "issues", r##"<path d="M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83z"/><path d="M2 12a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 12"/><path d="M2 17a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 17"/>"##;
    PROJECT = "project", r##"<path d="M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z"/><path d="m3.3 7 8.7 5 8.7-5"/><path d="M12 22V12"/>"##;
    VIEWS = "views", r##"<path d="M17 3a2 2 0 0 1 2 2v15a1 1 0 0 1-1.496.868l-4.512-2.578a2 2 0 0 0-1.984 0l-4.512 2.578A1 1 0 0 1 5 20V5a2 2 0 0 1 2-2z"/>"##;
    WIKI = "wiki", r##"<path d="M12 5v16"/><path d="M20.001 19A2 2 0 0022 17V5a2 2 0 00-1.999-2L16 3.002A5 5 0 0012 5a5 5 0 00-4-2H4a2 2 0 00-2 2v12a2 2 0 001.999 2H8a5 5 0 014 2 5 5 0 014-2z"/>"##;
    KEY = "key", r##"<path d="M2.586 17.414A2 2 0 0 0 2 18.828V21a1 1 0 0 0 1 1h3a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h1a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h.172a2 2 0 0 0 1.414-.586l.814-.814a6.5 6.5 0 1 0-4-4z"/><circle cx="16.5" cy="7.5" r=".5" fill="currentColor"/>"##;
    MONITOR = "monitor", r##"<rect width="20" height="14" x="2" y="3" rx="2"/><line x1="8" x2="16" y1="21" y2="21"/><line x1="12" x2="12" y1="17" y2="21"/>"##;
    PALETTE = "palette", r##"<path d="M11 17a4 4 0 0 1-8 0V5a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2Z"/><path d="M16.7 13H19a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2H7"/><path d="M 7 17h.01"/><path d="m11 8 2.3-2.3a2.4 2.4 0 0 1 3.404.004L18.6 7.6a2.4 2.4 0 0 1 .026 3.434L9.9 19.8"/>"##;
    PEN = "pencil", r##"<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/>"##;
    CLIP = "paperclip", r##"<path d="m16 6-8.414 8.586a2 2 0 0 0 2.829 2.829l8.414-8.586a4 4 0 1 0-5.657-5.657l-8.379 8.551a6 6 0 1 0 8.485 8.485l8.379-8.551"/>"##;
    SEARCH = "search", r##"<path d="m21 21-4.34-4.34"/><circle cx="11" cy="11" r="8"/>"##;
    SCREEN = "screen", r##"<rect width="20" height="14" x="2" y="3" rx="2"/><path d="M8 21h8"/><path d="M12 17v4"/>"##;
    PANEL = "panel", r##"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/>"##;
    PLUS = "plus", r##"<path d="M5 12h14"/><path d="M12 5v14"/>"##;
    LIST = "list", r##"<path d="M3 5h.01"/><path d="M3 12h.01"/><path d="M3 19h.01"/><path d="M8 5h13"/><path d="M8 12h13"/><path d="M8 19h13"/>"##;
    BOARD = "board", r##"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/><path d="M15 3v18"/>"##;
    FILTER = "filter", r##"<path d="M2 5h20"/><path d="M6 12h12"/><path d="M9 19h6"/>"##;
    MIC = "mic", r##"<path d="M12 19v3"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/><rect x="9" y="2" width="6" height="13" rx="3"/>"##;
    STOP = "square", r##"<rect width="14" height="14" x="5" y="5" rx="2" fill="currentColor"/>"##;
    EYE = "eye", r##"<path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0"/><circle cx="12" cy="12" r="3"/>"##;
    X = "x", r##"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"##;
    CHECK = "check", r##"<path d="M20 6 9 17l-5-5"/>"##;
    RIGHT = "right", r##"<path d="M5 12h14"/><path d="m12 5 7 7-7 7"/>"##;
    LOCATE = "locate", r##"<circle cx="12" cy="12" r="7"/><circle cx="12" cy="12" r="1"/><path d="M12 2v3m0 14v3M2 12h3m14 0h3"/>"##;
    FOLD = "fold", r##"<path d="m7 3 5 5 5-5M7 21l5-5 5 5M3 12h18"/>"##;
    UNFOLD = "unfold", r##"<path d="m7 8 5-5 5 5M7 16l5 5 5-5M3 12h18"/>"##;
    CHEVL = "chevl", r##"<path d="m15 18-6-6 6-6"/>"##;
    CHEV = "chev", r##"<path d="m9 18 6-6-6-6"/>"##;
    DOWN = "down", r##"<path d="m6 9 6 6 6-6"/>"##;
    SETTINGS = "settings", r##"<path d="M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915"/><circle cx="12" cy="12" r="3"/>"##;
    PLAY = "play", r##"<polygon points="6 3 20 12 6 21 6 3"/>"##;
    CLOCK = "clock", r##"<circle cx="12" cy="12" r="10"/><path d="M12 6v6h4"/>"##;
    REPLY = "reply", r##"<path d="M20 4v7a4 4 0 0 1-4 4H4"/><path d="m9 10-5 5 5 5"/>"##;
    UNDO = "undo", r##"<path d="M9 14 4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11"/>"##;
    PR = "pr", r##"<circle cx="18" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><path d="M13 6h3a2 2 0 0 1 2 2v7"/><line x1="6" x2="6" y1="9" y2="21"/>"##;
    MERGED = "merged", r##"<circle cx="18" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><path d="M6 21V9a9 9 0 0 0 9 9"/>"##;
    BOLD = "bold", r##"<path d="M6 12h9a4 4 0 0 1 0 8H7a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1h7a4 4 0 0 1 0 8"/>"##;
    ITALIC = "italic", r##"<line x1="19" x2="10" y1="4" y2="4"/><line x1="14" x2="5" y1="20" y2="20"/><line x1="15" x2="9" y1="4" y2="20"/>"##;
    HEADING = "heading", r##"<path d="M6 12h12"/><path d="M6 20V4"/><path d="M18 20V4"/>"##;
    CODE = "code", r##"<path d="m16 18 6-6-6-6"/><path d="m8 6-6 6 6 6"/>"##;
    LINK = "link", r##"<path d="M9 17H7A5 5 0 0 1 7 7h2"/><path d="M15 7h2a5 5 0 1 1 0 10h-2"/><line x1="8" x2="16" y1="12" y2="12"/>"##;
    FOLDER = "folder", r##"<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"##;
    COPY = "copy", r##"<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"##;
    PAGE = "page", r##"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M14 2v5a1 1 0 0 0 1 1h5"/><path d="M10 9H8"/><path d="M16 13H8"/><path d="M16 17H8"/>"##;
    MORE = "more", r##"<circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/><circle cx="5" cy="12" r="1"/>"##;
    CMD = "cmd", r##"<path d="M15 6v12a3 3 0 1 0 3-3H6a3 3 0 1 0 3 3V6a3 3 0 1 0-3 3h12a3 3 0 1 0-3-3"/>"##;
    SHIFT = "shift", r##"<path d="M9 19a1 1 0 0 0 1 1h4a1 1 0 0 0 1-1v-6a1 1 0 0 1 1-1h3.293a.707.707 0 0 0 .5-1.207l-7.086-7.086a1 1 0 0 0-1.414 0l-7.086 7.086a.707.707 0 0 0 .5 1.207H8a1 1 0 0 1 1 1z"/>"##;
    USERS = "users", r##"<path d="M18 21a8 8 0 0 0-16 0"/><circle cx="10" cy="8" r="5"/><path d="M22 20c0-3.37-2-6.5-4-8a5 5 0 0 0-.45-8.3"/>"##;
    MILESTONE = "milestone", r##"<path d="M2.7 10.3a2.41 2.41 0 0 0 0 3.41l7.59 7.59a2.41 2.41 0 0 0 3.41 0l7.59-7.59a2.41 2.41 0 0 0 0-3.41l-7.59-7.59a2.41 2.41 0 0 0-3.41 0Z"/>"##;
    CALENDAR = "calendar", r##"<path d="M8 2v3"/><path d="M16 2v3"/><rect x="3" y="3" width="18" height="18" rx="2"/><path d="M3 9h18"/>"##;
    CYCLE = "cycle", r##"<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>"##;
    PLUG = "plug", r##"<path d="M6.3 20.3a2.4 2.4 0 0 0 3.4 0L12 18l-6-6-2.3 2.3a2.4 2.4 0 0 0 0 3.4Z"/><path d="m2 22 3-3"/><path d="M7.5 13.5 10 11"/><path d="M10.5 16.5 13 14"/><path d="m18 3-4 4h6l-4 4"/>"##;
    MAP = "map", r##"<circle cx="6" cy="19" r="3"/><path d="M9 19h8.5a3.5 3.5 0 0 0 0-7h-11a3.5 3.5 0 0 1 0-7H15"/><circle cx="18" cy="5" r="3"/>"##;
    SHIELD = "shield", r##"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/><path d="m9 12 2 2 4-4"/>"##;
    LOCK = "lock", r##"<circle cx="12" cy="16" r="1"/><rect x="3" y="10" width="18" height="12" rx="2"/><path d="M7 10V7a5 5 0 0 1 10 0v3"/>"##;
    CAL2 = "cal2", r##"<path d="M6 5h12"/><path d="M4 12h10"/><path d="M12 19h8"/>"##;
    COMMENT = "comment", r##"<path d="M22 17a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 21.286V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2z"/>"##;
    SUB = "sub", r##"<path d="M8 5h13"/><path d="M13 12h8"/><path d="M13 19h8"/><path d="M3 10a2 2 0 0 0 2 2h3"/><path d="M3 5v12a2 2 0 0 0 2 2h3"/>"##;
    BLOCK = "block", r##"<path d="M2.586 16.726A2 2 0 0 1 2 15.312V8.688a2 2 0 0 1 .586-1.414l4.688-4.688A2 2 0 0 1 8.688 2h6.624a2 2 0 0 1 1.414.586l4.688 4.688A2 2 0 0 1 22 8.688v6.624a2 2 0 0 1-.586 1.414l-4.688 4.688a2 2 0 0 1-1.414.586H8.688a2 2 0 0 1-1.414-.586z"/><path d="M8 12h8"/>"##;
    BOLT = "bolt", r##"<path d="M15.914 4a1.5 1.5 0 00-2.474-1.561l-9 9A1.5 1.5 0 005.5 14h4.002a.5.5 0 01.471.666L8.086 20a1.5 1.5 0 002.475 1.56l9-9A1.5 1.5 0 0018.5 10h-3.997a.5.5 0 01-.472-.667z"/>"##;
    OFF = "off", r##"<path d="M10.94 5.274A7 7 0 0 1 15.71 10h1.79a4.5 4.5 0 0 1 4.222 6.057"/><path d="M18.796 18.81A4.5 4.5 0 0 1 17.5 19H9A7 7 0 0 1 5.79 5.78"/><path d="m2 2 20 20"/>"##;
    TAG = "tag", r##"<path d="M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z"/><circle cx="7.5" cy="7.5" r=".5" fill="currentColor"/>"##;
    SIGNAL = "signal", r##"<path d="M2 20h.01"/><path d="M7 20v-4"/><path d="M12 20v-8"/><path d="M17 20V8"/>"##;
    WARN = "warn", r##"<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/>"##;
    COMPANY = "company", r##"<path d="M6 22V4a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v18Z"/><path d="M6 12H4a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2h2"/><path d="M18 9h2a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-2"/><path d="M10 6h4"/><path d="M10 10h4"/><path d="M10 14h4"/><path d="M10 18h4"/>"##;
    DEAL = "deal", r##"<path d="m11 17 2 2a1 1 0 1 0 3-3"/><path d="m14 14 2.5 2.5a1 1 0 1 0 3-3l-3.88-3.88a3 3 0 0 0-4.24 0l-.88.88a1 1 0 1 1-3-3l2.81-2.81a5.79 5.79 0 0 1 7.06-.87l.47.28a2 2 0 0 0 1.42.25L21 4"/><path d="m21 3 1 11h-2"/><path d="M3 3 2 14l6.5 6.5a1 1 0 1 0 3-3"/><path d="M3 4h8"/>"##;
    TASK = "task", r##"<circle cx="12" cy="12" r="10"/><path d="m9 12 2 2 4-4"/>"##;
    REPORT = "report", r##"<path d="M3 3v16a2 2 0 0 0 2 2h16"/><path d="M18 17V9"/><path d="M13 17V5"/><path d="M8 17v-3"/>"##;
    PHONE = "phone", r##"<path d="M13.832 16.568a1 1 0 0 0 1.213-.303l.355-.465A2 2 0 0 1 17 15h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2A18 18 0 0 1 2 4a2 2 0 0 1 2-2h3a2 2 0 0 1 2 2v3a2 2 0 0 1-.8 1.6l-.468.351a1 1 0 0 0-.292 1.233 14 14 0 0 0 6.392 6.384"/>"##;
    MAIL = "mail", r##"<path d="m22 7-8.991 5.727a2 2 0 0 1-2.009 0L2 7"/><rect x="2" y="4" width="20" height="16" rx="2"/>"##;
    ARROWUP = "arrowup", r##"<path d="m5 12 7-7 7 7"/><path d="M12 19V5"/>"##;
    SORT = "sort", r##"<path d="m21 16-4 4-4-4"/><path d="M17 20V4"/><path d="m3 8 4-4 4 4"/><path d="M7 4v16"/>"##;
    SLIDERS = "sliders", r##"<path d="M14 17H5"/><path d="M19 7h-9"/><circle cx="17" cy="17" r="3"/><circle cx="7" cy="7" r="3"/>"##;
    ARROWDOWN = "arrowdown", r##"<path d="M12 5v14"/><path d="m19 12-7 7-7-7"/>"##;
}

glyph! {
    RING_NEEDS = "ring-needs", 14.0, r##"<circle cx="7" cy="7" r="5.75" fill="none" stroke="currentColor" stroke-width="1.5"/><circle cx="7" cy="7" r="2.75" fill="currentColor"/>"##;
    RING_WORKING = "ring-working", 14.0, r##"<circle cx="7" cy="7" r="5.75" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M7 3.5A3.5 3.5 0 0 1 7 10.5Z" fill="currentColor"/>"##;
    RING_BLOCKED = "ring-blocked", 14.0, r##"<circle cx="7" cy="7" r="5.75" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M4.5 7h5" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"/>"##;
    RING_TODO = "ring-todo", 14.0, r##"<circle cx="7" cy="7" r="5.75" fill="none" stroke="currentColor" stroke-width="1.5"/>"##;
    RING_BACKLOG = "ring-backlog", 14.0, r##"<circle cx="7" cy="7" r="5.75" fill="none" stroke="currentColor" stroke-width="1.5" stroke-dasharray="1.8 1.8"/>"##;
    DISC = "disc", 14.0, r##"<circle cx="7" cy="7" r="6.5" fill="currentColor"/>"##;
    DISC_CHECK = "disc-check", 14.0, r##"<path d="m4.4 7.2 1.8 1.8 3.5-3.7" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"##;
    DISC_CROSS = "disc-cross", 14.0, r##"<path d="m5 5 4 4M9 5 5 9" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"##;
    TICK = "tick", 24.0, r##"<path d="M20 6 9 17l-5-5" fill="none" stroke="currentColor" stroke-width="3.5" stroke-linecap="round" stroke-linejoin="round"/>"##;
    DIAMOND = "diamond", 10.0, r##"<path d="M5 .8 9.2 5 5 9.2.8 5Z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="miter"/>"##;
    DIAMOND_FULL = "diamond-full", 10.0, r##"<path d="M5 .8 9.2 5 5 9.2.8 5Z" fill="currentColor" stroke="currentColor" stroke-width="1.3"/>"##;
    PRIO_NONE = "prio-none", 16.0, r##"<path d="M3 8h10" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-dasharray="2 2.6"/>"##;
    PRIO_MARK = "prio-mark", 16.0, r##"<path d="M8 4.5v4" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"/><circle cx="8" cy="11.3" r="1" fill="currentColor"/>"##;
    PRIO_ON_1 = "prio-on-1", 16.0, r##"<rect x="2.0" y="9" width="3" height="5" rx="1" fill="currentColor"/>"##;
    PRIO_OFF_1 = "prio-off-1", 16.0, r##"<rect x="6.5" y="6" width="3" height="8" rx="1" fill="currentColor"/><rect x="11.0" y="3" width="3" height="11" rx="1" fill="currentColor"/>"##;
    PRIO_ON_2 = "prio-on-2", 16.0, r##"<rect x="2.0" y="9" width="3" height="5" rx="1" fill="currentColor"/><rect x="6.5" y="6" width="3" height="8" rx="1" fill="currentColor"/>"##;
    PRIO_OFF_2 = "prio-off-2", 16.0, r##"<rect x="11.0" y="3" width="3" height="11" rx="1" fill="currentColor"/>"##;
    PRIO_ON_3 = "prio-on-3", 16.0, r##"<rect x="2.0" y="9" width="3" height="5" rx="1" fill="currentColor"/><rect x="6.5" y="6" width="3" height="8" rx="1" fill="currentColor"/><rect x="11.0" y="3" width="3" height="11" rx="1" fill="currentColor"/>"##;
}

/// The pictures somebody can give a saved view.
pub static VIEW: [&Icon; 16] = [
    &VIEWS, &LIST, &BOARD, &PROJECT, &USER, &USERS, &BOLT, &SIGNAL, &CALENDAR, &CYCLE, &MILESTONE,
    &TAG, &CLOCK, &WARN, &LOCK, &COMMENT,
];
