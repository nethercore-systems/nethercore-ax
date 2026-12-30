//! Provisional, transport-independent peer admission. See docs/peer-input.md.
use crate::{
    InputSession, MAX_PREDICTION,
    cartridge::{
        Artwork, Rom, RomError, SoundBank,
        budget::{Budgets, CartridgeSlot, Package},
        generation::{OpenCache, TextureCache},
    },
    game::{Checkpoint, Context, Delivery, Diagnostics, Fault, Game},
    input::{ActionSample, ActionSchema, MAX_SLOTS},
    save_slot::{self, Saves},
};
use ggrs::{Frame, NonBlockingSocket, PlayerType};
use sha2::{Digest, Sha256};
use std::io::{self, Read};
use std::rc::Rc;

/// Hash the exact stream consumed by the bounded reader, not a second open.
pub struct Hashed<R>(pub R, pub Sha256);
impl<R: Read> Read for Hashed<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1.update(&buf[..n]);
        Ok(n)
    }
}

const VERSION: u8 = 1;
const BUILD_SHA256: std::ops::Range<usize> = 11..43;
const ROM_SHA256: std::ops::Range<usize> = 43..75;
const HEADER: usize = 19;
const WINDOW: Frame = MAX_PREDICTION as Frame;
/// One canonical packet carrying a single seat for one tick.
pub const TICK_PACKET: usize = HEADER + ActionSample::BYTE_LEN;
pub const MAX_PACKET: usize = HEADER + MAX_PREDICTION * ActionSample::BYTE_LEN;

/// Trusted channel metadata for these exact bytes, never decoded from them.
/// Peer handles are scoped to one fresh session, not accounts or device IDs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Endpoint {
    pub session: u64,
    pub peer: u8,
}

pub struct Setup<'a> {
    cart: Rc<CartridgeSlot<'a, Rom<'a>>>,
    context: Context,
    seats: &'a [(u8, u8)],
    local: Endpoint,
    schema: ActionSchema,
    offer: [u8; 171],
    saves: Saves,
}

fn identity(value: &impl serde::Serialize) -> [u8; 32] {
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, value).expect("bounded declarations and integer context");
    hash.finalize().into()
}

fn check_roster(context: &Context, seats: &[(u8, u8)], local: Endpoint) -> Result<(), String> {
    if !(1..=MAX_SLOTS).contains(&seats.len())
        || seats.len() != context.teams.len()
        || seats
            .iter()
            .enumerate()
            .any(|(i, &(slot, _))| usize::from(slot) != i + 1)
        || !seats.iter().any(|&(_, owner)| owner == local.peer)
    {
        return Err("invalid peer roster".into());
    }
    Ok(())
}

/// The exact file inspected by the launcher, before a session is chosen.
/// Neither the charged slot nor its identity can be replaced independently.
pub struct Selection<'a> {
    cart: CartridgeSlot<'a, Rom<'a>>,
    digest: [u8; 32],
}

impl<'a> Selection<'a> {
    pub fn inspect(budgets: &'a Budgets, input: impl Read) -> Result<Self, RomError> {
        Self::read(budgets, input, None, None)
    }

    /// A standalone selection may open private local storage after validation.
    /// Peer installation and session validation never opt in.
    pub fn inspect_local(
        budgets: &'a Budgets,
        input: impl Read,
        open: &dyn Fn() -> Option<TextureCache>,
    ) -> Result<Self, RomError> {
        Self::read(budgets, input, None, Some(open))
    }

    fn read(
        budgets: &'a Budgets,
        input: impl Read,
        context: Option<&Context>,
        cache: OpenCache<'_>,
    ) -> Result<Self, RomError> {
        let mut cart = CartridgeSlot::new(budgets);
        let mut reader = Hashed(input, Sha256::new());
        cart.read_local(&mut reader, context, cache)?;
        Ok(Self {
            cart,
            digest: reader.1.finalize().into(),
        })
    }

    pub fn rom(&self) -> &Rom<'a> {
        self.cart.installed().unwrap()
    }

    pub fn digest(&self) -> [u8; 32] {
        self.digest
    }

    pub fn into_media(mut self) -> (SoundBank<'a>, Artwork) {
        self.cart.take_media().unwrap()
    }

    pub fn admit(self, context: &Context) -> Result<Installation<'a>, String> {
        self.rom()
            .check_session(context)
            .map_err(|e| e.to_string())?;
        Installation::admitted(self.cart, context, self.digest)
    }
}

/// Admitted local bytes, before a transport assigns owners. No Game or
/// offer exists until the trusted endpoint and roster are supplied.
pub struct Installation<'a> {
    cart: CartridgeSlot<'a, Rom<'a>>,
    context: Context,
    digest: [u8; 32],
    local_limit: usize,
    schema: ActionSchema,
    saves: Saves,
}

impl<'a> Installation<'a> {
    pub fn read(budgets: &'a Budgets, input: impl Read, context: &Context) -> Result<Self, String> {
        let file =
            Selection::read(budgets, input, Some(context), None).map_err(|e| e.to_string())?;
        Self::admitted(file.cart, context, file.digest)
    }

    /// Admit an already staged playtest cartridge. No caller-provided hash is trusted.
    pub fn staged(
        budgets: &'a Budgets,
        bytes: &Package,
        context: &Context,
    ) -> Result<Self, String> {
        let mut cart = CartridgeSlot::new(budgets);
        cart.install(|_| Ok((&bytes[..], None)), Some(context))
            .map_err(|e| e.to_string())?;
        Self::admitted(cart, context, bytes.digest())
    }

    fn admitted(
        cart: CartridgeSlot<'a, Rom<'a>>,
        context: &Context,
        digest: [u8; 32],
    ) -> Result<Self, String> {
        let rom = cart.installed().unwrap();
        let schema = rom
            .actions()
            .map_err(|e| e.to_string())?
            .ok_or("missing action schema")?;
        let local_limit = rom
            .local_player_limit(&context.mode, &schema)
            .map_err(|e| e.to_string())?;
        let context = rom.resolve_params(context).into_owned();
        Ok(Self {
            cart,
            local_limit,
            saves: vec![None; context.teams.len()],
            context,
            schema,
            digest,
        })
    }
    /// The exact settings offered to peers and passed to Game, including cartridge defaults.
    pub fn context(&self) -> &Context {
        &self.context
    }
    pub fn schema(&self) -> &ActionSchema {
        &self.schema
    }
    pub fn title(&self) -> Option<&str> {
        self.cart.installed()?.title()
    }
    pub fn rom_sha256(&self) -> &[u8] {
        &self.digest
    }
    pub fn local_limit(&self) -> usize {
        self.local_limit
    }
    pub fn slot_count(&self) -> usize {
        self.context.teams.len()
    }
    /// Bind opaque values in match order before the offer is frozen.
    pub fn set_starting_saves(&mut self, saves: Saves) -> Result<(), String> {
        save_slot::check_starting_saves(
            self.slot_count(),
            &save_slot::starting_values(&saves),
            save_slot::VERSION,
            save_slot::SLOT_BYTES,
            save_slot::SESSION_BYTES,
        )
        .map_err(|error| format!("invalid starting saves: {error:?}"))?;
        self.saves = saves;
        Ok(())
    }

    pub fn bind(
        self,
        seats: &'a [(u8, u8)],
        local: Endpoint,
        build: [u8; 32],
    ) -> Result<Setup<'a>, String> {
        check_roster(&self.context, seats, local)?;
        if seats.iter().any(|&(_, peer)| {
            seats.iter().filter(|&&(_, owner)| peer == owner).count() > self.local_limit
        }) {
            return Err("too many local players on one Console".into());
        }
        let Self {
            local_limit: _,
            cart,
            context,
            digest,
            schema,
            saves,
        } = self;
        let rom = cart.installed().unwrap();
        // Compare one exact record. No peer-controlled lengths or deserialization.
        let mut offer = [0; 171];
        offer[0] = VERSION;
        offer[1..3].copy_from_slice(&rom.contract_version().to_le_bytes());
        offer[3..11].copy_from_slice(&local.session.to_le_bytes());
        offer[BUILD_SHA256].copy_from_slice(&build);
        offer[ROM_SHA256].copy_from_slice(&digest);
        offer[75..107].copy_from_slice(&Sha256::digest(rom.source()));
        offer[107..139].copy_from_slice(&identity(&schema.declarations()));
        // Keep the offer fixed-size even with 16 full saves. A present
        // empty value has a digest, unlike an absent one.
        let progress: Vec<Option<[u8; 32]>> = saves
            .iter()
            .map(|v| v.as_ref().map(|bytes| Sha256::digest(bytes).into()))
            .collect();
        offer[139..].copy_from_slice(&identity(&(
            context.version,
            &context.mode,
            seats.len(),
            seats,
            &context.teams,
            context.seed,
            &context.params,
            progress,
        )));
        Ok(Setup {
            cart: Rc::new(cart),
            context,
            seats,
            local,
            schema,
            offer,
            saves,
        })
    }
}

impl<'a> Setup<'a> {
    /// Local inputs only. Seats are (Game slot, owning peer) in Game order.
    /// The host supplies its own compatible-build digest, not a peer's claim.
    pub fn new(
        budgets: &'a Budgets,
        bytes: &[u8],
        context: &'a Context,
        seats: &'a [(u8, u8)],
        local: Endpoint,
        build: [u8; 32],
    ) -> Result<Self, String> {
        Self::read(budgets, bytes, context, seats, local, build)
    }

    pub fn read(
        budgets: &'a Budgets,
        input: impl Read,
        context: &'a Context,
        seats: &'a [(u8, u8)],
        local: Endpoint,
        build: [u8; 32],
    ) -> Result<Self, String> {
        Installation::read(budgets, input, context)?.bind(seats, local, build)
    }

    pub fn context(&self) -> &Context {
        &self.context
    }

    pub fn offer(&self) -> &[u8] {
        &self.offer
    }

    /// Complete packaged ROM digest in the local offer, before peer agreement.
    pub fn rom_sha256(&self) -> &[u8] {
        &self.offer[ROM_SHA256]
    }

    pub fn schema(&self) -> &ActionSchema {
        &self.schema
    }

    /// Require exactly one authenticated agreement per distinct remote owner.
    pub fn agree(self, replies: &[(Endpoint, &[u8])]) -> Result<Peers<'a>, &'static str> {
        self.agree_with_companion(replies, None)
    }

    /// The host may supply one independently verified companion build.
    /// Compare complete offers, including the session and every content digest.
    pub fn agree_with_companion(
        self,
        replies: &[(Endpoint, &[u8])],
        companion: Option<[u8; 32]>,
    ) -> Result<Peers<'a>, &'static str> {
        let companion = companion.map(|digest| {
            let mut expected = self.offer;
            expected[BUILD_SHA256].copy_from_slice(&digest);
            expected
        });
        if replies.is_empty() || replies.len() >= self.seats.len() {
            return Err("invalid peer count");
        }
        let mut agreed = [false; 256];
        agreed[usize::from(self.local.peer)] = true;
        for &(from, bytes) in replies {
            let seen = &mut agreed[usize::from(from.peer)];
            if *seen
                || from.session != self.local.session
                || !self.seats.iter().any(|&(_, p)| p == from.peer)
            {
                return Err("unexpected setup sender");
            }
            if bytes != self.offer && companion.as_ref().is_none_or(|other| bytes != other) {
                return Err("incompatible peer setup");
            }
            *seen = true;
        }
        if self.seats.iter().any(|&(_, p)| !agreed[usize::from(p)]) {
            return Err("missing peer agreement");
        }
        Ok(Peers {
            setup: self,
            next: [(0, 0); MAX_SLOTS],
        })
    }
}

pub struct Peers<'a> {
    setup: Setup<'a>,
    // Strict ordered delivery, one (sequence, tick) cursor per seat, no input ring.
    next: [(u32, Frame); MAX_SLOTS],
}

#[derive(Debug)]
pub struct Batch {
    pub slot: u8,
    pub first: Frame,
    count: usize,
    samples: [ActionSample; MAX_PREDICTION],
}

impl Batch {
    pub fn samples(&self) -> &[ActionSample] {
        &self.samples[..self.count]
    }
}

impl<'a> Peers<'a> {
    /// Retain the agreed installation while packet cursors advance. No second
    /// admission, charge or mutable access to the active slot.
    pub fn cartridge(&self) -> Rc<CartridgeSlot<'a, Rom<'a>>> {
        self.setup.cart.clone()
    }

    pub fn schema(&self) -> &ActionSchema {
        &self.setup.schema
    }

    /// After Game startup a single presenter may take the media. Packet
    /// agreement, ordinals and retransmission cursors are independent of it.
    pub fn take_media(&mut self) -> Option<(SoundBank<'a>, Artwork)> {
        let media = Rc::get_mut(&mut self.setup.cart)?.take_media()?;
        self.setup.saves.clear();
        Some(media)
    }

    /// Only the agreed setup can launch. GGRS receives complete remote rows
    /// from one trusted in-process producer. Physical ownership still controls
    /// each seat in `receive`; never deserialize peer traffic into this socket.
    pub fn start(
        &self,
        socket: impl NonBlockingSocket<u8> + 'static,
        producer: u8,
    ) -> Result<(Game, InputSession<Checkpoint>), Fault> {
        self.start_with_diagnostics(socket, producer, None)
    }

    /// The local Console may collect a stop report. This observer never goes
    /// into a checkpoint or over the connection.
    pub fn start_with_diagnostics(
        &self,
        socket: impl NonBlockingSocket<u8> + 'static,
        producer: u8,
        diagnostics: Option<Diagnostics>,
    ) -> Result<(Game, InputSession<Checkpoint>), Fault> {
        let s = &self.setup;
        let roster: Vec<_> = s
            .seats
            .iter()
            .map(|&(_, peer)| {
                if peer == s.local.peer {
                    PlayerType::Local
                } else {
                    PlayerType::Remote(producer)
                }
            })
            .collect();
        let history = InputSession::new(&roster, MAX_PREDICTION, s.schema.clone(), socket)
            .map_err(|e| Fault::Host(e.to_string()))?;
        let rom = s
            .cart
            .installed()
            .ok_or_else(|| Fault::Host("peer media already taken".into()))?;
        let mut game = Game::from_rom_with_saves(
            rom,
            &s.context,
            Delivery::Live,
            &save_slot::starting_values(&s.saves),
            diagnostics,
        )?;
        game.trace_inputs()?;
        Ok((game, history))
    }

    fn seat(&self, slot: u8, peer: u8) -> Result<usize, &'static str> {
        self.setup
            .seats
            .iter()
            .position(|&pair| pair == (slot, peer))
            .ok_or("unassigned peer slot")
    }

    /// Retain the returned bytes for retransmission; never resample a retry.
    pub fn encode(
        &mut self,
        slot: u8,
        first: Frame,
        source: &ActionSchema,
        samples: &[ActionSample],
    ) -> Result<Vec<u8>, &'static str> {
        let mut bytes = Vec::new();
        self.append(slot, first, source, samples, &mut bytes)?;
        Ok(bytes)
    }

    /// Append one complete #29 packet per seat without allocating per seat.
    pub fn encode_tick(
        &mut self,
        slots: &[u8],
        tick: Frame,
        source: &ActionSchema,
        row: &[ActionSample],
    ) -> Result<Vec<u8>, &'static str> {
        if row.len() != slots.len() || !(1..=MAX_SLOTS).contains(&slots.len()) {
            return Err("invalid local row");
        }
        let mut bytes = Vec::with_capacity(slots.len() * TICK_PACKET);
        let before = self.next;
        for (&slot, sample) in slots.iter().zip(row) {
            if let Err(error) =
                self.append(slot, tick, source, std::slice::from_ref(sample), &mut bytes)
            {
                self.next = before;
                return Err(error);
            }
        }
        Ok(bytes)
    }

    fn append(
        &mut self,
        slot: u8,
        first: Frame,
        source: &ActionSchema,
        samples: &[ActionSample],
        bytes: &mut Vec<u8>,
    ) -> Result<(), &'static str> {
        let local = self.setup.local;
        let i = self.seat(slot, local.peer)?;
        let (seq, tick) = self.next[i];
        if source != self.schema()
            || first != tick
            || !(1..=MAX_PREDICTION).contains(&samples.len())
        {
            return Err("invalid local batch");
        }
        let end = first
            .checked_add(samples.len() as Frame)
            .ok_or("tick exhausted")?;
        bytes.reserve(HEADER + samples.len() * ActionSample::BYTE_LEN);
        bytes.push(VERSION);
        bytes.extend(local.session.to_le_bytes());
        bytes.push(slot);
        bytes.extend(seq.to_le_bytes());
        bytes.extend(first.to_le_bytes());
        bytes.push(samples.len() as u8);
        for &sample in samples {
            bytes.extend(
                self.schema()
                    .bind(sample)
                    .map_err(|_| "invalid local sample")?
                    .to_le_bytes(),
            );
        }
        self.next[i] = (seq + 1, end);
        Ok(())
    }

    /// `frame` is the host's next forward tick, not a peer timestamp or a replay cursor.
    pub fn receive(
        &mut self,
        from: Endpoint,
        frame: Frame,
        bytes: &[u8],
    ) -> Result<Batch, &'static str> {
        let (h, payload) = bytes.split_first_chunk::<HEADER>().ok_or("short packet")?;
        let local = self.setup.local;
        if h[0] != VERSION
            || h[1..9] != local.session.to_le_bytes()
            || from.session != local.session
            || from.peer == local.peer
        {
            return Err("wrong version, session or sender");
        }
        let slot = h[9];
        let i = self.seat(slot, from.peer)?;
        let count = usize::from(h[18]);
        if !(1..=MAX_PREDICTION).contains(&count) || payload.len() != count * ActionSample::BYTE_LEN
        {
            return Err("invalid batch length");
        }
        let seq = u32::from_le_bytes(h[10..14].try_into().unwrap());
        let first = Frame::from_le_bytes(h[14..18].try_into().unwrap());
        let end = first.checked_add(count as Frame).ok_or("tick exhausted")?;
        if (seq, first) != self.next[i]
            || frame < 0
            || first < frame - WINDOW
            || end - 1 > frame.saturating_add(WINDOW)
        {
            return Err("unexpected sequence or tick range");
        }
        let mut samples = [ActionSample::default(); MAX_PREDICTION];
        for (out, raw) in samples
            .iter_mut()
            .zip(payload.as_chunks::<{ ActionSample::BYTE_LEN }>().0)
        {
            *out = self
                .schema()
                .bind(ActionSample::read(raw))
                .map_err(|_| "invalid peer sample")?;
        }
        // Nonempty batches: sequence cannot outgrow the checked signed tick.
        self.next[i] = (seq + 1, end);
        Ok(Batch {
            slot,
            first,
            count,
            samples,
        })
    }
}
