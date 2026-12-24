mod common;

use bt_engine::Kind;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::Duration;

#[test]
fn sse_handlers_match_immediate_events_and_keep_receives_independent() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let peer = std::thread::spawn(move || {
        for generation in 1..=2 {
            let (mut client, _) = listener.accept().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(client.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 0 && !line.ends_with("\r\n\r\n") {}
            write!(client, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\nevent: noise\ndata: unrelated\n\nevent: update\nid: {generation}\ndata: first\n\nevent: update\ndata: second\n\n").unwrap();
            if generation == 1 {
                line.clear();
                assert_eq!(
                    reader.read_line(&mut line).unwrap(),
                    0,
                    "SSE close must release the connection"
                );
            }
        }
    });
    let source = r#"
        import {flow,defineProject} from "breaktest";
        export const main = flow({name:"feed"}, async vu => {
            const options = {socketId:"feed", url:BASE+"/feed", countIncoming:false};
            for (let generation = 1; generation <= 2; generation++) {
                const names = [], ids = [];
                const r = await vu.sseConnect({...options, listeners:{audit:{exact:"first"}}, on:[
                    {match:{eventName:"update"}, handle:async (child, event) => {
                        names.push(event.text());
                        if (event.extracted.eventName !== "update") throw Error("wrong event name");
                        child.vars.lastEvent = event.text();
                    }},
                    {match:{eventId:String(generation),regex:"^(first|second)$"}, handle:(_, event) => {
                        ids.push(event.extracted.eventId);
                    }}
                ]});
                if (!r.ok) throw Error("connect");
                if (generation === 1) {
                    const reused = await vu.sseConnect({...options,existingSessionAction:"reuse",
                        on:[{match:{}, handle:()=>{throw Error("unexpected replacement handler");}}]});
                    if (!reused.ok) throw Error("reuse");
                }
                const first = await vu.sseReceive({socketId:"feed",listener:"audit"});
                const other = await vu.sseReceive({socketId:"feed",match:{eventName:"noise"}});
                if (first.text() !== "first" || other.text() !== "unrelated") throw Error("missing foreground event");
                for (let i=0; i<100 && (names.length<2 || ids.length<2); i++) await vu.sleep("2ms");
                if (names.join() !== "first,second" || ids.join() !== [generation,generation].join()
                    || vu.vars.lastEvent !== "second") throw Error("handler order, metadata or VU state");
                await vu.sseClose({socketId:"feed"});
            }
        });
        export default defineProject({name:"SSE hooks",profiles:{local:{}},
            tests:{test:{profile:"local", duration:"5s", flows:[{flow:main, loops:1}]}}});
    "#.replace("BASE", &serde_json::to_string(&base).unwrap());
    let dir = common::temp_dir("sse-match");
    let path = dir.join("breaktest.config.ts");
    std::fs::write(&path, source).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    let loaded = project
        .resolve(&bt_engine::evaluate_project(&project.evaluation_script()).unwrap())
        .unwrap();
    let result = common::run(&loaded, "test");
    assert_eq!(result.errors(), 0, "{:?}", common::reasons(&result));
    assert_eq!(result.script_errors, 0, "{:?}", common::reasons(&result));
    assert_eq!(
        result.entries[&(Kind::Request, "SSE Receive".into())].count,
        4
    );
    assert!(
        !result
            .entries
            .keys()
            .any(|(kind, _)| matches!(kind, Kind::Custom | Kind::Message))
    );
    peer.join().unwrap();
}
