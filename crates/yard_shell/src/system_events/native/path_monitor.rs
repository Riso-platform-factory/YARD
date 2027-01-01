use super::*;
use std::{
    sync::{Arc, Mutex},
    time::Instant,
};

pub(super) struct PathDelivery(Mutex<Option<(Sender, bool)>>);

impl PathDelivery {
    fn new(sender: &Sender) -> Self {
        Self(Mutex::new(Some((sender.clone(), false))))
    }

    /// Returns whether this was the first accepted callback for the monitor.
    pub(super) fn publish(&self, status: Option<NetworkStatus>) -> bool {
        let mut delivery = self.0.lock().unwrap();
        let Some((sender, received)) = delivery.as_mut() else {
            return false;
        };
        // Fails only when the receiver has gone.
        sender
            .unbounded_send(Signal::Readings(Readings {
                network: Some(status.into()),
                ..Readings::default()
            }))
            .ok();
        !std::mem::replace(received, true)
    }

    fn received(&self) -> bool {
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|(_, received)| *received)
    }

    fn expire(&self) -> bool {
        let mut delivery = self.0.lock().unwrap();
        if delivery.as_ref().is_some_and(|(_, received)| !received) {
            delivery.take();
            return true;
        }
        false
    }

    fn cancel(&self) {
        self.0.lock().unwrap().take();
    }
}

struct Monitor<M> {
    delivery: Arc<PathDelivery>,
    _native: M,
}

impl<M> Drop for Monitor<M> {
    fn drop(&mut self) {
        self.delivery.cancel();
    }
}

pub(super) struct PathObservation<M> {
    monitor: Option<Monitor<M>>,
    deadline: Option<Instant>,
    retry: Instant,
}

impl<M> PathObservation<M> {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            monitor: None,
            deadline: None,
            retry: now,
        }
    }

    pub(super) fn update(
        &mut self,
        now: Instant,
        wake: bool,
        sender: &Sender,
        start: impl FnOnce(Arc<PathDelivery>) -> Option<M>,
    ) -> Option<SystemReading<NetworkStatus>> {
        let mut reading = None;
        if self
            .monitor
            .as_ref()
            .is_some_and(|monitor| monitor.delivery.received())
        {
            self.deadline = None;
        }
        if self.deadline.is_some_and(|deadline| now >= deadline) {
            if self
                .monitor
                .as_ref()
                .is_some_and(|monitor| monitor.delivery.expire())
            {
                self.monitor.take();
                reading = Some(SystemReading::Unavailable);
                self.retry = now + RETRY;
            }
            self.deadline = None;
        }
        if (self.monitor.is_some() && wake) || (self.monitor.is_none() && now >= self.retry) {
            self.monitor.take();
            let delivery = Arc::new(PathDelivery::new(sender));
            self.monitor = start(delivery.clone()).map(|native| Monitor {
                delivery,
                _native: native,
            });
            if self.monitor.is_some() {
                self.deadline.get_or_insert(now + DEADLINE);
            } else {
                self.deadline = None;
                reading = Some(SystemReading::Unavailable);
                self.retry = now + RETRY;
            }
        }
        reading
    }

    pub(super) fn next(&self) -> Option<Instant> {
        self.deadline
            .or_else(|| self.monitor.is_none().then_some(self.retry))
    }
}
