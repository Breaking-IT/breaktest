//! The BreakTest fork's WebSocket samplers as `wsConnect`, `wsSend` and `wsClose` steps. A
//! sampler names its connection by session; the step by `socketId`.
use super::*;

impl Converter<'_> {
    pub(super) fn websocket(&mut self, element: &Element, outer: &Scope) -> Vec<Value> {
        let mut scope = outer.clone();
        scope.throttles.clear();
        scope.data_steps.clear();
        self.path.push(element.name.clone());
        self.collect(&element.children, &mut scope);
        self.path.pop();

        let mut notes: Vec<String> = Vec::new();
        let mut options = json!({
            "name": text(&element.name),
            "socketId": text(element.given("sessionName").unwrap_or("default")),
        });
        let timeout = |raw: Option<&str>, notes: &mut Vec<String>| match raw {
            None => None,
            Some(raw) => {
                let ms = millis(raw);
                if ms.is_none() {
                    notes.push(format!("the timeout `{raw}` is not converted"));
                }
                ms.map(Value::from)
            }
        };
        let mut hex = false;
        let method = match element.class.as_str() {
            "WebSocketConnectSampler" => {
                options["url"] = text(element.text("url")).into();
                // The sampler's own headers win over the Header Managers in its scope.
                let mut headers = Map::new();
                for (name, value) in scope
                    .headers
                    .iter()
                    .cloned()
                    .chain(request::headers_of(element, "headers"))
                {
                    headers.insert(name, text(&value).into());
                }
                if !headers.is_empty() {
                    options["headers"] = Value::Object(headers);
                }
                match element.text("existingSessionAction").trim() {
                    "" | "Close and reconnect" => {}
                    "Reuse if connected" => options["existingSessionAction"] = "reuse".into(),
                    "Fail if exists" => options["existingSessionAction"] = "fail".into(),
                    other => notes.push(format!(
                        "the existing-session action `{other}` is not converted"
                    )),
                }
                if !element.flag("countIncoming", true) {
                    options["countIncoming"] = false.into();
                }
                if let Some(ms) = timeout(element.given("timeout"), &mut notes) {
                    options["timeout"] = ms;
                }
                "wsConnect"
            }
            "WebSocketSendWaitSampler" => {
                hex = element.flag("binary", false);
                options["payload"] = text(element.text("payload")).into();
                let wait = element.text("action").trim() != "Send only";
                options["waitForResponse"] = wait.into();
                if wait {
                    match element.text("waitMode").trim() {
                        "" | "Next message" => {}
                        "Message matching regular expression" => {
                            options["match"] = json!({ "regex": text(element.text("responsePattern")) });
                        }
                        other => notes.push(format!("the wait mode `{other}` is not converted; the send waits for the next message")),
                    }
                    if let Some(ms) = timeout(element.given("waitTimeout"), &mut notes) {
                        options["timeout"] = ms;
                    }
                }
                "wsSend"
            }
            _ => "wsClose",
        };
        if method != "wsClose" && (!scope.extract.is_empty() || !scope.asserts.is_empty()) {
            notes.push(
                "port the extractors and assertions to the returned WebSocket response".into(),
            );
        }
        self.report.requests += 1;
        self.record(
            element,
            if notes.is_empty() {
                Outcome::Converted
            } else {
                Outcome::Review(notes.join("; "))
            },
        );
        let mut steps = scope.data_steps;
        steps.extend(scope.timers.iter().map(|pause| json!({"think": pause})));
        steps.extend(scope.before);
        steps.push(json!({method: {"options": options, "hexPayload": hex}}));
        steps.extend(scope.after);
        steps.extend(scope.assert_hooks);
        if steps.len() > 1 {
            vec![json!({"group": {"name": text(&element.name), "steps": steps}})]
        } else {
            steps
        }
    }
}
