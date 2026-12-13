//! Editable pickup variants: a faceted arena barrier and a waving pennant.
use serde_json::{Value, json};

pub fn fixture(skin: bool) -> (String, Value) {
    let mut positions = vec![];
    let mut uv = vec![];
    let mut normals = vec![];
    let mut tangents = vec![];
    let mut colors = vec![];
    let mut influences = vec![];
    let mut triangles = vec![];
    // Two strips of triangles submitted separately, deliberately beyond a 16-slot cache.
    // Independent panel corners duplicate the adjoining edge until the mirrored seam.
    for i in 0..20 {
        for j in [0, 1, 2, 3] {
            let k = i + usize::from(j == 1 || j == 2);
            let t = k as f32 / 20.;
            let top = j >= 2;
            let edge = if skin {
                0.4 - 0.18 * t
            } else {
                0.28 + 0.05 * (k % 2) as f32
            };
            positions.push([1.8 * t - 0.9, if top { edge } else { -edge }, 0.]);
            let side = if i < 10 { 1. } else { -1. };
            uv.push([
                if i < 10 { 4. * t - 1.25 } else { 3.25 - 4. * t },
                if top { 1. } else { 0. },
            ]);
            normals.push([0.36, 0.48, 0.8]);
            tangents.push([0.8 * side, -0.6 * side, 0., side]);
            colors.push([0.15 + 0.8 * t, if top { 0.72 } else { 0.23 }, 0.35, 1.]);
            influences.push(if k == 0 {
                json!([[0, 1]])
            } else {
                json!([[0, 1. - 0.9 * t], [1, 0.2 * t], [2, 0.3 * t], [3, 0.4 * t]])
            });
        }
        triangles.push([4 * i, 4 * i + 1, 4 * i + 2]);
    }
    for i in 0..20 {
        triangles.push([4 * i, 4 * i + 2, 4 * i + 3]);
    }
    let mut mesh =
        json!({"positions":positions,"triangles":triangles,"packing":{"independent":true}});
    let draw = if skin {
        let mut joints = vec![];
        for dy in [0., 0.21, -0.17, 0.35] {
            let mut joint = json!({"translation":[0,0,0],"rotation":[0,0,0,1],"scale":[1,1,1],
                "inverse_bind":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1],
                "channels":[{"path":"translation","interpolation":"LINEAR","times":[0,2],"values":[[0,0,0],[0,dy,0]]}]});
            if !joints.is_empty() {
                joint["parent"] = json!(0);
            }
            joints.push(joint);
        }
        mesh["skin"] = json!({"clip":"lift","influences":influences,"joints":joints});
        include_str!("../../examples/pickup/pose.luau")
    } else {
        mesh["normals"] = json!(normals);
        mesh["surface"] = json!({"uv":uv,"tangents":tangents,"colors":colors,
            "images":{"size":[2,1],"layers":[[[255,200,100,255],[100,200,255,255]]]}});
        "    draw = function()\n        ax.mesh(0, 0, 0, {vertex_color=true, base_map=1})\n    end,\n}\n"
    };
    let entry = include_str!("../../examples/pickup/main.luau");
    let (game, _) = entry.split_once("    draw = function()").unwrap();
    (game.to_owned() + draw, mesh)
}
