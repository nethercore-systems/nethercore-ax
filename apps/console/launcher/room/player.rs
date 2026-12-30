//! One explicit switch to a signed standalone Windows Console. Keep the
//! invitation in the original lobby even if the other process starts.
use super::{Invite, Launcher, Notice, Page, Receiver, Reply, Result, Stop, Task, room};
use crate::builds::{self, Error, Player};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::windows::io::AsRawHandle,
    process::Stdio,
    time::{Duration, Instant},
};

pub(super) const TAG: &str = "Copy the full dev- tag from AX GitHub Releases.";
const MANUAL: &str = "Open that Console manually. Paste the invite there.";
const FAILED: &str = "Could not pass the invite. Retry in this window.";
const TIMEOUT: Duration = Duration::from_secs(5);
const READY: [u8; 4] = *b"AXJ1";
const STAGED: [u8; 4] = *b"IDLE";
const OPEN: [u8; 4] = *b"OPEN";

fn message(error: Error) -> &'static str {
    match error {
        Error::InvalidTag => TAG,
        Error::Network | Error::Timeout => "Check your connection and try again.",
        Error::Access => "GitHub refused access. Try again later.",
        Error::Unavailable => "Release unavailable. Check the tag with the host.",
        Error::Changed => "Saved player changed. Check the Players folder.",
        Error::Storage | Error::StorageFull => "Check folder permissions and free disk space.",
        Error::Busy | Error::InUse => "Player store busy. Try again shortly.",
        Error::UnsupportedHost => "This player requires x86-64 Windows.",
        Error::Cancelled => "",
        _ => "Cannot verify this AX release. Check its source.",
    }
}

impl Launcher<'_> {
    pub(super) fn can_switch_player(&self) -> bool {
        // Only a standalone desktop opens an owner profile.
        self.progress.is_some()
            && self.lobby.guest.is_some()
            && matches!(self.lobby.page, Page::Join)
            && !self.waiting
    }

    pub(super) fn choose_player(&mut self, tag: String) -> Result<()> {
        if !self.can_switch_player() || !builds::valid_tag(&tag) {
            return Err(TAG);
        }
        self.lobby.page = Page::Player(tag);
        Ok(())
    }

    pub(super) fn open_player(
        &mut self,
        prepare: impl FnOnce(&str, &Stop) -> Result<Player, Error> + Send + 'static,
    ) -> Result<()> {
        let Page::Player(tag) = &self.lobby.page else {
            return Err(TAG);
        };
        if self.waiting || self.progress.is_none() {
            return Err(TAG);
        }
        let tag = tag.clone();
        let invite = self.lobby.guest.clone().ok_or(super::PASTE)?;
        self.lobby.task = Some(Task::worker(
            self.lobby.wake.clone(),
            move |stop, post, reply| {
                let result = prepare(&tag, stop)
                    .map_err(message)
                    .and_then(|player| handoff(&player, &invite, stop, post, reply));
                Notice::PlayerDone(match result {
                    Ok(()) => "Invite ready. Choose Connect in the other Console.",
                    Err(problem) => problem,
                })
            },
        )?);
        self.waiting = true;
        Ok(())
    }

    // Run before creating a window, opening a profile or starting a connection.
    // A failed or cancelled exchange must not leave an extra desktop behind.
    pub(crate) fn receive_invite(&mut self) -> Result<File> {
        let held = builds::hold_player().map_err(|_| "handoff")?;
        self.stage_invite(&mut io::stdout())?;
        Ok(held)
    }

    fn stage_invite(&mut self, output: &mut (impl AsRawHandle + Write)) -> Result<()> {
        let mut input = io::stdin();
        if self.owner != 0
            || std::env::var_os("AX_CONSOLE_INVITED").is_some()
            || std::env::var_os("AX_COMPILER_CHILD").is_some()
            || !room::pipe(&input)
            || !room::pipe(output)
        {
            return Err("handoff");
        }
        signal(output, READY)?;
        self.lobby.guest = Some(room::receive_code().map_err(|_| "handoff")?);
        self.lobby.page = Page::Join;
        signal(output, STAGED)?;
        expect(&mut input, OPEN, Instant::now() + TIMEOUT, &Stop::default())
    }
}

fn signal(pipe: &mut impl Write, marker: [u8; 4]) -> Result<()> {
    pipe.write_all(&marker)
        .and_then(|()| pipe.flush())
        .map_err(|_| "handoff")
}

fn expect(
    pipe: &mut (impl AsRawHandle + Read),
    marker: [u8; 4],
    deadline: Instant,
    stop: &Stop,
) -> Result<()> {
    let mut bytes = [0; 4];
    while !stop.cancelled() && Instant::now() < deadline {
        if crate::pipe_bytes(pipe).ok_or("handoff")? >= bytes.len() as u32 {
            pipe.read_exact(&mut bytes).map_err(|_| "handoff")?;
            if bytes == marker {
                return Ok(());
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err("handoff")
}

fn handoff(
    player: &Player,
    invite: &Invite,
    stop: &Stop,
    post: &dyn Fn(Notice) -> bool,
    reply: Receiver<Reply>,
) -> Result<()> {
    let permit = || {
        post(Notice::PlayerReady)
            && matches!(reply.recv_timeout(TIMEOUT), Ok(Reply::OpenPlayer))
            && !stop.cancelled()
    };
    if !permit() {
        return Err(FAILED);
    }
    let mut child = player
        .command()
        .arg(crate::JOIN_PLAYER)
        .env_remove("AX_COMPILER_CHILD")
        .env_remove("AX_CONSOLE_INVITED")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Cannot start this Console. Check the saved player.")?;
    let result = exchange(
        child.stdout.as_mut().unwrap(),
        child.stdin.as_mut().unwrap(),
        invite,
        stop,
        permit,
    );
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    // On Windows the acknowledged child now holds its own lease. Dropping
    // its process handle leaves it independent of the original desktop.
    result
}

fn exchange(
    output: &mut (impl AsRawHandle + Read),
    input: &mut impl Write,
    invite: &Invite,
    stop: &Stop,
    permit: impl Fn() -> bool,
) -> Result<()> {
    let deadline = Instant::now() + TIMEOUT;
    // Previous releases exit on the unknown mode without ever receiving
    // the secret. Only a current, acknowledged receiver opens a window.
    expect(output, READY, deadline, stop).map_err(|_| MANUAL)?;
    room::write_code(input, invite).map_err(|_| FAILED)?;
    expect(output, STAGED, deadline, stop).map_err(|_| FAILED)?;
    if !permit() {
        return Err(FAILED);
    }
    signal(input, OPEN).map_err(|_| FAILED)
}

#[cfg(test)]
mod tests;
