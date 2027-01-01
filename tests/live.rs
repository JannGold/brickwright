use brickwright::Engine;

/// Runs a script that leaves its results in the names of workspace children.
fn after(source: &str, steps: usize, seconds: f64) -> Engine {
    let engine = Engine::new().unwrap();
    engine.run("test", source).unwrap();
    for _ in 0..steps {
        engine.step(seconds);
    }
    engine
}

fn check(engine: &Engine, source: &str) {
    if let Err(e) = engine.run("check", source) {
        panic!("{e}");
    }
}

#[test]
fn wait_pauses_and_reports_time() {
    let script = r#"
        elapsed, total = wait(1)
        done = true
    "#;
    let engine = after(script, 3, 0.25);
    check(&engine, "assert(not done)");
    assert!(engine.is_busy());
    engine.step(0.25);
    check(
        &engine,
        "assert(done and elapsed == 1 and total == 1 and time() == 1)",
    );
    assert!(!engine.is_busy());
}

#[test]
fn loops_run_once_per_step() {
    let engine = after("n = 0 while true do n = n + 1 wait() end", 10, 0.05);
    check(&engine, "assert(n == 11, n)");
}

#[test]
fn spawn_and_delay_run_in_time_order() {
    let script = r#"
        log = ""
        delay(0.2, function() log = log .. "c" end)
        delay(0.1, function() log = log .. "b" end)
        spawn(function() log = log .. "a" end)
        assert(log == "")
    "#;
    check(&after(script, 1, 1.0), r#"assert(log == "abc", log)"#);
}

#[test]
fn handlers_and_coroutines_can_wait() {
    let script = r#"
        workspace.ChildAdded:connect(function(p) wait(0.1) p.Name = "Late" end)
        part = Instance.new("Part", workspace)
        assert(part.Name == "Part")
        coroutine.wrap(function() wait(0.1) wrapped = true end)()
    "#;
    check(
        &after(script, 1, 0.1),
        r#"assert(part.Name == "Late" and wrapped)"#,
    );
}

#[test]
fn an_error_after_waiting_stops_only_that_script() {
    let script = r#"
        spawn(function() wait() error("expected in test output") end)
        spawn(function() wait() wait() survived = true end)
    "#;
    check(&after(script, 5, 0.1), "assert(survived)");
}

#[test]
fn failed_wait_inside_pcall_does_not_wake_the_script_early() {
    let script = r#"
        assert(not pcall(function() wait(0.1) end))
        wait(1)
        done = true
    "#;
    let engine = after(script, 1, 0.5);
    check(&engine, "assert(not done)");
    engine.step(0.5);
    check(&engine, "assert(done)");
}

#[test]
fn coroutines_still_behave_normally() {
    check(
        &Engine::new().unwrap(),
        r#"
        local co = coroutine.create(function(a) local b = coroutine.yield(a + 1) return b * 2 end)
        local _, x = coroutine.resume(co, 1)
        local _, y = coroutine.resume(co, 5)
        assert(x == 2 and y == 10 and coroutine.status(co) == "dead")
        local ok, err = pcall(coroutine.wrap(function() error("boom", 0) end))
        assert(not ok and tostring(err):find("boom"))
    "#,
    );
}

#[test]
fn endless_coroutine_nesting_is_an_error_not_a_crash() {
    let engine = Engine::new().unwrap();
    let script = "local function f() return coroutine.wrap(f)() end f()";
    let error = engine.run("test", script).unwrap_err().to_string();
    assert!(error.contains("nested"), "{error}");
}

#[test]
fn stuck_script_is_stopped() {
    let engine = Engine::new().unwrap();
    let error = engine
        .run("test", "while true do end")
        .unwrap_err()
        .to_string();
    assert!(error.contains("too long"), "{error}");
    check(&engine, "assert(true)");
}

#[test]
fn stuck_loops_after_waiting_or_in_coroutines_are_stopped() {
    let script = r#"
        spawn(function() coroutine.wrap(function() while true do end end)() end)
        spawn(function() ran = true end)
    "#;
    check(&after(script, 1, 0.1), "assert(ran)");
}

fn assert_stopped(source: &str) {
    let engine = Engine::new().unwrap();
    let error = engine.run("test", source).unwrap_err().to_string();
    assert!(error.contains("too long"), "{error}");
}

#[test]
fn pcall_cannot_hide_a_stuck_loop() {
    assert_stopped("while true do pcall(function() while true do end end) end");
}

#[test]
fn xpcall_cannot_hide_a_stuck_loop() {
    assert_stopped("while true do xpcall(function() while true do end end, print) end");
}

#[test]
fn coroutines_cannot_hide_a_stuck_loop() {
    assert_stopped(
        r#"while true do
            coroutine.resume(coroutine.create(function() while true do end end))
        end"#,
    );
}

#[test]
fn handlers_cannot_hide_a_stuck_loop() {
    assert_stopped(
        r#"
        workspace.ChildAdded:connect(function() while true do end end)
        while true do Instance.new("Part", workspace) end
    "#,
    );
}

#[test]
fn pcall_still_returns_results_and_errors() {
    check(
        &Engine::new().unwrap(),
        r#"
        local ok, a, b = pcall(function(x) return x, nil end, 5)
        assert(ok and a == 5 and b == nil)
        assert(select('#', pcall(function() return nil, nil end)) == 3)
        local ok, err = pcall(error, { code = 7 })
        assert(not ok and err.code == 7)
        local ok, err = xpcall(function() error("x", 0) end, function() return "handled" end)
        assert(not ok and err == "handled")
    "#,
    );
}

#[test]
fn handlers_can_do_what_set_them_off() {
    let engine = Engine::new().unwrap();
    engine
        .run(
            "test",
            "a, b, c = Instance.new('Model', workspace), Instance.new('Part'), Instance.new('Part')
            a.ChildAdded:connect(function(x) if x == b then c.Parent = a c.Name = 'Second' end end)
            b.Changed:connect(function(k) if k == 'Name' and b.Name == 'One' then b.Name = 'Two' end end)
            b.Parent = a b.Name = 'One'
            assert(c.Parent == a and c.Name == 'Second' and b.Name == 'Two')
            assert(not pcall(function() b.Parent = 5 end) and not pcall(function() b.ClassName = 'X' end))",
        )
        .unwrap();
}
