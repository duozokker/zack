fn capture(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let hit = |state: &State, tx: &Tx, id: &str| keys::hit(state, event, tx, id);
    if let Some(screen) = keys::sequence(state, tx, 'h').and_then(keys::nav_screen) {
        state.show(screen, tx);
        return true;
    }
    if hit(state, tx, "undo") { state.undo_last(tx); return true; }
    false
}
