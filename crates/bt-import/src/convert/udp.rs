//! JMeter UDP and the UDP plugin use the same socket and datagram properties.
use super::*;

impl Converter<'_> {
    /// A receiver may be nested or called through a module after the socket opens.
    /// Scan first so the opening send already has room for a burst of replies.
    pub(super) fn udp_receivers(&self, root: &Element) -> std::collections::BTreeSet<String> {
        let mut ids = std::collections::BTreeSet::new();
        let mut visited = std::collections::HashSet::new();
        let mut pending = vec![root];
        while let Some(element) = pending.pop() {
            if !element.enabled {
                continue;
            }
            if element.class == "UDPReceiverSampler"
                && let Some(id) = element.given("socket_id")
            {
                ids.insert(id.trim().to_owned());
            }
            if element.class == "ModuleController"
                && let [(path, target)] = self.module_candidates(element).as_slice()
                && visited.insert(path.clone())
            {
                pending.push(*target);
            }
            pending.extend(&element.children);
        }
        ids
    }

    pub(super) fn udp(&mut self, element: &Element, outer: &Scope) -> Vec<Value> {
        let receive = element.class == "UDPReceiverSampler";
        let host = element.given("hostname");
        let port = element.given("port");
        let socket = element.given("socket_id").map(str::trim);
        let codec = element.text("encodeclass").rsplit('.').next().unwrap_or("");
        let hex = matches!(codec, "HexStringUDPDecoder" | "HexStringUDPTrafficCodec");
        let mut scope = outer.clone();
        scope.throttles.clear();
        scope.data_steps.clear();
        self.path.push(element.name.clone());
        self.collect(&element.children, &mut scope);
        self.path.pop();

        let problem = if receive && socket.is_none() {
            Some("UDP receive needs an open socket ID".into())
        } else if !receive
            && (host.is_some() != port.is_some() || (host.is_none() && socket.is_none()))
        {
            Some("UDP send needs a host and port, or an open socket ID".into())
        } else if !hex
            && !matches!(
                codec,
                "" | "UTF8StringUDPDecoder" | "UTF8StringUDPTrafficCodec"
            )
        {
            Some(format!("UDP codec {codec} needs a manual translation"))
        } else {
            None
        };
        if let Some(reason) = problem {
            self.record(element, Outcome::Unsupported(reason));
            return vec![self.not_converted(element)];
        }

        let mut notes = Vec::new();
        let mut options = json!({"name": text(&element.name)});
        if let Some(id) = socket {
            options["socketId"] = text(id).into();
            if !receive && scope.udp_receivers.contains(id) {
                options["receiveBufferSize"] = 64.into();
            }
        }
        if let Some(timeout) = millis(element.given("timeout").unwrap_or("1000")) {
            options["timeout"] = timeout.into();
        } else {
            notes.push("review the sampler timeout");
        }
        if receive {
            options["failOnTimeout"] = element.flag("fail_on_timeout", false).into();
        } else {
            for (key, raw) in [
                ("host", host),
                ("bindAddress", element.given("bind_address")),
            ] {
                if let Some(raw) = raw {
                    options[key] = text(raw).into();
                }
            }
            for (key, raw) in [("port", port), ("bindPort", element.given("bind_port"))] {
                if let Some(raw) = raw {
                    options[key] = raw
                        .trim()
                        .parse::<u16>()
                        .map(Value::from)
                        .unwrap_or_else(|_| text(raw).into());
                }
            }
            options["payload"] = text(element.text("data")).into();
            options["waitForResponse"] = element.flag("waitresponse", true).into();
            options["closeSocket"] = element.flag("closechannel", false).into();
            if element.flag("allow_unexpected_disconnect", false) {
                notes.push("JMeter treats unexpected disconnects as successful");
            }
        }
        if !scope.extract.is_empty() || !scope.asserts.is_empty() {
            notes.push("port the response extractors and assertions to the returned UDP response");
        }
        if hex && (receive || element.flag("waitresponse", true)) {
            notes.push("JMeter exposes the response as hex text; use the returned datagram bytes for response processing");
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
        steps.extend(scope.throttles.into_iter().map(throttle_step));
        steps.extend(scope.timers.iter().map(|pause| json!({"think": pause})));
        steps.extend(scope.before);
        let method = if receive { "udpReceive" } else { "udpSend" };
        steps.push(json!({method: {"options": options, "hexPayload": hex && !receive}}));
        steps.extend(scope.after);
        steps.extend(scope.assert_hooks);
        if steps.len() > 1 {
            vec![json!({"group": {"name": text(&element.name), "steps": steps}})]
        } else {
            steps
        }
    }
}
