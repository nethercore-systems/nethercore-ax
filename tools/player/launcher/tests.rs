use super::*;
use crate::Pool;
use ax_bench::cartridge::export::build;

fn key(menu: &mut Launcher<'_>, name: &str) -> bool {
    menu.event(name, [-1.; 2], |_| panic!("unexpected file request"))
        .unwrap()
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
                assert!(!session);
                Ok(Some(cart.clone()))
            })
            .unwrap()
    );
    assert!(menu.recent.is_empty());
    assert!(menu.start().is_err());
    let invalid = root.join("wrong session.json");
    fs::write(&invalid, vec![b' '; input::JSON_LIMIT + 1]).unwrap();
    assert!(
        !menu
            .event("Enter", point, |_| Ok(Some(invalid.clone())))
            .unwrap()
    );
    assert!(menu.message.contains("Invalid session") && menu.start().is_err());
    let session = include_str!("../../../examples/pickup/session.json");
    fs::write(&invalid, session.replace("[null, null]", "[null]")).unwrap();
    assert!(
        !menu
            .event("Enter", point, |_| Ok(Some(invalid.clone())))
            .unwrap()
    );
    assert_eq!(
        menu.message,
        "Invalid session. Choose a matching session file."
    );
    let wrong = session.replace("pickup-duel", "wrong");
    fs::write(&invalid, wrong).unwrap();
    assert!(!menu.event("Enter", point, |_| Ok(Some(invalid))).unwrap());
    assert!(key(&mut menu, "Enter"));
    assert!(menu.start().is_err() && menu.recent.is_empty());
    key(&mut menu, "Down");
    assert!(
        !menu
            .event("Enter", point, |session| {
                assert!(session);
                Ok(Some("examples/pickup/session.json".into()))
            })
            .unwrap()
    );
    assert!(key(&mut menu, "Enter"));
    let (mut game, _) = menu.start().unwrap();
    assert_eq!(game.frame(), 0);
    assert_eq!(game.draw(&[Some(1), Some(2)]).unwrap().len(), 2);
    drop(game);
    menu.back("");
    key(&mut menu, "reset");
    assert_eq!(menu.recent, std::slice::from_ref(&cart));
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
    pub(crate) fn system_handler(&mut self, body: &str) {
        (self.vm, self.handler) = HostVm::system(&format!("return function() {body} end")).unwrap();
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
