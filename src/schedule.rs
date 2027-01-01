//! Runs scripts as coroutines so they can `wait()` while the world goes on.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mlua::{Error, Function, HookTriggers, IntoLuaMulti, Lua, Result, Thread, VmState};

/// The shortest `wait()`, in seconds.
const MIN_WAIT: f64 = 1.0 / 30.0;
/// How long a script may run without waiting before it's stopped.
const TIME_LIMIT: Duration = Duration::from_secs(3);
/// How deeply events may trigger other events. Lua 5.1 doesn't limit nested
/// coroutines itself and would overflow the real stack.
const MAX_DEPTH: usize = 50;

struct Waiter {
    thread: Thread,
    started: f64,
    wake: f64,
}

struct Scheduler {
    now: f64,
    waiting: Vec<Waiter>,
    depth: usize,
    deadline: Instant,
}

type Shared = Rc<RefCell<Scheduler>>;

fn scheduler(lua: &Lua) -> Shared {
    let shared = lua.app_data_ref::<Shared>();
    shared.expect("schedule::install runs first").clone()
}

impl Scheduler {
    fn sleep(&mut self, thread: Thread, seconds: f64) {
        // A `wait()` inside `pcall` fails after getting this far, so clear
        // any wait this thread never really started.
        self.waiting.retain(|w| w.thread != thread);
        let (started, wake) = (self.now, self.now + seconds);
        self.waiting.push(Waiter {
            thread,
            started,
            wake,
        });
    }
}

/// Registry name of the function behind `event:wait()`.
pub const WAIT_FOR: &str = "brickwright.wait_for";

// `wait` has to yield from Lua, since Lua 5.1 can't yield out of a Rust call.
// `resume` and `wrap` are replaced to add a nesting limit.
const PRELUDE: &str = r#"
local sleep, check_time, report, max_depth = ...
local running, yield = coroutine.running, coroutine.yield
local create, resume = coroutine.create, coroutine.resume
local error, pcall, xpcall = error, pcall, xpcall

-- Catching the time limit error doesn't buy a stuck script more time.
local function checked(...)
    check_time()
    return ...
end
function _G.pcall(...) return checked(pcall(...)) end
function _G.xpcall(...) return checked(xpcall(...)) end

function wait(seconds)
    sleep(running(), seconds)
    return yield()
end

local depth = 0
local function leave(...)
    depth = depth - 1
    check_time()
    return ...
end
function coroutine.resume(thread, ...)
    if depth >= max_depth then
        return false, "too many nested coroutines"
    end
    depth = depth + 1
    return leave(resume(thread, ...))
end

-- event:wait()
local function wait_for(signal)
    local thread, connection = running(), nil
    connection = signal:connect(function(...)
        connection:disconnect()
        local ok, err = resume(thread, ...)
        if not ok then report(err) end
    end)
    return yield()
end

local limited = coroutine.resume
local function unwrap(ok, ...)
    if not ok then error((...), 0) end
    return ...
end
function coroutine.wrap(f)
    local thread = create(f)
    return function(...) return unwrap(limited(thread, ...)) end
end

return wait_for
"#;

pub fn install(lua: &Lua) -> Result<()> {
    let shared = Rc::new(RefCell::new(Scheduler {
        now: 0.0,
        waiting: Vec::new(),
        depth: 0,
        deadline: Instant::now() + TIME_LIMIT,
    }));
    lua.set_app_data::<Shared>(shared);

    lua.set_global_hook(
        HookTriggers::new().every_nth_instruction(10_000),
        |lua, _| {
            check_time(lua)?;
            Ok(VmState::Continue)
        },
    )?;

    let sleep = lua.create_function(|lua, (thread, seconds): (Thread, Option<f64>)| {
        let seconds = seconds.unwrap_or(0.0).max(MIN_WAIT);
        scheduler(lua).borrow_mut().sleep(thread, seconds);
        Ok(())
    })?;
    let check = lua.create_function(|lua, ()| check_time(lua))?;
    let report = lua.create_function(|_, error: mlua::Value| {
        crate::problems::report(format!("script error: {}", error.to_string()?));
        Ok(())
    })?;
    let wait_for: Function = lua
        .load(PRELUDE)
        .set_name("=prelude")
        .call((sleep, check, report, MAX_DEPTH))?;
    lua.set_named_registry_value(WAIT_FOR, wait_for)?;

    let globals = lua.globals();
    globals.set(
        "delay",
        lua.create_function(|lua, (seconds, f): (f64, Function)| {
            let thread = lua.create_thread(f)?;
            let seconds = seconds.max(0.0);
            scheduler(lua).borrow_mut().sleep(thread, seconds);
            Ok(())
        })?,
    )?;
    globals.set(
        "spawn",
        lua.create_function(|lua, f: Function| {
            let thread = lua.create_thread(f)?;
            scheduler(lua).borrow_mut().sleep(thread, 0.0);
            Ok(())
        })?,
    )?;
    globals.set(
        "time",
        lua.create_function(|lua, ()| Ok(scheduler(lua).borrow().now))?,
    )?;
    globals.set(
        "tick",
        lua.create_function(|_, ()| {
            let since = SystemTime::now().duration_since(UNIX_EPOCH);
            Ok(since.map_or(0.0, |d| d.as_secs_f64()))
        })?,
    )
}

/// Fails if the running script has used up its time.
pub fn check_time(lua: &Lua) -> Result<()> {
    if Instant::now() > scheduler(lua).borrow().deadline {
        return Err(Error::runtime("script ran too long without calling wait()"));
    }
    Ok(())
}

/// Gives the code about to run a fresh time limit.
pub fn reset_time_limit(lua: &Lua) {
    scheduler(lua).borrow_mut().deadline = Instant::now() + TIME_LIMIT;
}

/// Runs `f` until it finishes or first waits.
/// Seconds the game has been running.
pub fn now(lua: &Lua) -> f64 {
    scheduler(lua).borrow().now
}

pub fn start(lua: &Lua, f: Function, args: impl IntoLuaMulti) -> Result<()> {
    let shared = scheduler(lua);
    if shared.borrow().depth >= MAX_DEPTH {
        return Err(Error::runtime("too many events triggering each other"));
    }
    let thread = lua.create_thread(f)?;
    shared.borrow_mut().depth += 1;
    let result = thread.resume::<()>(args);
    shared.borrow_mut().depth -= 1;
    result
}

/// Moves time forward and resumes every script whose wait is over.
pub fn step(lua: &Lua, seconds: f64) {
    let shared = scheduler(lua);
    let (now, mut due) = {
        let mut s = shared.borrow_mut();
        s.now += seconds;
        let now = s.now;
        let (due, waiting) = std::mem::take(&mut s.waiting)
            .into_iter()
            .partition::<Vec<_>, _>(|w| w.wake <= now);
        s.waiting = waiting;
        (now, due)
    };
    // Stable, so equal times keep the order they were scheduled in.
    due.sort_by(|a, b| a.wake.total_cmp(&b.wake));
    for waiter in due {
        // A script can resume a waiting coroutine itself.
        if !waiter.thread.is_resumable() {
            continue;
        }
        reset_time_limit(lua);
        if let Err(e) = waiter.thread.resume::<()>((now - waiter.started, now)) {
            crate::problems::report(format!("script error: {e}"));
        }
    }
}

/// Whether any script is waiting to continue.
pub fn is_busy(lua: &Lua) -> bool {
    !scheduler(lua).borrow().waiting.is_empty()
}
