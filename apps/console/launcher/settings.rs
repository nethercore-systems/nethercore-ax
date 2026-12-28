//! System receives only declared choices and the resolved match, never ROM bytes.
use super::{Context, Launcher, Result, Rom};
use ax_core::cartridge::{MAX_PARAMS, valid_id};
use mlua::{Lua, Table};

pub(super) struct Preset {
    pub index: usize,
    // [players, first layout index] for each supported group size, smallest first.
    counts: Vec<[usize; 2]>,
    multiplayer: Option<(usize, usize)>,
    pub local_limit: usize,
    pub return_to: Option<usize>,
    modes: Vec<String>,
    starts: Vec<usize>,
    current: usize,
    layouts: Vec<String>,
}

fn sizes(sizes: &[u8]) -> String {
    sizes
        .iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join("v")
}

impl Preset {
    // Keep the list of modes and just the active mode's layouts. Do not build
    // a Context or a Luau table for every possible match in a large cartridge.
    pub fn read(
        rom: &Rom<'_>,
        index: Option<usize>,
        seed: u16,
        devices: usize,
    ) -> Result<(Self, Context)> {
        let mut choices = Self {
            index: 0,
            counts: vec![],
            multiplayer: None,
            local_limit: devices,
            return_to: None,
            modes: vec![],
            starts: vec![],
            current: 0,
            layouts: vec![],
        };
        let mut count = 0;
        let mut chosen = None;
        // Prefer a playable local default. A network-only mode still
        // participates in the friends picker, even at the same count.
        let mut best = (true, usize::MAX);
        rom.visit_modes_with_limits(|mode, cap| {
            let limit = cap.min(devices);
            choices.starts.push(count);
            choices.modes.push(mode.id.to_owned());
            for layout in mode.layouts {
                let n = usize::from(layout.players);
                if n > 1 && choices.multiplayer.is_none_or(|(players, _)| n < players) {
                    choices.multiplayer = Some((n, count));
                }
                if n <= limit
                    && let Err(pos) = choices.counts.binary_search_by_key(&n, |pair| pair[0])
                {
                    choices.counts.insert(pos, [n, count]);
                }
                if index == Some(count) || (index.is_none() && (n > limit, n) < best) || count == 0
                {
                    choices.index = count;
                    choices.current = choices.modes.len() - 1;
                    choices.local_limit = limit;
                    best = (n > limit, n);
                    chosen = Some(Context::for_layout(mode.id, *layout, seed));
                }
                count += 1;
            }
            if choices.current + 1 == choices.modes.len() {
                choices.layouts = mode
                    .layouts
                    .iter()
                    .map(|layout| {
                        let n = layout.players;
                        if n == 1 {
                            if layout.team_sizes.is_empty() {
                                "1 player".to_owned()
                            } else {
                                "1 player    Team 1".to_owned()
                            }
                        } else if layout.team_sizes.is_empty() {
                            format!("{n} players    Free for all")
                        } else {
                            format!("{n} players    {}", sizes(layout.team_sizes))
                        }
                    })
                    .collect();
            }
        })
        .map_err(|_| "Cannot read game modes.")?;
        Ok((
            choices,
            chosen.ok_or("This cartridge does not have that game mode.")?,
        ))
    }

    pub fn multiplayer(&self) -> Option<usize> {
        self.multiplayer.map(|(_, index)| index)
    }

    pub fn show(&self, info: &Table) -> mlua::Result<()> {
        info.set("modes", self.modes.as_slice())?;
        info.set("starts", self.starts.as_slice())?;
        info.set("mode", self.current + 1)?;
        info.set("layouts", self.layouts.as_slice())?;
        info.set("layout", self.index - self.starts[self.current] + 1)?;
        info.set("counts", self.counts.as_slice())?;
        info.set("multiplayer", self.multiplayer().is_some())
    }
}

pub(super) fn view(lua: &Lua, ctx: &Context) -> mlua::Result<Table> {
    let game = lua.create_table()?;
    game.set("name", ctx.mode.as_str())?;
    game.set("seed", ctx.seed)?;
    game.set("players", ctx.teams.len())?;
    if ctx.teams.iter().all(Option::is_some) {
        let mut counts = std::collections::BTreeMap::new();
        for id in ctx.teams.iter().flatten() {
            *counts.entry(id).or_insert(0u8) += 1;
        }
        game.set("teams", sizes(&counts.into_values().collect::<Vec<_>>()))?;
        game.set("sides", ctx.teams.as_slice())?;
    }
    let params = lua.create_table()?;
    for (i, (name, value)) in ctx.params.iter().enumerate() {
        params.raw_set(i + 1, [name.as_str(), &value.to_string()])?;
    }
    game.set("params", params)?;
    Ok(game)
}

impl Launcher<'_> {
    #[cfg(desktop)]
    pub(super) fn paste_setting(
        &mut self,
        kind: &[u8],
        text: &str,
    ) -> Result<(), super::SystemFailure> {
        // Never forward arbitrary clipboard contents or a partial setting to System.
        let valid = match kind {
            b"paste_name" => valid_id(text),
            b"paste_seed" => {
                text.len() <= 5 && !text.starts_with('+') && text.parse::<u16>().is_ok()
            }
            _ => text.len() <= 11 && !text.starts_with('+') && text.parse::<i32>().is_ok(),
        };
        if !valid {
            self.message = "Copy a valid name or number for this field.";
            return Ok(());
        }
        self.message = "";
        self.dispatch("ClearField", [-1.; 2])?;
        for c in text.chars() {
            self.dispatch(&c.to_string(), [-1.; 2])?;
        }
        Ok(())
    }

    pub(super) fn choose(&mut self, index: Option<usize>, seed: u16) -> Result<()> {
        let schema = self.schema()?;
        let rom = self.rom().unwrap();
        let (preset, mut ctx) = Preset::read(rom, index, seed, super::input::local_limit(&schema))?;
        if index.is_some() && self.preset.is_some() {
            ctx.params
                .clone_from(&self.setup.as_ref().unwrap().0.params);
        }
        #[cfg(desktop)]
        if self.setup.is_none()
            && let Some((digest, i, hint)) = &self.invitation.preset
            && *digest == self.digest
            && *i == preset.index
            && hint.mode == ctx.mode
            && hint.version == ctx.version
        {
            // A desktop invitation may permute the declared teams, never add seats.
            let mut teams = hint.teams.clone();
            teams.sort_unstable();
            if teams == ctx.teams {
                ctx = hint.clone();
            }
        }
        self.configure(schema, ctx, Some(preset))
    }

    pub(super) fn edit(&mut self, request: &Table) -> Result<()> {
        let invalid = "Choose a valid match setting.";
        let (ctx, _) = self.setup.as_ref().ok_or(invalid)?;
        let mut ctx = ctx.clone();
        let field = |k| request.get::<String>(k).map_err(|_| invalid);
        match field("edit")?.as_str() {
            "seed" => {
                ctx.seed = field("value")?
                    .parse()
                    .map_err(|_| "Choose a seed from 0 to 65535.")?
            }
            action @ ("set" | "remove") => {
                let name = field("name")?;
                if !valid_id(&name) {
                    return Err("Use a-z, then a-z, 0-9, - or _ (32 max).");
                }
                if action == "remove" {
                    ctx.params.remove(&name);
                    self.schema()?;
                    ctx = self.rom().unwrap().resolve_params(&ctx).into_owned();
                } else {
                    let value = field("value")?
                        .parse()
                        .map_err(|_| "Use an integer from -2147483648 to 2147483647.")?;
                    ctx.params.insert(name, value);
                    if ctx.params.len() > MAX_PARAMS {
                        return Err("A match supports up to 32 game parameters.");
                    }
                }
            }
            "swap" => {
                let seat = |k| {
                    request
                        .get::<usize>(k)
                        .ok()
                        .filter(|&i| (1..=ctx.teams.len()).contains(&i))
                        .map(|i| i - 1)
                        .ok_or(invalid)
                };
                let (a, b) = (seat("first")?, seat("second")?);
                ctx.teams.swap(a, b);
            }
            _ => return Err(invalid),
        }
        let setup = self.setup.as_mut().unwrap();
        self.vm
            .run(|lua| setup.1.set("game", view(lua, &ctx)?))
            .map_err(|_| invalid)?;
        setup.0 = ctx;
        Ok(())
    }
}
