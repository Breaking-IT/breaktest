//! Incremental updates for Studio's live request list.
use bytes::Bytes;
use http::HeaderMap;
use serde_json::{Value, json};
use std::sync::Mutex;

#[derive(Clone, serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RequestUpdate {
    Transaction {
        name: String,
    },
    Start {
        id: usize,
        method: String,
        url: String,
    },
    Finish {
        id: usize,
        status: Option<u16>,
        body_bytes: Option<u64>,
    },
}

#[derive(Default)]
pub(super) struct Activity {
    details: Vec<Option<Detail>>,
    updates: Vec<RequestUpdate>,
}

#[derive(Clone, Default)]
pub(super) struct Detail {
    revision: usize,
    request_headers: HeaderMap,
    request_body: Option<Bytes>,
    response_headers: Option<HeaderMap>,
    response_body: Option<Bytes>,
    streamed: bool,
}

impl Detail {
    pub(super) fn snapshot(self) -> Value {
        fn body(bytes: Option<Bytes>, headers: Option<&HeaderMap>) -> Option<Value> {
            let bytes = bytes?;
            let encoding = headers
                .and_then(|h| h.get("content-encoding"))
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            let decoded = super::decoded(&bytes, encoding);
            Some(
                match decoded
                    .as_deref()
                    .and_then(|data| std::str::from_utf8(data).ok())
                    .filter(|s| !s.contains('\0'))
                {
                    Some(text) => json!({"text": text}),
                    None => {
                        json!({"text": super::base64(decoded.as_deref().unwrap_or(&bytes)), "base64": true})
                    }
                },
            )
        }
        json!({
            "revision": self.revision,
            "requestHeaders": super::header_list(&self.request_headers),
            "requestBody": body(self.request_body, Some(&self.request_headers)),
            "responseHeaders": self.response_headers.as_ref().map(super::header_list),
            "responseBody": body(self.response_body, self.response_headers.as_ref()),
            "streamed": self.streamed,
        })
    }
}

impl Activity {
    pub(super) fn mark(&mut self, name: &str) {
        self.updates.push(RequestUpdate::Transaction {
            name: name.to_owned(),
        });
    }

    pub(super) fn detail(
        &self,
        id: usize,
        revision: Option<usize>,
    ) -> Result<Option<Detail>, String> {
        let detail = self
            .details
            .get(id)
            .ok_or("Unknown request")?
            .as_ref()
            .ok_or("This host is passed through. Its headers and bodies are not recorded.")?;
        Ok((Some(detail.revision) != revision).then(|| detail.clone()))
    }
    pub(super) fn since(&self, cursor: usize) -> Vec<RequestUpdate> {
        self.updates.get(cursor..).unwrap_or_default().to_vec()
    }
}

pub(super) struct Pending<'a> {
    activity: &'a Mutex<Activity>,
    id: usize,
    body_bytes: Option<u64>,
    status: Option<u16>,
}

impl<'a> Pending<'a> {
    pub(super) fn start(
        activity: &'a Mutex<Activity>,
        method: &str,
        url: String,
        headers: Option<&HeaderMap>,
    ) -> Self {
        let mut log = activity.lock().unwrap();
        let id = log.details.len();
        log.details.push(headers.map(|headers| Detail {
            request_headers: headers.clone(),
            ..Default::default()
        }));
        log.updates.push(RequestUpdate::Start {
            id,
            method: method.to_owned(),
            url,
        });
        Self {
            activity,
            id,
            body_bytes: None,
            status: None,
        }
    }

    fn update(&self, change: impl FnOnce(&mut Detail)) {
        if let Some(detail) = &mut self.activity.lock().unwrap().details[self.id] {
            change(detail);
            detail.revision += 1;
        }
    }

    pub(super) fn request_body(&self, body: &Bytes) {
        self.update(|detail| detail.request_body = Some(body.clone()));
    }

    pub(super) fn response_headers(&self, headers: &HeaderMap) {
        self.update(|detail| detail.response_headers = Some(headers.clone()));
    }

    pub(super) fn response_body(&self, body: &Bytes) {
        self.update(|detail| detail.response_body = Some(body.clone()));
    }

    pub(super) fn streaming(&self) {
        self.update(|detail| detail.streamed = true);
    }

    pub(super) fn finish(mut self, status: u16, body_bytes: Option<u64>) {
        self.status = Some(status);
        self.body_bytes = body_bytes;
    }
}

// A dropped forwarding future also gets a terminal row.
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.activity
            .lock()
            .unwrap()
            .updates
            .push(RequestUpdate::Finish {
                id: self.id,
                status: self.status,
                body_bytes: self.body_bytes,
            });
    }
}
