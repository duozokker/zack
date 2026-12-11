use super::*;

#[derive(Clone, Debug)]
pub struct ProfileEdit {
    pub handle: String,
    pub new_handle: Option<String>,
    pub name: Option<String>,
}

impl Http {
    pub(super) fn edit_profile(&mut self, edit: ProfileEdit) -> Result<Outcome> {
        let mut body = json!({"handle": edit.handle});
        if let Some(name) = edit.name {
            body["name"] = json!(name);
        }
        if let Some(handle) = edit.new_handle {
            body["newHandle"] = json!(handle);
        }
        self.call::<serde_json::Value>("actor.update", body)?;
        Ok(Outcome::default())
    }
}
