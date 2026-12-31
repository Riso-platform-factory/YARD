use std::{
    net::SocketAddr,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};
use yard_http::{HttpClient, NetworkSettings};

pub struct PendingLookup {
    started: mpsc::Receiver<()>,
    reply: mpsc::Sender<Vec<SocketAddr>>,
}

impl PendingLookup {
    pub fn wait(&self) {
        self.started
            .recv_timeout(Duration::from_secs(1))
            .expect("SOCKS lookup did not start");
    }

    pub fn finish(self, addresses: Vec<SocketAddr>) {
        self.reply.send(addresses).unwrap();
    }
}

pub fn pending_lookup(scheme: &str) -> (HttpClient, PendingLookup) {
    let (started_tx, started) = mpsc::channel();
    let (reply, reply_rx) = mpsc::channel();
    let reply_rx = Mutex::new(reply_rx);
    let client = HttpClient::new(
        "PendingLookup/1.0",
        &NetworkSettings {
            proxy: Some(format!("{scheme}://proxy.test:1080")),
            ..Default::default()
        },
    )
    .unwrap()
    .with_socks_lookup_for_test(Arc::new(move |host, port| {
        assert_eq!((host, port), ("proxy.test", 1080));
        started_tx.send(()).unwrap();
        Ok(reply_rx.lock().unwrap().recv().unwrap_or_default())
    }));
    (client, PendingLookup { started, reply })
}
