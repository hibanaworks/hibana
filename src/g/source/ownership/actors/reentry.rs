//! Construction-only knowledge of resource-dependent reentry. Temporary and
//! permanent resource departures both require permission for another visit.
//! Independent par components stay independent.
//! The workspace below is compiler scratch, never resident protocol state.

use super::super::{
    Arm, At, Atom, Context, EndpointKey, EndpointKind, Evaluation, Message, Payload, Query, Scope,
    Scratch, Selection, Source,
};
use super::{ActorChoice, ActorImage, ActorPair, ActorRef};
use crate::g::{ProgramShape, source::SourceActors};

const ACTOR_COUNT: usize = u8::MAX as usize + 1;
const ACTOR_WORDS: usize = ACTOR_COUNT / u64::BITS as usize;
const ACTOR_ROOTS: [u8; ACTOR_COUNT] = {
    let mut roots = [0; ACTOR_COUNT];
    let mut actor = 0;
    while actor < ACTOR_COUNT {
        roots[actor] = actor as u8;
        actor += 1;
    }
    roots
};

#[cfg(kani)]
#[path = "reentry/kani.rs"]
mod kani;

#[cfg(all(test, hibana_repo_tests))]
#[path = "reentry/tests.rs"]
mod tests;

#[cfg(all(test, hibana_repo_tests))]
#[path = "reentry/entry_owners_tests.rs"]
mod entry_owners_tests;

#[cfg(hibana_profile)]
pub(super) const fn conflict<const S: usize, const E: usize, const D: usize>(
    source: &Source<'_>,
    image: &ActorImage<E, D>,
    facts: &Scratch<S, E>,
) -> Option<(usize, EndpointKey)> {
    with_source_capacity!(source.event_count(), |WORK| Checker::<WORK>::conflict(
        source, image, facts
    ))
}

// A separate constant checks the rolls whose first source event belongs to
// its interval. All obligations use the same ownership and source indexes.
macro_rules! reentry_intervals {
    ($($part:ident => $index:literal),+ $(,)?) => {
        $(const $part: bool = Self::reentry_interval($index, Self::REENTRY_INTERVALS);)+
        const REENTRY_INTERVALS: usize = [$($index),+].len();

        pub(in crate::g::source) const REENTRY_KNOWLEDGE: bool =
            true $(&& Self::$part)+;
    };
}

impl<Steps: ProgramShape, const CAPACITY: usize> SourceActors<Steps, CAPACITY> {
    const REENTRY_CHECKER: Option<Checker<'static, CAPACITY>> = match &Self::OWNERSHIP {
        Ok(Some(ownership)) => Some(Checker::validated(
            &Steps::SOURCE_NODE,
            &ownership.actors,
            ownership.facts,
        )),
        Ok(None) => None,
        Err(error) => crate::g::diagnostic_message::panic_diagnostic(
            crate::g::ProjectionDiagnostic::from_ownership_error(*error),
        ),
    };

    const fn reentry_interval(index: usize, count: usize) -> bool {
        match &Self::REENTRY_CHECKER {
            Some(checker) => {
                let width = checker.root.event_count().div_ceil(count);
                checker
                    .conflict_in((index * width, (index + 1) * width))
                    .is_none()
            }
            None => true,
        }
    }

    reentry_intervals!(
        REENTRY_0 => 0, REENTRY_1 => 1, REENTRY_2 => 2, REENTRY_3 => 3,
        REENTRY_4 => 4, REENTRY_5 => 5, REENTRY_6 => 6, REENTRY_7 => 7,
        REENTRY_8 => 8, REENTRY_9 => 9, REENTRY_10 => 10, REENTRY_11 => 11,
        REENTRY_12 => 12, REENTRY_13 => 13, REENTRY_14 => 14, REENTRY_15 => 15,
    );
}

struct Checker<'a, const E: usize> {
    root: &'a Source<'a>,
    events: &'a [ActorPair],
    decisions: &'a [ActorChoice],
    query: Query<'a>,
    messages: &'a [Option<Message>],
    // Nearest route and nearest forward-order exclusion, respectively.
    event_scopes: [(u16, u16); E],
    scopes: [(Scope, u16, u16); E],
    // Source-order Endpoint transfers only. Branch presence and actor binding
    // are still checked at each candidate; this index never selects a path.
    next_transfer: [u16; E],
    first_transfer: u16,
    transfer_events: [u16; E],
    transfer_offsets: [usize; ACTOR_COUNT + 1],
    // Source ordinals sorted within each role's range. Candidates still
    // compare full endpoint keys, including their components.
    use_events: [[u16; 3]; E],
    use_offsets: [usize; ACTOR_COUNT + 1],
    actor_bound: usize,
}

struct Body<'a> {
    source: &'a Source<'a>,
    start: usize,
    key: EndpointKey,
    entry_owners: &'a EntryOwners,
}

#[derive(Clone, Copy)]
struct EntryOwner {
    component: u16,
    actor: u8,
}

// Scratch for one roll under its selected ancestors. A slot is only a cache:
// full component/role equality is required, and a collision is a cache miss.
// This does not add ownership facts or retain any protocol state.
struct EntryOwners {
    roles: [Option<EntryOwner>; ACTOR_COUNT],
}

impl EntryOwners {
    const EMPTY: Self = Self {
        roles: [None; ACTOR_COUNT],
    };

    const fn insert(&mut self, key: EndpointKey, actor: u8) {
        self.roles[key.role as usize] = Some(EntryOwner {
            component: key.component,
            actor,
        });
    }

    const fn get(&self, key: EndpointKey) -> Option<u8> {
        match self.roles[key.role as usize] {
            Some(entry) if entry.component == key.component => Some(entry.actor),
            _ => None,
        }
    }
}

enum Transfer {
    Selected { sender: u8, receiver: u8 },
    ExcludedUntil(usize),
}

#[cfg(any(kani, all(test, hibana_repo_tests)))]
const fn wire_events<const E: usize>(source: &Source<'_>) -> [Option<Message>; E] {
    assert!(!source.has_delegation() && source.event_count() <= E);
    let mut messages = [None; E];
    let mut event = 0;
    while event < source.event_count() {
        messages[event] = Some(source.message_at(event));
        event += 1;
    }
    messages
}

impl<const E: usize> Checker<'_, E> {
    #[cfg(hibana_profile)]
    #[inline(never)]
    const fn conflict<const S: usize, const ROWS: usize, const D: usize>(
        source: &Source<'_>,
        image: &ActorImage<ROWS, D>,
        facts: &Scratch<S, ROWS>,
    ) -> Option<(usize, EndpointKey)> {
        Self::validated(source, image, facts).conflict_in((0, source.event_count()))
    }

    const fn validated<'a, const S: usize, const ROWS: usize, const D: usize>(
        source: &'a Source<'a>,
        image: &'a ActorImage<ROWS, D>,
        facts: &'a Scratch<S, ROWS>,
    ) -> Checker<'a, E> {
        if source.event_count() != image.event_len || facts.event_len != image.event_len {
            panic!("reentry source, ownership facts and actor image disagree");
        }
        let decisions = image.choices.split_at(image.choice_len).0;
        let events = image.event_actors();
        let query = Query::from_facts(source, facts, facts.event_len + 1)
            .with_projected_actors((events, decisions));
        let messages = facts.events.split_at(facts.event_len).0;
        Self::new(source, (events, decisions), (query, messages))
    }

    const fn conflict_in(&self, interval: (usize, usize)) -> Option<(usize, EndpointKey)> {
        self.nested(self.root, 0, &mut [None; E], interval)
    }

    const fn new<'a>(
        source: &'a Source<'a>,
        (events, decisions): (&'a [ActorPair], &'a [ActorChoice]),
        (query, messages): (Query<'a>, &'a [Option<Message>]),
    ) -> Checker<'a, E> {
        assert!(events.len() <= E);
        let mut checker = Checker {
            root: source,
            events,
            decisions,
            query,
            messages,
            event_scopes: [(0, 0); E],
            scopes: [(
                Scope {
                    start: 0,
                    split: 0,
                    stop: 0,
                },
                0,
                0,
            ); E],
            next_transfer: [u16::MAX; E],
            first_transfer: u16::MAX,
            transfer_events: [0; E],
            transfer_offsets: [0; ACTOR_COUNT + 1],
            use_events: [[0; 3]; E],
            use_offsets: [0; ACTOR_COUNT + 1],
            actor_bound: 1,
        };
        let mut choice = 0;
        while choice < decisions.len() {
            let row = decisions[choice];
            checker.include_actor_bound(row.left);
            checker.include_actor_bound(row.right);
            choice += 1;
        }
        checker.index_scopes(source, 0, (0, 0));
        let mut event = events.len();
        while event > 0 {
            event -= 1;
            checker.include_actor_bound(events[event].sender);
            checker.include_actor_bound(events[event].receiver);
            checker.next_transfer[event] = checker.first_transfer;
            if let Payload::Endpoint(key) = checker.message_at(event).payload {
                checker.first_transfer = event as u16;
                checker.transfer_offsets[key.role as usize] += 1;
            }
        }
        if checker.first_transfer != u16::MAX {
            checker.index_uses();
        }
        checker
    }

    const fn use_roles(message: Message) -> [Option<u8>; 3] {
        [
            Some(message.from.role),
            Some(message.to.role),
            match message.payload {
                Payload::Endpoint(key) => Some(key.role),
                Payload::Wire { .. } => None,
            },
        ]
    }

    const fn index_uses(&mut self) {
        let mut event = 0;
        while event < self.events.len() {
            let roles = Self::use_roles(self.message_at(event));
            let mut side = 0;
            while side < roles.len() {
                if let Some(role) = roles[side] {
                    self.use_offsets[role as usize] += 1;
                }
                side += 1;
            }
            event += 1;
        }
        let mut role = 0;
        let mut total = 0;
        let mut transfers = 0;
        while role < ACTOR_COUNT {
            total += self.use_offsets[role];
            self.use_offsets[role] = total;
            transfers += self.transfer_offsets[role];
            self.transfer_offsets[role] = transfers;
            role += 1;
        }
        self.use_offsets[ACTOR_COUNT] = total;
        self.transfer_offsets[ACTOR_COUNT] = transfers;
        // Filling from the end leaves each bucket's lower bound in its offset.
        while event > 0 {
            event -= 1;
            let roles = Self::use_roles(self.message_at(event));
            if let Some(role) = roles[2] {
                let slot = &mut self.transfer_offsets[role as usize];
                *slot -= 1;
                self.transfer_events[*slot] = event as u16;
            }
            let mut side = 0;
            while side < roles.len() {
                if let Some(role) = roles[side] {
                    let slot = &mut self.use_offsets[role as usize];
                    *slot -= 1;
                    self.use_events[*slot / 3][*slot % 3] = event as u16;
                }
                side += 1;
            }
        }
    }

    const fn first_role_use(&self, role: usize, begin: usize) -> usize {
        let mut first = self.use_offsets[role];
        let mut last = self.use_offsets[role + 1];
        while first < last {
            let at = first + (last - first) / 2;
            if (self.use_events[at / 3][at % 3] as usize) < begin {
                first = at + 1;
            } else {
                last = at;
            }
        }
        first
    }

    // A subtree occupies one interval of the flattened message ordinals.
    const fn uses_in(&self, key: EndpointKey, (begin, end): (usize, usize)) -> bool {
        let role = key.role as usize;
        let mut first = self.first_role_use(role, begin);
        while first < self.use_offsets[role + 1] {
            let event = self.use_events[first / 3][first % 3] as usize;
            if event >= end {
                break;
            }
            if self.message_at(event).uses(key) {
                return true;
            }
            first += 1;
        }
        false
    }

    const fn uses_before_return(
        &self,
        key: EndpointKey,
        (begin, end): (usize, usize),
        path: &Context<'_>,
    ) -> bool {
        let role = key.role as usize;
        let mut first = self.first_role_use(role, begin);
        while first < self.use_offsets[role + 1] {
            let event = self.use_events[first / 3][first % 3] as usize;
            if event > end {
                break;
            }
            if self.message_at(event).uses(key)
                && (event == end || self.before(event, end))
                && !matches!(self.present_at(event, path), Ok(false))
            {
                return true;
            }
            first += 1;
        }
        false
    }

    const fn include_actor_bound(&mut self, reference: ActorRef) {
        if reference.0 < 256 && reference.0 as usize >= self.actor_bound {
            self.actor_bound = reference.0 as usize + 1;
        }
    }

    const fn transfers_from(&self, cut: usize) -> usize {
        if cut == 0 {
            self.first_transfer as usize
        } else {
            self.next_transfer[cut - 1] as usize
        }
    }

    // Each bucket is in source order. Candidates still compare the full key.
    const fn first_role_transfer(&self, role: usize, cut: usize) -> usize {
        let mut first = self.transfer_offsets[role];
        let mut last = self.transfer_offsets[role + 1];
        while first < last {
            let at = first + (last - first) / 2;
            if (self.transfer_events[at] as usize) < cut {
                first = at + 1;
            } else {
                last = at;
            }
        }
        first
    }

    // Binary splits are unique and nonzero. Route membership needs only route
    // ancestors. Forward order needs only right arms of par/route ancestors
    // whose left arm contains the earlier event. Neither walk needs seq/roll.
    const fn index_scopes(
        &mut self,
        source: &Source<'_>,
        start: usize,
        (route, exclusion): (u16, u16),
    ) {
        match source {
            Source::Send(_) => {
                self.event_scopes[start] = (route, exclusion);
            }
            Source::Seq(left, right, _) => {
                self.index_scopes(left, start, (route, exclusion));
                self.index_scopes(right, start + left.event_count(), (route, exclusion));
            }
            Source::Par(left, right, _) | Source::Route { left, right, .. } => {
                let split = start + left.event_count();
                let scope = Scope {
                    start: start as u16,
                    split: split as u16,
                    stop: (split + right.event_count()) as u16,
                };
                self.scopes[split] = (scope, route, exclusion);
                let route = if matches!(source, Source::Route { .. }) {
                    split as u16
                } else {
                    route
                };
                self.index_scopes(left, start, (route, split as u16));
                self.index_scopes(right, split, (route, exclusion));
            }
            Source::Roll(body, _) => self.index_scopes(body, start, (route, exclusion)),
        }
    }

    const fn before(&self, first: usize, second: usize) -> bool {
        if first >= second {
            return false;
        }
        let mut split = self.event_scopes[first].1;
        while split != 0 {
            let (scope, _, parent) = self.scopes[split as usize];
            if split as usize <= second && second < scope.stop as usize {
                return false;
            }
            split = parent;
        }
        true
    }

    const fn present_at(&self, event: usize, path: &Context<'_>) -> Result<bool, Scope> {
        match self.excluded_until(self.event_scopes[event].0, event, path) {
            Ok(excluded) => Ok(excluded.is_none()),
            Err(scope) => Err(scope),
        }
    }

    // A selected ancestor rules out its other arm through that arm's end.
    // Retain the end so a transfer walk can skip all of its candidates.
    const fn excluded_until(
        &self,
        mut route: u16,
        event: usize,
        path: &Context<'_>,
    ) -> Result<Option<usize>, Scope> {
        let mut obstacle = Ok(None);
        while route != 0 {
            let (scope, parent, _) = self.scopes[route as usize];
            // An enclosing route takes precedence over anything in its arm,
            // including an inner exclusion when the outer choice is unknown.
            match path.get(scope) {
                None => obstacle = Err(scope),
                Some(Arm::Left) if event >= scope.split as usize => {
                    obstacle = Ok(Some(scope.stop as usize));
                }
                Some(Arm::Right) if event < scope.split as usize => {
                    obstacle = Ok(Some(scope.split as usize));
                }
                Some(_) => (),
            }
            route = parent;
        }
        obstacle
    }

    #[cfg(any(kani, all(test, hibana_repo_tests)))]
    const fn wire_fixture<'a, const D: usize>(
        source: &'a Source<'a>,
        image: &'a ActorImage<E, D>,
        messages: &'a [Option<Message>],
    ) -> Checker<'a, E> {
        assert!(!source.has_delegation());
        Checker::new(
            source,
            (
                image.event_actors(),
                image.choices.split_at(image.choice_len).0,
            ),
            (Query::wire(source), messages),
        )
    }

    const fn message_at(&self, event: usize) -> Message {
        match self.messages[event] {
            Some(message) => message,
            None => panic!("checked source message is missing"),
        }
    }

    const fn may_use_actor(
        &self,
        mut reference: ActorRef,
        actors: &[u64; ACTOR_WORDS],
        path: &Context<'_>,
    ) -> bool {
        while reference.0 >= 256 {
            let choice = self.decisions[reference.0 as usize - 256];
            reference = match path.get(choice.scope) {
                Some(Arm::Left) => choice.left,
                Some(Arm::Right) => choice.right,
                None => {
                    if self.may_use_actor(choice.left, actors, path) {
                        return true;
                    }
                    choice.right
                }
            };
        }
        let actor = reference.0 as usize;
        actors[actor / 64] & (1 << (actor % 64)) != 0
    }

    const fn owner(&self, key: EndpointKey, cut: usize, path: &Context<'_>) -> Result<u8, Scope> {
        // Both the repeated resource and a proposed guard are known payloads
        // of Endpoint transfers in the original source.
        match self.query.delegated_owner(At { key, cut }, path) {
            Evaluation::Atom(Atom::Actor(actor)) => Ok(actor),
            Evaluation::Choice(scope) => Err(scope),
            Evaluation::Atom(Atom::Initial(_)) => panic!("unresolved checked initial owner"),
        }
    }

    const fn entry_owner(
        &self,
        body: &Body<'_>,
        key: EndpointKey,
        path: &Context<'_>,
    ) -> Result<u8, Scope> {
        match body.entry_owners.get(key) {
            Some(actor) => Ok(actor),
            None => self.owner(key, body.start, path),
        }
    }

    const fn reentry_key(
        &self,
        symbol: super::super::Symbol,
        (start, end): (usize, usize),
    ) -> bool {
        let role = symbol.key.role as usize;
        let first = self.transfer_offsets[role];
        let stop = self.transfer_offsets[role + 1];
        matches!(symbol.kind, EndpointKind::Delegated)
            && first < stop
            && self.transfer_events[stop - 1] as usize >= end
            && self.uses_in(symbol.key, (start, end))
    }

    const fn collect_entry_owners(
        &self,
        interval: (usize, usize),
        ancestors: &Context<'_>,
    ) -> EntryOwners {
        let mut owners = EntryOwners::EMPTY;
        let mut index = 0;
        while index < self.query.symbols.len() {
            let Some(symbol) = self.query.symbols[index] else {
                panic!("collected reentry resource");
            };
            if self.reentry_key(symbol, interval) {
                // Production Checkers exist only after complete ownership
                // validation. Every queried full key is collected, all initial
                // owners are rooted, and the query returns an actor or a choice.
                // A choice (or an unresolved fixture atom) is not a diagnostic
                // here: leave it to the original demand-driven owner lookup.
                if let Evaluation::Atom(Atom::Actor(actor)) = self.query.delegated_owner(
                    At {
                        key: symbol.key,
                        cut: interval.0,
                    },
                    ancestors,
                ) {
                    owners.insert(symbol.key, actor);
                }
            }
            index += 1;
        }
        owners
    }

    #[cfg(any(kani, all(test, hibana_repo_tests)))]
    const fn present(
        source: &Source<'_>,
        start: usize,
        event: usize,
        path: &Context<'_>,
    ) -> Result<bool, Scope> {
        match source {
            Source::Send(_) => Ok(true),
            Source::Seq(left, right, _) | Source::Par(left, right, _) => {
                let split = start + left.event_count();
                if event < split {
                    Self::present(left, start, event, path)
                } else {
                    Self::present(right, split, event, path)
                }
            }
            Source::Route { left, right, .. } => {
                let split = start + left.event_count();
                let scope = Scope {
                    start: start as u16,
                    split: split as u16,
                    stop: (split + right.event_count()) as u16,
                };
                match path.get(scope) {
                    None => Err(scope),
                    Some(Arm::Left) if event < split => Self::present(left, start, event, path),
                    Some(Arm::Right) if event >= split => Self::present(right, split, event, path),
                    Some(_) => Ok(false),
                }
            }
            Source::Roll(body, _) => Self::present(body, start, event, path),
        }
    }

    const fn side(&self, event: usize, side: usize, path: &Context<'_>) -> Result<u8, Scope> {
        let pair = self.events[event];
        let reference = if side == 0 {
            pair.sender
        } else {
            pair.receiver
        };
        reference.resolve(self.decisions, path)
    }

    const fn run(
        &self,
        body: &Body<'_>,
        path: &Context<'_>,
        owners: &mut (Option<u8>, Option<u8>),
        (departure_floor, limit): (&mut usize, usize),
    ) -> Result<bool, Scope> {
        let owner = match owners.0 {
            Some(actor) => actor,
            None => match self.entry_owner(body, body.key, path) {
                Ok(actor) => {
                    owners.0 = Some(actor);
                    actor
                }
                Err(choice) => return Err(choice),
            },
        };
        let final_owner = match owners.1 {
            Some(actor) => actor,
            None => match self.owner(body.key, self.events.len(), path) {
                Ok(actor) => {
                    owners.1 = Some(actor);
                    actor
                }
                Err(choice) => return Err(choice),
            },
        };
        if owner == final_owner {
            return self.temporary_departures(body, (owner, limit), departure_floor, path);
        }
        self.origins(body, owner, path)
    }

    // An outgoing transfer occurs in its role's use bucket, which also
    // includes every use of that resource after the transfer.
    const fn departure_limit(&self, body: &Body<'_>) -> usize {
        let end = body.start + body.source.event_count();
        let mut limit = end;
        let mut outgoing = self.transfers_from(body.start);
        while outgoing < end {
            if let Payload::Endpoint(key) = self.message_at(outgoing).payload
                && !key.same(body.key)
            {
                let last = self.use_offsets[key.role as usize + 1] - 1;
                let boundary = self.use_events[last / 3][last % 3] as usize + 1;
                if boundary > limit {
                    limit = boundary;
                }
            }
            outgoing = self.next_transfer[outgoing] as usize;
        }
        limit
    }

    const fn transfer(
        &self,
        event: usize,
        key: EndpointKey,
        path: &Context<'_>,
    ) -> Result<Transfer, Scope> {
        if !matches!(self.message_at(event).payload,
            Payload::Endpoint(payload) if payload.same(key))
        {
            return Ok(Transfer::ExcludedUntil(event + 1));
        }
        match self.excluded_until(self.event_scopes[event].0, event, path) {
            Ok(Some(end)) => return Ok(Transfer::ExcludedUntil(end)),
            Ok(None) => (),
            Err(scope) => return Err(scope),
        }
        let sender = match self.side(event, 0, path) {
            Ok(actor) => actor,
            Err(scope) => return Err(scope),
        };
        match self.side(event, 1, path) {
            Ok(receiver) => Ok(Transfer::Selected { sender, receiver }),
            Err(scope) => Err(scope),
        }
    }

    /// A temporary absence is harmless when its return can proceed without
    /// resources moved by a fresh visit. Only irreversible sends that can
    /// obstruct that return need fresh permission; ordinary queued messages
    /// may wait for a return through an independent logical view.
    const fn temporary_departures(
        &self,
        body: &Body<'_>,
        (owner, limit): (u8, usize),
        floor: &mut usize,
        path: &Context<'_>,
    ) -> Result<bool, Scope> {
        let end = body.start + body.source.event_count();
        if limit <= end {
            return Ok(true);
        }
        let mut needed = [0; E];
        let mut first_seed = limit;
        let begin = if *floor > end { *floor } else { end };
        let role = body.key.role as usize;
        let mut candidate = self.first_role_transfer(role, begin);
        let stop = self.transfer_offsets[role + 1];
        while candidate < stop {
            let event = self.transfer_events[candidate] as usize;
            candidate += 1;
            if event >= limit {
                break;
            }
            // Every earlier candidate before the first seed is settled.
            *floor = if event < first_seed {
                event
            } else {
                first_seed
            };
            let pair = self.events[event];
            if (pair.sender.0 < 256 && pair.sender.0 != owner as u16)
                || pair.receiver.0 == owner as u16
            {
                continue;
            }
            match self.transfer(event, body.key, path) {
                Ok(Transfer::Selected { sender, receiver })
                    if sender == owner && receiver != owner =>
                {
                    let returned = match self.return_from(body.key, candidate, owner, path) {
                        Ok(Some(returned)) => returned,
                        Ok(None) => return Ok(false),
                        Err(scope) => return Err(scope),
                    };
                    // An already required transfer cannot add another seed.
                    // Unchosen arms remain possible for each unmarked transfer.
                    if !body.source.has_delegation()
                        || !self.outgoing_resource_used_between(
                            body,
                            (event, returned),
                            &needed,
                            path,
                        )
                    {
                        continue;
                    }
                    let mut returning = [0; E];
                    returning[returned] = 2;
                    let (source, start) = self.return_window(event, returned);
                    match self.dependency_prefix(
                        (source, [start, start + source.event_count()]),
                        (event, returned + 1, returned),
                        &mut returning,
                        &mut [0; ACTOR_WORDS],
                        path,
                    ) {
                        Ok(()) => (),
                        Err(scope) => return Err(scope),
                    }
                    let mut outgoing = self.transfers_from(body.start);
                    while outgoing < end {
                        if needed[outgoing] == 0
                            && let Payload::Endpoint(key) = self.message_at(outgoing).payload
                            && !key.same(body.key)
                        {
                            // The body walk filters seed occurrences by
                            // route. Resolving each outgoing occurrence here
                            // would split unrelated choices before that walk.
                            let role = key.role as usize;
                            let mut candidate = self.first_role_use(role, event);
                            while candidate < self.use_offsets[role + 1] {
                                let prior = self.use_events[candidate / 3][candidate % 3] as usize;
                                if prior > returned {
                                    break;
                                }
                                let required = returning[prior];
                                if required != 0 {
                                    let message = self.message_at(prior);
                                    if (required & 1 != 0 && message.from.same(key))
                                        || (required & 2 != 0 && message.to.same(key))
                                        || matches!(message.payload, Payload::Endpoint(payload) if payload.same(key))
                                    {
                                        needed[outgoing] = 1;
                                        // Candidates run in increasing order, so a
                                        // later duplicate could not move this bound.
                                        if event < first_seed {
                                            first_seed = event;
                                        }
                                        break;
                                    }
                                }
                                candidate += 1;
                            }
                        }
                        outgoing = self.next_transfer[outgoing] as usize;
                    }
                }
                Ok(Transfer::ExcludedUntil(next)) => {
                    if next > event + 1 {
                        candidate = self.first_role_transfer(role, next);
                    }
                }
                Ok(Transfer::Selected { .. }) => (),
                Err(scope) => return Err(scope),
            }
        }
        // An empty result stays empty when the path is refined. A merged
        // dependency result with seeds may shrink, so recompute those seeds.
        *floor = first_seed;
        if first_seed == limit {
            return Ok(true);
        }
        self.permitted_origins(body, owner, &mut needed, path)
    }

    // The return search has resolved every route that encloses `last`.
    // When the entire interval is in that arm, the enclosing route and its
    // inactive sibling have no effect on the backward dependency traversal.
    const fn return_window(&self, first: usize, last: usize) -> (&Source<'_>, usize) {
        let mut source = self.root;
        let mut start = 0;
        loop {
            let (left, right) = match source {
                Source::Seq(left, right, _)
                | Source::Par(left, right, _)
                | Source::Route { left, right, .. } => (left, right),
                Source::Roll(body, _) => {
                    source = body;
                    continue;
                }
                Source::Send(_) => return (source, start),
            };
            let split = start + left.event_count();
            if last < split {
                source = left;
            } else if first >= split {
                source = right;
                start = split;
            } else {
                return (source, start);
            }
        }
    }

    const fn outgoing_resource_used_between(
        &self,
        body: &Body<'_>,
        (begin, end): (usize, usize),
        needed: &[u8; E],
        path: &Context<'_>,
    ) -> bool {
        let stop = body.start + body.source.event_count();
        let mut outgoing = self.transfers_from(body.start);
        while outgoing < stop {
            if needed[outgoing] == 0
                && let Payload::Endpoint(key) = self.message_at(outgoing).payload
                && !key.same(body.key)
                && !matches!(self.present_at(outgoing, path), Ok(false))
                && self.uses_before_return(key, (begin, end), path)
            {
                return true;
            }
            outgoing = self.next_transfer[outgoing] as usize;
        }
        false
    }

    const fn return_after(
        &self,
        departure: usize,
        owner: u8,
        path: &Context<'_>,
    ) -> Result<Option<usize>, Scope> {
        let Payload::Endpoint(key) = self.message_at(departure).payload else {
            panic!("resource departure is not an Endpoint transfer");
        };
        let first = self.first_role_transfer(key.role as usize, departure + 1);
        self.return_from(key, first, owner, path)
    }

    const fn return_from(
        &self,
        key: EndpointKey,
        mut candidate: usize,
        owner: u8,
        path: &Context<'_>,
    ) -> Result<Option<usize>, Scope> {
        let role = key.role as usize;
        let stop = self.transfer_offsets[role + 1];
        while candidate < stop {
            let event = self.transfer_events[candidate] as usize;
            candidate += 1;
            let receiver = self.events[event].receiver;
            if (receiver.0 < 256 && receiver.0 != owner as u16)
                || !matches!(self.message_at(event).payload,
                    Payload::Endpoint(payload) if payload.same(key))
            {
                continue;
            }
            match self.excluded_until(self.event_scopes[event].0, event, path) {
                Ok(Some(next)) => candidate = self.first_role_transfer(role, next),
                Ok(None) => match receiver.resolve(self.decisions, path) {
                    Ok(actor) if actor == owner => return Ok(Some(event)),
                    Ok(_) => (),
                    Err(scope) => return Err(scope),
                },
                Err(scope) => return Err(scope),
            }
        }
        Ok(None)
    }

    const fn causally_before(
        &self,
        first: (usize, usize),
        second: (usize, usize),
        path: &Context<'_>,
    ) -> Result<bool, Scope> {
        if first.0 > second.0 || (first.0 == second.0 && first.1 >= second.1) {
            return Ok(false);
        }
        let strictly_ordered = self.before(first.0, second.0);
        if first.0 != second.0 && !strictly_ordered {
            // Actor-local edges follow source order. Transitive paths and
            // same-message send/receive edges cannot cross an unordered pair.
            return Ok(false);
        }
        let target_present = self.present_at(second.0, path);
        // An already selected path through the source can prove the edge
        // without building the target's full predecessor set.
        if strictly_ordered
            && matches!(target_present, Ok(true))
            && matches!(self.present_at(first.0, path), Ok(true))
            && let (Ok(origin), Ok(target)) = (
                self.side(first.0, first.1, path),
                self.side(second.0, second.1, path),
            )
        {
            let receiver = if first.1 == 0 {
                match self.side(first.0, 1, path) {
                    Ok(actor) => Some(actor),
                    Err(_) => None,
                }
            } else {
                None
            };
            let sender = if second.1 == 1 {
                match self.side(second.0, 0, path) {
                    Ok(actor) => Some(actor),
                    Err(_) => None,
                }
            } else {
                None
            };
            if origin == target
                || matches!(receiver, Some(actor) if actor == target)
                || matches!(sender, Some(actor) if actor == origin)
                || matches!((receiver, sender), (Some(left), Some(right)) if left == right)
                || self.known_causal_path(
                    (first.0, second.0),
                    (origin, receiver),
                    (target, sender),
                    path,
                )
            {
                return Ok(true);
            }
        }
        let mut needed = [0; E];
        needed[second.0] = 1 << second.1;
        let (source, start) = if matches!(target_present, Ok(true)) {
            // All enclosing routes of the target have been selected. Neither
            // sibling outside this window can contribute to its predecessors.
            self.return_window(first.0, second.0)
        } else {
            (self.root, 0)
        };
        match self.dependency_prefix(
            (source, [start, start + source.event_count()]),
            (first.0, second.0 + 1, second.0),
            &mut needed,
            &mut [0; ACTOR_WORDS],
            path,
        ) {
            Ok(()) => Ok(needed[first.0] & (1 << first.1) != 0),
            Err(scope) => Err(scope),
        }
    }

    // Every retained point witnesses a path from the origin. Extend it
    // only across structural source order, including between two intervening
    // messages. A preorder scan alone would wrongly connect parallel arms.
    const fn known_causal_path(
        &self,
        (first, last): (usize, usize),
        (origin, receiver): (u8, Option<u8>),
        (target, sender): (u8, Option<u8>),
        path: &Context<'_>,
    ) -> bool {
        let mut witnesses = [u16::MAX; ACTOR_COUNT];
        witnesses[origin as usize] = first as u16;
        if let Some(receiver) = receiver {
            witnesses[receiver as usize] = first as u16;
        }
        let mut event = first + 1;
        // Every witness is first or structurally after first. A right arm
        // excluded by first's source-order ancestors cannot extend any witness.
        // These ancestor ranges are increasing and disjoint; skip each once.
        let mut excluded = self.event_scopes[first].1;
        while event < last {
            while excluded != 0 && event >= excluded as usize {
                let (scope, _, parent) = self.scopes[excluded as usize];
                if event < scope.stop as usize {
                    event = scope.stop as usize;
                }
                excluded = parent;
            }
            if event >= last {
                break;
            }
            let pair = self.events[event];
            if let Ok(sender_actor) = pair.sender.resolve(self.decisions, path) {
                let prior = witnesses[sender_actor as usize];
                if prior != u16::MAX && self.before(prior as usize, event) {
                    match self.excluded_until(self.event_scopes[event].0, event, path) {
                        Ok(Some(end)) => {
                            event = end;
                            continue;
                        }
                        Err(scope) => {
                            event = scope.stop as usize;
                            continue;
                        }
                        Ok(None) => (),
                    }
                    if let Ok(receiver) = pair.receiver.resolve(self.decisions, path) {
                        if (receiver == target
                            || matches!(sender, Some(actor) if actor == receiver))
                            && self.before(event, last)
                        {
                            return true;
                        }
                        // An already witnessed point remains valid. Keeping one
                        // per actor is sufficient for this positive search.
                        if witnesses[receiver as usize] == u16::MAX {
                            witnesses[receiver as usize] = event as u16;
                        }
                    }
                }
            }
            event += 1;
        }
        false
    }

    /// A local entry resource can guard a remote resource's entire absence.
    /// Its send precedes the remote departure; restoring it follows acceptance
    /// of the remote return. That accepted return can then be received without
    /// another visit. Preorder alone supplies neither causal edge.
    const fn guarded_excursion(
        &self,
        body: &Body<'_>,
        (actor, owner): (u8, u8),
        departure: usize,
        path: &Context<'_>,
    ) -> Result<bool, Scope> {
        let floor = body.start + body.source.event_count();
        let mut guard = self.transfers_from(floor);
        let mut unresolved = None;
        let mut returned = None;
        while guard < departure {
            let pair = self.events[guard];
            // A definite different sender or a return to this actor cannot
            // take its entry resource away. Conditional actors still resolve
            // below, under the same path as the entry owner.
            if (pair.sender.0 < 256 && pair.sender.0 != actor as u16)
                || pair.receiver.0 == actor as u16
            {
                guard = self.next_transfer[guard] as usize;
                continue;
            }
            if let Payload::Endpoint(key) = self.message_at(guard).payload
                && !key.same(body.key)
                && self.uses_in(key, (body.start, floor))
            {
                let result = self.guard_covers_departure(
                    (body, key),
                    (actor, owner),
                    (guard, departure),
                    &mut returned,
                    path,
                );
                match result {
                    Ok(true) => return Ok(true),
                    Ok(false) => (),
                    Err(scope) if unresolved.is_none() => unresolved = Some(scope),
                    Err(_) => (),
                }
            }
            guard = self.next_transfer[guard] as usize;
        }
        match unresolved {
            Some(scope) => Err(scope),
            None => Ok(false),
        }
    }

    const fn guard_covers_departure(
        &self,
        (body, key): (&Body<'_>, EndpointKey),
        (actor, owner): (u8, u8),
        (guard, departure): (usize, usize),
        returned: &mut Option<Result<Option<usize>, Scope>>,
        path: &Context<'_>,
    ) -> Result<bool, Scope> {
        if !self.before(guard, departure) {
            return Ok(false);
        }
        let (sender, receiver) = match self.transfer(guard, key, path) {
            Ok(Transfer::Selected { sender, receiver }) => (sender, receiver),
            Ok(Transfer::ExcludedUntil(_)) => return Ok(false),
            Err(scope) => return Err(scope),
        };
        if sender != actor || receiver == actor {
            return Ok(false);
        }
        match self.entry_owner(body, key, path) {
            Ok(holder) if holder == actor => (),
            Ok(_) => return Ok(false),
            Err(scope) => return Err(scope),
        }
        match self.causally_before((guard, 0), (departure, 0), path) {
            Ok(true) => (),
            other => return other,
        }
        // A permanent guard never needs the restoration edge. A temporary
        // one shares the queried return with any other guard for this departure.
        let guard_return = match self.return_after(guard, actor, path) {
            Ok(Some(event)) => event,
            Ok(None) => return Ok(true),
            Err(scope) => return Err(scope),
        };
        let resource_return = match *returned {
            Some(result) => result,
            None => {
                let result = self.return_after(departure, owner, path);
                *returned = Some(result);
                result
            }
        };
        match resource_return {
            Ok(Some(event)) => self.causally_before((event, 0), (guard_return, 1), path),
            Ok(None) => Ok(false),
            Err(scope) => Err(scope),
        }
    }

    const fn guarded_departures(
        &self,
        body: &Body<'_>,
        owner: u8,
        actor: u8,
        path: &Context<'_>,
    ) -> Result<bool, Scope> {
        let mut found = false;
        let role = body.key.role as usize;
        let end = body.start + body.source.event_count();
        let mut candidate = self.first_role_transfer(role, end);
        let stop = self.transfer_offsets[role + 1];
        while candidate < stop {
            let event = self.transfer_events[candidate] as usize;
            candidate += 1;
            let pair = self.events[event];
            if (pair.sender.0 < 256 && pair.sender.0 != owner as u16)
                || pair.receiver.0 == owner as u16
            {
                continue;
            }
            match self.transfer(event, body.key, path) {
                Ok(Transfer::Selected { sender, receiver })
                    if sender == owner && receiver != owner =>
                {
                    found = true;
                    match self.guarded_excursion(body, (actor, owner), event, path) {
                        Ok(true) => (),
                        other => return other,
                    }
                }
                Ok(Transfer::ExcludedUntil(next)) => {
                    if next > event + 1 {
                        candidate = self.first_role_transfer(role, next);
                    }
                }
                Ok(Transfer::Selected { .. }) => (),
                Err(scope) => return Err(scope),
            }
        }
        Ok(found)
    }

    const fn origins(&self, body: &Body<'_>, owner: u8, path: &Context<'_>) -> Result<bool, Scope> {
        let mut needed = [0u8; E];
        let mut actors = [0u16; E];
        let mut parents = ACTOR_ROOTS;
        let mut connected = [false; ACTOR_COUNT];
        match self.origins_graph(
            (body.source, body.start),
            body.key,
            (&mut parents, &mut connected),
            (&mut needed, &mut actors),
            path,
        ) {
            Ok(()) => (),
            Err(scope) => return Err(scope),
        }
        let mut event = body.start;
        let end = body.start + body.source.event_count();
        while event < end {
            if needed[event] != 0 {
                let root = Self::component_root(&mut parents, (actors[event] >> 8) as u8);
                needed[event] = if connected[root as usize] { 3 } else { 0 };
            }
            event += 1;
        }
        // Every action in an included actor component is already marked on
        // both sides. Actor-ordered predecessors cannot add another component,
        // so repeating the general dependency closure changes no needed bit.
        self.permission_prefix(
            (body.source, body.start),
            &needed,
            (&mut [0; ACTOR_WORDS], &mut [0; ACTOR_WORDS]),
            (body, owner),
            path,
        )
    }

    const fn component_root(parents: &mut [u8; ACTOR_COUNT], mut actor: u8) -> u8 {
        let mut root = actor;
        while parents[root as usize] != root {
            root = parents[root as usize];
        }
        while actor != root {
            let next = parents[actor as usize];
            parents[actor as usize] = root;
            actor = next;
        }
        root
    }

    const fn join_component(
        (parents, connected): (&mut [u8; ACTOR_COUNT], &mut [bool; ACTOR_COUNT]),
        (sender, receiver): (u8, u8),
        seed: bool,
    ) {
        let left = Self::component_root(parents, sender);
        let right = Self::component_root(parents, receiver);
        let marked = seed || connected[left as usize] || connected[right as usize];
        let root = if left < right {
            parents[right as usize] = left;
            left
        } else {
            parents[left as usize] = right;
            right
        };
        connected[root as usize] = marked;
    }

    /// Merge an unresolved choice only when both arms yield the same partition
    /// and seeded components. Actor bindings are resolved under their actual
    /// arm; unequal states request the existing path split rather than joining
    /// possible holders. Cached event pairs belong only to compiler scratch.
    const fn origins_graph(
        &self,
        (source, start): (&Source<'_>, usize),
        key: EndpointKey,
        (parents, connected): (&mut [u8; ACTOR_COUNT], &mut [bool; ACTOR_COUNT]),
        (needed, actors): (&mut [u8; E], &mut [u16; E]),
        path: &Context<'_>,
    ) -> Result<(), Scope> {
        match source {
            Source::Send(_) => {
                let sender = match self.side(start, 0, path) {
                    Ok(actor) => actor,
                    Err(scope) => return Err(scope),
                };
                let receiver = match self.side(start, 1, path) {
                    Ok(actor) => actor,
                    Err(scope) => return Err(scope),
                };
                let message = self.message_at(start);
                let seed = message.from.same(key)
                    || message.to.same(key)
                    || matches!(message.payload, Payload::Endpoint(payload) if payload.same(key));
                actors[start] = (sender as u16) << 8 | receiver as u16;
                needed[start] = 1;
                Self::join_component((parents, connected), (sender, receiver), seed);
                Ok(())
            }
            Source::Seq(left, right, _) | Source::Par(left, right, _) => {
                match self.origins_graph(
                    (left, start),
                    key,
                    (parents, connected),
                    (needed, actors),
                    path,
                ) {
                    Ok(()) => (),
                    Err(scope) => return Err(scope),
                }
                self.origins_graph(
                    (right, start + left.event_count()),
                    key,
                    (parents, connected),
                    (needed, actors),
                    path,
                )
            }
            Source::Route { left, right, .. } => {
                let split = start + left.event_count();
                let scope = Scope {
                    start: start as u16,
                    split: split as u16,
                    stop: (split + right.event_count()) as u16,
                };
                match path.get(scope) {
                    Some(Arm::Left) => self.origins_graph(
                        (left, start),
                        key,
                        (parents, connected),
                        (needed, actors),
                        path,
                    ),
                    Some(Arm::Right) => self.origins_graph(
                        (right, split),
                        key,
                        (parents, connected),
                        (needed, actors),
                        path,
                    ),
                    None => {
                        let mut left_parents = *parents;
                        let mut left_connected = *connected;
                        match self.origins_graph(
                            (left, start),
                            key,
                            (&mut left_parents, &mut left_connected),
                            (needed, actors),
                            &path.select(Selection {
                                scope,
                                arm: Arm::Left,
                            }),
                        ) {
                            Ok(()) => (),
                            Err(scope) => return Err(scope),
                        }
                        match self.origins_graph(
                            (right, split),
                            key,
                            (parents, connected),
                            (needed, actors),
                            &path.select(Selection {
                                scope,
                                arm: Arm::Right,
                            }),
                        ) {
                            Ok(()) => (),
                            Err(scope) => return Err(scope),
                        }
                        let mut actor = 0;
                        while actor < self.actor_bound {
                            let a = Self::component_root(&mut left_parents, actor as u8);
                            let b = Self::component_root(parents, actor as u8);
                            if a != b || left_connected[a as usize] != connected[b as usize] {
                                return Err(scope);
                            }
                            actor += 1;
                        }
                        Ok(())
                    }
                }
            }
            Source::Roll(inner, _) => self.origins_graph(
                (inner, start),
                key,
                (parents, connected),
                (needed, actors),
                path,
            ),
        }
    }

    const fn permitted_origins(
        &self,
        body: &Body<'_>,
        owner: u8,
        needed: &mut [u8; E],
        path: &Context<'_>,
    ) -> Result<bool, Scope> {
        match self.close_dependencies(body.source, body.start, needed, path) {
            Ok(()) => (),
            Err(scope) => return Err(scope),
        }

        self.permission_prefix(
            (body.source, body.start),
            needed,
            (&mut [0; ACTOR_WORDS], &mut [0; ACTOR_WORDS]),
            (body, owner),
            path,
        )
    }

    // Every needed send must own its entry authority, observe an earlier
    // needed receive, or hold a causal guard over the resource's absence.
    // Seq carries receive facts forward; par never lends a sibling's facts
    // before the join. Checking a send precedes recording its own receive.
    const fn permission_event(
        &self,
        event: usize,
        needed: u8,
        (incoming, guards): (&mut [u64; ACTOR_WORDS], &mut [u64; ACTOR_WORDS]),
        (body, owner): (&Body<'_>, u8),
        path: &Context<'_>,
    ) -> Result<bool, Scope> {
        if needed & 1 != 0 {
            let actor = match self.side(event, 0, path) {
                Ok(actor) => actor,
                Err(scope) => return Err(scope),
            };
            if actor != owner
                && incoming[actor as usize / 64] & (1 << (actor % 64)) == 0
                && guards[actor as usize / 64] & (1 << (actor % 64)) == 0
            {
                match self.guarded_departures(body, owner, actor, path) {
                    Ok(true) => guards[actor as usize / 64] |= 1 << (actor % 64),
                    other => return other,
                }
            }
        }
        if needed & 2 != 0 {
            let actor = match self.side(event, 1, path) {
                Ok(actor) => actor,
                Err(scope) => return Err(scope),
            };
            incoming[actor as usize / 64] |= 1 << (actor % 64);
        }
        Ok(true)
    }

    const fn permission_prefix(
        &self,
        (source, start): (&Source<'_>, usize),
        needed: &[u8; E],
        (incoming, guards): (&mut [u64; ACTOR_WORDS], &mut [u64; ACTOR_WORDS]),
        (body, owner): (&Body<'_>, u8),
        path: &Context<'_>,
    ) -> Result<bool, Scope> {
        let stop = start + source.event_count();
        let mut marked = stop;
        while marked > start && needed[marked - 1] == 0 {
            marked -= 1;
        }
        if marked == start {
            return Ok(true);
        }
        if source.is_sequential() {
            let mut event = start;
            while event < marked {
                if needed[event] != 0 {
                    match self.permission_event(
                        event,
                        needed[event],
                        (incoming, guards),
                        (body, owner),
                        path,
                    ) {
                        Ok(true) => (),
                        other => return other,
                    }
                }
                event += 1;
            }
            return Ok(true);
        }
        match source {
            Source::Send(_) => unreachable!(),
            Source::Seq(left, right, _) => {
                match self.permission_prefix(
                    (left, start),
                    needed,
                    (incoming, guards),
                    (body, owner),
                    path,
                ) {
                    Ok(true) => (),
                    other => return other,
                }
                self.permission_prefix(
                    (right, start + left.event_count()),
                    needed,
                    (incoming, guards),
                    (body, owner),
                    path,
                )
            }
            Source::Par(left, right, _) => {
                let mut left_after = *incoming;
                match self.permission_prefix(
                    (left, start),
                    needed,
                    (&mut left_after, guards),
                    (body, owner),
                    path,
                ) {
                    Ok(true) => (),
                    other => return other,
                }
                match self.permission_prefix(
                    (right, start + left.event_count()),
                    needed,
                    (incoming, guards),
                    (body, owner),
                    path,
                ) {
                    Ok(true) => (),
                    other => return other,
                }
                let mut word = 0;
                while word < ACTOR_WORDS {
                    incoming[word] |= left_after[word];
                    word += 1;
                }
                Ok(true)
            }
            Source::Route { left, right, .. } => {
                let split = start + left.event_count();
                let scope = Scope {
                    start: start as u16,
                    split: split as u16,
                    stop: (split + right.event_count()) as u16,
                };
                match path.get(scope) {
                    Some(Arm::Left) => self.permission_prefix(
                        (left, start),
                        needed,
                        (incoming, guards),
                        (body, owner),
                        path,
                    ),
                    Some(Arm::Right) => self.permission_prefix(
                        (right, split),
                        needed,
                        (incoming, guards),
                        (body, owner),
                        path,
                    ),
                    None => {
                        let mut left_incoming = *incoming;
                        let mut left_guards = *guards;
                        match self.permission_prefix(
                            (left, start),
                            needed,
                            (&mut left_incoming, &mut left_guards),
                            (body, owner),
                            &path.select(Selection {
                                scope,
                                arm: Arm::Left,
                            }),
                        ) {
                            Ok(true) => (),
                            other => return other,
                        }
                        match self.permission_prefix(
                            (right, split),
                            needed,
                            (incoming, guards),
                            (body, owner),
                            &path.select(Selection {
                                scope,
                                arm: Arm::Right,
                            }),
                        ) {
                            Ok(true) => (),
                            other => return other,
                        }
                        let mut word = 0;
                        while word < ACTOR_WORDS {
                            if incoming[word] != left_incoming[word]
                                || guards[word] != left_guards[word]
                            {
                                return Err(scope);
                            }
                            word += 1;
                        }
                        Ok(true)
                    }
                }
            }
            Source::Roll(inner, _) => self.permission_prefix(
                (inner, start),
                needed,
                (incoming, guards),
                (body, owner),
                path,
            ),
        }
    }

    /// Close this visit's action dependencies with the original source order.
    const fn close_dependencies(
        &self,
        source: &Source<'_>,
        start: usize,
        needed: &mut [u8; E],
        path: &Context<'_>,
    ) -> Result<(), Scope> {
        self.close_dependencies_after(source, start, start, needed, path)
    }

    /// Propagate dependencies backwards through source structure. Sequence
    /// carries actor needs into its prefix; parallel arms receive the same
    /// suffix needs and merge only after both independent arms are processed.
    const fn close_dependencies_after(
        &self,
        source: &Source<'_>,
        start: usize,
        floor: usize,
        needed: &mut [u8; E],
        path: &Context<'_>,
    ) -> Result<(), Scope> {
        let begin = if floor > start { floor } else { start };
        let stop = start + source.event_count();
        let mut limit = stop;
        while limit > begin && needed[limit - 1] == 0 {
            limit -= 1;
        }
        let mut first_seed = begin;
        while first_seed < limit && needed[first_seed] == 0 {
            first_seed += 1;
        }
        self.dependency_prefix(
            (source, [start, stop]),
            (begin, limit, first_seed),
            needed,
            &mut [0; ACTOR_WORDS],
            path,
        )
    }

    // A u8 actor domain occupies four u64 words. This is compiler workspace,
    // not protocol progress or resident image storage.
    const fn dependency_event(
        &self,
        event: usize,
        needed: &mut [u8; E],
        incoming: &mut [u64; ACTOR_WORDS],
        path: &Context<'_>,
    ) -> Result<(), Scope> {
        let pair = self.events[event];
        let sender = if (pair.sender.0 as usize) < ACTOR_COUNT {
            pair.sender.0 as usize
        } else {
            match pair.sender.resolve(self.decisions, path) {
                Ok(actor) => actor as usize,
                Err(scope) => return Err(scope),
            }
        };
        let mut bits = needed[event];
        let mut receiver = pair.receiver.0 as usize;
        if receiver >= ACTOR_COUNT
            && (bits & 2 != 0 || incoming[0] | incoming[1] | incoming[2] | incoming[3] != 0)
        {
            receiver = match pair.receiver.resolve(self.decisions, path) {
                Ok(actor) => actor as usize,
                Err(scope) => return Err(scope),
            };
        }
        let sender_word = sender / 64;
        let sender_bit = 1 << (sender % 64);
        if incoming[sender_word] & sender_bit != 0 {
            bits |= 1;
        }
        if receiver < ACTOR_COUNT {
            let receiver_word = receiver / 64;
            let receiver_bit = 1 << (receiver % 64);
            if bits & 2 != 0 || incoming[receiver_word] & receiver_bit != 0 {
                incoming[receiver_word] |= receiver_bit;
                bits |= 3;
            }
        }
        if bits & 1 != 0 {
            incoming[sender_word] |= sender_bit;
        }
        needed[event] = bits;
        Ok(())
    }

    const fn dependency_prefix(
        &self,
        (mut source, [mut start, mut stop]): (&Source<'_>, [usize; 2]),
        (floor, mut limit, first_seed): (usize, usize, usize),
        needed: &mut [u8; E],
        incoming: &mut [u64; ACTOR_WORDS],
        path: &Context<'_>,
    ) -> Result<(), Scope> {
        loop {
            if floor >= limit || stop <= floor || start >= limit {
                return Ok(());
            }
            let end = if stop < limit { stop } else { limit };
            let active = incoming[0] | incoming[1] | incoming[2] | incoming[3] != 0;
            // An unvisited subtree can only start from an original seed or
            // from demand propagated across its boundary. The latter still
            // visits predecessors that precede the earliest possible seed.
            if !active && end <= first_seed {
                return Ok(());
            }
            if stop - start > 1 && source.is_sequential() {
                let begin = if start > floor { start } else { floor };
                let mut event = end;
                let mut active = active;
                while event > begin {
                    event -= 1;
                    if active || needed[event] != 0 {
                        match self.dependency_event(event, needed, incoming, path) {
                            Ok(()) => active = true,
                            Err(scope) => return Err(scope),
                        }
                    }
                }
                return Ok(());
            }
            limit = if !active && first_seed + 1 < end {
                let begin = if start > floor { start } else { floor };
                // A backward walk with no incoming demand can start at its
                // last seed. A query seeded at one operation already has that bound.
                let mut event = end;
                while event > begin && needed[event - 1] == 0 {
                    event -= 1;
                }
                if event == begin {
                    return Ok(());
                }
                event
            } else {
                end
            };
            match source {
                Source::Send(_) => return self.dependency_event(start, needed, incoming, path),
                Source::Seq(left, right, _) => {
                    let split = start + left.event_count();
                    if split <= floor {
                        source = right;
                        start = split;
                        continue;
                    }
                    if split < limit {
                        match self.dependency_prefix(
                            (right, [split, stop]),
                            (floor, limit, first_seed),
                            needed,
                            incoming,
                            path,
                        ) {
                            Ok(()) => (),
                            Err(scope) => return Err(scope),
                        }
                    }
                    source = left;
                    stop = split;
                }
                Source::Par(left, right, _) => {
                    let split = start + left.event_count();
                    if split <= floor || !active && split <= first_seed {
                        source = right;
                        start = split;
                        continue;
                    }
                    if split >= limit {
                        source = left;
                        stop = split;
                        continue;
                    }
                    let mut left_after = *incoming;
                    match self.dependency_prefix(
                        (left, [start, split]),
                        (floor, limit, first_seed),
                        needed,
                        &mut left_after,
                        path,
                    ) {
                        Ok(()) => (),
                        Err(scope) => return Err(scope),
                    }
                    match self.dependency_prefix(
                        (right, [split, stop]),
                        (floor, limit, first_seed),
                        needed,
                        incoming,
                        path,
                    ) {
                        Ok(()) => (),
                        Err(scope) => return Err(scope),
                    }
                    let mut word = 0;
                    while word < ACTOR_WORDS {
                        incoming[word] |= left_after[word];
                        word += 1;
                    }
                    return Ok(());
                }
                Source::Route { left, right, .. } => {
                    let split = start + left.event_count();
                    let scope = Scope {
                        start: start as u16,
                        split: split as u16,
                        stop: stop as u16,
                    };
                    match path.get(scope) {
                        Some(Arm::Left) => {
                            source = left;
                            stop = split;
                        }
                        Some(Arm::Right) => {
                            source = right;
                            start = split;
                        }
                        None => {
                            let mut left_incoming = *incoming;
                            match self.dependency_prefix(
                                (left, [start, split]),
                                (floor, limit, first_seed),
                                needed,
                                &mut left_incoming,
                                &path.select(Selection {
                                    scope,
                                    arm: Arm::Left,
                                }),
                            ) {
                                Ok(()) => (),
                                Err(scope) => return Err(scope),
                            }
                            match self.dependency_prefix(
                                (right, [split, stop]),
                                (floor, limit, first_seed),
                                needed,
                                incoming,
                                &path.select(Selection {
                                    scope,
                                    arm: Arm::Right,
                                }),
                            ) {
                                Ok(()) => (),
                                Err(scope) => return Err(scope),
                            }
                            // Each arm writes only its own rows. Outside the
                            // route, backward demand is observed only by the
                            // physical actors of the earlier source positions.
                            let differing = [
                                incoming[0] ^ left_incoming[0],
                                incoming[1] ^ left_incoming[1],
                                incoming[2] ^ left_incoming[2],
                                incoming[3] ^ left_incoming[3],
                            ];
                            if differing[0] | differing[1] | differing[2] | differing[3] != 0 {
                                let mut before = start;
                                while before > floor {
                                    before -= 1;
                                    let pair = self.events[before];
                                    if self.may_use_actor(pair.sender, &differing, path)
                                        || self.may_use_actor(pair.receiver, &differing, path)
                                    {
                                        return Err(scope);
                                    }
                                }
                            }
                            return Ok(());
                        }
                    }
                }
                Source::Roll(body, _) => source = body,
            }
        }
    }

    #[cfg(any(kani, all(test, hibana_repo_tests)))]
    const fn reference_close_dependencies(
        &self,
        source: &Source<'_>,
        start: usize,
        needed: &mut [u8; E],
        path: &Context<'_>,
    ) -> Result<(), Scope> {
        let mut event = start + source.event_count();
        while event > start {
            event -= 1;
            if needed[event] & 2 != 0 {
                needed[event] |= 1;
            }
            let mut side = 0;
            while side < 2 {
                if needed[event] & (1 << side) != 0 {
                    let actor = match self.side(event, side, path) {
                        Ok(actor) => actor,
                        Err(choice) => return Err(choice),
                    };
                    let mut prior = start;
                    while prior < event {
                        if source.before(prior - start, event - start) {
                            let mut previous_side = 0;
                            while previous_side < 2 {
                                let previous = match self.side(prior, previous_side, path) {
                                    Ok(actor) => actor,
                                    Err(choice) => return Err(choice),
                                };
                                if previous == actor {
                                    match Self::present(source, start, prior, path) {
                                        Ok(true) => needed[prior] |= 1 << previous_side,
                                        Ok(false) => (),
                                        Err(choice) => return Err(choice),
                                    }
                                }
                                previous_side += 1;
                            }
                        }
                        prior += 1;
                    }
                }
                side += 1;
            }
        }

        Ok(())
    }

    const fn selected_body(
        &self,
        body: &Body<'_>,
        selections: &mut [Option<Arm>; E],
        mut owners: (Option<u8>, Option<u8>),
        (mut departure_floor, limit): (usize, usize),
    ) -> bool {
        // Once a partial path resolves a boundary owner to an actor, further
        // choices cannot change it. Do not rerun its whole-source query when
        // exploring an unrelated conditional departure or return.
        let scope = match self.run(
            body,
            &Context::from_source_slots(selections),
            &mut owners,
            (&mut departure_floor, limit),
        ) {
            Ok(result) => return result,
            Err(scope) => scope,
        };
        let slot = scope.split as usize;
        assert!(selections[slot].is_none());
        selections[slot] = Some(Arm::Left);
        let mut valid = self.selected_body(body, selections, owners, (departure_floor, limit));
        if valid {
            selections[slot] = Some(Arm::Right);
            valid = self.selected_body(body, selections, owners, (departure_floor, limit));
        }
        selections[slot] = None;
        valid
    }

    // The selected ancestors stay indexed throughout the source walk. Each
    // check can temporarily extend those selections and restores them on exit.
    const fn nested(
        &self,
        source: &Source<'_>,
        start: usize,
        selections: &mut [Option<Arm>; E],
        interval: (usize, usize),
    ) -> Option<(usize, EndpointKey)> {
        if start >= interval.1 || start + source.event_count() <= interval.0 {
            return None;
        }
        match source {
            Source::Send(_) => None,
            Source::Seq(left, right, _) | Source::Par(left, right, _) => {
                match self.nested(left, start, selections, interval) {
                    None => self.nested(right, start + left.event_count(), selections, interval),
                    conflict => conflict,
                }
            }
            Source::Route { left, right, .. } => {
                let split = start + left.event_count();
                selections[split] = Some(Arm::Left);
                let mut conflict = self.nested(left, start, selections, interval);
                if conflict.is_none() {
                    selections[split] = Some(Arm::Right);
                    conflict = self.nested(right, split, selections, interval);
                }
                selections[split] = None;
                conflict
            }
            Source::Roll(inner, _) => {
                if start >= interval.0 {
                    let end = start + inner.event_count();
                    // Every later path used for this roll only refines these
                    // ancestors. A resolved owner remains the same under that
                    // refinement; unknowns still use the original query. The
                    // borrowed table is shared by all resources and guards in
                    // this roll, not copied during selected_body recursion.
                    let entry_owners = self.collect_entry_owners(
                        (start, end),
                        &Context::from_source_slots(selections),
                    );
                    // Collection already contains each complete resource key once.
                    // Reentry checks quantify over those keys, not every ordinary
                    // message followed by another search for its first transfer.
                    let mut index = 0;
                    while index < self.query.symbols.len() {
                        let Some(symbol) = self.query.symbols[index] else {
                            panic!("collected reentry resource");
                        };
                        // Ownership validation equates both sides of this roll.
                        // A resource with no later transfer keeps that owner and
                        // has no departure for this reentry check to inspect.
                        if self.reentry_key(symbol, (start, end)) {
                            let body = Body {
                                source: inner,
                                start,
                                key: symbol.key,
                                entry_owners: &entry_owners,
                            };
                            if !self.selected_body(
                                &body,
                                selections,
                                (None, None),
                                (start, self.departure_limit(&body)),
                            ) {
                                return Some((start, symbol.key));
                            }
                        }
                        index += 1;
                    }
                }
                self.nested(inner, start, selections, interval)
            }
        }
    }

    #[cfg(all(test, hibana_repo_tests))]
    const fn known_causal_path_unpruned(
        &self,
        (first, last): (usize, usize),
        (origin, receiver): (u8, Option<u8>),
        (target, sender): (u8, Option<u8>),
        path: &Context<'_>,
    ) -> bool {
        let mut witnesses = [u16::MAX; ACTOR_COUNT];
        witnesses[origin as usize] = first as u16;
        if let Some(receiver) = receiver {
            witnesses[receiver as usize] = first as u16;
        }
        let mut event = first + 1;
        while event < last {
            let pair = self.events[event];
            if let Ok(sender_actor) = pair.sender.resolve(self.decisions, path) {
                let prior = witnesses[sender_actor as usize];
                if prior != u16::MAX && self.before(prior as usize, event) {
                    match self.excluded_until(self.event_scopes[event].0, event, path) {
                        Ok(Some(end)) => {
                            event = end;
                            continue;
                        }
                        Err(scope) => {
                            event = scope.stop as usize;
                            continue;
                        }
                        Ok(None) => (),
                    }
                    if let Ok(receiver) = pair.receiver.resolve(self.decisions, path) {
                        if (receiver == target
                            || matches!(sender, Some(actor) if actor == receiver))
                            && self.before(event, last)
                        {
                            return true;
                        }
                        // An already witnessed point remains valid. Keeping one
                        // per actor is sufficient for this positive search.
                        if witnesses[receiver as usize] == u16::MAX {
                            witnesses[receiver as usize] = event as u16;
                        }
                    }
                }
            }
            event += 1;
        }
        false
    }
}
