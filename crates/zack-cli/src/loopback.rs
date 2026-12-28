//! A person at this computer presses once: the browser brings a code back to this command. Where
//! that does not work, the typed code does, next to it and without stopping the first.
use crate::{commands, error::Result, proof::pkce};
use std::{pin::pin, time::Duration};
use tokio::{
    sync::mpsc,
    time::{Instant, sleep},
};
use zack_proto::loopback::{Arrived, Loopback, browser};

pub struct Back {
    port: Loopback,
    arrived: mpsc::UnboundedReceiver<Arrived>,
}
impl Back {
    /// Nothing without a browser at this computer or without a free port.
    pub fn open() -> Option<Self> {
        browser()?;
        let (tell, arrived) = mpsc::unbounded_channel();
        let state = pkce().0.to_string();
        let port = Loopback::open(state, move |a| {
            let _ = tell.send(a);
        })?;
        Some(Self { port, arrived })
    }
    /// What the request for the sign-in adds.
    pub fn fields(&self) -> [(&str, &str); 2] {
        self.port.fields()
    }
}

/// Waits for `polled`, which answers after a typed code. `redeem` turns the code of the browser
/// into the sign-in that the page at `link` showed, which comes second here. With `alone` that is
/// the only one. `hint` is the typed way, printed when nothing happened for a while.
pub async fn wait<T>(
    back: Option<Back>,
    polled: impl Future<Output = Result<T>>,
    redeem: impl AsyncFn(String) -> Result<T>,
    link: &str,
    alone: bool,
    mut hint: Option<String>,
    second: Duration,
) -> Result<(Option<T>, Option<T>)> {
    let mut polled = pin!(polled);
    let mut late = pin!(sleep(second * 10));
    let mut back = back;
    let mut shown = None;
    loop {
        let browser = async {
            match &mut back {
                Some(back) => back.arrived.recv().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            token = &mut polled => {
                // Whoever came back in this moment still sees how it ended.
                if let Some(arrived) = back.as_mut().and_then(|b| b.arrived.try_recv().ok()) {
                    arrived.go(link);
                }
                return Ok((Some(token?), shown));
            }
            () = &mut late, if hint.is_some() => {
                commands::print_line(&hint.take().unwrap_or_default())?;
            }
            arrived = browser => {
                back = None;
                let Some(arrived) = arrived else { continue };
                let token = redeem(arrived.code.clone()).await;
                // The page says how it ended.
                arrived.go(link);
                match token {
                    Ok(token) if alone => return Ok((None, Some(token))),
                    Ok(token) => {
                        shown = Some(token);
                        hint = None;
                    }
                    // The typed way is left, and says at once how.
                    Err(_) => late.as_mut().reset(Instant::now()),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Error;
    use std::{
        io::{Read, Write},
        net::TcpStream,
    };

    /// A port, and a browser that comes to it. Ends with what the browser is told.
    fn coming() -> (Back, tokio::task::JoinHandle<String>) {
        let state = "s".repeat(43);
        let (tell, arrived) = mpsc::unbounded_channel();
        let port = Loopback::open(state.clone(), move |a| {
            let _ = tell.send(a);
        })
        .unwrap();
        let address = port.fields()[0].1.to_owned();
        let browser = tokio::task::spawn_blocking(move || {
            let host = address.strip_prefix("http://").unwrap();
            let mut stream = TcpStream::connect(host.strip_suffix("/zack").unwrap()).unwrap();
            let code = "c".repeat(43);
            write!(
                stream,
                "GET /zack?code={code}&state={state} HTTP/1.1\r\n\r\n"
            )
            .unwrap();
            let mut reply = String::new();
            stream.read_to_string(&mut reply).unwrap();
            reply
        });
        (Back { port, arrived }, browser)
    }
    const PAGE: &str = "https://zack.example/connect/1";

    /// The browser brings a code that is no longer good. The typed code still connects.
    #[tokio::test]
    async fn a_failed_way_back_leaves_the_typed_code() {
        let (back, browser) = coming();
        let typed = async {
            let reply = browser.await.unwrap();
            assert!(reply.contains(&format!("Location: {PAGE}")), "{reply}");
            Ok("typed")
        };
        let late = async |_| Err(Error::invalid("too late"));
        let second = Duration::from_secs(1);
        let done = wait(Some(back), typed, late, PAGE, true, None, second).await;
        assert_eq!(done.unwrap(), (Some("typed"), None));
    }

    /// The request runs out while the browser is already here.
    #[tokio::test]
    async fn a_browser_at_the_last_moment_still_gets_the_page() {
        let (mut back, browser) = coming();
        let arrived = back.arrived.recv().await.unwrap();
        let (tell, again) = mpsc::unbounded_channel();
        assert!(tell.send(arrived).is_ok());
        back.arrived = again;
        let over = async { Err::<&str, _>(Error::invalid("The code expired.")) };
        let late = async |_| Err(Error::invalid("too late"));
        let second = Duration::from_secs(1);
        let done = wait(Some(back), over, late, PAGE, true, None, second).await;
        assert!(done.is_err());
        let reply = browser.await.unwrap();
        assert!(reply.contains(&format!("Location: {PAGE}")), "{reply}");
    }
}
