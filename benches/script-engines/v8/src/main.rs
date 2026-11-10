//! V8 through the `v8` crate (rusty_v8). Default flags: Ignition interpreter plus the JIT tiers.
//! `--variant jitless` runs with `--jitless`.

use bench_common::{Config, Isolation, Script, SharedHost, Worker};
use std::mem::MaybeUninit;

struct Slot {
    context: v8::Global<v8::Context>,
    run: v8::Global<v8::Function>,
}

struct V8 {
    slots: Vec<Slot>,
    isolates: Vec<v8::OwnedIsolate>,
    per_user_vm: bool,
    shared: bool,
}

const PRELUDE: &str = r#"
globalThis.vars = { put: __put };
globalThis.log = { info: __log };
globalThis.response = Object.defineProperty({}, 'body', { get: __body });
"#;

fn source(script: Script) -> &'static str {
    match script {
        Script::Iban => include_str!("../../scripts/iban.js"),
        Script::IbanBigint => include_str!("../../scripts/iban_bigint.js"),
        Script::Glue => include_str!("../../scripts/glue.js"),
    }
}

fn put_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue) {
    let host = scope.get_slot::<SharedHost>().unwrap().clone();
    let key = args.get(0).to_string(scope).unwrap();
    let value = args.get(1).to_string(scope).unwrap();
    let mut key_buf = [MaybeUninit::<u8>::uninit(); 64];
    let mut value_buf = [MaybeUninit::<u8>::uninit(); 256];
    let key = key.to_rust_cow_lossy(scope, &mut key_buf);
    let value = value.to_rust_cow_lossy(scope, &mut value_buf);
    host.borrow_mut().put(&key, &value);
}

fn log_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue) {
    let host = scope.get_slot::<SharedHost>().unwrap().clone();
    let message = args.get(0).to_string(scope).unwrap();
    let mut buf = [MaybeUninit::<u8>::uninit(); 256];
    let message = message.to_rust_cow_lossy(scope, &mut buf);
    host.borrow_mut().log(&message);
}

fn body_callback(scope: &mut v8::PinScope, _args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let host = scope.get_slot::<SharedHost>().unwrap().clone();
    let body = v8::String::new(scope, host.borrow().body()).unwrap();
    rv.set(body.into());
}

fn isolate(host: &SharedHost) -> (v8::OwnedIsolate, v8::Global<v8::ObjectTemplate>) {
    let mut isolate = v8::Isolate::new(v8::CreateParams::default());
    isolate.set_slot(host.clone());
    let template = {
        v8::scope!(let scope, &mut isolate);
        let global = v8::ObjectTemplate::new(scope);
        let name = v8::String::new(scope, "__put").unwrap();
        global.set(name.into(), v8::FunctionTemplate::new(scope, put_callback).into());
        let name = v8::String::new(scope, "__log").unwrap();
        global.set(name.into(), v8::FunctionTemplate::new(scope, log_callback).into());
        let name = v8::String::new(scope, "__body").unwrap();
        global.set(name.into(), v8::FunctionTemplate::new(scope, body_callback).into());
        v8::Global::new(scope, global)
    };
    (isolate, template)
}

fn slot(isolate: &mut v8::OwnedIsolate, template: &v8::Global<v8::ObjectTemplate>, script: Script) -> Slot {
    v8::scope!(let scope, isolate);
    let global_template = v8::Local::new(scope, template);
    let context = v8::Context::new(scope, v8::ContextOptions { global_template: Some(global_template), ..Default::default() });
    let mut context_scope = v8::ContextScope::new(scope, context);
    v8::scope!(let scope, &mut context_scope);
    v8::tc_scope!(let tc, scope);
    // The script body becomes a function, so every run starts with fresh locals.
    let wrapped = format!("(function () {{\n{}\n}})", source(script));
    let mut last = None;
    for code in [PRELUDE, &wrapped] {
        let code = v8::String::new(tc, code).unwrap();
        let result = v8::Script::compile(tc, code, None).and_then(|script| script.run(tc));
        match result {
            Some(value) => last = Some(value),
            None => {
                let exception = tc.exception().unwrap();
                panic!("compile failed: {}", exception.to_rust_string_lossy(tc));
            }
        }
    }
    let run = v8::Local::<v8::Function>::try_from(last.unwrap()).expect("function");
    Slot { context: v8::Global::new(tc, context), run: v8::Global::new(tc, run) }
}

impl Worker for V8 {
    const ENGINE: &'static str = "v8";

    fn process_init(cfg: &Config) {
        if cfg.variant == "jitless" {
            v8::V8::set_flags_from_string("--jitless");
        }
        let platform = v8::new_default_platform(0, false).make_shared();
        v8::V8::initialize_platform(platform);
        v8::V8::initialize();
    }

    fn new(cfg: &Config, users: usize, host: SharedHost) -> Self {
        let mut isolates = Vec::new();
        let mut slots = Vec::new();
        match cfg.isolation {
            Isolation::VmPerUser => {
                for _ in 0..users {
                    let (mut iso, template) = isolate(&host);
                    slots.push(slot(&mut iso, &template, cfg.script));
                    isolates.push(iso);
                }
            }
            Isolation::ContextPerUser => {
                let (mut iso, template) = isolate(&host);
                for _ in 0..users {
                    slots.push(slot(&mut iso, &template, cfg.script));
                }
                isolates.push(iso);
            }
            Isolation::Shared => {
                let (mut iso, template) = isolate(&host);
                slots.push(slot(&mut iso, &template, cfg.script));
                isolates.push(iso);
            }
        }
        V8 { slots, isolates, per_user_vm: cfg.isolation == Isolation::VmPerUser, shared: cfg.isolation == Isolation::Shared }
    }

    fn exec(&mut self, user: usize) {
        let slot = &self.slots[if self.shared { 0 } else { user }];
        let isolate = &mut self.isolates[if self.per_user_vm { user } else { 0 }];
        // Every isolate of this thread was entered when it was created; with one isolate per
        // user the one we need is usually not the innermost, so enter it for this call.
        if self.per_user_vm {
            unsafe { isolate.enter() };
        }
        {
            v8::scope!(let scope, isolate);
            let context = v8::Local::new(scope, &slot.context);
            let mut context_scope = v8::ContextScope::new(scope, context);
            v8::scope!(let scope, &mut context_scope);
            v8::tc_scope!(let tc, scope);
            let run = v8::Local::new(tc, &slot.run);
            let receiver = v8::undefined(tc).into();
            if run.call(tc, receiver, &[]).is_none() {
                let exception = tc.exception().unwrap();
                panic!("script failed: {}", exception.to_rust_string_lossy(tc));
            }
        }
        if self.per_user_vm {
            unsafe { isolate.exit() };
        }
    }

    fn heap_bytes(&mut self) -> Option<u64> {
        Some(self.isolates.iter_mut().map(|iso| iso.get_heap_statistics().used_heap_size() as u64).sum())
    }

    fn gc(&mut self) {
        for iso in &mut self.isolates {
            unsafe { iso.enter() };
            iso.low_memory_notification();
            unsafe { iso.exit() };
        }
    }
}

impl Drop for V8 {
    fn drop(&mut self) {
        self.slots.clear();
        // Isolates must go in the reverse order of creation.
        while let Some(iso) = self.isolates.pop() {
            drop(iso);
        }
    }
}

fn main() {
    bench_common::run::<V8>();
}
