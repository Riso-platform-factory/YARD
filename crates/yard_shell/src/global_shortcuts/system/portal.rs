use super::*;
use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use futures::{FutureExt, StreamExt, channel::mpsc, future::BoxFuture, stream::FuturesUnordered};
use std::{collections::HashMap, sync::PoisonError};
use zbus::{
    Connection, Proxy,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE: &str = "org.freedesktop.portal.GlobalShortcuts";
const FAILED: GlobalShortcutError = GlobalShortcutError::Failed;
type Options = HashMap<String, OwnedValue>;
type Cancel = oneshot::Sender<(Cause, Option<oneshot::Sender<NativeResult>>)>;

pub(super) struct Portal {
    address: Option<String>,
    app_id: Option<String>,
    deadline: Duration,
    executor: BackgroundExecutor,
    commands: Option<mpsc::UnboundedSender<Command>>,
    done: Option<oneshot::Receiver<()>>,
    abort: Option<futures::future::AbortHandle>,
}

impl Portal {
    pub(super) fn new(
        address: Option<String>,
        app_id: Option<String>,
        deadline: Duration,
        executor: BackgroundExecutor,
    ) -> Self {
        Self {
            address,
            app_id,
            deadline,
            executor,
            commands: None,
            done: None,
            abort: None,
        }
    }

    pub(super) fn register(
        &mut self,
        pending: PendingGlobalShortcutRegister,
        events: &mpsc::UnboundedSender<u64>,
    ) {
        if self.commands.is_none() {
            let (commands, receive) = mpsc::unbounded();
            let (done, response) = oneshot::channel();
            let address = self.address.clone();
            let deadline = self.deadline;
            let executor = self.executor.clone();
            let app_id = self.app_id.clone();
            let events = events.clone();
            let (abort, registration) = futures::future::AbortHandle::new_pair();
            match std::thread::Builder::new()
                .name("yard-global-shortcuts-portal".into())
                .spawn(move || {
                    #[allow(
                        clippy::disallowed_methods,
                        reason = "yard-global-shortcuts-portal worker"
                    )]
                    // Fails only when shutdown aborted the portal worker.
                    futures::executor::block_on(futures::future::Abortable::new(
                        run(address, app_id, deadline, executor, receive, events),
                        registration,
                    ))
                    .ok();
                    // Fails only when the caller stopped waiting.
                    done.send(()).ok();
                }) {
                Ok(_) => {
                    self.commands = Some(commands);
                    self.done = Some(response);
                    self.abort = Some(abort);
                }
                Err(error) => {
                    log::warn!(
                        "could not start global shortcuts portal thread ({:?})",
                        error.kind()
                    );
                }
            }
        }
        self.send(Command::Register(pending));
    }

    pub(super) fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            if let Err(error) = commands.unbounded_send(command) {
                error.into_inner().refuse();
            }
        } else {
            command.refuse();
        }
    }

    pub(super) fn stop(&mut self, cause: Cause) -> Option<Shutdown> {
        self.send(Command::Stop(cause));
        self.commands.take();
        Some(Shutdown::Worker {
            done: self.done.take()?,
            abort: self
                .abort
                .take()
                .map(|abort| Box::new(move || abort.abort()) as Box<dyn FnOnce()>),
        })
    }
}

async fn bounded<T>(
    deadline: Duration,
    executor: &BackgroundExecutor,
    work: impl std::future::Future<Output = Result<T, GlobalShortcutError>>,
) -> Result<T, GlobalShortcutError> {
    gpui::FutureExt::with_timeout(work, deadline, executor)
        .await
        .unwrap_or(Err(FAILED))
}

async fn run(
    address: Option<String>,
    app_id: Option<String>,
    deadline: Duration,
    executor: BackgroundExecutor,
    mut commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::UnboundedSender<u64>,
) {
    let mut cancels: HashMap<u64, Cancel> = HashMap::new();
    let mut tasks: FuturesUnordered<BoxFuture<'static, ()>> = FuturesUnordered::new();
    loop {
        let command = if tasks.is_empty() {
            commands.next().await
        } else {
            futures::select! { command = commands.next().fuse() => command, _ = tasks.next().fuse() => continue }
        };
        match command {
            Some(Command::Register(pending)) => {
                let (cancel, cancelled) = oneshot::channel();
                cancels.insert(pending.id(), cancel);
                tasks.push(
                    session(
                        address.clone(),
                        app_id.clone(),
                        deadline,
                        executor.clone(),
                        pending,
                        events.clone(),
                        cancelled,
                    )
                    .boxed(),
                );
            }
            Some(Command::Release {
                registration,
                cause,
                reply,
                ..
            }) => {
                if let Some(cancel) = cancels.remove(&registration.id) {
                    if let Err((_, Some(reply))) = cancel.send((cause, Some(reply))) {
                        // Fails only when the caller stopped waiting.
                        reply.send(Ok(())).ok();
                    }
                } else {
                    // Fails only when the caller stopped waiting.
                    reply.send(Ok(())).ok();
                }
            }
            Some(Command::Stop(cause)) => {
                for (_, cancel) in cancels.drain() {
                    // Fails only when the session task already exited.
                    cancel.send((cause, None)).ok();
                }
                while tasks.next().await.is_some() {}
                break;
            }
            None => break,
        }
    }
}

async fn connect(
    address: Option<String>,
    app_id: Option<String>,
    deadline: Duration,
    executor: BackgroundExecutor,
) -> Result<Connection, GlobalShortcutError> {
    bounded(deadline, &executor, async {
        let connection = match address {
            Some(address) => {
                zbus::connection::Builder::address(address.as_str())
                    .map_err(|_| FAILED)?
                    .build()
                    .await
            }
            None => Connection::session().await,
        }
        .map_err(|_| FAILED)?;
        if let Some(app_id) = app_id.and_then(|id| id.parse().ok())
            && ashpd::register_host_app_with_connection(connection.clone(), app_id)
                .await
                .is_err()
        {
            log::warn!("could not register global shortcuts host app");
        }
        let proxy = GlobalShortcuts::with_connection(connection.clone())
            .await
            .map_err(|_| FAILED)?;
        if proxy
            .get_property::<u32>("version")
            .await
            .map_err(|_| FAILED)?
            == 0
        {
            return Err(FAILED);
        }
        Ok(connection)
    })
    .await
}

fn options(token: &str) -> Options {
    HashMap::from([(
        "handle_token".into(),
        Value::from(token).try_into().unwrap(),
    )])
}

async fn object<'a>(
    connection: &'a Connection,
    path: &'a str,
    interface: &'a str,
) -> Result<Proxy<'a>, GlobalShortcutError> {
    Proxy::new(connection, DEST, path, interface)
        .await
        .map_err(|_| FAILED)
}

async fn close(
    connection: &Connection,
    path: &str,
    interface: &str,
    executor: &BackgroundExecutor,
) -> NativeResult {
    close_if_present(connection, path, interface, false, executor).await
}

async fn close_if_present(
    connection: &Connection,
    path: &str,
    interface: &str,
    allow_absent: bool,
    executor: &BackgroundExecutor,
) -> NativeResult {
    bounded(Duration::from_millis(100), executor, async {
        let proxy = object(connection, path, interface).await?;
        // Completed requests disappear, and a speculative session may not exist
        // yet. Only protocol absence is idempotent; other errors stay classified.
        match proxy.call::<_, _, ()>("Close", &()).await {
            Ok(()) => Ok(()),
            Err(zbus::Error::MethodError(name, _, _))
                if allow_absent
                    && matches!(
                        name.as_str(),
                        "org.freedesktop.DBus.Error.UnknownObject"
                            | "org.freedesktop.DBus.Error.UnknownInterface"
                            | "org.freedesktop.DBus.Error.UnknownMethod"
                    ) =>
            {
                Ok(())
            }
            Err(_) => Err(FAILED),
        }
    })
    .await
}

async fn session(
    address: Option<String>,
    app_id: Option<String>,
    deadline: Duration,
    executor: BackgroundExecutor,
    pending: PendingGlobalShortcutRegister,
    events: mpsc::UnboundedSender<u64>,
    cancelled: oneshot::Receiver<(Cause, Option<oneshot::Sender<NativeResult>>)>,
) {
    // A registration owns its bus connection, including any late CreateSession reply.
    // Disconnecting this owner cannot affect another registration.
    futures::pin_mut!(cancelled);
    let connection = match select(
        connect(address, app_id, deadline, executor.clone()).boxed(),
        &mut cancelled,
    )
    .await
    {
        Either::Left((Ok(connection), _)) => connection,
        Either::Left((Err(_), _)) => {
            pending.finish(Err(GlobalShortcutError::Unavailable(
                GlobalShortcutUnavailable::Wayland,
            )));
            return;
        }
        Either::Right((cancel, _)) => {
            pending.finish(Err(NO_SERVICE));
            if let Ok((_, Some(reply))) = cancel {
                // Fails only when the caller stopped waiting.
                reply.send(Ok(())).ok();
            }
            return;
        }
    };
    let native = pending.native();
    let (id, description) = native.portal_metadata.lock().unwrap().clone().unwrap();
    let sender = connection
        .unique_name()
        .unwrap()
        .as_str()
        .trim_start_matches(':')
        .replace('.', "_");
    let token = format!("yard{}", native.id);
    let session_path = format!("{PATH}/session/{sender}/{token}");
    let create_path = format!("{PATH}/request/{sender}/{token}create");
    let bind_path = format!("{PATH}/request/{sender}/{token}bind");
    let created = std::sync::atomic::AtomicBool::new(false);
    let was_revoked = std::sync::atomic::AtomicBool::new(false);
    let late_responses = std::sync::Mutex::new(None);
    let work = async {
        let proxy = object(&connection, PATH, IFACE).await?;
        let create = async {
            let request =
                object(&connection, &create_path, "org.freedesktop.portal.Request").await?;
            let mut responses = request
                .receive_signal("Response")
                .await
                .map_err(|_| FAILED)?;
            // Install cleanup ownership before issuing CreateSession, including
            // a Response racing the setup timeout.
            let observer = request
                .receive_signal("Response")
                .await
                .map_err(|_| FAILED)?;
            *late_responses.lock().unwrap() = Some(observer);
            let mut opts = options(&format!("{token}create"));
            opts.insert(
                "session_handle_token".into(),
                Value::from(token.as_str()).try_into().unwrap(),
            );
            let _: OwnedObjectPath = proxy
                .call("CreateSession", &opts)
                .await
                .map_err(|_| FAILED)?;
            let message = responses.next().await.ok_or(FAILED)?;
            let (code, _): (u32, Options) = message.body().deserialize().map_err(|_| FAILED)?;
            response(code)
        };
        bounded(deadline, &executor, create).await?;
        created.store(true, Ordering::Relaxed);
        let session = object(&connection, &session_path, "org.freedesktop.portal.Session").await?;
        let mut closed = session.receive_signal("Closed").await.map_err(|_| FAILED)?;
        let signals = proxy.receive_all_signals().await.map_err(|_| FAILED)?;
        let binding = async {
            // Keep the request handle before consent; ashpd exposes its Request only after the response.
            let request = object(&connection, &bind_path, "org.freedesktop.portal.Request").await?;
            let mut responses = request
                .receive_signal("Response")
                .await
                .map_err(|_| FAILED)?;
            let trigger = trigger(&native.chord);
            let shortcuts =
                [NewShortcut::new(&id, &description).preferred_trigger(trigger.as_str())];
            let path = OwnedObjectPath::try_from(session_path.clone()).map_err(|_| FAILED)?;
            let _: OwnedObjectPath = proxy
                .call(
                    "BindShortcuts",
                    &(
                        path,
                        shortcuts.as_slice(),
                        "",
                        options(&format!("{token}bind")),
                    ),
                )
                .await
                .map_err(|_| FAILED)?;
            let message = responses.next().await.ok_or(FAILED)?;
            let (code, result): (u32, Options) =
                message.body().deserialize().map_err(|_| FAILED)?;
            response(code)?;
            let value = result.get("shortcuts").ok_or(FAILED)?;
            let shortcuts =
                <Vec<(String, Options)>>::try_from(value.try_clone().map_err(|_| FAILED)?)
                    .map_err(|_| FAILED)?;
            let (_, info) = shortcuts.iter().find(|(key, _)| key == &id).ok_or(FAILED)?;
            if let Some(value) = info.get("trigger_description") {
                let value = <&str>::try_from(value).map_err(|_| FAILED)?;
                *native.assigned_trigger.lock().unwrap() = Some(value.to_owned().into());
            }
            Ok::<_, GlobalShortcutError>(())
        };
        futures::pin_mut!(binding);
        // Bias toward revocation, including when consent and Closed are both queued.
        futures::select_biased! {
            _ = closed.next().fuse() => {
                was_revoked.store(true, Ordering::Relaxed);
                Err(GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::Declined))
            },
            result = binding.fuse() => {
                result?;
                if closed.next().now_or_never().is_some() {
                    was_revoked.store(true, Ordering::Relaxed);
                    return Err(GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::Declined));
                }
                Ok((session, closed, signals))
            }
        }
    };
    futures::pin_mut!(work);
    let outcome = select(work, &mut cancelled).await;
    match outcome {
        Either::Left((Ok((_session, mut closed, mut signals)), _)) => {
            pending.finish(Ok(()));
            let mut pressed = false;
            loop {
                futures::select! {
                    cancel = cancelled.as_mut().fuse() => {
                        if let Ok((cause, reply)) = cancel {
                            let result = native.release_info.release_async("portal", cause,
                                close(&connection, &session_path, "org.freedesktop.portal.Session", &executor)).await;
                            // Retain this owner until the failed Close is replaced by disconnect.
                            // Fails only if the connection already closed after the logged Close failure.
                            if result.is_err() {
                                connection.clone().close().await.ok();
                            }
                            if let Some(reply) = reply {
                                // Fails only when the caller stopped waiting.
                                reply.send(result).ok();
                            }
                        }
                        break;
                    },
                    _ = closed.next().fuse() => {
                        revoked(&native);
                        break;
                    },
                    message = signals.next().fuse() => {
                        let Some(message) = message else { revoked(&native); break; };
                        if !matches_signal(&message, &session_path, &id) { continue; }
                        match message.header().member().map(|name| name.as_str()) {
                            Some("Activated") if !pressed && native.holds_slot() => {
                                pressed = true;
                                // Fails only when the event receiver has gone.
                                events.unbounded_send(native.id).ok();
                            }
                            Some("Deactivated") => pressed = false,
                            _ => {}
                        }
                    }
                }
            }
        }
        Either::Left((Err(error), _)) => {
            pending.finish(Err(error));
            if was_revoked.load(Ordering::Relaxed) {
                revoked(&native);
            }
            let responses = late_responses
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            // release_async already logged any failure.
            native
                .release_info
                .release_async("portal", Cause::Setup, async {
                    let mut result = cleanup(
                        &connection,
                        &session_path,
                        &bind_path,
                        &create_path,
                        created.load(Ordering::Relaxed) && !was_revoked.load(Ordering::Relaxed),
                        &executor,
                    )
                    .await;
                    // A cancelled Request need not emit another Response. Bound this
                    // observer independently of the already-finished UI registration.
                    if !created.load(Ordering::Relaxed)
                        && let Some(mut responses) = responses
                    {
                        let late = bounded(Duration::from_millis(500), &executor, async {
                            responses.next().await.ok_or(FAILED)
                        });
                        futures::pin_mut!(late);
                        if matches!(select(late, &mut cancelled).await, Either::Left((Ok(_), _))) {
                            result = result.and(
                                close_if_present(
                                    &connection,
                                    &session_path,
                                    "org.freedesktop.portal.Session",
                                    true,
                                    &executor,
                                )
                                .await,
                            );
                        }
                    }
                    result.and(connection.clone().close().await.map_err(|_| FAILED))
                })
                .await
                .ok();
            return;
        }
        Either::Right((cancel, _)) => {
            let (cause, reply) = cancel.unwrap_or((Cause::Drop, None));
            let result = native
                .release_info
                .release_async("portal", cause, async {
                    // The desktop may remove the session before cancellation
                    // wins the race with its Closed signal.
                    let result = cleanup(
                        &connection,
                        &session_path,
                        &bind_path,
                        &create_path,
                        false,
                        &executor,
                    )
                    .await;
                    result.and(connection.clone().close().await.map_err(|_| FAILED))
                })
                .await;
            pending.finish(Err(NO_SERVICE));
            if let Some(reply) = reply {
                // Fails only when the caller stopped waiting.
                reply.send(result).ok();
            }
            return;
        }
    }
    // Fails only if the connection is already closed at task exit.
    connection.clone().close().await.ok();
}

async fn cleanup(
    connection: &Connection,
    session: &str,
    bind: &str,
    create: &str,
    session_exists: bool,
    executor: &BackgroundExecutor,
) -> NativeResult {
    // All closes share the same 100 ms budget; Session.Close is polled first.
    bounded(Duration::from_millis(100), executor, async {
        let (session, bind, create) = futures::join!(
            close_if_present(
                connection,
                session,
                "org.freedesktop.portal.Session",
                !session_exists,
                executor,
            ),
            close_if_present(
                connection,
                bind,
                "org.freedesktop.portal.Request",
                true,
                executor,
            ),
            close_if_present(
                connection,
                create,
                "org.freedesktop.portal.Request",
                true,
                executor,
            ),
        );
        session.and(bind).and(create)
    })
    .await
}

fn response(code: u32) -> NativeResult {
    match code {
        0 => Ok(()),
        1 => Err(GlobalShortcutError::Unavailable(
            GlobalShortcutUnavailable::Declined,
        )),
        _ => Err(FAILED),
    }
}

fn matches_signal(message: &zbus::Message, session: &str, id: &str) -> bool {
    message
        .body()
        .deserialize::<(OwnedObjectPath, String, u64, Options)>()
        .is_ok_and(|(path, key, _, _)| path.as_str() == session && key == id)
}

fn trigger(chord: &GlobalShortcutChord) -> String {
    use super::super::chord::{ALT, CTRL, PLATFORM, SHIFT};
    let mut parts = Vec::new();
    for (flag, name) in [
        (CTRL, "CTRL"),
        (ALT, "ALT"),
        (SHIFT, "SHIFT"),
        (PLATFORM, "LOGO"),
    ] {
        if chord.has(flag) {
            parts.push(name.to_owned());
        }
    }
    parts.push(if chord.key().len() > 1 && chord.key().starts_with('f') {
        chord.key().to_uppercase()
    } else {
        chord.key().to_owned()
    });
    parts.join("+")
}

fn revoked(native: &NativeRegistration) {
    native.retire(Cause::Revoked);
    native.release_info.in_scope(|| {
        let _released =
            native
                .release_info
                .release_with("portal", Cause::Revoked, false, || Ok(()));
    });
}
