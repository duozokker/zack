fn send(&self) {
    let url = format!("{}/api/v1/op/{op}", self.config.url);
    self.client.post(url);
}
