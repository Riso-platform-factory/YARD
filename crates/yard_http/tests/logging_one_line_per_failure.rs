//! A failure is logged once through `log`: a refused connection produces exactly one `WARN`
//! in total (one diagnostic record and zero duplicate trace warnings).

use std::{
    future::Future,
    net::TcpListener,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
    thread,
};
use yard_http::{
    HttpClient, NetworkSettings,
    http_client::{AsyncBody, HttpClient as _},
};
use yard_log_capture::capture_logs_on_all_threads;

fn block_on<F: Future>(future: F) -> F::Output {
    struct ThreadWaker(thread::Thread);

    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => thread::park(),
        }
    }
}

#[test]
fn refused_connection_produces_one_warn_in_captured_trace() {
    let client = HttpClient::new("OneLineTest/1.0", &NetworkSettings::default()).unwrap();

    let unused = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_addr = unused.local_addr().unwrap();
    drop(unused);

    capture_logs_on_all_threads(|trace| {
        let url = format!("http://{closed_addr}/unreachable");
        let result = block_on(client.get(&url, AsyncBody::empty(), true));
        assert!(result.is_err(), "refused connection must fail");

        let trace_warns: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|e| e.target.starts_with("yard_http") && e.level == tracing::Level::WARN)
            .collect();
        let diag_warns: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|d| d.target.starts_with("yard_http") && d.level == log::Level::Warn)
            .collect();
        assert_eq!(
            trace_warns.len() + diag_warns.len(),
            1,
            "refused connection must emit exactly one WARN in total, not two: trace={trace_warns:#?} diag={diag_warns:#?}"
        );
        assert_eq!(
            diag_warns.len(),
            1,
            "refused connection must emit exactly one diagnostic WARN: {diag_warns:#?}"
        );
    });
}
