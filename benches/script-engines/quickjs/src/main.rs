//! QuickJS-NG through `rquickjs`: a bytecode interpreter, no JIT.

use bench_common::{Config, Isolation, Script, SharedHost, Worker};
use rquickjs::{Context, Function, Persistent, Runtime};

/// One place a script can run: a context with the host objects installed and the compiled
/// script. Field order matters: the function must go before its context and runtime.
struct Slot {
    run: Persistent<Function<'static>>,
    ctx: Context,
    rt: Runtime,
}

struct QuickJs {
    slots: Vec<Slot>,
    shared: bool,
    per_user_vm: bool,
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

fn slot(rt: &Runtime, script: Script, host: &SharedHost) -> Slot {
    let ctx = Context::full(rt).expect("context");
    let run = ctx.with(|ctx| {
        let globals = ctx.globals();
        let h = host.clone();
        let put = Function::new(ctx.clone(), move |key: String, value: String| h.borrow_mut().put(&key, &value)).unwrap();
        let h = host.clone();
        let log = Function::new(ctx.clone(), move |message: String| h.borrow_mut().log(&message)).unwrap();
        let h = host.clone();
        let body = Function::new(ctx.clone(), move || h.borrow().body().to_owned()).unwrap();
        globals.set("__put", put).unwrap();
        globals.set("__log", log).unwrap();
        globals.set("__body", body).unwrap();
        ctx.eval::<(), _>(PRELUDE).expect("prelude");
        // The script body becomes a function, so every run starts with fresh locals.
        let wrapped = format!("(function () {{\n{}\n}})", source(script));
        let run: Function = ctx.eval(wrapped).expect("compile");
        Persistent::save(&ctx, run)
    });
    Slot { run, ctx, rt: rt.clone() }
}

impl Worker for QuickJs {
    const ENGINE: &'static str = "quickjs";

    fn new(cfg: &Config, users: usize, host: SharedHost) -> Self {
        let slots = match cfg.isolation {
            Isolation::VmPerUser => (0..users).map(|_| slot(&Runtime::new().expect("runtime"), cfg.script, &host)).collect(),
            Isolation::ContextPerUser => {
                let rt = Runtime::new().expect("runtime");
                (0..users).map(|_| slot(&rt, cfg.script, &host)).collect()
            }
            Isolation::Shared => vec![slot(&Runtime::new().expect("runtime"), cfg.script, &host)],
        };
        QuickJs { slots, shared: cfg.isolation == Isolation::Shared, per_user_vm: cfg.isolation == Isolation::VmPerUser }
    }

    fn exec(&mut self, user: usize) {
        let slot = &self.slots[if self.shared { 0 } else { user }];
        slot.ctx.with(|ctx| {
            let run = slot.run.clone().restore(&ctx).unwrap();
            if let Err(e) = run.call::<_, ()>(()) {
                panic!("script failed: {e:?} {:?}", ctx.catch());
            }
        });
    }

    fn heap_bytes(&mut self) -> Option<u64> {
        let runtimes = if self.per_user_vm { self.slots.len() } else { self.slots.len().min(1) };
        Some(self.slots[..runtimes].iter().map(|s| s.rt.memory_usage().malloc_size as u64).sum())
    }

    fn gc(&mut self) {
        let runtimes = if self.per_user_vm { self.slots.len() } else { self.slots.len().min(1) };
        for s in &self.slots[..runtimes] {
            s.rt.run_gc();
        }
    }
}

fn main() {
    bench_common::run::<QuickJs>();
}
