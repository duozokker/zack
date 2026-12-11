fn capture(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    use crate::keys::hit;
    hit(state, event, tx, "task.delete")
}
