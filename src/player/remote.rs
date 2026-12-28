//! One channel per media part. No libmpv handle crosses a thread boundary.
use serde_json::Value;
use std::{
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

type Reply = Result<Value, String>;

struct Request {
    action: String,
    args: Value,
    deadline: Instant,
    reply: mpsc::Sender<Reply>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Remote(Arc<Mutex<Option<mpsc::SyncSender<Request>>>>);

pub(super) struct Channel {
    remote: Remote,
    inbox: mpsc::Receiver<Request>,
}

impl Remote {
    pub(super) fn attach(&self) -> Channel {
        let (sender, inbox) = mpsc::sync_channel(1);
        *self.0.lock().unwrap() = Some(sender);
        Channel {
            remote: self.clone(),
            inbox,
        }
    }

    pub(crate) fn request(&self, action: &str, args: &Value) -> Reply {
        const NOT_READY: &str = "Lecteur indisponible ou en cours de chargement.";
        let (reply, result) = mpsc::channel();
        // The current mpv event wait is at most 200 ms. Expire unprocessed
        // requests before replying so a delayed seek cannot affect a new file.
        let sender = self.0.lock().unwrap().clone().ok_or(NOT_READY)?;
        sender
            .try_send(Request {
                action: action.to_owned(),
                args: args.clone(),
                deadline: Instant::now() + Duration::from_millis(450),
                reply,
            })
            .map_err(|_| NOT_READY)?;
        result
            .recv_timeout(Duration::from_millis(500))
            .map_err(|_| "Délai du lecteur dépassé. Vérifiez player.state.")?
    }
}

impl Channel {
    pub(super) fn poll(&self, apply: impl FnOnce(&str, &Value) -> Reply) {
        if let Ok(req) = self.inbox.try_recv()
            && Instant::now() < req.deadline
        {
            let _ = req.reply.send(apply(&req.action, &req.args));
        }
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        self.remote.0.lock().unwrap().take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_ready_player_receives_orders_and_expired_requests_are_inert() {
        let remote = Remote::default();
        assert!(remote.request("player.state", &json!({})).is_err());
        let channel = remote.attach();
        let (reply, _) = mpsc::channel();
        remote
            .0
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .send(Request {
                action: "player.pause".into(),
                args: json!({}),
                deadline: Instant::now(),
                reply,
            })
            .unwrap();
        channel.poll(|_, _| panic!("requête expirée"));
        let client = remote.clone();
        let worker = std::thread::spawn(move || client.request("player.seek", &json!({"ms":1234})));
        let limit = Instant::now() + Duration::from_secs(2);
        while !worker.is_finished() && Instant::now() < limit {
            channel.poll(|action, args| Ok(json!([action, args])));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            worker.join().unwrap().unwrap(),
            json!(["player.seek",{"ms":1234}])
        );
        drop(channel);
        assert!(remote.request("player.state", &json!({})).is_err());
    }
}
