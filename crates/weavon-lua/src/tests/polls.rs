use super::run;
use weavon_core::Error;

use crate::{INSTRUCTION_LIMIT_MESSAGE, LuaRuntime, Mode, RuntimeLimits};

const SOURCES: [(&str, &str); 7] = [
    (
        "lbaselib.c",
        include_str!(concat!(env!("OUT_DIR"), "/lbaselib_inst.c")),
    ),
    (
        "loslib.c",
        include_str!(concat!(env!("OUT_DIR"), "/loslib_inst.c")),
    ),
    (
        "lstrlib.c",
        include_str!(concat!(env!("OUT_DIR"), "/lstrlib_inst.c")),
    ),
    (
        "ltablib.c",
        include_str!(concat!(env!("OUT_DIR"), "/ltablib_inst.c")),
    ),
    (
        "lutf8lib.c",
        include_str!(concat!(env!("OUT_DIR"), "/lutf8lib_inst.c")),
    ),
    (
        "lpcap.c",
        include_str!(concat!(env!("OUT_DIR"), "/lpeg/lpcap.c")),
    ),
    (
        "lptree.c",
        include_str!(concat!(env!("OUT_DIR"), "/lpeg/lptree.c")),
    ),
];

const BOUNDED: &[(&str, &str, &str)] = &[
    // The names of the conversion specifiers.
    (
        "loslib.c",
        "checkoption",
        "for (; *option != '\\0' && oplen <= convlen; option += oplen) {",
    ),
    // At most LUA_MAXCAPTURES captures.
    (
        "lstrlib.c",
        "capture_to_close",
        "for (level--; level>=0; level--)",
    ),
    (
        "lstrlib.c",
        "push_captures",
        "for (i = 0; i < nlevels; i++)",
    ),
    // The digits of one number.
    (
        "lstrlib.c",
        "num2straux",
        "do {  /* add as many digits as needed */",
    ),
    ("lstrlib.c", "lua_number2strx", "for (i = 0; i < n; i++)"),
    ("lstrlib.c", "getnum", "do {"),
    // The caller charges the bytes that weavon_memeq compares.
    ("lstrlib.c", "weavon_memeq", "while (n - done > block) {"),
    // At most MAXINTSIZE bytes of one integer, or the bytes of one float.
    ("lstrlib.c", "packint", "for (i = 1; i < size; i++) {"),
    (
        "lstrlib.c",
        "packint",
        "for (i = SZINT; i < size; i++)  /* correct extra bytes */",
    ),
    ("lstrlib.c", "copywithendian", "while (size-- != 0)"),
    ("lstrlib.c", "str_pack", "while (ntoalign-- > 0)"),
    (
        "lstrlib.c",
        "unpackint",
        "for (i = limit - 1; i >= 0; i--) {",
    ),
    ("lstrlib.c", "unpackint", "for (i = limit; i < size; i++) {"),
    // The words of a clock and a time.
    (
        "ltablib.c",
        "l_randomizePivot",
        "for (i = 0; i < sof(buff); i++)",
    ),
    // At most five continuation bytes.
    (
        "lutf8lib.c",
        "utf8_decode",
        "for (; c & 0x40; c <<= 1) {  /* while it needs continuation bytes... */",
    ),
    // Each step calls pushcapture, which polls.
    (
        "lpcap.c",
        "pushnestedvalues",
        "while (capinside(head, cs->cap))",
    ),
    ("lpcap.c", "foldcap", "while (capinside(head, cs->cap)) {"),
    ("lpcap.c", "getcaptures", "do {  /* collect their values */"),
    // One step for each value that pushcapture pushed.
    (
        "lpcap.c",
        "tablecap",
        "for (i = k; i > 0; i--)  /* store all values into table */",
    ),
    // At most MAXLOP captures.
    (
        "lpcap.c",
        "capvisible",
        "while (i-- > 0 && cap-- > cs->ocap) {",
    ),
    // Each capture one time, before the match removes it.
    ("lpcap.c", "finddyncap", "for (; cap < last; cap++) {"),
    // The function charges the steps of the loop with weavon_lpeg_polls.
    ("lpcap.c", "findopen", "for (;;) {"),
    (
        "lpcap.c",
        "nextcap",
        "for (;;) {  /* look for corresponding close */",
    ),
    (
        "lpcap.c",
        "nextcap",
        "for (next = cap + 1; capinside(cap, next); next++)",
    ),
    (
        "lpcap.c",
        "findback",
        "while (cap-- > cs->ocap) {  /* repeat until end of list */",
    ),
    (
        "lpcap.c",
        "stringcap",
        "for (i = 0; i < len; i++) {  /* traverse format string */",
    ),
    ("lpcap.c", "substcap", "while (capinside(head, cs->cap)) {"),
    // Each step calls nextcap, which charges, except at most MAXSTRCAPS steps.
    (
        "lpcap.c",
        "getstrcaps",
        "while (capinside(head, cs->cap)) {",
    ),
    // newtree charged the nodes that the loop fills.
    (
        "lptree.c",
        "fillseq",
        "for (i = 0; i < n - 1; i++) {  /* initial n-1 copies of Seq tag; Seq ... */",
    ),
    ("lptree.c", "lp_star", "while (n--)  /* repeat 'n' times */"),
    (
        "lptree.c",
        "lp_star",
        "for (; n > 1; n--) {  /* repeat (n - 1) times */",
    ),
    (
        "lptree.c",
        "lp_constcapture",
        "for (i = 1; i <= n - 1; i++) {",
    ),
    // newcharset stops at CHARSETSIZE, lp_utfr at the ASCII range, and createcat at UCHAR_MAX.
    (
        "lptree.c",
        "newcharset",
        "for (i = 0; i < info.size; i++) {",
    ),
    ("lptree.c", "lp_utfr", "for (f = (int)from; f <= to; f++)"),
    ("lptree.c", "createcat", "for (c = 0; c <= UCHAR_MAX; c++)"),
    // A grammar has at most MAXRULES rules.
    (
        "lptree.c",
        "buildgrammar",
        "for (i = 0; i < n; i++) {  /* add each rule into new tree */",
    ),
    (
        "lptree.c",
        "verifyerror",
        "for (i = npassed - 1; i >= 0; i--) {  /* search for a repetition */",
    ),
    ("lptree.c", "verifyerror", "for (j = i - 1; j >= 0; j--) {"),
    (
        "lptree.c",
        "verifygrammar_walk",
        "for (rule = sib1(grammar); rule->tag == TRule; rule = sib2(rule)) {",
    ),
];

fn function_name(line: &str) -> Option<&str> {
    let first = line.chars().next()?;
    if first.is_whitespace() || "#/*}{".contains(first) || line.trim_end().ends_with(';') {
        return None;
    }
    let head = &line[..line.find('(')?];
    head.split_whitespace()
        .last()
        .map(|word| word.trim_start_matches('*'))
}

fn loop_head(line: &str) -> Option<&str> {
    let text = line.trim();
    let starts = ["for (", "for(", "while (", "while(", "do {"];
    (starts.iter().any(|start| text.starts_with(start)) || text == "do").then_some(text)
}

#[test]
fn each_loop_of_a_library_function_polls_the_limits() {
    let mut unpolled = Vec::new();
    let mut bounded = Vec::new();
    for (file, source) in SOURCES {
        let lines: Vec<&str> = source.lines().collect();
        let mut function = "";
        for (index, line) in lines.iter().enumerate() {
            if let Some(name) = function_name(line) {
                function = name;
            }
            let Some(head) = loop_head(line) else {
                continue;
            };
            let end = (index + 3).min(lines.len());
            if lines[index..end]
                .iter()
                .any(|line| line.contains("WEAVON_POLL") || line.contains("weavon_charge"))
            {
                continue;
            }
            if BOUNDED.contains(&(file, function, head)) {
                bounded.push((file, function, head));
            } else {
                unpolled.push(say!("{} {}: {}", file, function, head));
            }
        }
    }
    assert!(
        unpolled.is_empty(),
        "loops with no poll:\n{}",
        unpolled.join("\n")
    );
    let stale: Vec<_> = BOUNDED
        .iter()
        .filter(|entry| !bounded.contains(entry))
        .collect();
    assert!(stale.is_empty(), "entries that match no loop: {stale:?}");
}

#[test]
fn a_long_loop_of_a_library_function_stops_at_the_instruction_limit() {
    const SETUP: &str = r#"
        local MB = 1 << 20
        local small = {}
        for i = 1, 100000 do small[i] = i end
        local continued = 'a' .. ('\x80'):rep(MB)
        "#;
    let cases = [
        (
            "string.packsize",
            Mode::Restricted,
            "local f = (' '):rep(MB) for _ = 1, 20 do string.packsize(f) end",
        ),
        (
            "string.pack",
            Mode::Restricted,
            "local f = ('x'):rep(MB) for _ = 1, 20 do string.pack(f) end",
        ),
        (
            "string.pack padding",
            Mode::Restricted,
            "for _ = 1, 20 do string.pack('c' .. MB, '') end",
        ),
        (
            "string.unpack",
            Mode::Restricted,
            "local f, d = ('x'):rep(MB), ('\\0'):rep(MB) for _ = 1, 20 do string.unpack(f, d) end",
        ),
        (
            "string.find class",
            Mode::Full,
            "local c = '[' .. ('b'):rep(MB) .. ']' for _ = 1, 10 do string.find('a', c) end",
        ),
        (
            "string.find NUL",
            Mode::Full,
            "local p = ('\\0'):rep(MB) for _ = 1, 20 do string.find('a', p) end",
        ),
        (
            "table.unpack",
            Mode::Restricted,
            "for _ = 1, 200 do table.unpack(small) end",
        ),
        (
            "utf8.offset back",
            Mode::Restricted,
            "for _ = 1, 20 do utf8.offset(continued, -1) end",
        ),
        (
            "utf8.offset forward",
            Mode::Restricted,
            "for _ = 1, 20 do utf8.offset(continued, 2) end",
        ),
        (
            "utf8.codes",
            Mode::Restricted,
            "local step = utf8.codes('a') for _ = 1, 20 do step(continued, 1) end",
        ),
        (
            "os.date",
            Mode::Full,
            "local f = ('x'):rep(MB) for _ = 1, 20 do os.date(f) end",
        ),
        (
            "tonumber",
            Mode::Restricted,
            "local s = ('1'):rep(MB) for _ = 1, 20 do tonumber(s, 2) end",
        ),
        (
            "tonumber spaces",
            Mode::Restricted,
            "local s = (' '):rep(8 * MB) for _ = 1, 100 do tonumber(s, 10) end",
        ),
        (
            "plain find",
            Mode::Restricted,
            "local s, n = ('a'):rep(MB), ('a'):rep(4096) .. 'b' \
             for _ = 1, 3 do string.find(s, n, 1, true) end",
        ),
        (
            "lpeg.S",
            Mode::Restricted,
            "local s = ('x'):rep(MB) for _ = 1, 20 do lpeg.S(s) end",
        ),
        (
            "lpeg.R",
            Mode::Restricted,
            "local r = {} for i = 1, 30000 do r[i] = '\\0\\255' end \
             for _ = 1, 20 do lpeg.R(table.unpack(r)) end",
        ),
        (
            "lpeg.P",
            Mode::Restricted,
            "local s = ('x'):rep(MB) for _ = 1, 50 do lpeg.P(s) end",
        ),
        (
            "lpeg repetition",
            Mode::Restricted,
            "local p = lpeg.P(('x'):rep(1000)) for _ = 1, 50 do local _ = p^1000 end",
        ),
        (
            "lpeg sequence",
            Mode::Restricted,
            "local p = lpeg.P'x' for _ = 1, 8000 do p = p * 'y' end",
        ),
        (
            "lpeg constant captures",
            Mode::Restricted,
            "local p = lpeg.P(true) for i = 1, 5000 do p = p * lpeg.Cc(i) end",
        ),
        (
            "lpeg back reference",
            Mode::Restricted,
            "local p = lpeg.Cg(lpeg.Cc(1), 'n') * (lpeg.Cb'n' * 'y')^0 \
             lpeg.match(p, ('y'):rep(20000))",
        ),
        (
            "lpeg named group",
            Mode::Restricted,
            "local p = lpeg.Cg(lpeg.Cg(lpeg.C'x'^0, 'inner'), 'n') * (lpeg.Cb'n' * 'y')^0 \
             lpeg.match(p, ('x'):rep(1 << 18) .. ('y'):rep(100))",
        ),
        (
            "lpeg string capture",
            Mode::Restricted,
            "local p = lpeg.C'a' / ('x'):rep(MB) for _ = 1, 50 do lpeg.match(p, 'a') end",
        ),
    ];
    let limits = RuntimeLimits {
        max_instructions: Some(5_000_000),
        max_memory: Some(128 << 20),
    };
    let missed: Vec<String> = cases
        .iter()
        .filter_map(|(name, mode, code)| {
            let runtime = LuaRuntime::with_limits(*mode, limits).unwrap();
            match run(&runtime, &format!("{SETUP}{code}")) {
                Err(Error::Lua(message)) if message.contains(INSTRUCTION_LIMIT_MESSAGE) => None,
                other => Some(format!("{name}: {other:?}")),
            }
        })
        .collect();
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

#[test]
fn a_plain_find_charges_the_bytes_that_it_compares() {
    let limits = RuntimeLimits {
        max_instructions: Some(50_000_000),
        max_memory: Some(128 << 20),
    };
    let runtime = LuaRuntime::with_limits(Mode::Restricted, limits).unwrap();
    let result = run(
        &runtime,
        "local s, n = ('ab'):rep(1 << 21), 'a' .. ('c'):rep(65535) \
         for _ = 1, 5 do assert(not string.find(s, n, 1, true)) end",
    );
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn the_work_inside_one_instruction_stops_at_the_instruction_limit() {
    const SETUP: &str = r#"
        local MB = 1 << 20
        local big, other = ('x'):rep(8 * MB), ('x'):rep(8 * MB)
        local one, two = ('x'):rep(MB), ('x'):rep(MB)
        local values = {}
        for i = 1, 20000 do values[i] = i end
        "#;
    let cases = [
        (
            "equal strings",
            "for _ = 1, 300 do local _ = big == other end",
        ),
        (
            "ordered strings",
            "for _ = 1, 300 do local _ = big < other end",
        ),
        (
            "table.sort",
            "local t = {} for i = 1, 64 do t[i] = i % 2 == 0 and big or other end table.sort(t)",
        ),
        (
            "string keys",
            "local t = {[one] = true} for _ = 1, 2000 do local _ = t[two] end",
        ),
        (
            "hashed strings",
            "for i = 1, 100 do local _ = {[one .. i] = true} end",
        ),
        ("concat", "for _ = 1, 300 do local _ = big .. 'y' end"),
        (
            "number",
            "local s = ('1'):rep(MB) for _ = 1, 40 do local _ = s + 0 end",
        ),
        (
            "load",
            "local c = ('x=1 '):rep(MB // 4) for _ = 1, 5 do load(c) end",
        ),
        (
            "long string literal",
            "local c = 'return [[' .. big .. ']]' for _ = 1, 5 do load(c) end",
        ),
        (
            "varargs",
            "local function f(...) for _ = 1, 4000 do local _ = select('#', ...) end end \
             f(table.unpack(values))",
        ),
        (
            "results",
            "local function g(...) return ... end \
             local function f(...) for _ = 1, 1000 do local _ = select('#', g(...)) end end \
             f(table.unpack(values))",
        ),
        (
            "coroutine",
            "local co = coroutine.wrap(function() while true do coroutine.yield() end end) \
             local function f(...) for _ = 1, 2000 do co(...) end end \
             f(table.unpack(values))",
        ),
        (
            "table list",
            "local function f(...) for _ = 1, 2500 do local _ = {...} end end \
             f(table.unpack(values))",
        ),
        (
            "tail call",
            "local function f(n, ...) if n == 0 then return end return f(n - 1, ...) end \
             f(2500, table.unpack(values))",
        ),
    ];
    let limits = RuntimeLimits {
        max_instructions: Some(20_000_000),
        max_memory: Some(128 << 20),
    };
    let missed: Vec<String> = cases
        .iter()
        .filter_map(|(name, code)| {
            let runtime = LuaRuntime::with_limits(Mode::Restricted, limits).unwrap();
            match run(&runtime, &format!("{SETUP}{code}")) {
                Err(Error::Lua(message)) if message.contains(INSTRUCTION_LIMIT_MESSAGE) => None,
                other => Some(format!("{name}: {other:?}")),
            }
        })
        .collect();
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

#[test]
fn a_loop_that_pays_work_at_each_step_keeps_the_size_of_its_stack() {
    let limits = RuntimeLimits {
        max_instructions: Some(2_000_000_000),
        max_memory: Some(64 << 20),
    };
    let runtime = LuaRuntime::with_limits(Mode::Restricted, limits).unwrap();
    let grown = runtime
        .lua()
        .load(
            r#"
            local a, b = ('x'):rep(1 << 16), ('x'):rep(1 << 16)
            collectgarbage() collectgarbage()
            local before = collectgarbage('count')
            for _ = 1, 550000 do local _ = a == b end
            collectgarbage() collectgarbage()
            return math.floor(collectgarbage('count') - before)
            "#,
        )
        .eval::<i64>();
    match grown {
        Ok(kib) => assert!(kib < 256, "the loop kept {kib} KiB"),
        Err(error) => panic!("the loop stopped: {error}"),
    }
}

#[test]
fn the_work_of_a_state_counts_after_a_nested_state_ends() {
    let limits = RuntimeLimits {
        max_instructions: Some(2_000_000_000),
        max_memory: Some(64 << 20),
    };
    let outer = LuaRuntime::with_limits(Mode::Restricted, limits).unwrap();
    let compare: mlua::Function = outer
        .lua()
        .load(
            "local a, b = ('x'):rep(4 << 20), ('x'):rep(4 << 20) \
             return function() for _ = 1, 3 do local _ = a == b end end",
        )
        .eval()
        .unwrap();
    let inner = LuaRuntime::with_limits(Mode::Restricted, limits).unwrap();
    run(&inner, "local s = ('x'):rep(1 << 20)").unwrap();
    drop(inner);
    let steps = || {
        outer
            .lua()
            .app_data_ref::<std::rc::Rc<crate::runtime::VmControl>>()
            .unwrap()
            .steps_charged()
    };
    let before = steps();
    compare.call::<()>(()).unwrap();
    let charged = steps() - before;
    assert!(
        charged >= 3 * ((4 << 20) >> 6),
        "the comparisons charged {charged} steps"
    );
}
