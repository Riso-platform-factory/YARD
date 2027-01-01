use super::{EventStreamError, EventStreamEvent};
use std::{mem, time::Duration};

pub(super) const MAX_ID_BYTES: usize = 4 * 1024;

const DEFAULT_EVENT_NAME: &str = "message";

pub(super) struct BufferedEvent {
    name: String,
    data: String,
    id: Option<String>,
}

impl BufferedEvent {
    pub(super) fn bytes(&self) -> usize {
        self.name.len() + self.data.len() + self.id.as_deref().unwrap_or_default().len()
    }

    pub(super) fn into_public(self) -> EventStreamEvent {
        EventStreamEvent {
            event: if self.name.is_empty() {
                DEFAULT_EVENT_NAME.into()
            } else {
                self.name
            },
            data: self.data,
            id: self.id,
        }
    }
}

#[derive(Default)]
pub(super) struct Parser {
    max_event_bytes: usize,
    line: Vec<u8>,
    data: Option<String>,
    name: String,
    id: Option<String>,
    past_bom: bool,
    skip_lf: bool,
}

impl Parser {
    pub(super) fn new(id: Option<String>, max_event_bytes: usize) -> Self {
        Self {
            id,
            max_event_bytes,
            ..Self::default()
        }
    }

    /// Consume bytes up to the next dispatch, preserving a partial line across reads.
    pub(super) fn next(
        &mut self,
        input: &mut &[u8],
        checkpoint: &mut Option<String>,
        retry: &mut Duration,
    ) -> Result<Option<BufferedEvent>, EventStreamError> {
        while let Some((&byte, rest)) = input.split_first() {
            *input = rest;
            if mem::take(&mut self.skip_lf) && byte == b'\n' {
                continue;
            }
            if !matches!(byte, b'\r' | b'\n') {
                if self.line.len() == self.max_event_bytes + 16 {
                    return Err(EventStreamError::LineTooLong);
                }
                self.line.push(byte);
                if !self.past_bom && self.line.len() == 3 {
                    self.past_bom = true;
                    if self.line == b"\xef\xbb\xbf" {
                        self.line.clear();
                    }
                }
                continue;
            }

            self.past_bom = true;
            self.skip_lf = byte == b'\r';
            if self.line.is_empty() {
                checkpoint.clone_from(&self.id);
                let name = mem::take(&mut self.name);
                if let Some(data) = self.data.take() {
                    return Ok(Some(BufferedEvent {
                        name,
                        data,
                        id: self.id.clone(),
                    }));
                }
                continue;
            }

            let mut line = mem::take(&mut self.line);
            self.field(&String::from_utf8_lossy(&line), retry)?;
            line.clear();
            self.line = line;
        }
        // At EOF the caller drops the unfinished line and event.
        Ok(None)
    }

    fn field(&mut self, line: &str, retry: &mut Duration) -> Result<(), EventStreamError> {
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        let data_bytes = self.data.as_deref().unwrap_or_default().len();
        let id_bytes = self.id.as_deref().unwrap_or_default().len();
        match field {
            "data" => {
                let separator_bytes = usize::from(self.data.is_some());
                self.check_event_size(
                    data_bytes + separator_bytes + value.len(),
                    self.name.len(),
                    id_bytes,
                )?;
                if let Some(data) = &mut self.data {
                    data.push('\n');
                    data.push_str(value);
                } else {
                    self.data = Some(value.into());
                }
            }
            "event" => {
                let name = if value == DEFAULT_EVENT_NAME {
                    ""
                } else {
                    value
                };
                self.check_event_size(data_bytes, name.len(), id_bytes)?;
                self.name = name.into();
            }
            "id" if !value.contains('\0') => {
                if value.len() > MAX_ID_BYTES {
                    return Err(EventStreamError::IdTooLong);
                }
                self.check_event_size(data_bytes, self.name.len(), value.len())?;
                self.id = (!value.is_empty()).then(|| value.to_owned());
            }
            "retry" if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) => {
                let millis = value.bytes().fold(0u64, |millis, byte| {
                    millis
                        .saturating_mul(10)
                        .saturating_add(u64::from(byte - b'0'))
                });
                *retry = Duration::from_millis(millis);
            }
            _ => {}
        }
        Ok(())
    }

    fn check_event_size(
        &self,
        data: usize,
        name: usize,
        id: usize,
    ) -> Result<(), EventStreamError> {
        if data + name + id > self.max_event_bytes {
            return Err(EventStreamError::EventTooLarge);
        }
        Ok(())
    }
}
