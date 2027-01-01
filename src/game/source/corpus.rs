//! Independent expectations for Luau 0.748 Parser.test.cpp (numbers, continue,
//! compound assignment, attributes, classes) and conformance/{literals,ifelseexpr}.
use super::parse;
use crate::cartridge::{Layout, Manifest, Mode};
use crate::game::{Context, Delivery, Game, compiler, conformance};

#[test]
fn shared_fragment_is_admitted_without_rewriting() {
    crate::ax_compile_worker();
    let fragment = conformance::load_fragment();
    let raw = conformance::raw_source(&fragment.fixture);
    assert!(parse(&raw, &mut []).is_ok());
    assert!(compiler().compile(&raw).is_ok());
    let source = conformance::game_source(&fragment.fixture, &fragment.expected);
    assert!(parse(&source, &mut []).is_ok());
    assert!(compiler().compile(&source).is_ok());
}

#[test]
fn grammar() {
    crate::ax_compile_worker();
    let manifest = Manifest {
        contract_version: 1,
        modes: &[Mode {
            id: "solo",
            layouts: &[Layout {
                players: 1,
                team_sizes: &[],
            }],
        }],
        expected_match_duration: None,
    };
    let context = Context {
        version: 1,
        mode: "solo".into(),
        teams: vec![None],
        seed: 1,
        params: Default::default(),
    };
    let registers = "local x = 1\n".repeat(201);
    // Parsed by Luau, compiled by unfiltered O0, admitted by the production
    // worker, ran the assertions in Game. No type checker participates.
    let run = [true; 4];
    let gated = [true, true, false, false];
    let malformed = [false; 4];
    for (body, expected) in [
        ("--!strict\nlocal n: string = 42; assert(n == 42)", run),
        ("type A = typeof(error('erased'))", run),
        ("type A = typeof(`text`)", run),
        ("type A = typeof(`id { {1} }`)", run),
        ("type A = typeof(`id {#{} }`)", run),
        ("type A = typeof(#{})", run),
        ("local a: {f: () -> (number, typeof(2^3))}", gated),
        ("type F = () -> ...typeof(1%2)", run),
        ("type F = () -> ...typeof(1^2)", gated),
        ("type A = typeof(function() for k in {} do end end)", gated),
        ("local a = {} :: {x: typeof(1 :: typeof(#{}))}", run),
        (
            "local t={}; function t:id<T>(v:T) return v end; assert(t:id<<typeof(1)>>(3)==3)",
            run,
        ),
        (
            "local t={}; function t:id<T>(v:T) return v end; t:id<<typeof(#{})>>(3)",
            run,
        ),
        (
            "local t={}; function t:f<T...>() end; t:f<<(number, typeof(#{}))>>()",
            run,
        ),
        (
            "--!nocheck\nlocal function id<T>(x:T):T return x end; assert((id(3) :: number)==3)",
            run,
        ),
        (
            "local a={n=2}; function a:f() return self.n end; assert(a:f()==2)",
            run,
        ),
        ("assert(0xff == 255 and 0b1_1 == 3 and .5e1 == 5)", run),
        (r#"assert('\065\x42\u{43}\0' == 'ABC\000')"#, run),
        (
            "--[=[--!native\nrequire]=]\nassert([[a\nb]] == 'a\\nb')",
            run,
        ),
        (
            "local n=0; for i=1,3 do if i==2 then continue end n+=i end; assert((if n==4 then 1 else 0)==1)",
            run,
        ),
        (
            "local n=7; n-=1; n*=2; n/=3; n//=3; assert(n==1 and -7//3==-3)",
            run,
        ),
        ("local s='a'; s..='b'; assert(s=='ab')", run),
        ("--!native", gated),
        ("--!optimize 2", gated),
        ("--!strict\r\n--!optimize 0", gated),
        (
            "local function outer() @native local function f() end end",
            gated,
        ),
        (
            "local n=0; for _,row in ipairs({{3},{8}}) do for i,v in ipairs(row) do n=n*10+v end end; assert(n==38)",
            run,
        ),
        ("for k,v in {} do end", gated),
        ("for k,v in pairs({}) do end", gated),
        ("for k,v in next, {} do end", gated),
        ("local ipairs = type; for i in ipairs({}) do end", gated),
        ("for i in ipairs({}),{} do end", gated),
        ("for i in ipairs({},1) do end", gated),
        ("local f=ipairs", gated),
        ("local f,t=ipairs({})", gated),
        (
            "for i: typeof(function() for j in ipairs({}) do end end) in ipairs({3}) do assert(i==1) end",
            run,
        ),
        ("for i: typeof(ipairs) in ipairs({}) do end", gated),
        ("for i in ipairs({ipairs}) do end", gated),
        ("for i in ipairs({}) do local f=ipairs end", gated),
        ("for i in ipairs({}) do local n=#{} end", run),
        (
            "local last=0; for i,c in utf8.codes('é!') do last=i+c end; assert(last==36)",
            run,
        ),
        (
            "local utf8={codes=function() return {} end}; for i in utf8.codes('x') do end",
            gated,
        ),
        ("for i in utf8:codes('x') do end", gated),
        ("for i in utf8.codes('x'),{} do end", gated),
        ("for i in utf8.codes(ipairs) do end", gated),
        (
            "local s=''; for a,b in string.gmatch('A1B2','(%a)(%d)') do s..=b..a end; assert(s=='1A2B')",
            run,
        ),
        (
            "local string={gmatch=function() return {} end}; for i in string.gmatch('x','.') do end",
            gated,
        ),
        ("for i in s:gmatch('.') do end", gated),
        ("for i in string.gmatch('x','.'),{} do end", gated),
        ("for i in string.gmatch('x') do end", gated),
        ("local function hidden() return #{} end", run),
        (
            "assert(select('#',...) == 0 and #{} == 0) -- keep the module boundary",
            run,
        ),
        ("local t={1,2}; assert(# --[[keep]] t + #'abc' == 5)", run),
        (
            "local s='abcd';assert(#s:sub(1,3)==3 and #({1,2,3})==3)",
            run,
        ),
        ("local t={1,2}; assert(#t==2) assert(#{3}==1)", run),
        (
            "local table, string, type, __ax_len0 = 0,0,0,0; assert(#'abc'==3 and #{}==0)",
            run,
        ),
        (
            "local n=0; local function f() n+=1 return {1,2},3 end; assert(select('#',#f())==1 and n==1)",
            run,
        ),
        ("local t={1,2,3}; assert('len=3'==`len={#t}`)", run),
        // The same writes can produce native lengths of 1 or 4 on different heaps.
        (
            r#"local a, b, c, t = {}, {}, {}, {}
               t[1] = 1
               t[3] = 3
               t[a] = true
               t[b] = true
               t[c] = true
               t[a] = nil
               t[4] = 4
               assert(#t == 1 and table.getn(t) == 1)
               assert(table.concat(t) == "1" and select('#', unpack(t)) == 1)
               assert(table.find(t,4) == nil and table.find(t,4,3) == 4)
               table.sort(t, error)
               assert(table.remove(table.clone(t)) == 1)
               table.insert(t, 2)
               assert(#t == 4 and t[2] == 2 and t[4] == 4)"#,
            run,
        ),
        (
            "assert(`text` == 'text' and `{3}% {`id {4}`}` == '3% id 4')",
            run,
        ),
        ("local x=`id { {1} }`", [true, true, true, false]),
        ("local x=`id {2^3}`", gated),
        ("local x=`id {ipairs}`", gated),
        ("local n=1%2; assert(n==1 and -7%3==2 and 7%-3==-2)", run),
        ("local n=2^3", gated),
        ("local n=-7; n%=3; assert(n==2)", run),
        ("local n=2; n^=3", gated),
        ("local f=require", gated),
        ("local f=loadfile", gated),
        ("local f=dofile", gated),
        ("local f=loadstring", gated),
        ("class C end", malformed), // DebugLuauUserDefinedClasses off
        ("@unknown local function f() end", malformed),
        ("local a: = 1", malformed),
        ("local s=[=[unfinished", malformed),
        ("--[[unfinished", malformed),
        ("local n=0b102", malformed),
        (registers.as_str(), [true, false, false, false]),
        ("error('ran')", [true, true, true, false]),
    ] {
        let source = format!(
            "{body}\nreturn {{init=function() end,update=function() end,draw=function() end}}"
        );
        let parsed = matches!(
            parse(&source, &mut []),
            Ok(_) | Err(super::Rejection::Policy(..))
        );
        let compiled = compiler().compile(&source).is_ok();
        let (admitted, ran) =
            match Game::start(&manifest, context.clone(), &source, Delivery::OfflineReplay) {
                Ok(_) => (true, true),
                Err(e) if e == "invalid Game source" => (false, false),
                Err(e) if e == "Game error during load" => (true, false),
                Err(other) => panic!("{body}: {other:?}"),
            };
        assert_eq!([parsed, compiled, admitted, ran], expected, "{body}");
    }
}
