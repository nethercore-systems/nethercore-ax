use super::document::run;
use super::*;
use ax_core::{
    InputSession, Sample,
    cartridge::budget::{Budgets, CartridgeSlot},
    cartridge::export::document::{Access, Project},
    game::{Checkpoint, Context, Delivery, Game},
};
use ggrs::{
    PlayerType::{Local, Remote},
    SessionState,
};
use std::{cell::RefCell, rc::Rc};

const CART: &str = include_str!("../../examples/queries/ax.toml");
const SOURCE: &str = include_str!("../../examples/queries/main.luau");

#[derive(Clone, Copy, PartialEq)]
enum Lane {
    Ray,
    Sweep,
    Reach,
    Gate,
}

// Box ray rows: metres x 2, ID for all three hits, dimension,
// mask/exclusion winners, then the seventh hit ID.
// The ray grazes y=0. Gate 9 at 1.5 m moves to 5.5 m on press;
// 3 and 7 both enter at 3 m. No backend or captured output as oracle.
fn expected(tick: usize, moved: bool, lane: Lane) -> [[i32; 5]; 2] {
    let dim = 2 + (tick % 2) as i32;
    if lane == Lane::Gate {
        // The compound is first until the late press moves it behind the
        // panels. The capsule stops one metre short of the sight ray.
        return if moved && tick >= 1 {
            [[5, 3, 5, 7, dim], [9, 9, 4, 3, 5]]
        } else {
            [[3, 9, 5, 3, dim], [5, 7, 2, 3, 11]]
        };
    }
    if lane != Lane::Ray {
        // The gap is centre distance minus two. B stays on the nearest tip.
        // A sits one metre from the start for closest, at B for a sweep.
        let sign = if dim == 2 { 1 } else { -1 };
        let witness = |b| {
            let a = if lane == Lane::Reach { 1 } else { b };
            1000 + (100 + 10 * a + b) * sign
        };
        return if moved && tick >= 1 {
            [[4, 3, 4, 7, dim], [8, 9, 1, 3, witness(5)]]
        } else {
            [[2, 9, 4, 3, dim], [4, 7, 2, 3, witness(3)]]
        };
    }
    if moved && tick >= 1 {
        [[6, 3, 6, 7, dim], [11, 9, 3, 3, 14]]
    } else {
        [[3, 9, 6, 3, dim], [6, 7, 3, 3, 14]]
    }
}

fn difference(rows: &[[i32; 5]], moved: bool, lane: Lane) -> Option<(usize, &'static str)> {
    for (tick, row) in rows.chunks_exact(2).enumerate() {
        let expected = expected(tick, moved, lane);
        for (range, name) in [
            (0..2, "nearest"),
            (2..4, "second"),
            (4..5, "dimension"),
            (5..7, "third"),
            (
                7..8,
                match lane {
                    Lane::Ray => "mask",
                    Lane::Sweep => "overlap/contact",
                    Lane::Reach => "reach",
                    Lane::Gate => "capsule travel",
                },
            ),
            (8..9, "exclude"),
            (
                9..10,
                match lane {
                    Lane::Gate => "gate part or panel face",
                    Lane::Ray => "seventh hit",
                    _ => "normal/witnesses",
                },
            ),
        ] {
            if row.as_flattened()[range.clone()] != expected.as_flattened()[range] {
                return Some((tick, name));
            }
        }
    }
    None
}

#[test]
fn admission_and_recovery() {
    let mut c = Case::with_project(
        "query-errors",
        CART,
        include_str!("../fixtures/invalid_queries.luau"),
    );
    c.command = "draw";
    let r = c.run("validation", "15", "--neutral", 0);
    assert_eq!(r["result"]["tick"], 14);
    c.export(CART, include_str!("../fixtures/ball_queries.luau"));
    let volumes = c.run("volumes", "34", "--neutral", 0);
    assert_eq!(volumes["result"]["tick"], 33);
    c.export(CART, include_str!("../fixtures/part_queries.luau"));
    let parts = c.run("parts", "6", "--neutral", 0);
    assert_eq!(parts["result"]["tick"], 5);
    c.command = "run";
    let full = r#"
        local t = {}
        for i=1,16 do t[i] = {"box",i,1,{1,0},{2,1}} end
        for i=1,4 do
            local hits = ax.query({"ray",2,{0,0},{1,0},1,t,0,{},0})
            assert(hits[1] == nil)
        end
    "#;
    // Two prepaid input slots and four interrupts for the empty update.
    let available = Game::UPDATE_WORK - (2 * 36 + 4);
    // The four masked rays pay 128 each plus 10 for each decoded box and
    // one for its filter. Dropping one box per call buys 4 * 11 loop edges.
    // The remaining 36 units cover the Luau setup and loop interrupts.
    let at = available - 36 - 4 * (128 + 16 * 11);
    let smaller = at + 4 * 11;
    let fewer = full.replace("for i=1,4", "t[16]=nil; for i=1,4");
    // Two simultaneous bank shots and both remaining segments. All 25
    // boxes tie at the range limit. The lowest ID is excluded on each ray.
    let salvos = r#"
        local boxes = {}
        for i=1,25 do boxes[i] = {"box",26-i,1,{1,0,-1},{2,1,1}} end
        local ray = {"ray",3,{0,0,0},{1,0,0},1,boxes,1,{1},1,"normal"}
        for i=1,4 do
            local hits = ax.query(ray)
            assert(hits[1][2] == 2 and hits[1][3][1] == -1 and hits[2] == nil)
        end
    "#;
    let retry = r#"
        ray[9] = 4
        local hits, why = ax.query(ray)
        assert(why == nil and hits[4][2] == 5 and hits[5] == nil)
        ray[9] = 1
        boxes[25][4][2] = "0"
        hits, why = ax.query(ray)
        assert(hits == nil and why == "invalid")
        ray[6] = {boxes[1]}
        assert(ax.query(ray)[1][2] == 25)
    "#;
    // Four drivers, 25 colliders each. All hit at half travel. One
    // excluded, with the rest in reverse ID order. Compare a sorted prefix.
    let driving = r#"
        local t = {}
        for i=1,25 do t[i] = {"box",26-i,1,{4,1,0},{1,1,1},{0,0,0,1}} end
        local q = {"sweep",3,{0,1,0},{"box",{1,1,1},{0,0,0,1}},{4,0,0},t,1,{1},1}
        q[9] = 17
        local hits,why = ax.query(q)
        assert(why == nil and hits[17][2] == 18 and hits[18] == nil)
        q[9] = 1
        for driver=1,4 do
            local h = ax.query(q)[1]
            assert(h[1] == 0.5 and h[2] == 2 and h[3][1] == 1)
        end
    "#;
    // Four vehicles move, eight shots fly and two rebound against 25 targets.
    // Starting inside every box instead must exhaust work during the sweep.
    let convoy = r#"
        local t = {}
        local box = {"box",{1,1,1},{0,0,0,1}}
        for i=1,21 do t[i] = {"box",26-i,1,{3,0,-1},{5,2,1}} end
        for i=22,25 do t[i] = {"box",26-i,1,{4,1,0},box[2],box[3]} end
        local q = {"sweep",3,{0,1,0},box,{4,0,0},t,1,{},1}
        local group = {q,q,q,q}
        local hits,why = ax.query(group)
        assert(hits,why)
        for i=1,4 do
            local h = hits[i][1]
            assert(h[2] == 1 and h[1] == 0.5 and h[3][1] == 1)
        end
        local r = {"ray",3,{0,1,0},{1,0,0},4,t,1,{1},1,"normal"}
        local shots = ax.query({r,r,r,r,r,r,r,r})
        assert(shots[8][1][2] == 2 and shots[8][1][3][1] == -1)
        r[3],r[4],r[8] = {3,1,0},{-1,0,0},{2}
        assert(ax.query({r,r})[2][1][1] == 0)
    "#;
    // Tapered crossing. At x=-3 the shot starts outside the solid but
    // inside its bounding box. Rays and falling bodies share the crown.
    let crossing = r#"
        local foot = {{-5,0.003,-2.2},{5,0.003,-2.2},{5,0.003,2.2},{-5,0.003,2.2}}
        local points = {foot[1],foot[2],foot[3],foot[4],
            {-1.25,1.5,-1.364},{1.25,1.5,-1.364},{1.25,1.5,1.364},{-1.25,1.5,1.364}}
        local dock = {"hull",6,1,{0,0,-12.5},points}
        local t = {dock}
        local function shot(z) return {"ray",3,{-3,1.17,z},{1,0,0},8,t,1,{},1,"normal"} end
        local cast = shot(-12.5)
        local pair = ax.query({cast,shot(-10.6)})
        local h = pair[1][1]
        assert(h[2]==6 and math.round(h[1]*1000)==923 and h[3][2]>0.92 and not pair[2][1])
        local drop = {"sweep",3,{0,3,-12.5},{"box",{1.07,0.825,1.42},{0,0,0,1}},{0,-3,0},t,1,{},1}
        assert(math.round(ax.query(drop)[1][1]*10000)==2250)
        -- A quarter turn puts the end of the dock outside its unrotated bounds.
        dock[6],drop[3][3] = {0,1,0,1},-16.5
        assert(ax.query(drop)[1][2] == 6)
        dock[6] = nil
        assert(not ax.query(drop)[1])
        drop[3][3] = -12.5
        drop[4] = 0.5
        assert(math.round(ax.query(drop)[1][1]*3000)==1000)
        drop[1],drop[5] = "contact",{0,0,0}
        local hit,why = ax.query(drop)
        assert(not hit and why=="unsupported")
        -- The wall alone is selected for contact, the dock remains in the world.
        t[2] = {"box",7,2,{0.25,2,-13},{1,4,-12}}
        drop[7] = 2
        local wall = assert(ax.query(drop))[1]
        assert(wall[2]==7 and wall[1]==0.25 and wall[3][1]==1)
        drop[7],drop[8] = 3,{6}
        assert(ax.query(drop)[1][1]==wall[1])
        t[2][2] = 6
        local dup,reason = ax.query(drop)
        assert(not dup and reason=="invalid")
        t[2][2] = 7
        dock[5],cast[7] = foot,0
        local bad,err = ax.query(cast)
        assert(not bad and err=="invalid")
        bad,err = ax.query(drop)
        assert(not bad and err=="invalid")
    "#;
    // Both ray forms used to return 4.346 m from 16 cm beyond the deck.
    let deck = r#"
        local p = {}
        for _,x in ipairs({{-18,-18.5},{18,-18.5},{29.5,-10},{29.5,-6},
                            {23,-1.75},{-23,-1.75},{-29.5,-6},{-29.5,-10}}) do
            for _,y in ipairs({0,-.5}) do table.insert(p,{x[1],y,x[2]}) end
        end
        local t = {{"hull",71,2,{0,0,0},p}}
        local function check(z, expected)
            local origin, down = {0,4,z},{0,-1,0}
            local shot = {"ray",3,origin,down,5,t,2,{},1}
            local named = {origin=origin,direction=down,distance=5,
                           mask=2,exclude={},limit=1,normal=true}
            local h = assert(ax.query_group({dimension=3,targets=t,rays={named}}))[1]
            local hits = assert(ax.query({shot}))[1]
            assert((h and h.distance or nil) == expected)
            assert((hits[1] and hits[1][1]) == expected)
        end
        check(-18.66, nil)
        check(-18.34, 4)
    "#;
    let tangency = r#"
        local points = {}
        for x=-1,1,2 do for y=-1,1,2 do for z=-1,1,2 do
            table.insert(points,{x,y,z})
        end end end
        local t = {{"hull",7,1,{0,0,0},points}}
        local shot = {"ray",3,{0,2,0},{0,-1,0},1,t,1,{},1,"normal"}
        local h = assert(ax.query(shot))[1]
        assert(h and h[1]==1 and h[2]==7 and h[3][2]==1)
        shot[5]=1-1/16777216
        assert(not ax.query(shot)[1])
        local pos = {0,0,0}
        local q = {"overlap",3,pos,1,{0,0,0},t,1,{},1}
        for _,shape in ipairs({1,{"capsule",{0.25,0,0},0.75},{"box",{1,1,1},{0,0,0,1}}}) do
            q[4]=shape
            pos[1]=2
            assert(ax.query(q)[1][2]==7)
            pos[1]=2+1/4194304
            assert(not ax.query(q)[1])
        end
        local cast = {"sweep",3,{3,0,0},{"capsule",{0.25,0,0},0.75},{-2,0,0},t,1,{},1}
        local step = assert(ax.query(cast))[1]
        assert(step[2]==7 and math.abs(step[1]-0.5)<0.0001 and step[3][1]<-0.999)
        cast[3],cast[5]={1.5,0,0},{2,0,0}
        local initial = assert(ax.query(cast))[1]
        assert(initial[1]==0 and initial[3]==nil)
        -- A quarter turn puts the long dimension on world Z.
        for _,v in ipairs(points) do v[1]*=4 end
        t[1][6]={0,1,0,1}
        shot[3],shot[5]={0,2,3},2
        assert(ax.query(shot)[1][2]==7)
        pos[1],pos[3]=0,3
        assert(ax.query(q)[1][2]==7)
        t[1][6]=nil
        assert(not ax.query(shot)[1] and not ax.query(q)[1])
    "#;
    let named = r#"
        for dim = 2, 3 do
            local function v(x,y,z) return if dim == 2 then {x,y} else {x,y,z} end
            local o, d = v(0,0,0), v(1,0,0)
            local box = {"box",v(.5,.5,.5),if dim == 2 then 0 else {0,0,0,1}}
            local t = {{"box",7,1,v(2,-1,-1),v(4,1,1)}, {"box",9,1,v(2,-1,-1),v(4,1,1)}}
            local rows, compact = {}, {}
            for i = 16, 1, -1 do
                local mask = if i % 4 == 0 then 2 else 1
                local skip = if i % 3 == 0 then {7,7} else {}
                local normal = i % 5 ~= 0
                if i % 2 == 1 then
                    rows[i] = {origin=o,direction=d,distance=2,mask=mask,exclude=skip,limit=1,normal=normal}
                    compact[i] = {"ray",dim,o,d,2,t,mask,skip,1,if normal then "normal" else nil}
                else
                    local start = if i == 6 then v(3,0,0) else o
                    local motion = v(4,0,0)
                    local body = if i==2 then {"capsule",v(0,0.5,0),0.5} else box
                    rows[i] = {origin=start,body=body,motion=motion,mask=mask,exclude=skip,limit=1}
                    compact[i] = {"sweep",dim,start,body,motion,t,mask,skip,1}
                end
            end
            local g = {dimension=dim,targets=t,rows=rows}
            local hits = assert(ax.query_group(g))
            local ref = assert(ax.query(compact))
            local function same(v,w)
                if w == nil then return v == nil end
                if #v ~= dim then return false end
                for k = 1, dim do if v[k] ~= w[k] then return false end end
                return true
            end
            assert(#hits == 16)
            for i = 1, 16 do
                local h,r = hits[i],ref[i][1]
                if r == nil then
                    assert(h == false)
                else
                    assert(h.id == r[2] and h[1] == nil and same(h.normal,r[3]))
                    assert(same(h.source_point,r[4]) and same(h.target_point,r[5]))
                    if i % 2 == 1 then
                        assert(h.distance == r[1] and h.fraction == nil)
                    else
                        assert(h.fraction == r[1] and h.distance == nil)
                    end
                end
            end
            hits[1].normal[1] = 123
            assert(hits[3].normal[1] == -1 and ax.query_group(g)[1].normal[1] == -1)
            local function reject(key, slot, bad, reason)
                local r,q = rows[2],compact[2]
                local old = r[key]
                r[key],q[slot] = bad,bad
                local hits,why,detail = ax.query_group(g)
                local ref,status = ax.query(compact)
                assert(not hits and not ref and why == reason and status == why)
                assert(detail == "row 2." .. key .. " (" .. why .. ")")
                r[key],q[slot] = old,old
            end
            reject("origin",3,false,"invalid")
            reject("body",4,1,"unsupported")
            reject("body",4,{"capsule",o,1},"invalid")
            reject("motion",5,{},"invalid")
            reject("mask",7,-1,"invalid")
            reject("exclude",8,{0},"invalid")
            reject("limit",9,2,"unsupported")
        end
    "#;
    let grouped_rays = r#"
        local t = {{"box",1,1,{1,0},{2,1}},{"box",2,2,{3,0},{4,1},0}}
        local rays = {}
        for i=1,16 do rays[i] = {"ray",2,{0,0},{1,0},5,t,1,{},1,"normal"} end
        rays[16][7],rays[16][10] = 2,nil
        local hits,why = ax.query(rays)
        assert(hits,why)
        assert(hits[1][1][3][1] == -1 and hits[16][1][2] == 2 and hits[16][1][3] == nil)
        hits[1][1][2] = 0
        assert(hits[2][1][2] == 1 and hits[17] == nil)
        local second = assert(ax.query(rays))
        assert(ax.query(rays)[16][1][2] == 2)
        assert(ax.query({rays[1], rays[2]})[2][1][2] == 1)
        assert(hits[1][1][2] == 0 and second[1][1][2] == 1)
    "#;
    // Keep earlier misses alive as the next volley hits.
    let rebounds = r#"
        local t = {{"box",1,1,{1,0},{2,1}}}
        local r = {"ray",2,{0,0},{-1,0},5,t,1,{},1,"normal"}
        local rays = {}
        for i=1,16 do rays[i] = r end
        local a,b = ax.query(rays),ax.query(rays)
        assert(ax.query(rays)[16][1] == nil and ax.query(rays)[16][1] == nil)
        r[4] = {1,0}
        assert(a[1][1] == nil and b[1][1] == nil and a[1] ~= b[1])
        local hits,why = ax.query(rays)
        assert(why == nil and hits[16][1][3][1] == -1)
        assert(ax.query({r,r})[2][1][3][1] == -1)
    "#;
    let hulls = r#"
        local foot = {{0,0,0},{1,0,0},{0,1,0},{0,0,1}}
        local points = {}
        for i=1,600 do points[i] = foot[i] or foot[1] end
        local t = {{"hull",1,1,{0,0,0},points},{"hull",2,1,{0,0,0},points}}
        local batch = {}
    "#;
    // Keep the ray and box reservations independently observable.
    let hull_room = hulls.to_owned()
        + r#"
        local r = {"ray",3,{-1,0.25,0.25},{1,0,0},2,t,0,{},1}
        for i=1,16 do batch[i] = r end
        local hits,why = ax.query(batch)
        assert(why == nil and hits[16][1] == nil)
        t[2],r[7],r[10] = nil,1,"normal"
        t[1][5] = foot
        assert(ax.query({r})[1][1][2] == 1)
    "#;
    let hull_sweeps = hulls.to_owned()
        + r#"
        -- Both hulls are selected. The batch can afford one bounds pass
        -- per hull, but not a new point scan for each box.
        local q = {"sweep",3,{-1,0,2},{"box",{0.5,0.5,0.5},{0,0,0,1}},{2,0,0},t,1,{},1}
        for i=1,16 do batch[i] = q end
        assert(not ax.query(batch)[16][1])
    "#;
    // Rays and box sweeps in the same group share one world bound per hull.
    let mixed = hulls.to_owned()
        + r#"
        local ray = {"ray",3,{-1,0,2},{1,0,0},2,t,1,{},1}
        local box = {"sweep",3,{-1,0,2},{"box",{.5,.5,.5},{0,0,0,1}},{2,0,0},t,1,{},1}
        for i=1,16 do batch[i] = if i%2==0 then box else ray end
        local hits = assert(ax.query(batch))
        assert(not hits[1][1] and not hits[16][1])
    "#;
    let ball_batch = r#"
        local t = {}
        for i=1,16 do t[i] = {"ball",i,1,{1,0},1} end
        assert(ax.query({"contact",2,{0,0},1,{0,0},t,0,{},0})[1] == nil)
    "#;
    // A row of two-sided wall panels. Only the first lies on this path.
    // The last panel still needs to fit, even when the nearest hit is known.
    let panels = r#"
        local vertices,faces = {},{}
        for i=1,96 do
            local y,k = (i-1)*8, 3*i
            vertices[k-2],vertices[k-1],vertices[k] = {3,y-2,-2},{3,y+2,-2},{3,y,2}
            faces[i] = {1000-i,k-2,k-1,k}
        end
        local wall = {"mesh",9,1,vertices,faces}
        local h = ax.query({"sweep",3,{0,0,0},{"capsule",{0,0.5,0},0.5},{4,0,0},{wall},1,{},1})
        assert(h[1].part==999 and h[1][2]==9)
    "#;
    let salvo_at = available - 1_761;
    let before_balls = available - (340 - 1); // One short for the masked batch.
    for (name, body, exit) in [
        ("control", "for i=1,4000 do end", 0),
        ("wrong-type", "for i=1,200 do ax.query(false) end", 4),
        ("ball-control", ball_batch, 0),
        ("driving", driving, 0),
        (
            "twelve-drivers",
            &driving.replace("driver=1,4", "driver=1,12"),
            0,
        ),
        ("convoy", convoy, 0),
        ("panels", panels, 0),
        ("panels-over", &panels.replace("i=1,96", "i=1,640"), 4),
        (
            "initial-contacts",
            &convoy
                .replace("{0,1,0}", "{3,1,0}")
                .replace("{q,q,q,q}", "{q,q,q,q,q,q,q,q,q,q,q,q}"),
            4,
        ),
        ("crossing", crossing, 0),
        ("deck", deck, 0),
        ("tangency", tangency, 0),
        ("grouped-rays", grouped_rays, 0),
        ("named", named, 0),
        ("rebounds", rebounds, 0),
        ("hull-room", &hull_room, 0),
        ("hull-sweeps", &hull_sweeps, 0),
        ("hull-mixed", &mixed, 0),
        ("hull-over", &hull_room.replace("i=1,600", "i=1,2000"), 4),
        (
            "driving-over",
            &driving.replace("driver=1,4", "driver=1,20"),
            4,
        ),
        ("salvos-retry", &format!("{salvos} {retry}"), 0),
        (
            "salvos-at",
            &format!("for i=1,{salvo_at} do end; {salvos}"),
            0,
        ),
        (
            "salvos-over",
            &format!("for i=1,{} do end; {salvos}", salvo_at + 1),
            4,
        ),
        (
            // The 16 masked balls must pay for validation and filtering.
            "ball-work",
            &format!("for i=1,{before_balls} do end; {ball_batch}"),
            4,
        ),
        (
            "ball-empty",
            &format!(
                "for i=1,{before_balls} do end; {}",
                ball_batch.replace(",t,", ",{},")
            ),
            0,
        ),
        ("full", full, 0),
        ("below", &format!("for i=1,{} do end; {full}", at - 1), 0),
        ("at", &format!("for i=1,{at} do end; {full}"), 0),
        ("one-over", &format!("for i=1,{} do end; {full}", at + 1), 4),
        ("fewer", &format!("for i=1,{smaller} do end; {fewer}"), 0),
        (
            "fewer-over",
            &format!("for i=1,{} do end; {fewer}", smaller + 1),
            4,
        ),
        ("fresh", full, 0),
    ] {
        c.export(
            CART,
            &format!(
                "return {{init=function() end,draw=function() end,update=function() {body} end}}"
            ),
        );
        let r = c.run(name, "2", "--neutral", exit);
        let scratch = &r["limits"]["query_scratch"];
        assert_eq!(scratch["budget"], 1 << 20);
        match name {
            "salvos-at" => assert_eq!(scratch["peak"], 2 * 64 * 4 + 192),
            "grouped-rays" | "rebounds" => assert_eq!(scratch["peak"], 3_328),
            "panels" => assert_eq!(scratch["peak"], 704 + 864 + 96 * (3 * 12 + 4)),
            "hull-room" => assert_eq!(scratch["peak"], 3_328 + 600 * 12),
            "hull-sweeps" | "hull-mixed" => assert_eq!(scratch["peak"], 3_328 + 864 + 600 * 12),
            _ => {}
        }
        if exit == 4 {
            assert_eq!(r["reason"], "work_budget");
            assert_eq!(r["failed_tick"], 0);
            assert_eq!(r["forward"], 0);
            if name == "initial-contacts" {
                assert!(
                    r["detail"]
                        .as_str()
                        .unwrap()
                        .starts_with("ax.query (requests 12, targets 25) needs at least ")
                );
            }
        }
    }
}

#[test]
fn ray_pair_work() {
    // Each of the 32 hulls is decoded and filtered, even when masked.
    // Each selected hull builds bounds once for all 16 requests.
    let body = r#"
        local p = {{-1,-1,-1},{-1,-1,1},{-1,1,-1},{-1,1,1},
                   {1,-1,-1},{1,-1,1},{1,1,-1},{1,1,1}}
        local t, rays = {}, {}
        for i=1,32 do t[i] = {"hull",i,1,{0,0,4*i},p} end
        local r = {"ray",3,{-2,0,0},{1,0,0},4,t,1,{},1}
        for i=1,16 do rays[i]=r end
        local hits = assert(ax.query(rays))
        assert(hits[16][1]==nil)
    "#;
    let c = Case::new("ray-pair-work");
    let work = |name: &str, body: &str, points| {
        c.export(
            CART,
            &format!(
                "return {{init=function() end,draw=function() end,update=function() {body} end}}"
            ),
        );
        let r = c.run(name, "2", "--neutral", 0);
        assert_eq!(r["limits"]["query_scratch"]["peak"], 3_328 + points * 12);
        r["limits"]["peak_update_work"].as_u64().unwrap()
    };
    let balls = body.replace(r#""hull",i,1,{0,0,4*i},p"#, r#""ball",i,1,{0,0,4*i},1"#);
    let capsules = body.replace(
        r#""hull",i,1,{0,0,4*i},p"#,
        r#""capsule",i,1,{0,0,4*i},{0,1,0},1"#,
    );
    for (shape, rows, points, cast) in [
        ("hull", body, 8, 2),
        ("ball", balls.as_str(), 0, 2),
        ("capsule", capsules.as_str(), 0, 4),
    ] {
        let masked = work(
            &format!("{shape}-masked"),
            &rows.replace("4,t,1,", "4,t,0,"),
            points,
        );
        let sparse = work(&format!("{shape}-miss"), rows, points);
        let near = rows.replace("4*i", "4*i-4").replace("==nil", "[2]==1");
        let hit = work(&format!("{shape}-hit"), &near, points);
        if points != 0 {
            // Build each bound once, then test only one hull in every row.
            assert_eq!(sparse - masked, 32 * 8);
            assert_eq!(hit - sparse, 16 * (cast + 2 * 8 + 1));
        } else {
            // Test every selected primitive. Each actual hit adds one unit.
            assert_eq!(sparse - masked, 16 * 32 * cast);
            assert_eq!(hit - sparse, 16);
        }
    }
}

#[test]
fn moved_rom_and_deep_correction() {
    ax_compile_worker();
    replay("box-ray-v2", SOURCE, Lane::Ray, &[]);
    let round = include_str!("../fixtures/round_rays.luau");
    replay("ball-ray-v1", round, Lane::Ray, &[]);
    let lane = include_str!("../../examples/queries/balls.luau");
    replay("ball-v1", lane, Lane::Sweep, &[]);
    replay("box-sweep-v1", lane, Lane::Sweep, &["crates"]);
    replay("box-group-v1", lane, Lane::Sweep, &["crates", "group"]);
    replay("capsule-ray-v1", round, Lane::Ray, &["capsules"]);
    replay("capsule-sweep-v1", lane, Lane::Sweep, &["capsules"]);
    replay(
        "capsule-group-v1",
        lane,
        Lane::Sweep,
        &["capsules", "group"],
    );
    let reach = include_str!("../../examples/queries/reach.luau");
    replay("hull-reach-v1", reach, Lane::Reach, &[]);
    let gate = include_str!("../../examples/queries/gate.luau");
    replay("gate-v1", gate, Lane::Gate, &[]);
}

fn replay(profile: &str, source: &str, lane: Lane, params: &[&str]) {
    println!("query profile {profile}");
    let mut c = Case::with_project(profile, CART, source);
    let mut session: Value = serde_json::from_str(SESSION).unwrap();
    if !params.is_empty() {
        for &param in params {
            session["params"][param] = json!(1);
        }
        c.put("session.json", session.to_string());
    }
    let difference = |rows: &[[i32; 5]], moved| difference(rows, moved, lane);
    let mut samples = [[Sample::default(); 2]; 14];
    samples[1][0].buttons.held = 1;
    samples[1][0].buttons.pressed = 1;
    samples[2][0].buttons.released = 1;
    c.put(
        "press.bin",
        samples
            .iter()
            .flatten()
            .flat_map(|s| s.to_le_bytes())
            .collect::<Vec<_>>(),
    );
    let args = "--input-schema move.json --inputs press.bin";
    let cpu = c.run("cpu", "14", args, 0);
    assert_eq!(
        cpu["identity"]["inputs_sha256"],
        hash(c.cwd.join("press.bin"))
    );
    assert_eq!(cpu["identity"]["player_sha256"], hash(CONSOLE));
    println!("Console SHA-256: {}", cpu["identity"]["player_sha256"]);
    assert!(cpu["identity"].get("mesh").is_none());
    let mut want = score(48, if lane == Lane::Ray { 11 } else { 10 });
    want["tick"] = json!(13);
    assert_eq!(cpu["result"], want);
    // Keep the author's working copy outside the Console's directory.
    fs::write(c.root.join("ax.toml"), CART).unwrap();
    let project = Project::open(&c.root, document::LIMITS).unwrap();
    let (editor, lease) = project.grant(Access::Edit).unwrap();
    run(
        &editor,
        r#"
        name = 'ax.toml'
        function edit(note)
            local d = assert(project.read(name))
            assert(project.edit(name, d.revision, d.source .. '\n# ' .. note))
            return assert(project.read(name))
        end
        function check(expected)
            local d = assert(project.read(name))
            assert(d.dirty and d.source == expected.source and d.revision == expected.revision)
            assert(not ax and not random_u16 and not editor_clock)
            local ok, err = project.save(name, d.revision)
            assert(not ok and err.code == 'denied')
        end
        first = edit('before launch')
    "#,
    );
    c.command = "draw";
    let straight = c.run("straight", "14", args, 0);
    run(&editor, "check(first)");
    assert_eq!(straight["result"], want);
    let rows: Vec<[i32; 5]> =
        serde_json::from_value(straight["views"][0]["rects"].clone()).unwrap();
    assert_eq!(rows.len(), 28);
    assert_eq!(difference(&rows, true), None, "straight {rows:?}");
    let mut wrong = rows.clone();
    wrong[2].swap(1, 3);
    assert_eq!(difference(&wrong, true), Some((1, "nearest")));

    let ctx = Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 2,
        params: serde_json::from_value(session["params"].clone()).unwrap(),
    };
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(
        fs::File::open(c.cwd.join("game.axrom")).unwrap(),
        Some(&ctx),
    )
    .unwrap();
    let rom = slot.installed().unwrap();
    let schema = rom.actions().unwrap().unwrap();
    let mut a = Game::from_rom(rom, &ctx, Delivery::Live).unwrap();
    let mut b = Game::from_rom(rom, &ctx, Delivery::OfflineReplay).unwrap();
    let bus = Rc::<RefCell<link::Link>>::default();
    let peer = |id, roster: [_; 2]| {
        InputSession::<Checkpoint>::new(&roster, 18, schema.clone(), link::Port(id, bus.clone()))
            .unwrap()
    };
    let mut receiver = peer(0, [Remote(1), Local]);
    let mut sender = peer(1, [Local, Remote(0)]);
    let end = Instant::now() + Duration::from_secs(5);
    while (receiver.poll().unwrap(), sender.poll().unwrap())
        != (SessionState::Running, SessionState::Running)
    {
        assert!(Instant::now() < end);
    }
    let mut publications = vec![];
    let mut prediction = vec![];
    let mut correction = Duration::ZERO;
    for (tick, pair) in samples.iter().enumerate() {
        bus.borrow_mut().hold_a = (1..=12).contains(&tick);
        for (game, history, input) in [
            (&mut b, &mut sender, pair[0]),
            (&mut a, &mut receiver, pair[1]),
        ] {
            let started = Instant::now();
            assert_eq!(
                game.dispatch(
                    Duration::from_secs(1),
                    1,
                    |f| history.step(f, &schema, &[input]),
                    |r| publications.push(r.clone())
                )
                .unwrap(),
                1
            );
            if tick == 13 && game.work().restores > 0 {
                correction = started.elapsed();
            }
        }
        // Draw the on-time peer every tick, the late peer only around correction.
        assert_eq!(b.draw(&[None]).unwrap()[0].rects, rows[..2 * (tick + 1)]);
        if tick == 12 {
            assert_eq!(a.last_confirmed(), Some(0));
            assert!(publications.is_empty());
            prediction = a.draw(&[None]).unwrap().remove(0).rects;
            assert_eq!(prediction.len(), 26);
            assert_eq!(difference(&prediction, false), None);
            assert_eq!(difference(&prediction, true), Some((1, "nearest")));
            run(
                &editor,
                "pending = edit('after prediction'); assert(pending.revision ~= first.revision and pending.source ~= first.source)",
            );
        }
    }
    let work = a.work();
    assert_eq!(
        (work.restores, work.max_depth, work.resimulated),
        (1, 12, 12)
    );
    assert_eq!(a.last_confirmed(), Some(13));
    assert_eq!(publications.len(), 1);
    assert_eq!(
        serde_json::to_value(&publications[0]).unwrap(),
        cpu["result"]
    );
    assert_eq!(
        serde_json::to_value(a.confirmed_result().unwrap()).unwrap(),
        want
    );
    let corrected = a.draw(&[None]).unwrap().remove(0).rects;
    assert_eq!(
        difference(&corrected, true),
        None,
        "corrected {corrected:?}"
    );
    assert_eq!(corrected, rows);
    run(&editor, "check(pending)");
    drop((a, b, receiver, sender));
    slot.unload();
    run(
        &editor,
        r#"
        check(pending)
        assert(project.undo(name, pending.revision))
        assert(project.read(name).source == first.source)
    "#,
    );
    drop(lease);
    run(
        &editor,
        "local d,e = project.read(name); assert(not d and e.code == 'expired')",
    );
    assert_eq!(fs::read_to_string(c.root.join("ax.toml")).unwrap(), CART);
    println!("12 repeated updates + forward (including GGRS): {correction:?}");
    println!(
        "AX-QUERIES {}",
        json!({
            "profile":profile, "rom":cpu["identity"]["rom_sha256"],
            "input":cpu["identity"]["inputs_sha256"], "seed":2,
            "straight":rows, "prediction":prediction, "corrected":corrected,
            "result":publications[0], "work":work
        })
    );
}
