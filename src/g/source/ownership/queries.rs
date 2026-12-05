//! Source-prefix ownership queries. These run during projection
//! checking, never on the production runtime's hot path.
use super::actors::ActorChoice;
use super::{ActorPair, EndpointKey, Payload, Source};

#[cfg(kani)]
#[path = "queries/kani.rs"]
mod kani;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope {
    pub start: u16,
    pub split: u16,
    pub stop: u16,
}

impl Scope {
    pub(super) const fn same(self, other: Self) -> bool {
        self.start == other.start && self.split == other.split && self.stop == other.stop
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arm {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub scope: Scope,
    pub arm: Arm,
}

/// Borrowed selections for a compile-time control path.
pub(crate) enum Context<'a> {
    Linear(&'a [Selection]),
    Indexed(&'a [Option<Selection>]),
    SourceSlots(&'a [Option<Arm>]),
    Choice(Selection, &'a Context<'a>),
}

impl<'a> Context<'a> {
    pub(crate) const fn new(base: &'a [Selection]) -> Self {
        Self::Linear(base)
    }

    /// Indexed selections that can also be queried with non-source scopes.
    pub(crate) const fn from_index(indexed: &'a [Option<Selection>]) -> Self {
        Self::Indexed(indexed)
    }

    /// Every slot and query names a route in the same validated source.
    /// Two such routes cannot have the same binary split.
    pub(super) const fn from_source_slots(slots: &'a [Option<Arm>]) -> Self {
        Self::SourceSlots(slots)
    }

    pub(crate) const fn select<'b>(&'b self, selection: Selection) -> Context<'b> {
        Context::Choice(selection, self)
    }

    pub(crate) const fn get(&self, scope: Scope) -> Option<Arm> {
        let mut context = self;
        loop {
            match context {
                Self::Choice(selection, parent) => {
                    if selection.scope.same(scope) {
                        return Some(selection.arm);
                    }
                    context = parent;
                }
                Self::Indexed(indexed) => {
                    if (scope.split as usize) < indexed.len()
                        && let Some(selection) = indexed[scope.split as usize]
                        && selection.scope.same(scope)
                    {
                        return Some(selection.arm);
                    }
                    return None;
                }
                Self::SourceSlots(slots) => {
                    let split = scope.split as usize;
                    return if split < slots.len() {
                        slots[split]
                    } else {
                        None
                    };
                }
                Self::Linear(base) => {
                    let mut index = 0;
                    while index < base.len() {
                        if base[index].scope.same(scope) {
                            return Some(base[index].arm);
                        }
                        index += 1;
                    }
                    return None;
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct At {
    pub key: EndpointKey,
    pub cut: usize,
}

#[derive(Clone, Copy)]
pub(super) enum Atom {
    Actor(u8),
    Initial(EndpointKey),
}

#[derive(Clone, Copy)]
enum Value {
    Unchanged,
    Atom(Atom),
    Before(At),
    Choice(Scope),
}

pub(super) enum Evaluation {
    Atom(Atom),
    Choice(Scope),
}

pub(super) struct Query<'a> {
    source: &'a Source<'a>,
    pub(super) symbols: &'a [Option<super::Symbol>],
    first_symbol: &'a [u16; super::ENDPOINT_ROLES],
    initial: &'a [super::InitialOwner],
    projected: (&'a [ActorPair], &'a [ActorChoice]),
    closed_before: usize,
}

impl<'a> Query<'a> {
    #[cfg(any(kani, all(test, hibana_repo_tests)))]
    pub(super) const fn wire(source: &'a Source<'a>) -> Self {
        Self {
            source,
            symbols: &[],
            first_symbol: &[u16::MAX; super::ENDPOINT_ROLES],
            initial: &[],
            projected: (&[], &[]),
            closed_before: 0,
        }
    }

    /// A roll whose end is strictly before this validation cut has already
    /// equated its entry and exit. The roll being checked can end at the cut.
    pub(super) const fn from_facts<const S: usize, const E: usize>(
        source: &'a Source<'a>,
        facts: &'a super::Scratch<S, E>,
        closed_before: usize,
    ) -> Self {
        Self {
            source,
            symbols: facts.symbols.split_at(facts.symbol_len).0,
            first_symbol: &facts.first_symbol,
            initial: &facts.initial,
            projected: (&[], &[]),
            closed_before,
        }
    }

    /// The bindings have already been derived for this same validated source.
    pub(super) const fn with_projected_actors(
        self,
        projected: (&'a [ActorPair], &'a [ActorChoice]),
    ) -> Self {
        assert!(projected.0.len() == self.source.event_count());
        Self { projected, ..self }
    }

    const fn normalize(&self, atom: Atom) -> Atom {
        let Atom::Initial(key) = atom else {
            return atom;
        };
        let Some(mut index) =
            super::symbol_index(self.symbols, self.first_symbol[key.role as usize], key)
        else {
            panic!("queried initial owner was not collected");
        };
        while self.initial[index].parent as usize != index {
            index = self.initial[index].parent as usize;
        }
        match self.initial[index].actor {
            Some(actor) => Atom::Actor(actor),
            None => atom,
        }
    }

    const fn same_atom(left: Atom, right: Atom) -> bool {
        match (left, right) {
            (Atom::Actor(left), Atom::Actor(right)) => left == right,
            (Atom::Initial(left), Atom::Initial(right)) => left.same(right),
            _ => false,
        }
    }

    const fn known_atom(&self, value: Value) -> Option<Atom> {
        match value {
            Value::Atom(atom) => Some(self.normalize(atom)),
            Value::Before(at) if !self.is_delegated(at.key) => Some(Atom::Actor(at.key.role)),
            Value::Unchanged | Value::Before(_) | Value::Choice(_) => None,
        }
    }

    const fn is_delegated(&self, key: EndpointKey) -> bool {
        if !self.source.may_transfer(key) {
            return false;
        }
        let Some(index) =
            super::symbol_index(self.symbols, self.first_symbol[key.role as usize], key)
        else {
            return false;
        };
        matches!(
            self.symbols[index],
            Some(super::Symbol {
                kind: super::EndpointKind::Delegated,
                ..
            })
        )
    }

    pub(super) const fn owner(&self, at: At, context: &Context<'_>) -> Evaluation {
        if !self.is_delegated(at.key) {
            return Evaluation::Atom(Atom::Actor(at.key.role));
        }
        self.delegated_owner(at, context)
    }

    /// The caller has already established that this full key is transferred
    /// by the validated source.
    pub(super) const fn delegated_owner(&self, at: At, context: &Context<'_>) -> Evaluation {
        match self.last_transfer(self.source, 0, at, context) {
            Value::Unchanged => Evaluation::Atom(self.normalize(Atom::Initial(at.key))),
            Value::Atom(atom) => Evaluation::Atom(self.normalize(atom)),
            Value::Before(at) => self.owner(at, context),
            Value::Choice(scope) => match context.get(scope) {
                Some(_) => self.delegated_owner(
                    At {
                        key: at.key,
                        cut: scope.stop as usize,
                    },
                    context,
                ),
                None => Evaluation::Choice(scope),
            },
        }
    }

    const fn last_transfer(
        &self,
        source: &Source<'_>,
        start: usize,
        at: At,
        context: &Context<'_>,
    ) -> Value {
        if at.cut <= start || !source.may_transfer(at.key) {
            return Value::Unchanged;
        }
        match source {
            Source::Send(message) => {
                if let Payload::Endpoint(key) = message.payload
                    && key.same(at.key)
                {
                    // A binding resolved by the already selected source arms
                    // identifies the receiver at this occurrence, including
                    // when the receiver is another delegated role.
                    let (events, decisions) = self.projected;
                    if start < events.len()
                        && let Ok(actor) = events[start].receiver.resolve(decisions, context)
                    {
                        return Value::Atom(Atom::Actor(actor));
                    }
                    // A conditional owner still needs the source prefix at
                    // this event, before any later move of the receiver.
                    Value::Before(At {
                        key: message.to,
                        cut: start,
                    })
                } else {
                    Value::Unchanged
                }
            }
            Source::Seq(left, right, _) | Source::Par(left, right, _) => {
                let split = start + left.event_count();
                if at.cut <= split {
                    return self.last_transfer(left, start, at, context);
                }
                match self.last_transfer(right, split, at, context) {
                    // In a validated par, only one arm may transfer this
                    // resource. In a seq, the later transfer supplies its
                    // owner without evaluating any overwritten prefix.
                    Value::Unchanged => self.last_transfer(left, start, at, context),
                    written @ (Value::Atom(_) | Value::Before(_) | Value::Choice(_)) => written,
                }
            }
            Source::Route { left, right, .. } => {
                let split = start + left.event_count();
                let stop = split + right.event_count();
                let scope = Scope {
                    start: start as u16,
                    split: split as u16,
                    stop: stop as u16,
                };
                let selected = match context.get(scope) {
                    Some(arm) => Some(arm),
                    None if at.cut < stop => Some(if at.cut < split {
                        Arm::Left
                    } else {
                        Arm::Right
                    }),
                    None => None,
                };
                match selected {
                    Some(Arm::Left) => self.last_transfer(left, start, at, context),
                    Some(Arm::Right) => self.last_transfer(right, split, at, context),
                    None => {
                        let left_path = context.select(Selection {
                            scope,
                            arm: Arm::Left,
                        });
                        let right_path = context.select(Selection {
                            scope,
                            arm: Arm::Right,
                        });
                        let left = self.last_transfer(left, start, at, &left_path);
                        let right = self.last_transfer(right, split, at, &right_path);
                        if matches!((left, right), (Value::Unchanged, Value::Unchanged)) {
                            return Value::Unchanged;
                        }
                        match (self.known_atom(left), self.known_atom(right)) {
                            (Some(left), Some(right)) if Self::same_atom(left, right) => {
                                Value::Atom(left)
                            }
                            _ => Value::Choice(scope),
                        }
                    }
                }
            }
            Source::Roll(body, _) => {
                let end = start + body.event_count();
                if end < self.closed_before && end <= at.cut {
                    Value::Unchanged
                } else {
                    self.last_transfer(body, start, at, context)
                }
            }
        }
    }
}
