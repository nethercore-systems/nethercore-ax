use super::*;
use crate::Pool;
use ax_core::cartridge::export::build;

fn key(menu: &mut Launcher<'_>, name: &str) -> bool {
    menu.event(name, [-1.; 2], |_| panic!("unexpected file request"))
        .unwrap()
}

pub(super) fn enter(menu: &mut Launcher<'_>, text: &str) {
    for c in text.chars() {
        assert!(!key(menu, &c.to_string()));
    }
    assert!(!key(menu, "Enter"));
}

const START_GAME: &str = "return {init=function() end, update=function() end,
            draw=function() ax.text(1,'Start',10,20,0xffffffff) end}";

#[test]
fn only_local_play_reuses_generated_finishes() -> Result<(), Box<dyn std::error::Error>> {
    crate::ax_compile_worker();
    let scene = tempfile::tempdir()?;
    let root = scene.path();
    fs::create_dir(root.join("crane"))?;
    fs::copy("examples/winch/crane/mesh.glb", root.join("crane/mesh.glb"))?;
    fs::write(root.join("main.luau"), START_GAME)?;
    fs::write(
        root.join("ink.luau"),
        "--@module texture 1\nreturn function(j) buffer.fill(j.layers.base, 0, 255) end",
    )?;
    fs::write(
        root.join("ax.toml"),
        r#"contract = 1
entry = "main.luau"
actions = [["drop", "button"]]
[models]
crane = "crane/mesh.glb"
[scene.records.left]
kind = "region"
mesh = "crane"
materials = { 2 = "ink" }
[scene.records.right]
kind = "region"
mesh = "crane"
materials = { 2 = "snow" }
[generators.ink]
version = 1
[materials.ink]
generator = "ink"
version = 1
width = 1024
height = 1024
layers = { base = "rgba8" }
[materials.snow]
generator = "ink"
version = 1
width = 1024
height = 1024
layers = { base = "rgba8" }
"#,
    )?;
    let measured = ax_core::cartridge::export::qualify(root, usize::MAX)?;
    let path = root.join("test.axrom");
    build(root)?.publish(&path)?;
    let home = tempfile::tempdir()?;
    let local = home.path().join("Nethercore/AX");
    let outputs = local.join("Textures");
    let pools = Budgets::console();
    let mut guest = Launcher::new(&pools)?;
    guest.owner = 1;
    guest.open_profile(Some(home.path().to_owned()), true);
    assert!(guest.texture_profile.is_none());
    drop(guest);
    let select = |standalone| {
        let mut menu = Launcher::new(&pools).unwrap();
        menu.open_profile(Some(home.path().to_owned()), standalone);
        menu.select_startup(path.clone(), standalone).unwrap();
        let rom = menu.rom().unwrap();
        assert_eq!(rom.generation_usage(), Some((1, measured.work)));
        let capture = ax_core::game::Diagnostics::limits_only();
        Game::from_rom_with_diagnostics(
            rom,
            &menu.setup.as_ref().unwrap().0,
            Delivery::Live,
            Some(capture.clone()),
        )
        .unwrap();
        let load = serde_json::to_value(capture.load_usage().unwrap()).unwrap();
        let stages = ["setup_work", "module_work", "init_work"].map(|k| load[k].as_u64().unwrap());
        let total = u64::from(measured.work) + stages.iter().sum::<u64>();
        assert_eq!(load["total_work"], total);
        assert_eq!(
            load["remaining_work"],
            u64::from(Game::STARTUP_WORK) - total
        );
        stages
    };
    select(false); // Workshop sets preview only after selection.
    assert!(!outputs.exists());
    let cold = select(true);
    let entry = fs::read_dir(&outputs)?.next().unwrap()?.path();
    let valid = fs::read(&entry)?;
    let lock = fs::File::open(local.join("Library/textures.key"))?;
    lock.try_lock()?;
    fs::write(&entry, b"short")?;
    select(true);
    assert_eq!(fs::read(&entry)?, b"short");
    drop(lock);
    select(true);
    assert_eq!(fs::read(&entry)?, valid);
    assert_eq!(select(true), cold);
    for pool in [Pool::Resident, Pool::Temporary, Pool::PlannedGraphics] {
        assert_eq!(pools.usage(pool).live, 0);
    }
    Ok(())
}

#[test]
fn local_history_requires_a_presented_frame() {
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let budget = Budgets::new(32 << 20);
    let open = || {
        let mut menu = Launcher::new(&budget).unwrap();
        menu.open_profile(Some(root.to_owned()), true);
        menu
    };
    fs::write(
        root.join("ax.toml"),
        "title='Local Arcade'\nentry='main.luau'\n",
    )
    .unwrap();
    let export = |name: &str, source: String| {
        let file = root.join(name);
        fs::write(root.join("main.luau"), source).unwrap();
        build(root).unwrap().publish(&file).unwrap();
        file
    };
    let first = export("first.axrom", START_GAME.replace("Start", "First"));
    let second = export("second.axrom", START_GAME.replace("Start", "Second"));
    let fault = export(
        "fault.axrom",
        START_GAME.replace("ax.text", "error('draw fault') ax.text"),
    );
    let mut menu = open();
    for file in [&first, &second, &fault] {
        menu.click("open", Some(file));
        assert!(menu.shows("Local Arcade") && key(&mut menu, "Enter"));
        let result = menu.play(|_, mut game, _, presented| {
            game.draw(&[Some(1)]).map_err(crate::Failure::from)?;
            *presented = true;
            Ok(false)
        });
        assert_eq!(result.is_err(), file == &fault);
        menu.finish_play(result);
        key(&mut menu, "reset");
    }
    assert!(menu.shows("draw"));
    assert!(!root.join("Nethercore/AX/Textures").exists());
    assert!(!root.join("Nethercore/AX/Library/textures.key").exists());
    key(&mut menu, "Escape");
    assert_eq!(menu.recent.len(), 2);
    assert_eq!(open().recent.len(), 2);
    for (id, path) in [("1", &second), ("2", &first)] {
        let label = menu.button(id).unwrap().get::<String>(5).unwrap();
        menu.click(id, None);
        assert_eq!(&menu.selected.as_ref().unwrap().path, path);
        assert_eq!(
            label,
            format!(
                "Local Arcade   Build {}",
                crate::files::hex(&menu.digest[..6])
            )
        );
        menu.back("");
        key(&mut menu, "reset");
    }

    // A later failure cannot erase play. A reset before the next frame
    // must not count as a second presentation.
    menu.select(first.clone()).unwrap();
    let played = menu.digest;
    let mut reset = false;
    let result = menu.play(|_, _, _, presented| {
        assert!(!*presented);
        if reset {
            return Err("Reset failed.".into());
        }
        reset = true;
        *presented = true;
        Ok(true)
    });
    assert!(reset && result.is_err());
    assert_eq!(menu.recent[0].digest, played);
    menu.finish_play(result);

    // Closing a re-export before its first frame, or replacing it during play, must not
    // evict the previous good record at that path.
    fs::copy(&fault, &first).unwrap();
    menu.select(first.clone()).unwrap();
    let result = menu.play(|_, _, _, _| Ok(false));
    menu.finish_play(result);
    let old = || {
        open()
            .recent
            .iter()
            .any(|g| g.path == first && g.digest == played)
    };
    assert!(old());
    fs::copy(&second, &first).unwrap();
    menu.select(first.clone()).unwrap();
    menu.play(|_, _, _, presented| {
        *presented = true;
        fs::copy(&fault, &first).unwrap();
        Ok(false)
    })
    .unwrap();
    assert!(old());
    assert!(open().recent.iter().any(|g| g.path == second));
}

#[test]
fn a_presented_preview_repairs_a_download_even_after_a_later_fault() {
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let budget = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budget).unwrap();
    menu.open_library(root);
    let preview = root.join("preview.axrom");
    let game = build(Path::new("examples/pickup")).unwrap();
    game.publish(&preview).unwrap();
    menu.select_startup(preview, false).unwrap();
    let saved = menu
        .library
        .as_ref()
        .unwrap()
        .save(menu.digest, "Pickup".into(), game.bytes())
        .unwrap();
    fs::write(&saved.path, b"damaged").unwrap();
    menu.play(|_, _, _, _| Ok(false)).unwrap();
    assert_eq!(fs::read(&saved.path).unwrap(), b"damaged");
    let result = menu.play(|_, _, _, presented| {
        *presented = true;
        Err("Display lost.".into())
    });
    menu.finish_play(result);
    assert_eq!(fs::read(&saved.path).unwrap(), game.bytes());
    menu.open_library(root);
    assert_eq!(menu.recent.len(), 1);
    assert!(menu.recent[0].downloaded && menu.recent[0].path == saved.path);
}

#[test]
fn a_three_callback_game_opens_as_solo_with_no_match_files() {
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path();
    let manifest = project.join("ax.toml");
    fs::write(&manifest, "entry='main.luau'\n").unwrap();
    fs::write(project.join("main.luau"), START_GAME).unwrap();
    let solo = build(project).unwrap();
    fs::write(
        &manifest,
        "contract=1\nentry='main.luau'\nactions=[]\n[modes]\nsolo=[[1]]\n",
    )
    .unwrap();
    assert_eq!(solo.bytes(), build(project).unwrap().bytes());
    let rom = project.join("solo.axrom");
    solo.publish(&rom).unwrap();
    let budget = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budget).unwrap();
    menu.select(rom).unwrap();
    assert!(menu.button("friends").is_none());
    assert!(menu.button("counts").is_none());
    assert!(!menu.shows("Seed") && !menu.shows("Match settings"));
    assert_eq!(menu.slots(), 1);
    assert!(key(&mut menu, "Enter"));
    let (mut game, schema) = menu.start().unwrap();
    assert!(schema.declarations().is_empty());
    assert_eq!(game.draw(&[Some(1)]).unwrap().len(), 1);
}

#[test]
fn local_play_offers_only_the_player_counts_in_the_cartridge() {
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path();
    fs::write(
        project.join("ax.toml"),
        "contract=1\nentry='main.luau'\nactions=[]\n[modes]\narena=[[2,1,1],[2],[4],[5],[7],[8],[9],[10],[16]]\npractice=[[1]]\n",
    )
    .unwrap();
    fs::write(project.join("main.luau"), START_GAME).unwrap();
    let rom = project.join("race.axrom");
    build(project).unwrap().publish(&rom).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    menu.select(rom).unwrap();
    let original = menu.setup.as_ref().unwrap().0.clone();
    assert_eq!(original.mode, "practice");
    assert!(!menu.shows("Seed") && !menu.shows("Network seats"));
    menu.click("counts", None);
    assert!(menu.shows("2 players") && !menu.shows("3 players"));
    assert!(menu.shows("5 players") && !menu.shows("7 players"));
    assert!(!key(&mut menu, "Escape"));
    assert_eq!(menu.setup.as_ref().unwrap().0, original);
    menu.click("counts", None);
    menu.click("2", None);
    let ctx = &menu.setup.as_ref().unwrap().0;
    assert_eq!(ctx.teams, [None, None]);
    assert_eq!(ctx.seed, original.seed);
    assert_eq!(ctx.mode, "arena");
    assert!(!menu.shows("Online player"));
    assert!(key(&mut menu, "Enter"));
    let (mut game, _) = menu.start().unwrap();
    assert_eq!(game.draw(&[Some(1), Some(2)]).unwrap().len(), 2);
    drop(game);

    // Two supported layouts share this count. Reconfirming it must keep the chosen teams.
    menu.click("advanced", None);
    menu.click("settings", None);
    menu.click("layouts", None);
    menu.click("2", None);
    menu.click("return", None);
    menu.click("return", None);
    menu.click("counts", None);
    menu.click("2", None);
    assert_eq!(menu.setup.as_ref().unwrap().0.teams, [Some(1), Some(2)]);
    assert!(key(&mut menu, "Enter"));

    menu.click("friends", None);
    menu.click("settings", None);
    menu.click("layouts", None);
    menu.click("next", None);
    assert!(menu.shows("16 players"));
    menu.click("9", None);
    menu.click("return", None);
    menu.click("return", None);
    assert!(menu.button("play").is_none());
    assert!(menu.button("friends").is_some());
    assert!(menu.shows("4 consoles"));
    menu.click("counts", None);
    menu.click("4", None);
    assert_eq!(menu.slots(), 5);
    assert!(menu.button("play").is_some() && menu.shows("keyboard"));
}

#[test]
fn local_play_and_network_seats_follow_the_selected_mode() {
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path();
    fs::write(
        project.join("ax.toml"),
        "contract=1\nentry='main.luau'\nactions=[['look','delta']]\n\
         [modes]\ncoop=[[2],[3],[4]]\npractice=[[1]]\nversus=[[4],[8],[16]]\n\
         [max_local_players]\ncoop=1\nversus=4\n",
    )
    .unwrap();
    fs::write(project.join("main.luau"), START_GAME).unwrap();
    let rom = project.join("arena.axrom");
    build(project).unwrap().publish(&rom).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    menu.select(rom).unwrap();
    // Four local humans must select versus, even though coop also accepts four.
    menu.click("counts", None);
    assert!(menu.shows("4 players") && !menu.shows("2 players") && !menu.shows("3 players"));
    menu.click("2", None);
    assert_eq!(menu.setup.as_ref().unwrap().0.mode, "versus");
    assert_eq!(menu.owners, [0, 0, 1, 1]);
    assert!(menu.button("play").is_some());
    assert!(menu.start().is_ok());

    // Changing mode without changing player count must recheck a 2+2 split.
    menu.choose(Some(2), 7).unwrap();
    assert_eq!(menu.setup.as_ref().unwrap().0.mode, "coop");
    assert_eq!(menu.owners, [0, 1, 2, 3]);
    assert!(menu.button("play").is_none() && menu.button("friends").is_some());
    assert!(menu.shows("4 consoles"));
    assert!(menu.start().is_err());
    menu.click("counts", None);
    menu.click("2", None);
    assert_eq!(menu.setup.as_ref().unwrap().0.mode, "versus");
    assert!(menu.button("play").is_some());
    menu.choose(Some(6), 7).unwrap();
    assert_eq!(menu.slots(), 16);
    assert_eq!(
        menu.owners,
        [0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3]
    );
    assert!(menu.start().is_err());

    #[cfg(windows)]
    {
        // An invitation may match the player count but not this mode.
        menu.owner = 1;
        menu.invitation.roster = vec![0, 0, 1, 1];
        menu.choose(Some(2), 7).unwrap();
        assert!(menu.button("join").is_none() && menu.shows("Ask Host to regroup"));
        menu.click("advanced", None);
        assert!(menu.button("join").is_none());
        assert!(menu.prepare().unwrap_err().contains("regroup"));
        assert!(menu.pending.is_none());
        menu.click("return", None);
        menu.choose(Some(4), 7).unwrap();
        assert!(menu.button("join").is_some());
        assert_eq!(menu.owners, menu.invitation.roster);
    }
}

#[test]
fn match_settings_travel_with_the_invitation() {
    crate::ax_compile_worker();
    let folder = tempfile::tempdir().unwrap();
    let rom = folder.path().join("game.axrom");
    build(Path::new("examples/pickup"))
        .unwrap()
        .publish(&rom)
        .unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    menu.select(rom.clone()).unwrap();
    assert_eq!(menu.slots(), 2);
    assert!(menu.button("counts").is_none());
    assert!(!menu.shows("spawn_distance"));
    menu.click("advanced", None);
    menu.click("settings", None);
    menu.click("layouts", None);
    menu.click("2", None);
    menu.click("teams", None);
    menu.click("1", None);
    menu.click("2", None);
    menu.click("return", None);
    let teams = menu.setup.as_ref().unwrap().0.teams.clone();
    menu.click("layouts", None);
    menu.click("2", None);
    assert_eq!(menu.setup.as_ref().unwrap().0.teams, teams);
    menu.click("seed", None);
    enter(&mut menu, "65536");
    assert!(menu.message.contains("65535"));
    menu.click("seed", None);
    enter(&mut menu, "65535");
    menu.click("params", None);
    menu.click("1", None);
    enter(&mut menu, "20");
    assert_eq!(menu.setup.as_ref().unwrap().0.params["spawn_distance"], 20);
    menu.click("1", None);
    menu.click("remove", None);
    menu.click("add", None);
    key(&mut menu, "v");
    menu.paste_setting(b"paste_name", "not a setting").unwrap();
    assert!(menu.message.contains("valid name"));
    menu.paste_setting(b"paste_name", "duration_seconds")
        .unwrap();
    key(&mut menu, "Enter");
    menu.paste_setting(b"paste_value", "90").unwrap();
    key(&mut menu, "Enter");
    menu.click("add", None);
    enter(&mut menu, "offset");
    enter(&mut menu, "-2147483648");
    menu.click("2", None);
    enter(&mut menu, "2147483648");
    assert!(menu.message.contains("integer"));
    menu.click("2", None);
    key(&mut menu, "Backspace");
    key(&mut menu, "Escape");
    menu.click("return", None);
    menu.click("return", None);
    menu.click("return", None);
    let ctx = menu.setup.as_ref().unwrap().0.clone();
    assert_eq!(ctx.seed, u16::MAX);
    assert_eq!(ctx.teams, [Some(2), Some(1)]);
    assert_eq!(ctx.params["duration_seconds"], 90);
    assert_eq!(ctx.params["spawn_distance"], 60);
    assert_eq!(ctx.params["offset"], i32::MIN);
    menu.click("controls", None);
    menu.click("assign", None);
    menu.click("1", None);
    menu.click("2", None);
    assert_eq!(&menu.controls[..2], &[2, 1]);
    assert!(
        menu.button("1")
            .unwrap()
            .get::<String>(5)
            .unwrap()
            .starts_with("P2  Keys")
    );
    menu.click("return", None);
    menu.click("switch", None);
    assert!(menu.button("assign").is_none());
    menu.click("return", None);
    assert_eq!(menu.setup.as_ref().unwrap().0, ctx);
    assert_eq!(menu.owners, [0, 1]);
    let index = menu.preset.as_ref().unwrap().index;
    menu.invitation.preset = Some(([0; 32], index, ctx.clone()));
    menu.select(rom.clone()).unwrap();
    assert!(!menu.setup.as_ref().unwrap().0.params.contains_key("offset"));
    menu.invitation.preset = Some((menu.digest, index, ctx.clone()));
    menu.select(rom).unwrap();
    assert_eq!(menu.setup.as_ref().unwrap().0, ctx);
    menu.start().unwrap();
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[test]
fn renamed_workshop_game_keeps_its_title() {
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let demo = Path::new("examples/pickup");
    let source = fs::read_to_string(demo.join("workshop.toml")).unwrap();
    fs::write(
        root.join("ax.toml"),
        format!("title = 'Dusk ROAD'\n{source}"),
    )
    .unwrap();
    fs::copy(demo.join("workshop.luau"), root.join("main.luau")).unwrap();
    fs::copy(demo.join("mesh.json"), root.join("mesh.json")).unwrap();
    let moved = root.join("elsewhere.axrom");
    let output = root.join("race.axrom");
    build(root).unwrap().publish(&output).unwrap();
    fs::rename(output, &moved).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    let row = |menu: &Launcher<'_>, i: i32| {
        let rows = menu.dispatch("paint", [-1.; 2]).unwrap().1.unwrap();
        rows.get::<Table>(i).unwrap().get::<String>(5).unwrap()
    };
    menu.select(moved).unwrap();
    assert_eq!(row(&menu, 1), "Dusk ROAD");
    assert!(!root.join("session.json").exists());
    assert!(key(&mut menu, "Enter"));
    assert_eq!(menu.slots(), 2);
    assert!(menu.message.is_empty());
    menu.play_to_frame();
    menu.back("");
    assert_eq!(row(&menu, 3), "Dusk ROAD");
}

#[test]
fn graphics_follow_the_device_across_restarts_without_the_game() {
    use crate::video::Level;
    let dir = tempfile::tempdir().unwrap();
    let budgets = Budgets::new(32 << 20);
    let open = |discrete: bool| {
        let mut menu = Launcher::new(&budgets).unwrap();
        menu.open_library(dir.path());
        menu.video
            .adapters
            .push(("igpu".into(), "Vulkan Integrated".into()));
        if discrete {
            menu.video
                .adapters
                .push(("dgpu".into(), "Dx12 Discrete".into()));
        }
        menu.click("graphics", None);
        menu
    };
    {
        let mut menu = open(true);
        assert!(menu.shows("> Automatic"));
        assert!(menu.shows("Bloom    Off"));
        assert!(menu.shows("MSAA    1x"));
        let previous = menu.local_player().live;
        menu.click("msaa", None);
        assert!(menu.shows("MSAA    2x"));
        menu.click("bloom", None);
        assert!(menu.shows("Bloom    On"));
        assert!(!previous.settings.bloom && menu.local_player().live.settings.bloom);
        menu.click("2", None);
        menu.click("meter", None);
        assert!(menu.shows("> Dx12 Discrete") && menu.shows("Compact"));
        assert_eq!(menu.video.settings.preferred.as_deref(), Some("dgpu"));
    }
    {
        let menu = open(false);
        assert!(menu.shows("unavailable"));
        assert!(menu.shows("Bloom    On"));
        assert!(menu.shows("MSAA    2x"));
        assert!(menu.local_player().live.settings.bloom);
        assert_eq!(menu.video.settings.monitor, Level::Compact);
    }
    let mut menu = open(true);
    assert!(menu.shows("> Dx12 Discrete"));
    menu.click("msaa", None);
    assert!(menu.shows("MSAA    4x"));
    menu.click("msaa", None);
    assert!(menu.shows("MSAA    1x"));
    menu.click("bloom", None);
    assert!(menu.shows("Bloom    Off"));
    assert!(!menu.local_player().live.settings.bloom);
    menu.click("0", None);
    menu.click("meter", None);
    assert!(menu.shows("Detailed"));
    menu.click("meter", None);
    assert_eq!(menu.video.settings, Default::default());
    let display = dir.path().join("Nethercore/AX/Library/console.display");
    assert!(!display.exists());
    menu.click("return", None);
    assert!(menu.shows("Open cartridge"));
    // Preferences written before bloom preserve the adapter and monitor.
    fs::write(display, br#"{"preferred":"dgpu","monitor":"Compact"}"#).unwrap();
    let menu = open(true);
    assert!(menu.shows("> Dx12 Discrete") && menu.shows("Compact"));
    assert!(menu.shows("MSAA    1x"));
    assert!(!menu.local_player().live.settings.bloom);
}

#[test]
fn exported_hotbar_follows_local_controls_without_changing_actions() {
    use crate::local::{Control, Seats};
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let manifest = root.join("ax.toml");
    let rom = root.join("hotbar.axrom");
    let mut source = String::from("title='Hotbar'\nentry='main.luau'\nactions=[['move','vector'],");
    for i in 1..=8 {
        source.push_str(&format!("['skill{i}','button'],"));
    }
    source.push_str("['target','button'],['interact','button'],['swap','button'],['help','button']]\n[default_params]\nduration=90\n");
    fs::write(
        root.join("main.luau"),
        r#"
        return {init=function() end, update=function() end, draw=function()
            local key = ax.binding(1, "skill1")
            if not key then return end
            assert(key == "9" and ax.binding(1, "skill1", 2) == "Right mouse")
            assert(ax.binding(1, "skill1", 3) == "Pad North")
            assert(not ax.binding(1, "skill1", 4) and not ax.binding(1, "skill1\0"))
            assert(ax.binding(1, "skill8") == "8" and ax.binding(1, "swap") == "Space")
            ax.text(1, key, 2, 3, 0xffffffff)
        end}
    "#,
    )
    .unwrap();
    fs::write(&manifest, &source).unwrap();
    let bare = build(root).unwrap();
    let long = format!("{} done", "abcdefghij".repeat(12));
    source.push_str(&format!("[controls]\nmove={{description='{long}'}}\nskill1={{key='1',mouse='Right',pad='North',description='Fire bolt'}}\n"));
    for i in 2..=8 {
        source.push_str(&format!("skill{i}={{key='{i}'}}\n"));
    }
    fs::write(&manifest, &source).unwrap();
    let game = build(root).unwrap();
    assert_eq!(game.manifest_version(), 16);
    assert_eq!(game.actions(), bare.actions());
    assert_eq!(
        game.actions().unwrap().recording_json(),
        bare.actions().unwrap().recording_json()
    );
    game.publish(&rom).unwrap();
    let budgets = Budgets::new(32 << 20);
    let open = || {
        let mut menu = Launcher::new(&budgets).unwrap();
        menu.open_library(root);
        menu.select(rom.clone()).unwrap();
        menu.click("controls", None);
        menu
    };
    let mut menu = open();
    assert!(menu.shows("skill1       1/Right mouse/Pad North  Fire bolt"));
    // A keyboard or D-pad press across the bottom edge scrolls by one.
    for _ in 0..6 {
        assert!(!key(&mut menu, "Down"));
    }
    assert!(menu.button("1").is_none() && menu.button("7").is_some());
    assert!(!key(&mut menu, "Enter"));
    assert!(menu.shows("skill6") && menu.shows("Add another control"));
    assert!(!key(&mut menu, "Escape"));
    menu.reflow([1920, 1080], 1.);
    assert!(!key(&mut menu, "blur"));
    assert!(menu.button("13").is_some() && menu.button("more").is_none());
    menu.reflow([1920, 1080], 1.5);
    assert!(!key(&mut menu, "blur"));
    assert!(menu.button("10").is_some() && menu.button("11").is_none());
    menu.reflow([480, 270], 1.);
    assert!(!key(&mut menu, "blur"));
    assert!(menu.button("7").is_some() && menu.button("1").is_none());
    assert!(!key(&mut menu, "WheelUp"));
    menu.click("1", None);
    assert!(menu.shows(&long[..55]) && menu.shows(&long[55..110]));
    menu.click("help", None);
    assert!(menu.shows(&long[110..]));
    menu.click("return", None);
    menu.click("2", None);
    menu.click("1", None);
    menu.bind_button(Control::keyboard(winit::keyboard::KeyCode::Digit9));
    drop(menu);
    let mut menu = open();
    assert!(menu.shows("skill1       9/Right mouse/Pad North  Fire bolt"));
    let (mut game, schema) = menu.start().unwrap();
    let seats = Seats::<u8>::live(&schema, &[1], menu.local_controls(), true).unwrap();
    assert!(game.draw(&[Some(1)]).unwrap()[0].hud.is_empty());
    game.set_binding_labels(seats.labels(&[1]));
    assert!(!game.draw(&[Some(1)]).unwrap()[0].hud.is_empty());
    assert!(game.draw(&[None]).unwrap()[0].hud.is_empty());
    for invalid in [
        "bad={key='B'}",
        "target={key='A'}",
        "target={key='1'}",
        "target={mouse='right'}",
        "target={key='F8'}",
        "target={pad='North'}",
    ] {
        fs::write(&manifest, format!("{source}{invalid}\n")).unwrap();
        assert!(build(root).is_err(), "{invalid}");
    }
}

#[test]
fn controls_follow_the_same_game_and_local_player_across_launches() {
    use crate::local::Control;
    use std::os::windows::fs::OpenOptionsExt;
    use winit::keyboard::KeyCode;
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let rom = dir.path().join("pulse.axrom");
    let pulse = build(Path::new("examples/pulse")).unwrap();
    pulse.publish(&rom).unwrap();
    let budgets = Budgets::new(32 << 20);
    let open = || {
        let mut menu = Launcher::new(&budgets).unwrap();
        menu.open_library(dir.path());
        menu.select(rom.clone()).unwrap();
        menu.click("controls", None);
        menu
    };
    let mut menu = open();
    menu.click("2", None); // Fire, currently Space, left mouse and pad South
    menu.click("1", None);
    assert!(menu.listening());
    menu.bind_button(Control::keyboard(KeyCode::KeyW));
    assert!(menu.message.contains("movement"));
    menu.click("1", None);
    menu.bind_button(Control::keyboard(KeyCode::KeyE));
    assert!(menu.shows("bound to guard"));
    assert!(!key(&mut menu, "Enter")); // The safe default on a conflict is Cancel.
    assert!(!menu.shows("bound to guard") && menu.shows("Space"));
    menu.click("1", None);
    menu.bind_button(Control::keyboard(KeyCode::KeyE));
    assert!(!key(&mut menu, "Up"));
    assert!(!key(&mut menu, "Enter"));
    menu.click("add", None);
    menu.bind_button(Control::keyboard(KeyCode::Semicolon));
    menu.click("return", None);
    assert!(menu.shows("E/Semicolon/Left mouse/Pad South"));
    assert!(menu.shows("Space/Right mouse/Pad East"));
    let saved = menu.local_controls().profile;
    let schema = menu.schema().unwrap();
    let other = menu.load_profile(&[0; 32], &schema);
    assert_ne!(saved, other);
    let file = dir
        .path()
        .join("Nethercore/AX/Library")
        .join(crate::files::hex(&menu.digest))
        .with_extension("controls");
    let locked = File::options()
        .read(true)
        .share_mode(1)
        .open(&file)
        .unwrap();
    menu.click("2", None);
    menu.click("1", None);
    menu.bind_button(Control::keyboard(KeyCode::KeyI));
    assert!(menu.message.contains("Could not save"));
    assert_eq!(menu.local_controls().profile, saved);
    drop(locked);
    drop(menu);

    let mut menu = open();
    assert_eq!(menu.local_controls().profile, saved);
    menu.click("seat", None);
    assert!(menu.shows("P2") && !menu.shows("Semicolon"));
    menu.click("2", None);
    menu.click("1", None);
    menu.bind_button(Some(Control::Pad(1)));
    menu.click("swap", None);
    menu.click("return", None);
    menu.click("seat", None);
    assert!(menu.shows("E/Semicolon/Left mouse/Pad South"));
    menu.click("defaults", None);
    menu.click("reset", None);
    assert!(menu.shows("Space/Left mouse/Pad South"));
    drop(menu);
    let mut menu = open();
    assert!(menu.shows("Space/Left mouse/Pad South"));
    menu.click("seat", None);
    assert!(menu.shows("fire    Pad East"));
    menu.click("2", None);
    menu.click("1", None);
    menu.bind_button(None);
    assert!(menu.button("1").is_none());
    assert!(!key(&mut menu, "Enter") && menu.listening()); // Add is the only remaining binding action.
    menu.bindings.cancel_binding();
    menu.click("return", None);
    menu.click("defaults", None);
    menu.click("reset", None);
    assert!(!file.exists());
    assert_eq!(fs::read(rom).unwrap(), pulse.bytes());
}

#[test]
fn local_library_tracks_reexports_and_never_removes_the_original() {
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let rom = dir.path().join("local.axrom");
    let duplicate = dir.path().join("different name.axrom");
    let budget = Budgets::new(32 << 20);
    let open = || {
        let mut app = Launcher::new(&budget).unwrap();
        app.open_library(dir.path());
        app
    };
    let a = build(Path::new("examples/pickup")).unwrap();
    let b = build(Path::new("examples/pulse")).unwrap();
    a.publish(&rom).unwrap();
    fs::copy(&rom, &duplicate).unwrap();
    let mut app = open();
    let stage = tempfile::tempdir().unwrap();
    let preview = stage.path().join("game.axrom");
    fs::copy(&rom, &preview).unwrap();
    app.select_startup(preview.clone(), false).unwrap();
    app.play_to_frame();
    app.back("");
    assert!(open().recent.is_empty());
    assert!(app.shows("Preview - "));
    app.click("1", None);
    assert_eq!(app.selected.as_ref().unwrap().path, preview);
    app.play_to_frame();
    app.back("");

    // A second Console can have saved a real shortcut in the meantime.
    let mut player = open();
    player.select_startup(rom.clone(), true).unwrap();
    player.play_to_frame();
    drop(player);
    fs::remove_file(&preview).unwrap();
    inspect_library(&mut app, |_| {});
    app.click("manage", None);
    assert!(app.shows("Missing") && app.button("cleanup").is_none());
    app.click("manage", None);
    fs::copy(&rom, &preview).unwrap();
    app.remove_game(0).unwrap();
    assert_eq!(open().recent[0].path, rom);

    for path in [&rom, &duplicate] {
        app.select(path.clone()).unwrap();
        app.play_to_frame();
        app.back("");
    }
    // Reselecting the preview, including the host's confirmed offer,
    // must not displace the last durable path for the same game.
    app.select(preview.clone()).unwrap();
    app.remember_selection(Some(a.bytes()));
    assert_eq!(app.recent.len(), 1);
    assert_eq!(open().recent[0].path, duplicate);
    drop(app);

    // The saved shortcut went stale before the next Workshop launch.
    // Its pending check must not hide the playable copy after returning.
    fs::remove_file(&duplicate).unwrap();
    let mut app = open();
    app.select_startup(preview.clone(), false).unwrap();
    inspect_library(&mut app, |app| {
        app.play_to_frame();
        app.back("");
    });
    app.click("1", None);
    assert_eq!(app.selected.as_ref().unwrap().path, preview);

    // Re-export twice without restarting this Console. Only the last
    // build at that path should be in the next player's library.
    for bytes in [b.bytes(), a.bytes()] {
        fs::write(&duplicate, bytes).unwrap();
        app.select(duplicate.clone()).unwrap();
        app.play_to_frame();
        let library = open();
        assert_eq!(library.recent.len(), 1);
        assert_eq!(library.recent[0].digest, app.digest);
    }
    // Another Console moved A's shortcut before we replaced that old path.
    let mut player = open();
    player.select(rom.clone()).unwrap();
    player.play_to_frame();
    drop(player);
    fs::write(&duplicate, b.bytes()).unwrap();
    app.select(duplicate.clone()).unwrap();
    app.play_to_frame();
    assert_eq!(open().recent.len(), 2);
    // A locked old shortcut cannot turn a successful save into a failure.
    use std::os::windows::fs::OpenOptionsExt;
    let id = crate::files::hex(&app.preview.as_ref().unwrap().digest);
    let index = dir
        .path()
        .join("Nethercore/AX/Library")
        .join(format!("{id}.game"));
    let lock = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(index)
        .unwrap();
    app.play_to_frame();
    assert_eq!(
        app.library_warning,
        Some("Game saved. Check older shortcuts.")
    );
    drop(lock);
    fs::copy(&rom, &duplicate).unwrap();
    app.select(duplicate.clone()).unwrap();
    app.play_to_frame();
    drop(app);
    drop(stage);
    let mut app = open();
    assert_eq!(app.recent.len(), 1);
    assert_eq!(app.recent[0].path, duplicate);
    let previous = app.recent[0].digest;
    fs::write(&duplicate, b.bytes()).unwrap();
    app.click("1", None);
    assert_ne!(app.digest, previous);
    app.back("");
    assert!(app.button("1").is_none());
    assert!(app.library.as_ref().unwrap().find(previous).is_some());
    app.click("manage", None);
    app.click("1", None);
    assert!(app.shows("Changed"));
    app.click("retry_game", None);
    app.play_to_frame();
    drop(app);
    let mut app = open();
    assert_eq!(app.recent.len(), 1);
    assert!(app.library.as_ref().unwrap().find(previous).is_none());
    app.click("manage", None);
    app.click("1", None);
    app.click("cancel_remove", None);
    assert!(app.managing && app.recent.len() == 1);
    app.click("1", None);
    app.click("remove_game", None);
    assert!(open().recent.is_empty());
    assert_eq!(fs::read(&rom).unwrap(), a.bytes());
    assert_eq!(fs::read(&duplicate).unwrap(), b.bytes());
}

fn inspect_library(menu: &mut Launcher<'_>, pending: impl FnOnce(&mut Launcher<'_>)) {
    let (wake, events) = std::sync::mpsc::channel();
    menu.check_library(move || wake.send(()).unwrap());
    pending(menu);
    if menu.checks.is_some() {
        events
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        assert!(menu.poll_library() && menu.checks.is_none());
    }
}

#[test]
fn managing_keeps_the_current_page_for_consecutive_removals() {
    use std::os::windows::fs::OpenOptionsExt;

    let dir = tempfile::tempdir().unwrap();
    let budget = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budget).unwrap();
    menu.open_library(dir.path());
    let folder = dir.path().join("Nethercore/AX/Library");
    for id in 1..=8 {
        let path = dir.path().join(format!("{id}.axrom"));
        let record = folder.join(format!("{}.game", crate::files::hex(&[id; 32])));
        fs::write(record, format!("Arcade\n{}", path.display())).unwrap();
    }
    menu.open_library(dir.path());
    inspect_library(&mut menu, |_| {});
    menu.click("manage", None);
    menu.click("next_games", None);
    menu.click("7", None);
    menu.click("retry_game", None);
    assert!(menu.managing && menu.first == 6 && menu.shows("File missing"));
    let record = folder.join(format!(
        "{}.game",
        crate::files::hex(&menu.recent[6].digest)
    ));
    let locked = File::options()
        .read(true)
        .share_mode(1)
        .open(record)
        .unwrap();
    menu.click("7", None);
    menu.click("remove_game", None);
    assert!(menu.managing && menu.first == 6 && menu.shows("Cannot remove"));
    drop(locked);
    assert!(!key(&mut menu, "Enter"));
    menu.click("remove_game", None);
    assert!(menu.managing && menu.first == 6 && menu.button("7").is_some());
    assert!(!key(&mut menu, "Enter"));
    menu.click("cancel_remove", None);
    assert!(menu.managing && menu.first == 6 && menu.recent.len() == 7);
    assert!(!key(&mut menu, "Enter"));
    menu.click("remove_game", None);
    assert!(menu.managing && menu.first == 0 && menu.button("6").is_some());
    assert!(!key(&mut menu, "Escape") && !menu.managing);
    menu.open_library(dir.path());
    assert_eq!(menu.recent.len(), 6);
}

#[test]
fn cleanup_rechecks_only_stale_shortcuts_across_pages() {
    use sha2::Digest;
    use std::os::windows::fs::OpenOptionsExt;

    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let budget = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budget).unwrap();
    menu.open_library(dir.path());
    let folder = dir.path().join("Nethercore/AX/Library");
    let record = |id: u8| folder.join(format!("{}.game", crate::files::hex(&[id; 32])));
    let local = |id: u8| dir.path().join(format!("{id}.axrom"));
    let shortcut = |id| format!("Arcade\n{}", local(id).display());
    let game = build(Path::new("examples/pickup")).unwrap();
    let repaired = build(Path::new("examples/pulse")).unwrap();
    let saved = menu
        .library
        .as_ref()
        .unwrap()
        .save(
            sha2::Sha256::digest(game.bytes()).into(),
            "Arcade".into(),
            game.bytes(),
        )
        .unwrap();
    let restored = folder.join(format!("{:x}.game", sha2::Sha256::digest(repaired.bytes())));
    fs::write(&restored, shortcut(9)).unwrap();
    for id in 1..=6 {
        fs::write(record(id), shortcut(id)).unwrap();
    }
    fs::write(local(2), b"invalid").unwrap();
    fs::write(local(3), game.bytes()).unwrap(); // Good file, different digest.
    fs::write(local(4), game.bytes()).unwrap();
    let busy = File::options()
        .read(true)
        .share_mode(0)
        .open(local(4))
        .unwrap();
    for id in [7, 8] {
        fs::write(record(id), "Arcade\n").unwrap();
    }
    let changed_download = record(8).with_extension("axrom");
    fs::write(&changed_download, game.bytes()).unwrap();

    menu.open_library(dir.path());
    let (wake, events) = std::sync::mpsc::channel();
    let finish = |menu: &mut Launcher<'_>| {
        events
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        assert!(menu.poll_library() && menu.checks.is_none());
    };
    menu.check_library(move || wake.send(()).unwrap());
    menu.click("manage", None);
    assert!(menu.shows("Checking") && menu.button("cleanup").is_none());
    finish(&mut menu);
    assert!(menu.shows("Clean up all stale shortcuts (7)"));
    menu.click("next_games", None);
    menu.click("cleanup", None);
    assert!(menu.shows("Forget 7 stale shortcuts?"));
    assert!(!key(&mut menu, "Enter")); // Cancel by default.
    assert!(menu.managing && menu.first == 6 && menu.recent.len() == 10);
    menu.click("cleanup", None);
    assert!(!key(&mut menu, "Escape"));
    assert!(menu.managing && menu.first == 6 && menu.checks.is_none());
    assert!(!key(&mut menu, "Enter")); // Return focus to cleanup.

    // A restored game, a locked record and another Console's new path
    // must all survive, without blocking removals elsewhere in the list.
    fs::write(local(9), repaired.bytes()).unwrap();
    let locked = File::options()
        .read(true)
        .share_mode(1)
        .open(record(5))
        .unwrap();
    fs::write(record(6), shortcut(10)).unwrap();
    menu.click("clean_shortcuts", None);
    assert!(menu.shows("Checking shortcuts") && menu.button("1").is_none());
    finish(&mut menu);
    assert!(menu.managing && menu.first == 0 && menu.recent.len() == 6);
    assert!(menu.shows("Some shortcuts kept") && menu.shows("Clean up all stale shortcuts (2)"));
    for id in [1, 2, 3, 7] {
        assert!(!record(id).exists());
    }
    assert!(record(4).is_file() && record(5).is_file() && restored.is_file());
    assert_eq!(fs::read_to_string(record(6)).unwrap(), shortcut(10));
    assert!(
        menu.recent
            .iter()
            .any(|g| g.path == local(9) && g.problem.is_none())
    );
    drop(locked);
    fs::write(record(6), shortcut(6)).unwrap();
    menu.click("cleanup", None);
    for event in ["Down", "Enter"] {
        assert!(!key(&mut menu, event));
    }
    finish(&mut menu);
    assert!(menu.shows("Cleaned up") && menu.button("cleanup").is_none());
    menu.click("manage", None);
    drop(busy);
    menu.open_library(dir.path());
    assert_eq!(menu.recent.len(), 4);
    assert!(record(4).is_file() && record(8).is_file() && restored.is_file());
    assert_eq!(fs::read(local(2)).unwrap(), b"invalid");
    for path in [local(3), local(4), saved.path, changed_download] {
        assert_eq!(fs::read(path).unwrap(), game.bytes());
    }
}

#[test]
fn unavailable_files_are_repairable_outside_the_playable_list() {
    use std::os::windows::fs::OpenOptionsExt;
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let budget = Budgets::new(32 << 20);
    let pack = dir.path().join("Games");
    fs::create_dir(&pack).unwrap();
    let path = pack.join("Local.axrom");
    let game = build(Path::new("examples/pickup")).unwrap();
    game.publish(&path).unwrap();
    let mut app = Launcher::new(&budget).unwrap();
    app.open_library(dir.path());
    app.select(path.clone()).unwrap();
    app.play_to_frame();
    app.back("");
    let moved = dir.path().join("Renamed.axrom");
    fs::rename(&path, &moved).unwrap();
    app.click("1", None);
    assert!(app.button("1").is_none());
    assert_eq!(
        app.dispatch("Enter", [-1.; 2])
            .unwrap()
            .0
            .as_string()
            .unwrap()
            .to_str()
            .unwrap(),
        "open"
    );
    let reopen = || {
        let mut app = Launcher::new(&budget).unwrap();
        app.open_library(dir.path());
        inspect_library(&mut app, |_| {});
        app
    };
    drop(app);
    let mut app = reopen();
    assert!(app.button("1").is_none(), "missing game is still playable");
    app.click("manage", None);
    app.click("1", None);
    assert!(app.shows("Missing") && app.shows("Forget game"));
    fs::copy(&moved, &path).unwrap();
    app.click("retry_game", None);
    app.play_to_frame();
    drop(app);
    let renamed = dir.path().join("Old games");
    fs::rename(&pack, &renamed).unwrap();
    assert_eq!(reopen().recent[0].failure(), Some("Missing"));
    fs::rename(&renamed, &pack).unwrap();
    let busy = File::options()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    let mut app = reopen();
    assert!(app.button("1").is_none());
    app.click("manage", None);
    app.click("1", None);
    assert!(app.shows("Unreadable") && !app.shows("Invalid ROM"));
    drop(busy);
    app.click("retry_game", None);
    app.play_to_frame();
    drop(app);
    fs::write(&path, b"not an AX cartridge").unwrap();
    let mut app = reopen();
    assert!(app.button("1").is_none());
    app.click("manage", None);
    app.click("1", None);
    assert!(app.shows("Invalid ROM"));
    app.click("remove_game", None);
    assert!(reopen().recent.is_empty());
    assert_eq!(fs::read(path).unwrap(), b"not an AX cartridge");
    assert_eq!(fs::read(moved).unwrap(), game.bytes());

    // A readable legacy export can lack the control declaration required for play.
    use sha2::Digest;
    fs::write(dir.path().join("main.luau"), START_GAME).unwrap();
    fs::write(
        dir.path().join("ax.toml"),
        "contract=1\nentry='main.luau'\n[modes]\nsolo=[[1]]\n",
    )
    .unwrap();
    let legacy = build(dir.path()).unwrap();
    let digest = sha2::Sha256::digest(legacy.bytes()).into();
    app.library
        .as_ref()
        .unwrap()
        .save(digest, "Legacy".into(), legacy.bytes())
        .unwrap();
    let mut app = reopen();
    assert!(
        app.button("1").is_none(),
        "unsupported game is still playable"
    );
    app.click("manage", None);
    app.click("1", None);
    assert!(app.shows("Unsupported"));
    app.click("retry_game", None);
    assert!(app.managing && app.button("1").is_some());
    assert!(app.shows("Missing control layout"));
    app.click("manage", None);
    assert!(app.button("1").is_none());
}

#[test]
fn same_named_downloads_are_distinct_across_pages() {
    use sha2::Digest;
    use std::os::windows::fs::OpenOptionsExt;
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let budget = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budget).unwrap();
    menu.open_library(dir.path());
    let project = dir.path().join("pickup");
    fs::create_dir(&project).unwrap();
    let source = Path::new("examples/pickup");
    for file in ["main.luau", "mesh.json"] {
        fs::copy(source.join(file), project.join(file)).unwrap();
    }
    let manifest = fs::read_to_string(source.join("ax.toml")).unwrap();
    for distance in 60..67 {
        let revision = manifest.replace(
            "spawn_distance = 60",
            &format!("spawn_distance = {distance}"),
        );
        let title = if distance == 60 { "Arcade " } else { "Arcade" };
        fs::write(
            project.join("ax.toml"),
            format!("title = '{title}'\n{revision}"),
        )
        .unwrap();
        let game = build(&project).unwrap();
        let id = sha2::Sha256::digest(game.bytes()).into();
        let entry = menu
            .library
            .as_ref()
            .unwrap()
            .save(id, title.into(), game.bytes())
            .unwrap();
        // Several saves can share the same timestamp on Windows.
        File::options()
            .write(true)
            .open(entry.path.with_extension("game"))
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
        menu.remember(entry);
        assert_eq!(menu.recent[0].digest, id);
    }
    assert_eq!(menu.recent.len(), 7);
    // Reopening breaks timestamp ties by digest. Compare the saved order
    // before and after the access failure.
    menu = Launcher::new(&budget).unwrap();
    menu.open_library(dir.path());
    assert_eq!(menu.recent.len(), 7);
    let first = menu.recent[0].clone();
    let last = menu.recent[6].clone();
    let busy = File::options()
        .read(true)
        .share_mode(0)
        .open(last.path.with_extension("game"))
        .unwrap();
    menu.open_library(dir.path());
    assert!(menu.shows("could not be read") && menu.recent.len() == 6);
    assert!(!menu.recent.iter().any(|game| game.digest == last.digest));
    drop(busy);
    menu.open_library(dir.path());
    assert!(!menu.shows("could not be read") && menu.recent.len() == 7);

    // An unavailable game ahead of a pressed row must not redirect the click to
    // the next build. All seven rows are usable before the one worker reply.
    let busy = File::options()
        .read(true)
        .share_mode(0)
        .open(&first.path)
        .unwrap();
    let row = menu.button("2").unwrap();
    let point = [
        row.get::<f64>(1).unwrap() + 5.,
        row.get::<f64>(2).unwrap() + 5.,
    ];
    inspect_library(&mut menu, |menu| {
        assert!(menu.shows("Checking saved games") && menu.listing().count() == 7);
        menu.action("down", point, |_| unreachable!()).unwrap();
    });
    assert_eq!(menu.listing().count(), 6);
    menu.action("up", point, |_| unreachable!()).unwrap();
    assert!(menu.selected.is_none());

    // Both paging buttons disappear when seven entries become six. An
    // invited guest has a game as the last fallback row. Enter must not open it.
    menu.owner = 1;
    for steps in 1..=2 {
        menu.open_library(dir.path());
        menu.dispatch("reset", [-1.; 2]).unwrap();
        let highlight = menu.button("open").unwrap().get::<u32>(6).unwrap();
        inspect_library(&mut menu, |menu| {
            for _ in 0..steps {
                menu.dispatch("Up", [-1.; 2]).unwrap();
            }
            let id = if steps == 1 {
                "next_games"
            } else {
                "prev_games"
            };
            assert_eq!(menu.button(id).unwrap().get::<u32>(6).unwrap(), highlight);
        });
        assert_eq!(
            menu.button("open").unwrap().get::<u32>(6).unwrap(),
            highlight
        );
        assert!(menu.dispatch("Enter", [-1.; 2]).unwrap().0.is_nil());
    }
    menu.owner = 0;
    drop(busy);
    menu.open_library(dir.path());
    inspect_library(&mut menu, |menu| {
        // A pending scan has not changed any games. Crossing either end
        // of the viewport must preserve focus, including through a resize.
        menu.dispatch("reset", [-1.; 2]).unwrap();
        let focus = menu.button("open").unwrap().get::<u32>(6).unwrap();
        for _ in 0..7 {
            assert!(!key(menu, "Down"));
        }
        assert_eq!(menu.button("7").unwrap().get::<u32>(6).unwrap(), focus);
        menu.reflow([1920, 1080], 1.);
        assert!(!key(menu, "blur"));
        menu.reflow([960, 540], 1.);
        assert!(!key(menu, "blur"));
        assert_eq!(menu.button("7").unwrap().get::<u32>(6).unwrap(), focus);
        for _ in 0..6 {
            assert!(!key(menu, "Up"));
        }
        assert_eq!(menu.button("1").unwrap().get::<u32>(6).unwrap(), focus);
        assert!(matches!(
            menu.dispatch("Enter", [-1.; 2]).unwrap().0,
            Value::Integer(1)
        ));
    });
    // Escape from a focused game in Manage returns to the button, not
    // the list. The next blur or wheel event must treat it as a button.
    menu.click("manage", None);
    for input in ["Up", "Escape", "blur", "WheelDown", "WheelUp"] {
        assert!(!key(&mut menu, input));
    }
    assert!(!menu.managing && menu.first == 0);
    // The same pixels show another build after a scroll. Resize can
    // also move that target between press and release. Both cancel capture.
    menu.dispatch("reset", [-1.; 2]).unwrap();
    menu.action("down", point, |_| unreachable!()).unwrap();
    assert!(!key(&mut menu, "WheelDown"));
    assert_eq!(menu.first, 1);
    menu.action("up", point, |_| unreachable!()).unwrap();
    assert!(menu.selected.is_none() && menu.button("7").is_some());
    menu.action("down", point, |_| unreachable!()).unwrap();
    let grid = menu.reflow([960, 720], 2.);
    assert!(!key(&mut menu, "blur"));
    assert_eq!(menu.first, 0);
    let row = menu.button("2").unwrap();
    let right = row.get::<f64>(1).unwrap() + row.get::<f64>(3).unwrap();
    let top = row.get::<f64>(2).unwrap();
    let here = grid.pointer([right * 2. - 1., top * 2. + 1.]).unwrap();
    menu.action("up", here, |_| unreachable!()).unwrap();
    let outside = grid.pointer([right * 2., top * 2. + 1.]).unwrap();
    for event in ["down", "up"] {
        menu.action(event, outside, |_| unreachable!()).unwrap();
    }
    assert!(menu.selected.is_none());
    menu.action("down", here, |_| unreachable!()).unwrap();
    menu.action("up", here, |_| unreachable!()).unwrap();
    assert_eq!(
        menu.selected.as_ref().unwrap().digest,
        menu.recent[1].digest
    );
    menu.back("");
    menu.reflow([960, 540], 1.);
    menu.dispatch("reset", [-1.; 2]).unwrap();
    for game in [&first, &last] {
        if game.digest == last.digest {
            menu.click("next_games", None);
        }
        let id = if game.digest == last.digest { "7" } else { "1" };
        let row = menu.button(id).unwrap().get::<String>(5).unwrap();
        assert!(
            row.contains("Arcade") && row.contains(&crate::files::hex(&game.digest[..6])),
            "expected {}, got {row}",
            crate::files::hex(&game.digest[..6])
        );
    }
    // A valid cartridge stored under the wrong key must never appear as
    // another playable build or make cleanup target the first page.
    fs::copy(&first.path, &last.path).unwrap();
    menu = Launcher::new(&budget).unwrap();
    menu.open_library(dir.path());
    inspect_library(&mut menu, |_| {});
    assert!(menu.button("next_games").is_none() && menu.shows("Fix or remove (1)"));
    menu.click("manage", None);
    assert!(menu.dispatch("Paste", [-1.; 2]).unwrap().0.is_nil());
    assert!(menu.shows("Changed"));
    menu.click("7", None);
    assert!(!key(&mut menu, "Enter")); // Cancel gets focus first.
    assert!(last.path.exists());
    assert!(menu.managing && menu.first == 6 && menu.button("cleanup").is_none());
    menu.click("7", None);
    assert!(menu.dispatch("Paste", [-1.; 2]).unwrap().0.is_nil());
    assert!(menu.shows(&crate::files::hex(&last.digest[..6])));
    menu.click("remove_game", None);
    assert!(!last.path.exists() && first.path.is_file());
    menu.open_library(dir.path());
    assert_eq!(menu.recent.len(), 6);
    assert!(menu.recent.iter().any(|c| c.digest == first.digest));
}

#[test]
fn disconnect_keeps_a_failed_library_write_visible() {
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let rom = dir.path().join("local.axrom");
    build(Path::new("examples/pickup"))
        .unwrap()
        .publish(&rom)
        .unwrap();
    let budget = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budget).unwrap();
    let profile = dir.path().join("profile");
    menu.open_library(&rom); // A file cannot serve as the profile folder.
    assert!(menu.shows("Library unavailable") && menu.library.is_none());
    fs::create_dir(&profile).unwrap();
    menu.open_library(&profile);
    assert!(!menu.shows("Library unavailable") && menu.recent.is_empty());
    menu.select(rom).unwrap();
    fs::rename(&profile, dir.path().join("unavailable")).unwrap();
    menu.play_to_frame();
    assert!(menu.library_warning.is_some());
    menu.back(playtest_disconnect(0, None, "peer_timeout").unwrap());
    assert!(menu.shows("Connection timed out. Open the cartridge to retry."));
    let open = menu.button("open").unwrap().get::<String>(5).unwrap();
    assert!(open.contains("Open cartridge"));
    assert!(menu.button("lan_resume").is_none());
    assert!(menu.shows("not saved"));
    menu.back(playtest_disconnect(0, Some(0), "peer_disconnected").unwrap());
    assert!(menu.shows("Connection closed. Choose Resume your room."));
    for confirmed in [None, Some(0)] {
        menu.back(playtest_disconnect(1, confirmed, "window_closed").unwrap());
        assert!(menu.shows("You left the match. Rejoin when the host is ready."));
        menu.back(playtest_disconnect(1, confirmed, "peer_io").unwrap());
        assert!(menu.shows("Connection error. Rejoin when the host is ready."));
    }
    menu.back(playtest_disconnect(1, None, "peer_timeout").unwrap());
    let rows = menu.dispatch("paint", [-1.; 2]).unwrap().1.unwrap();
    let line = rows
        .sequence_values::<Table>()
        .map(|r| r.unwrap())
        .find(|r| r.get::<String>(5).unwrap() == menu.message)
        .unwrap();
    assert!(8 + menu.message.len() * 8 <= line.get::<usize>(3).unwrap());
    menu.click("1", None);
    assert!(!menu.shows("not saved"));
}

#[test]
fn round_trip() {
    crate::ax_compile_worker();
    let root = std::env::temp_dir().join(format!("AX moved carts {}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let bad = root.join("bad cart.axrom");
    let cart = root.join("A game.AXROM");
    fs::write(&bad, b"broken").unwrap();
    let output = root.join("export.axrom");
    build(Path::new("examples/pickup"))
        .unwrap()
        .publish(&output)
        .unwrap();
    fs::rename(output, &cart).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    assert_eq!(route(&[]), Some(None));
    for name in ["lower.axrom", "upper.AXROM", "mixed.aXrOm"] {
        let path = root.join(name);
        fs::copy(&cart, &path).unwrap();
        let selected = route(&[path.clone().into()]).unwrap().unwrap();
        assert_eq!(selected, path);
        menu.select(selected).unwrap();
        menu.back("");
    }
    assert_eq!(route(&["other.bin".into()]), None);
    for args in [
        vec!["run"],
        vec!["draw"],
        vec!["--unknown.axrom"],
        vec!["a.axrom", "--bad"],
    ] {
        assert_eq!(
            route(&args.into_iter().map(Into::into).collect::<Vec<_>>()),
            None
        );
    }
    let point = [30., 47.];
    for event in ["down", "blur", "up"] {
        assert!(
            !menu
                .event(event, point, |_| panic!("capture survived blur"))
                .unwrap()
        );
    }
    assert!(!menu.event("Enter", point, |_| Ok(None)).unwrap());
    assert!(!menu.event("Enter", point, |_| Err("system")).unwrap());
    assert_eq!(menu.message, "system");
    assert!(
        !menu
            .event("Enter", point, |_| Ok(Some(bad.clone())))
            .unwrap()
    );
    let rejected = menu.message;
    assert!(rejected.contains("Invalid"));
    assert_eq!(
        menu.select(route(&[bad.into()]).unwrap().unwrap()),
        Err(rejected)
    );

    assert!(!menu.paint(&budgets).unwrap().0.is_empty());
    assert!(menu.recent.is_empty() && menu.start().is_err());
    assert!(
        !menu
            .event("Enter", point, |session| {
                assert_eq!(session, Choice::Cartridge);
                Ok(Some(cart.clone()))
            })
            .unwrap()
    );
    assert!(menu.recent.is_empty());
    assert!(key(&mut menu, "Enter"));
    let original = menu.setup.as_ref().unwrap().0.clone();
    assert_eq!(original.teams, [None, None]);
    // Both windows restore the same auto-generated choice on a retry.
    menu.invitation.preset = Some((
        menu.digest,
        menu.preset.as_ref().unwrap().index,
        original.clone(),
    ));
    menu.select(cart.clone()).unwrap();
    assert_eq!(menu.setup.as_ref().unwrap().0, original);
    menu.invitation.preset = None;
    menu.click("advanced", None);
    menu.click("settings", None);
    menu.click("layouts", None);
    menu.click("2", None);
    let teams = &menu.setup.as_ref().unwrap().0;
    assert_eq!(teams.teams, [Some(1), Some(2)]);
    assert_eq!(teams.seed, original.seed);
    menu.click("teams", None);
    menu.click("1", None);
    menu.click("2", None);
    assert_eq!(menu.setup.as_ref().unwrap().0.teams, [Some(2), Some(1)]);
    menu.click("return", None);
    menu.click("layouts", None);
    menu.click("1", None);
    assert_eq!(menu.setup.as_ref().unwrap().0, original);
    menu.click("return", None);
    menu.click("return", None);

    // An invalid optional override leaves normal Play intact.
    let invalid = root.join("wrong session.json");
    fs::write(&invalid, vec![b' '; input::JSON_LIMIT + 1]).unwrap();
    menu.click("advanced", None);
    menu.click("session", Some(&invalid));
    assert!(menu.message.contains("Invalid session"));
    assert_eq!(menu.setup.as_ref().unwrap().0, original);
    let session = include_str!("../../../examples/pickup/session.json");
    fs::write(&invalid, session.replace("[null, null]", "[null]")).unwrap();
    menu.click("session", Some(&invalid));
    assert_eq!(
        menu.message,
        "Invalid session. Choose a matching session file."
    );
    fs::write(&invalid, session.replace("pickup-duel", "wrong")).unwrap();
    menu.click("session", Some(&invalid));
    assert!(menu.message.contains("Invalid session"));
    assert_eq!(menu.setup.as_ref().unwrap().0, original);
    assert!(menu.recent.is_empty());
    menu.click("session", Some(Path::new("examples/pickup/session.json")));
    assert!(key(&mut menu, "Enter"));
    menu.play(|_, mut game, _, presented| {
        assert_eq!(game.frame(), 0);
        assert_eq!(game.draw(&[Some(1), Some(2)]).unwrap().len(), 2);
        *presented = true;
        Ok(false)
    })
    .unwrap();
    menu.back("");
    key(&mut menu, "reset");
    assert_eq!(menu.recent.len(), 1);
    assert_eq!(menu.recent[0].path, cart);
    assert_eq!(menu.recent[0].label, "A game.AXROM");
    key(&mut menu, "Down");
    fs::write(&cart, b"replaced").unwrap();
    assert!(!key(&mut menu, "Enter"));
    assert_eq!(menu.message, rejected);
    assert!(menu.recent.is_empty());
    for pool in [Pool::Resident, Pool::Temporary, Pool::PlannedGraphics] {
        assert_eq!(budgets.usage(pool).live, 0);
    }
    fs::remove_dir_all(root).unwrap();
}

impl Launcher<'_> {
    // Stand in for the desktop's first presentation in library action tests.
    pub(super) fn play_to_frame(&mut self) {
        self.play(|_, _, _, presented| {
            *presented = true;
            Ok(false)
        })
        .unwrap();
    }

    #[cfg(windows)]
    pub(crate) fn check_report_keys(&self) {
        // Check the Luau requests without writing to the system clipboard.
        for (key, want) in [("F4", "copy_report"), ("Enter", "back")] {
            let (action, _) = self.dispatch(key, [-1.; 2]).unwrap();
            assert!(matches!(action, Value::String(s) if s.as_bytes().as_ref()==want.as_bytes()));
        }
    }

    pub(crate) fn shows(&self, text: &str) -> bool {
        let rows = self.dispatch("paint", [-1.; 2]).unwrap().1.unwrap();
        rows.sequence_values::<Table>()
            .any(|row| row.unwrap().get::<String>(5).unwrap().contains(text))
    }

    pub(crate) fn button(&self, id: &str) -> Option<Table> {
        let rows = self.dispatch("paint", [-1.; 2]).unwrap().1.unwrap();
        rows.sequence_values::<Table>()
            .map(|r| r.unwrap())
            .find(|row| row.get::<String>("id").is_ok_and(|name| name == id))
    }

    // Exercise the real pointer handler without pinning diagnostics to row positions.
    pub(crate) fn click(&mut self, id: &str, file: Option<&Path>) {
        let row = self
            .button(id)
            .unwrap_or_else(|| panic!("missing button {id}"));
        let point = [
            row.get::<f64>(1).unwrap() + 5.,
            row.get::<f64>(2).unwrap() + 5.,
        ];
        for event in ["down", "up"] {
            assert!(
                !self
                    .action(event, point, |kind| {
                        assert_eq!(
                            kind,
                            match id {
                                "open" => Choice::Cartridge,
                                "session" => Choice::Session,
                                _ => Choice::Recording,
                            }
                        );
                        Ok(file.map(PathBuf::from))
                    })
                    .unwrap()
            );
        }
    }

    pub(crate) fn system_handler(&mut self, body: &str) {
        let (vm, self_handler) = HostVm::system(&format!("return function() {body} end")).unwrap();
        self.vm = std::rc::Rc::new(vm);
        self.handler = self_handler;
    }
}

#[test]
fn system_failure_is_fatal() {
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    for body in [
        "error('Choose a regular local file.')",
        "return 'unknown'",
        "return 0",
    ] {
        menu.system_handler(body);
        assert!(matches!(
            menu.event("Enter", [-1.; 2], |_| unreachable!()),
            Err(SystemFailure)
        ));
    }
}

#[test]
fn peer_actions() {
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    let path = std::env::temp_dir().join(format!("peer-menu-{}.axrom", std::process::id()));
    build(Path::new("examples/pickup"))
        .unwrap()
        .publish(&path)
        .unwrap();
    menu.select(path.clone()).unwrap();
    fs::remove_file(path).unwrap();
    menu.session(Path::new("examples/pickup/session.json"))
        .unwrap();
    let request = |event, y| menu.dispatch(event, [32., y]).unwrap().0;
    request("reset", 0.);
    request("Up", 0.);
    request("Up", 0.);
    assert!(request("Enter", 0.).is_nil()); // Advanced
    for _ in 0..4 {
        request("Down", 0.);
    }
    assert_eq!(
        request("Enter", 0.)
            .as_string()
            .unwrap()
            .as_bytes()
            .as_ref(),
        b"host"
    );
    request("down", 112.);
    request("blur", 0.);
    assert!(request("up", 112.).is_nil());
    request("down", 112.);
    assert_eq!(
        request("up", 112.).as_string().unwrap().as_bytes().as_ref(),
        b"host"
    );
    menu.recording = Some("first.bin".into());
    key(&mut menu, "Escape");
    menu.click("advanced", None);
    menu.click("seat", None);
    menu.click("late", None);
    for event in ["1", "7", "9"] {
        assert!(!key(&mut menu, event));
    }
    assert_eq!(
        (menu.owners.as_slice(), menu.late),
        (&[1, 0][..], Some(179))
    );
    assert!(menu.recording.is_none());
    assert!(!menu.paint(&budgets).unwrap().0.is_empty());
    for _ in 0..3 {
        key(&mut menu, "Backspace");
    }
    assert_eq!(menu.late, None);
    // The same bundled handler exposes Join only in the invited role.
    // Inspect requests, never launch another test executable or open a window.
    menu.owner = 1;
    let action = |event, y| menu.dispatch(event, [32., y]).unwrap().0;
    action("reset", 0.);
    assert_eq!(
        action("Enter", 0.).as_string().unwrap().as_bytes().as_ref(),
        b"join"
    );
    action("down", 63.);
    assert_eq!(
        action("up", 63.).as_string().unwrap().as_bytes().as_ref(),
        b"join"
    );
    // Local play has no published port and must not consume the Join role.
    crate::ax_compile_worker();
    menu.play(|_, game, _, _| {
        assert_eq!(game.frame(), 0);
        Ok(false)
    })
    .unwrap();
    assert!(menu.owner != 0 && !menu.waiting && !menu.close);
    // A solo setup leaves only local play in either role.
    menu.setup.as_mut().unwrap().0.teams.truncate(1);
    for invited in [true, false] {
        menu.owner = u8::from(invited);
        menu.dispatch("reset", [-1.; 2]).unwrap();
        menu.dispatch("down", [32., 126.]).unwrap();
        assert!(menu.dispatch("up", [32., 126.]).unwrap().0.is_nil());
        let play = menu.dispatch("Enter", [-1.; 2]).unwrap().0;
        assert_eq!(play.as_string().unwrap().as_bytes().as_ref(), b"play");
    }
    menu.session(Path::new("examples/pickup/session.json"))
        .unwrap();
    menu.waiting = true;
    menu.owner = 0;
    assert!(!key(&mut menu, "Escape"));
    assert!(menu.owner == 0 && !menu.waiting && menu.connection.is_none());
    key(&mut menu, "Escape");
    assert!(menu.selected.is_none() && menu.setup.is_none() && !menu.waiting);
    assert!(menu.owners.is_empty());
    assert_eq!(budgets.usage(Pool::Resident).live, 0);
}
#[test]
fn choose_nonconsecutive_seats_before_inviting() {
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let rom = dir.path().join("friends.axrom");
    fs::write(dir.path().join("ax.toml"),
        "entry='main.luau'\ncontract=1\nactions=[['move','button']]\n[modes]\npickup-duel=[[2,1,1]]\nrace=[[3],[4],[16]]\n").unwrap();
    fs::write(dir.path().join("main.luau"), START_GAME).unwrap();
    build(dir.path()).unwrap().publish(&rom).unwrap();
    let path = dir.path().join("session.json");
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    let click = |menu: &mut Launcher<'_>, x, y| {
        for e in ["down", "up"] {
            menu.action(e, [x, y], |_| unreachable!()).unwrap();
        }
    };
    for n in [3, 4, 16] {
        let session = serde_json::json!({"version":1, "mode":"race", "player_count":n,
            "slots":(1..=n).collect::<Vec<_>>(), "teams":vec![();n],
            "starting_saves":vec![();n],"seed":2,"params":{}});
        fs::write(&path, session.to_string()).unwrap();
        for invited in [false, true] {
            menu.owner = u8::from(invited);
            menu.select(rom.clone()).unwrap();
            menu.session(&path).unwrap();
            menu.dispatch("reset", [-1.; 2]).unwrap();
            let mut old = menu.owners.clone();
            if n == 16 {
                assert_eq!(old, [0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3]);
                assert!(menu.button("play").is_none());
            }
            if !invited {
                menu.click("advanced", None);
            }
            menu.click("party", None);
            assert!(!menu.paint(&budgets).unwrap().0.is_empty());
            click(&mut menu, 32., 55.);
            if n == 16 {
                menu.click("3", None);
                assert!(menu.button("apply").is_none() && menu.shows("Console 2"));
            }
            menu.action("Escape", [-1.; 2], |_| unreachable!()).unwrap();
            assert_eq!(menu.owners, old);
            menu.click("party", None);
            click(&mut menu, 32., 55.);
            let last = if n == 16 { 16 } else { 3 };
            click(
                &mut menu,
                if n == 16 { 260. } else { 32. },
                if n == 16 { 188. } else { 77. },
            );
            click(&mut menu, 32., 213.);
            old[1] = 1;
            old[last - 1] = 0;
            assert_eq!(menu.owners, old);
            assert!(menu.shows("Network seats"));
            if !invited {
                assert!(menu.button("host").is_some());
                menu.click("return", None);
            }
            assert!(menu.shows(if invited { "Join" } else { "Play with friends" }));
            if n == 4 && !invited {
                menu.click("friends", None);
                menu.click("party", None);
                click(&mut menu, 32., 12.);
                click(&mut menu, 32., 213.);
                assert_eq!(menu.owners, [0, 0, 1, 2]);
                menu.click("players", None);
                // Guests 3 and 4 choose their own names and devices.
                assert!(menu.button("3").is_none());
                menu.click("2", None);
                enter(&mut menu, "Piper");
                menu.click("assign", None);
                menu.click("1", None);
                menu.click("2", None);
                menu.click("return", None);
                menu.click("done", None);
                assert_eq!(&menu.controls[..4], &[2, 1, 3, 4]);
                assert_eq!(menu.owners, [0, 0, 1, 2]);
                menu.click("return", None);
                // Both ends retain the desktop invitation after a seed mismatch.
                menu.invitation.roster = menu.owners.clone();
                menu.back("Seeds differ.");
                menu.select(rom.clone()).unwrap();
                menu.session(&path).unwrap();
                assert_eq!(menu.owners, [0, 0, 1, 2]);
                // The third Console can correct a wrong player count without
                // publishing a port or re-entering the host's seat selection.
                menu.owner = 2;
                menu.session(Path::new("examples/pickup/session.json"))
                    .unwrap();
                click(&mut menu, 32., 63.);
                assert!(!menu.waiting && menu.pending.is_none());
                menu.session(&path).unwrap();
                assert_eq!(menu.owners, [0, 0, 1, 2]);
                assert_eq!(crate::direct::local_seats(&menu.owners, menu.owner), [4]);
                // Host disconnected before Join. A recording for seat 4
                // cannot be reused as interleaved inputs for seats 1 and 2.
                menu.recording = Some("right.bin".into());
                menu.cancel("Host disconnected.");
                assert_eq!(crate::direct::local_seats(&menu.owners, menu.owner), [1, 2]);
                assert!(menu.recording.is_none());
            }
        }
    }
}

#[test]
fn graphics_errors_on_return_to_library() {
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    for (reason, hint) in [
        ("frame_memory", "game's graphics memory limit"),
        ("target_memory", "smaller window"),
        ("bitmap_staging", "smaller window"),
    ] {
        let error = crate::Failure::new(6, "unsupported", reason, "graphics").phase("presentation");
        for text in [play_message(&error), peer_message(&error)] {
            menu.back(text);
            key(&mut menu, "reset");
            assert!(menu.shows(hint));
        }
    }
}

#[test]
fn audio_stops_name_the_operation_without_private_detail() {
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    for (fault, operation) in [
        (crate::Failure::host("audio_memory", "audio"), "mixer"),
        (crate::Failure::host("audio_memory", "trackers"), "tracker"),
        (crate::Failure::rom("tracker_decode", "trackers"), "decode"),
    ] {
        assert!(peer_recovery(&fault, true, 1, None).is_none());
        let reason = fault.reason;
        menu.finish_play(Err(fault.detail("PRIVATE track".into()).into()));
        let rows = menu.report.join("\n");
        assert!(rows.contains(operation) && rows.contains(reason), "{rows}");
        assert!(rows.contains("author") && !rows.contains("PRIVATE") && !rows.contains("Linked"));
        assert!(menu.report.iter().all(|s| s.len() <= 56));
    }
}

#[test]
fn peer_stops_keep_the_failed_step_and_let_the_room_handle_disconnects() {
    for (reason, operation) in [
        ("peer_history", "history"),
        ("peer_checkpoint", "checkpoint"),
        ("peer_sync", "synchronize"),
        ("peer_stall", "advance"),
    ] {
        let failure = crate::Failure::host(reason, "peer")
            .at(42)
            .detail("PRIVATE room".into());
        for private in [true, false] {
            assert!(
                peer_recovery(&failure, private, 0, Some(40)).is_none(),
                "{reason}"
            );
        }
        let rows = stop_report(&failure, &[0x23; 32], &Diagnostics::player());
        let report = rows.join("\n");
        for expected in [
            reason,
            operation,
            "play   tick 42",
            "ROM 232323232323",
            "session",
        ] {
            assert!(report.contains(expected), "{report}");
        }
        assert!(!report.contains("Linked") && !report.contains("PRIVATE"));
        assert!(rows.iter().all(|s| s.len() <= 56));
    }
    for reason in [
        "peer_io",
        "peer_timeout",
        "peer_disconnected",
        "window_closed",
    ] {
        let fault = crate::Failure::host(reason, "peer");
        assert!(
            peer_recovery(&fault, true, 1, Some(40))
                .unwrap()
                .contains("Rejoin")
        );
        assert_eq!(
            peer_recovery(&fault, false, 0, None),
            Some(peer_message(&fault))
        );
    }
    for reason in ["incompatible_setup", "incompatible_context"] {
        let fault = crate::Failure::input(reason, "peer");
        assert_eq!(
            peer_recovery(&fault, true, 1, None),
            Some(peer_message(&fault))
        );
    }
}

#[test]
fn peer_schema_message() {
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    let schema = crate::ActionSchema::new(&[ax_core::input::Action {
        name: "move",
        kind: ax_core::input::ActionKind::Button,
    }])
    .unwrap();
    let good = r#"{"version":1,"actions":[{"name":"move","kind":"button"}]}"#;
    for (bad, field) in [
        (good.replace("move", "jump"), "actions[0].name"),
        (good.replace("button", "scalar"), "actions[0].kind"),
        (good.replace("button", "bad"), "actions"),
        (String::new(), "input_schema"),
    ] {
        let error = input::schema_bytes(bad.as_bytes(), &schema).unwrap_err();
        assert_eq!(error.field, field);
        menu.back(peer_message(&error));
        assert!(
            menu.message.contains("schema.json"),
            "{}: {}",
            field,
            menu.message
        );
        let rows = menu.dispatch("paint", [-1.; 2]).unwrap().1.unwrap();
        assert!(
            rows.sequence_values::<Table>()
                .any(|row| row.unwrap().get::<String>(5).unwrap() == menu.message)
        );
        let (quads, _) = menu.paint(&budgets).unwrap();
        assert!(quads.iter().any(|q| q.clip[1] == 225
            && q.dst[2..] == [8, 8]
            && matches!(q.image, ax_graphics::canvas::Image::Glyph(2, 33..=126))));
    }
    let dir = std::env::temp_dir().join(format!("peer-schema-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("seat.bin");
    assert!(
        read_recording(&file, &budgets, 1)
            .err()
            .unwrap()
            .contains("schema.json")
    );
    fs::write(dir.join("schema.json"), good).unwrap();
    assert!(
        read_recording(&file, &budgets, 1)
            .err()
            .unwrap()
            .contains("seat recording")
    );
    for bytes in [
        vec![0],
        vec![255; crate::Sample::BYTE_LEN],
        vec![0; crate::Sample::BYTE_LEN],
    ] {
        fs::write(&file, &bytes).unwrap();
        let (json, recording, _hold) = read_recording(&file, &budgets, 1).unwrap();
        let source = input::schema_bytes(&json, &schema).unwrap();
        let decoded = input::decode(&recording, &schema, &source, 1, 1);
        if bytes == [0; crate::Sample::BYTE_LEN] {
            decoded.unwrap();
        } else {
            assert!(peer_message(&decoded.unwrap_err()).contains("seat recording"));
        }
    }
    fs::remove_dir_all(dir).unwrap();
    assert!(peer_message(&crate::Failure::host("peer_io", "peer")).contains("Connection error"));
    assert!(peer_message(&crate::Failure::host("device_error", "display")).contains("display"));
}

#[test]
fn peer_cancel_owner() {
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    for invited in [false, true] {
        menu.owner = u8::from(invited);
        menu.waiting = true;
        assert_eq!(
            menu.dispatch("Escape", [-1.; 2])
                .unwrap()
                .0
                .as_string()
                .unwrap()
                .as_bytes()
                .as_ref(),
            if invited {
                b"close".as_slice()
            } else {
                b"cancel"
            }
        );
        menu.event("down", [32., 120.], |_| unreachable!()).unwrap();
        menu.event("up", [32., 120.], |_| unreachable!()).unwrap();
        assert_eq!(menu.close, invited);
        assert!(!menu.waiting && menu.owner == 0 && menu.connection.is_none());
    }
}
#[test]
fn multi_action_peer() {
    crate::ax_compile_worker();
    let budgets = Budgets::new(32 << 20);
    let root = std::env::temp_dir().join(format!("peer-pulse-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let cart = root.join("pulse.axrom");
    build(Path::new("examples/pulse"))
        .unwrap()
        .publish(&cart)
        .unwrap();
    let recording = root.join("seat.bin");
    fs::write(&recording, vec![0; 36_000 * crate::Sample::BYTE_LEN]).unwrap();
    let mut menu = Launcher::new(&budgets).unwrap();
    for invited in [false, true] {
        menu.select(cart.clone()).unwrap();
        menu.owner = u8::from(invited);
        let start = if invited { "join" } else { "host" };
        if !invited {
            menu.click("advanced", None);
        }
        menu.click(start, None);
        assert!(menu.waiting_on_pipe() && menu.pending.is_some() && (menu.owner != 0) == invited);
        menu.cancel("");
        menu.owner = u8::from(invited);
        menu.click("controls", None);
        let rows = menu.dispatch("paint", [-1.; 2]).unwrap().1.unwrap();
        let labels: Vec<_> = rows
            .sequence_values::<Table>()
            .map(|row| row.unwrap().get::<String>(5).unwrap())
            .collect();
        for control in ["Pad L stick", "Arrows", "Space/Left", "/Right"] {
            assert!(labels.iter().any(|s| s.contains(control)), "{labels:?}");
        }
        assert!(!menu.action("Escape", [-1.; 2], |_| unreachable!()).unwrap());
        menu.click("advanced", None);
        menu.click("input", Some(&recording));
        let schema = root.join("schema.json");
        fs::write(&schema, b"{}").unwrap();
        menu.click(start, None);
        assert!(!menu.waiting && menu.message.contains("schema.json"));
        fs::write(schema, menu.schema().unwrap().recording_json()).unwrap();
        menu.click("late", None);
        for digit in ["3", "5", "9", "9", "6", "0"] {
            assert!(!menu.action(digit, [-1.; 2], |_| unreachable!()).unwrap());
        }
        assert_eq!(menu.late, Some(35_996));
        menu.click(start, None);
        assert!(menu.waiting_on_pipe() && menu.pending.is_some() && (menu.owner != 0) == invited);
        assert_eq!(
            budgets.usage(Pool::Temporary).live,
            36_000 * size_of::<crate::Sample>()
        );
        menu.cancel("");
        assert_eq!(menu.recording.is_some(), !invited);
        menu.back("");
        assert_eq!(budgets.usage(Pool::Temporary).live, 0);
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn retry_before_publication() {
    let budgets = Budgets::new(32 << 20);
    let root = std::env::temp_dir().join(format!("admit-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let cart = root.join("pickup.axrom");
    build(Path::new("examples/pickup"))
        .unwrap()
        .publish(&cart)
        .unwrap();
    let session = Path::new("examples/pickup/session.json");
    let original = fs::read(&cart).unwrap();
    let alternate = root.join("alternate");
    fs::create_dir(&alternate).unwrap();
    for file in ["ax.toml", "mesh.json", "round.luau"] {
        fs::copy(
            session.with_file_name(file),
            alternate.join(if file == "round.luau" {
                "main.luau"
            } else {
                file
            }),
        )
        .unwrap();
    }
    let changed = build(&alternate).unwrap();
    let bad = root.join("bad.json");
    fs::write(
        &bad,
        fs::read_to_string(session)
            .unwrap()
            .replace("pickup-duel", "unsupported"),
    )
    .unwrap();
    let mut menu = Launcher::new(&budgets).unwrap();
    for invited in [false, true] {
        menu.owner = u8::from(invited);
        menu.select(cart.clone()).unwrap();
        let start = if invited { "join" } else { "host" };
        let click = |menu: &mut Launcher<'_>, id: &str, file: Option<&Path>| {
            menu.dispatch("reset", [-1.; 2]).unwrap();
            menu.click("advanced", None);
            menu.click(id, file);
            assert_eq!(menu.owner != 0, invited);
            assert!(!menu.close);
            if !menu.waiting {
                assert!(menu.pending.is_none() && !menu.poll());
            }
            (menu.waiting, menu.message)
        };
        let previous = menu.setup.as_ref().unwrap().0.clone();
        assert_eq!(
            click(&mut menu, "session", Some(&bad)),
            (
                false,
                "Invalid session. Check the mode, player count and teams."
            )
        );
        assert_eq!(menu.setup.as_ref().unwrap().0, previous);
        click(&mut menu, "session", Some(session));
        assert!(menu.inspection.is_some());
        fs::write(&cart, changed.bytes()).unwrap();
        assert_eq!(
            click(&mut menu, start, None),
            (false, "Cartridge changed. Open it again.")
        );
        fs::write(&cart, &original).unwrap();
        if !invited {
            click(&mut menu, "seat", None);
            assert_eq!(menu.owners, [1, 0]);
        }
        let schema = root.join("schema.json");
        let recording = root.join("move.bin");
        let good = r#"{"version":1,"actions":[{"name":"move","kind":"button"}]}"#;
        fs::write(&recording, [0; crate::Sample::BYTE_LEN]).unwrap();
        click(&mut menu, "input", Some(&recording));
        for wrong in [
            good.replace("move", "jump"),
            good.replace("button", "scalar"),
            String::new(),
        ] {
            fs::write(&schema, wrong).unwrap();
            let (waiting, message) = click(&mut menu, start, None);
            assert!(!waiting && message.contains("schema.json"));
            assert_eq!(budgets.usage(Pool::Temporary).live, 0);
        }
        fs::write(&schema, good).unwrap();
        fs::write(&recording, [255; crate::Sample::BYTE_LEN]).unwrap();
        assert!(click(&mut menu, start, None).1.contains("seat recording"));
        fs::write(&recording, [0; crate::Sample::BYTE_LEN]).unwrap();
        click(&mut menu, "late", None);
        menu.action("0", [-1.; 2], |_| unreachable!()).unwrap();
        click(&mut menu, start, None);
        assert!(!menu.waiting && menu.message.contains("delayed input"));
        // Retry with a following row. Freeze the admitted bytes, not paths.
        fs::write(&recording, [0; 2 * crate::Sample::BYTE_LEN]).unwrap();
        click(&mut menu, start, None);
        assert!(menu.waiting_on_pipe() && menu.pending.is_some() && (menu.owner != 0) == invited);
        let round = &menu.pending.as_ref().unwrap().round;
        let player = menu.peer_player(Default::default(), round, None);
        assert!(player.live.menu.is_none());
        assert_eq!(player.live.rom, Some(menu.digest));
        assert!(budgets.usage(Pool::Temporary).live > 0 && menu.inspection.is_none());
        fs::remove_file(&recording).unwrap();
        fs::write(&cart, changed.bytes()).unwrap();
        menu.cancel("");
        assert!(matches!(
            menu.start(),
            Err(PlayError::Setup("Cartridge changed. Open it again."))
        ));
        fs::write(&cart, &original).unwrap();
        assert_eq!(budgets.usage(Pool::Temporary).live, 0);
        crate::ax_compile_worker();
        menu.play(|launcher, game, _, _| {
            assert_eq!(game.frame(), 0);
            let (_, mut art) = launcher.media();
            art.finish_upload();
            Ok(false)
        })
        .unwrap();
        // A local reset also reopens the selected cartridge. A missing,
        // damaged or different but valid file cannot replace the game.
        fs::remove_file(&cart).unwrap();
        assert!(menu.start().is_err());
        fs::write(&cart, b"broken").unwrap();
        assert!(menu.start().is_err());
        fs::write(&cart, changed.bytes()).unwrap();
        assert!(matches!(
            menu.start(),
            Err(PlayError::Setup("Cartridge changed. Open it again."))
        ));
        assert!(menu.inspection.is_none());
        fs::write(&cart, &original).unwrap();
        assert_eq!(menu.start().unwrap().0.frame(), 0);
        menu.back("");
        assert_eq!(budgets.usage(Pool::Resident).live, 0);
    }
    fs::remove_dir_all(root).unwrap();
}
