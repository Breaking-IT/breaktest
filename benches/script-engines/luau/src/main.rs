//! Luau through `mlua`. `--variant nojit` runs the bytecode interpreter only; the default
//! compiles every loaded function to native code (x86-64 and arm64).

use bench_common::{Config, Isolation, Script, SharedHost, Worker};
use mlua::chunk::Compiler;
use mlua::{Function, Lua, LuaString, Thread};

enum Slots {
    /// A: a whole VM per user.
    Vms(Vec<(Lua, Function)>),
    /// B: one VM; each user is a sandboxed thread with its own globals and its own closure.
    Threads(Lua, Vec<Thread>),
    /// C: one VM, one closure.
    Shared(Lua, Function),
}

struct Luau {
    slots: Slots,
}

const PRELUDE: &str = r#"
vars = { put = __put }
log = { info = __log }
response = setmetatable({}, { __index = function(_, key) if key == "body" then return __body() end return nil end })
json = { decode = __json_decode }
"#;

/// The body of a user's thread: load the script inside the thread, so its globals are the
/// thread's own, then run it once per resume.
const USER_THREAD: &str = r#"
local load_script = ...
local run = load_script()
coroutine.yield()
while true do
    run()
    coroutine.yield()
end
"#;

fn source(script: Script) -> &'static str {
    match script {
        Script::Glue => include_str!("../../scripts/glue.luau"),
        _ => include_str!("../../scripts/iban.luau"),
    }
}

fn vm(cfg: &Config, host: &SharedHost) -> Lua {
    let lua = Lua::new();
    lua.enable_jit(cfg.variant != "nojit");
    lua.set_compiler(Compiler::new().set_optimization_level(2).set_type_info_level(1));
    let globals = lua.globals();
    let h = host.clone();
    let put = lua
        .create_function(move |_, (key, value): (LuaString, LuaString)| {
            h.borrow_mut().put(&key.to_str()?, &value.to_str()?);
            Ok(())
        })
        .unwrap();
    let h = host.clone();
    let log = lua
        .create_function(move |_, message: LuaString| {
            h.borrow_mut().log(&message.to_str()?);
            Ok(())
        })
        .unwrap();
    let h = host.clone();
    let body = lua.create_function(move |lua, ()| lua.create_string(h.borrow().body())).unwrap();
    let decode = lua
        .create_function(|lua, text: LuaString| {
            let text = text.to_str()?;
            let mut json = serde_json::Deserializer::from_str(&text);
            serde_transcode::transcode(&mut json, mlua::serde::Serializer::new(lua))
        })
        .unwrap();
    globals.set("__put", put).unwrap();
    globals.set("__log", log).unwrap();
    globals.set("__body", body).unwrap();
    globals.set("__json_decode", decode).unwrap();
    lua.load(PRELUDE).exec().expect("prelude");
    // Read-only globals and libraries: lets Luau use its fast paths for built-ins.
    lua.sandbox(true).expect("sandbox");
    lua
}

fn compile(cfg: &Config, lua: &Lua) -> Function {
    lua.load(source(cfg.script)).set_name("script").into_function().expect("compile")
}

impl Worker for Luau {
    const ENGINE: &'static str = "luau";

    fn new(cfg: &Config, users: usize, host: SharedHost) -> Self {
        let slots = match cfg.isolation {
            Isolation::VmPerUser => Slots::Vms(
                (0..users)
                    .map(|_| {
                        let lua = vm(cfg, &host);
                        let run = compile(cfg, &lua);
                        (lua, run)
                    })
                    .collect(),
            ),
            Isolation::ContextPerUser => {
                let lua = vm(cfg, &host);
                let bytecode = Compiler::new().set_optimization_level(2).set_type_info_level(1).compile(source(cfg.script)).expect("compile");
                let loader = lua
                    .create_function(move |lua, ()| lua.load(&bytecode[..]).set_name("script").into_function())
                    .unwrap();
                let body = lua.load(USER_THREAD).set_name("user").into_function().unwrap();
                let threads = (0..users)
                    .map(|_| {
                        let thread = lua.create_thread(body.clone()).unwrap();
                        thread.sandbox().unwrap();
                        thread.resume::<()>(loader.clone()).expect("load in thread");
                        thread
                    })
                    .collect();
                Slots::Threads(lua, threads)
            }
            Isolation::Shared => {
                let lua = vm(cfg, &host);
                let run = compile(cfg, &lua);
                Slots::Shared(lua, run)
            }
        };
        Luau { slots }
    }

    fn exec(&mut self, user: usize) {
        let result = match &self.slots {
            Slots::Vms(vms) => vms[user].1.call::<()>(()),
            Slots::Threads(_, threads) => threads[user].resume::<()>(()),
            Slots::Shared(_, run) => run.call::<()>(()),
        };
        if let Err(e) = result {
            panic!("script failed: {e}");
        }
    }

    fn heap_bytes(&mut self) -> Option<u64> {
        Some(match &self.slots {
            Slots::Vms(vms) => vms.iter().map(|(lua, _)| lua.used_memory() as u64).sum(),
            Slots::Threads(lua, _) | Slots::Shared(lua, _) => lua.used_memory() as u64,
        })
    }

    fn gc(&mut self) {
        match &self.slots {
            Slots::Vms(vms) => vms.iter().for_each(|(lua, _)| lua.gc_collect().unwrap()),
            Slots::Threads(lua, _) | Slots::Shared(lua, _) => lua.gc_collect().unwrap(),
        }
    }
}

fn main() {
    bench_common::run::<Luau>();
}
