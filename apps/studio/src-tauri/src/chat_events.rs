use super::Chat;
use serde_json::Value;

impl Chat {
    fn provider_tool_label(&self, tool: &str, input: &Value) -> String {
        let detail = if tool.eq_ignore_ascii_case("read") {
            ["filePath", "path", "file_path"]
                .iter()
                .find_map(|key| input[*key].as_str().filter(|s| !s.trim().is_empty()))
                .map(|path| {
                    self.session_root
                        .as_ref()
                        .and_then(|root| std::path::Path::new(path).strip_prefix(root).ok())
                        .and_then(|relative| relative.to_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(path)
                })
        } else {
            input["command"].as_str()
        };
        match detail {
            Some(detail) => format!("{tool} · {detail}"),
            None => tool.to_owned(),
        }
    }

    pub(super) fn output_line(&mut self, line: &str) {
        if self.agent == "copilot" {
            self.block("reply", line, true);
            return;
        }
        let v: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => return self.failure(line),
        };
        let kind = v["type"].as_str().unwrap_or_default();
        match self.agent.as_str() {
            "pi" => match kind {
                "session" => self.remember(&v["id"]),
                "message_start" if v["message"]["role"] == "assistant" => {
                    self.streaming_id = v["message"]["timestamp"].to_string();
                }
                "message_update" if v["assistantMessageEvent"]["type"] == "text_delta" => {
                    if let Some(delta) = v["assistantMessageEvent"]["delta"].as_str() {
                        self.block(&self.streaming_id.clone(), delta, true);
                    }
                }
                "message_end" if v["message"]["role"] == "assistant" => {
                    let msg = &v["message"];
                    if let Some(error) = msg["errorMessage"].as_str() {
                        self.failure(error);
                    }
                    let text = msg["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|c| c["type"] == "text")
                        .filter_map(|c| c["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if !text.is_empty() {
                        self.block(&msg["timestamp"].to_string(), &text, false);
                    }
                }
                "tool_execution_start" | "tool_execution_end" => self.activity(
                    v["toolCallId"].as_str().unwrap_or("tool"),
                    &self.provider_tool_label(v["toolName"].as_str().unwrap_or("tool"), &v["args"]),
                    if kind.ends_with("start") {
                        "running"
                    } else if v["isError"] == true {
                        "failed"
                    } else {
                        "completed"
                    },
                ),
                _ => {}
            },
            "opencode" => {
                self.remember(&v["sessionID"]);
                let part = &v["part"];
                let id = part["id"].as_str().unwrap_or("reply");
                match kind {
                    "text" => self.block(id, part["text"].as_str().unwrap_or_default(), false),
                    "tool_use" => self.activity_with_note(
                        id,
                        &self.provider_tool_label(
                            part["tool"].as_str().unwrap_or("tool"),
                            &part["state"]["input"],
                        ),
                        match part["state"]["status"].as_str() {
                            Some("error") => "failed",
                            Some("completed") => "completed",
                            _ => "running",
                        },
                        part["state"]["error"].as_str(),
                    ),
                    "error" => self.failure(
                        v["error"]["data"]["message"]
                            .as_str()
                            .or(v["error"]["message"].as_str())
                            .unwrap_or("OpenCode request failed"),
                    ),
                    _ => {}
                }
            }
            "antigravity" => match v["event"].as_str() {
                Some("init") => self.remember(&v["conversation_id"]),
                Some("step_update") => {
                    let step = &v["step_update"];
                    if step["step_type"] == "agent_response" {
                        self.block(
                            "reply",
                            step["text_delta"].as_str().unwrap_or_default(),
                            true,
                        );
                    } else if step["step_type"] == "tool" {
                        self.activity(
                            &step["step_index"].to_string(),
                            step["tool_name"].as_str().unwrap_or("tool"),
                            if !step["tool_info"]["error"].is_null() {
                                "failed"
                            } else if step["state"] == "DONE" {
                                "completed"
                            } else {
                                "running"
                            },
                        );
                    }
                }
                Some("result") => {
                    let result = &v["result"];
                    self.remember(&result["conversation_id"]);
                    if result["status"] == "SUCCESS" {
                        if let Some(text) = result["response"].as_str() {
                            self.block("reply", text, false);
                        }
                    } else {
                        self.failure(
                            result["error"]["message"]
                                .as_str()
                                .or(result["response"].as_str())
                                .unwrap_or("Antigravity request failed"),
                        );
                    }
                }
                _ => {}
            },
            "cursor" if kind == "tool_call" => {
                let name = v["tool_call"]
                    .as_object()
                    .and_then(|o| o.keys().next())
                    .map_or("tool", String::as_str);
                self.activity(
                    v["call_id"].as_str().unwrap_or("tool"),
                    name,
                    if v["subtype"] == "completed" {
                        "completed"
                    } else {
                        "running"
                    },
                );
            }
            "cursor" if kind == "result" && v["is_error"] != true => {
                self.remember(&v["session_id"]);
                if let Some(reply) = v["result"].as_str() {
                    self.blocks.clear();
                    self.order.clear();
                    self.block("reply", reply, false);
                }
            }
            _ => self.event(&v),
        }
    }

    fn remember(&mut self, value: &Value) {
        if let Some(id) = value.as_str() {
            self.session = Some(id.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn read_targets_survive_status_updates() {
        for (agent, start, end) in [
            (
                "opencode",
                json!({"type":"tool_use","part":{"id":"a","tool":"read","state":{"input":{"filePath":"/project/src/a.ts"}}}}),
                json!({"type":"tool_use","part":{"id":"a","tool":"read","state":{"status":"completed"}}}),
            ),
            (
                "pi",
                json!({"type":"tool_execution_start","toolCallId":"a","toolName":"read","args":{"path":"src/a.ts"}}),
                json!({"type":"tool_execution_end","toolCallId":"a","toolName":"read"}),
            ),
        ] {
            let mut chat = Chat {
                agent: agent.into(),
                session_root: Some("/project".into()),
                ..Default::default()
            };
            chat.turns.push(json!({"activity":[]}));
            chat.output_line(&start.to_string());
            chat.output_line(&end.to_string());
            assert_eq!(
                chat.turns[0]["activity"],
                json!([{"id":"a","label":"read · src/a.ts","status":"completed","step":1}])
            );
        }
    }

    #[test]
    fn details_survive_bare_end_events_whatever_the_case() {
        for (start, end, label) in [
            (
                json!({"type":"tool_execution_start","toolCallId":"a","toolName":"bash","args":{"command":"pnpm test"}}),
                json!({"type":"tool_execution_end","toolCallId":"a","toolName":"bash"}),
                "bash · pnpm test",
            ),
            (
                json!({"type":"tool_execution_start","toolCallId":"a","toolName":"Read","args":{"path":"src/a.ts"}}),
                json!({"type":"tool_execution_end","toolCallId":"a","toolName":"read"}),
                "Read · src/a.ts",
            ),
        ] {
            let mut chat = Chat {
                agent: "pi".into(),
                ..Default::default()
            };
            chat.turns.push(json!({"activity":[]}));
            chat.output_line(&start.to_string());
            chat.output_line(&end.to_string());
            assert_eq!(
                chat.turns[0]["activity"],
                json!([{"id":"a","label":label,"status":"completed","step":1}])
            );
        }
    }

    /// Lines as OpenCode 2.4 writes them with `--format json`: a refused shell call, then the reply.
    #[test]
    fn opencode_2_events_show_the_reply_and_the_refused_command() {
        let mut chat = Chat {
            agent: "opencode".into(),
            ..Default::default()
        };
        chat.turns.push(json!({"activity":[]}));
        for line in [
            r#"{"type":"step_start","timestamp":1,"sessionID":"ses_1","part":{"id":"prt_1","sessionID":"ses_1","messageID":"msg_1","type":"step-start"}}"#,
            r#"{"type":"tool_use","timestamp":2,"sessionID":"ses_1","part":{"partID":"prt_2","sessionID":"ses_1","messageID":"msg_1","type":"tool","id":"call_1","tool":"shell","state":{"status":"error","input":{"command":"echo hi"},"error":"Permission denied: shell"}}}"#,
            r#"{"type":"step_finish","timestamp":3,"sessionID":"ses_1","part":{"id":"prt_3","type":"step-finish","reason":"tool-calls","cost":0,"tokens":{"input":1,"output":1}}}"#,
            r#"{"type":"text","timestamp":4,"sessionID":"ses_1","part":{"id":"prt_4","sessionID":"ses_1","messageID":"msg_2","type":"text","text":"It was refused.","time":{"start":4,"end":4}}}"#,
            r#"{"type":"step_finish","timestamp":5,"sessionID":"ses_1","part":{"id":"prt_5","type":"step-finish","reason":"stop","cost":0,"tokens":{"input":1,"output":1}}}"#,
        ] {
            chat.output_line(line);
        }
        assert_eq!(chat.session.as_deref(), Some("ses_1"));
        assert_eq!(chat.turns[0]["text"], "It was refused.");
        assert_eq!(
            chat.turns[0]["activity"],
            json!([{"id":"call_1","label":"shell · echo hi","status":"failed","step":1,"note":"Permission denied: shell"}])
        );
        assert!(chat.turns[0]["error"].is_null());
    }

    #[test]
    fn provider_transcripts_resume_the_same_session() {
        let session = "8eb727ce-af46-4397-8ebc-8e56786170bf";
        for (agent, resume, events) in [
            (
                "pi",
                "--session",
                vec![
                    json!({"type":"session","id":session}),
                    json!({"type":"message_start","message":{"role":"assistant","timestamp":1}}),
                    json!({"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"hel"}}),
                    json!({"type":"message_end","message":{"role":"assistant","timestamp":1,"content":[{"type":"text","text":"hello"}]}}),
                ],
            ),
            (
                "opencode",
                "--session",
                vec![json!({"type":"text","sessionID":session,"part":{"id":"a","text":"hello"}})],
            ),
            (
                "cursor",
                "--resume",
                vec![
                    json!({"type":"system","subtype":"init","session_id":session}),
                    json!({"type":"assistant","message":{"content":[{"type":"text","text":"hel"}]}}),
                    json!({"type":"result","result":"hello","session_id":session}),
                ],
            ),
            (
                "antigravity",
                "--conversation",
                vec![
                    json!({"event":"init","conversation_id":session}),
                    json!({"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"hel"}}),
                    json!({"event":"result","result":{"status":"SUCCESS","response":"hello","conversation_id":session}}),
                ],
            ),
            ("copilot", "--session-id", vec![]),
        ] {
            let mut chat = Chat {
                agent: agent.into(),
                ..Default::default()
            };
            chat.turns.push(json!({"activity":[]}));
            for event in events {
                chat.output_line(&event.to_string());
            }
            if agent == "copilot" {
                chat.session = Some(session.into());
                chat.output_line("hello");
            }
            assert_eq!(chat.turns[0]["text"], "hello", "{agent}");
            assert_eq!(chat.session.as_deref(), Some(session), "{agent}");
            let path = std::path::Path::new("/p");
            let args = super::super::arguments(
                agent,
                path,
                path,
                path,
                chat.session.as_deref(),
                &Default::default(),
                super::super::ToolAccess::Standard(&super::super::permissions::Guard::new(
                    path,
                    path,
                    Default::default(),
                )),
            )
            .unwrap();
            assert!(args.ends_with(&[resume.into(), session.into()]), "{agent}");
        }
    }
}
