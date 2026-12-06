use std::{boxed::Box, vec, vec::Vec};

use crate::{
    eff::{EffAtom, EventOrigin, EventPayload},
    global::{
        compiled::{
            images::{ProgramImageBytes, ProgramImagePlan, SourceOrderIndex},
            lowering::CompiledProgramImage,
        },
        const_dsl::{EffList, ReentryMark, ScopeId, ScopeKind},
    },
};

#[derive(Clone, Debug)]
enum Tree {
    Send,
    Seq(Box<Self>, Box<Self>),
    Par(Box<Self>, Box<Self>),
    Route(Box<Self>, Box<Self>),
    Roll(Box<Self>),
}

impl Tree {
    fn route_paths(
        &self,
        ordinal: u16,
        path: &mut Vec<(ScopeId, u8)>,
        routes: &mut Vec<(ScopeId, Vec<(ScopeId, u8)>)>,
    ) {
        match self {
            Self::Send => (),
            Self::Roll(body) => body.route_paths(ordinal + 1, path, routes),
            Self::Seq(a, b) | Self::Par(a, b) => {
                let first = ordinal + u16::from(matches!(self, Self::Par(..)));
                a.route_paths(first, path, routes);
                b.route_paths(first + a.scopes(), path, routes);
            }
            Self::Route(a, b) => {
                let scope = ScopeId::route(ordinal);
                routes.push((scope, path.clone()));
                path.push((scope, 0));
                a.route_paths(ordinal + 1, path, routes);
                path.pop();
                path.push((scope, 1));
                b.route_paths(ordinal + 1 + a.scopes(), path, routes);
                path.pop();
            }
        }
    }

    fn scopes(&self) -> u16 {
        match self {
            Self::Send => 0,
            Self::Seq(a, b) => a.scopes() + b.scopes(),
            Self::Par(a, b) | Self::Route(a, b) => 1 + a.scopes() + b.scopes(),
            Self::Roll(a) => 1 + a.scopes(),
        }
    }

    // Derive membership directly from the grammar, without image ranges or
    // parent links. Results use the same source-preorder identifiers as emit.
    fn rolls_at(&self, event: usize, ordinal: u16) -> Vec<ScopeId> {
        if event >= self.events() {
            return vec![];
        }
        match self {
            Self::Send => vec![],
            Self::Roll(body) => {
                let mut found = body.rolls_at(event, ordinal + 1);
                found.push(ScopeId::roll_scope(ordinal));
                found
            }
            Self::Seq(a, b) | Self::Par(a, b) | Self::Route(a, b) => {
                let first = ordinal + u16::from(!matches!(self, Self::Seq(..)));
                if event < a.events() {
                    a.rolls_at(event, first)
                } else {
                    b.rolls_at(event - a.events(), first + a.scopes())
                }
            }
        }
    }

    fn events(&self) -> usize {
        match self {
            Self::Send => 1,
            Self::Seq(a, b) | Self::Par(a, b) | Self::Route(a, b) => a.events() + b.events(),
            Self::Roll(a) => a.events(),
        }
    }

    fn unconditional_once(&self, event: usize) -> bool {
        if event >= self.events() {
            return false;
        }
        match self {
            Self::Send => true,
            Self::Roll(_) | Self::Route(_, _) => false,
            Self::Seq(a, b) | Self::Par(a, b) => {
                if event < a.events() {
                    a.unconditional_once(event)
                } else {
                    b.unconditional_once(event - a.events())
                }
            }
        }
    }

    fn markers(&self) -> usize {
        match self {
            Self::Send => 0,
            Self::Seq(a, b) => a.markers() + b.markers(),
            Self::Par(a, b) => a.markers() + b.markers() + 3,
            Self::Route(a, b) => a.markers() + b.markers() + 4,
            Self::Roll(a) => a.markers() + 2,
        }
    }

    // This comparator uses only the tree, independently of scope identifiers,
    // marker ordering, image serialization and the compiler's order index.
    fn before(&self, first: usize, second: usize) -> bool {
        if first >= second || second >= self.events() {
            return false;
        }
        match self {
            Self::Send => false,
            Self::Roll(a) => a.before(first, second),
            Self::Seq(a, b) | Self::Par(a, b) | Self::Route(a, b) => {
                let split = a.events();
                if second < split {
                    a.before(first, second)
                } else if first >= split {
                    b.before(first - split, second - split)
                } else {
                    matches!(self, Self::Seq(_, _))
                }
            }
        }
    }

    fn separating_route(
        &self,
        first: usize,
        second: usize,
        ordinal: u16,
        start: usize,
    ) -> Option<(ScopeId, usize)> {
        if first >= second || second >= self.events() {
            return None;
        }
        match self {
            Self::Send => None,
            Self::Roll(body) => body.separating_route(first, second, ordinal + 1, start),
            Self::Seq(a, b) | Self::Par(a, b) | Self::Route(a, b) => {
                let child = ordinal + u16::from(!matches!(self, Self::Seq(..)));
                let split = a.events();
                if second < split {
                    a.separating_route(first, second, child, start)
                } else if first >= split {
                    b.separating_route(
                        first - split,
                        second - split,
                        child + a.scopes(),
                        start + split,
                    )
                } else if matches!(self, Self::Route(..)) {
                    Some((ScopeId::route(ordinal), start + split))
                } else {
                    None
                }
            }
        }
    }

    fn emit<const E: usize>(&self, source: &mut EffList<E>, next: &mut u16) {
        let kind = match self {
            Self::Send => {
                source.push_event_mut(EffAtom {
                    from: 0,
                    to: 1,
                    label: 1,
                    payload: EventPayload::Wire(0),
                    origin: EventOrigin::User,
                    lane: 0,
                });
                return;
            }
            Self::Seq(a, b) => {
                a.emit(source, next);
                b.emit(source, next);
                return;
            }
            Self::Par(..) => ScopeKind::Parallel,
            Self::Route(..) => ScopeKind::Route,
            Self::Roll(..) => ScopeKind::Roll,
        };
        let scope = ScopeId::new(kind, *next);
        *next += 1;
        let start = source.len();
        match self {
            Self::Par(a, b) | Self::Route(a, b) => {
                a.emit(source, next);
                let split = source.len();
                b.emit(source, next);
                let end = source.len();
                match self {
                    Self::Par(..) => source.push_parallel_scope_mut(scope, start, split, end),
                    Self::Route(..) => source.push_route_scope_mut(
                        scope,
                        start,
                        split,
                        end,
                        ReentryMark::SinglePass,
                    ),
                    Self::Send | Self::Seq(..) | Self::Roll(_) => unreachable!(),
                }
            }
            Self::Roll(a) => {
                a.emit(source, next);
                source.push_roll_scope_mut(scope, start, source.len());
            }
            Self::Send | Self::Seq(..) => unreachable!(),
        }
    }
}

fn compare<const E: usize, const B: usize>(tree: &Tree) {
    let events = tree.events();
    // Cache only the independent grammar oracle. Every production query below
    // still runs for every original event, pair, boundary and sampled tree.
    let order: Vec<Vec<_>> = (0..events)
        .map(|first| {
            (0..events)
                .map(|second| tree.before(first, second))
                .collect()
        })
        .collect();
    let rolls: Vec<_> = (0..events).map(|event| tree.rolls_at(event, 0)).collect();
    let before = |first: usize, second: usize| {
        order
            .get(first)
            .and_then(|row| row.get(second))
            .copied()
            .unwrap_or(false)
    };
    let mut source = EffList::<E>::new_partitioned(events, tree.markers(), 0);
    tree.emit(&mut source, &mut 0);
    let plan = ProgramImagePlan::from_program(&source);
    let summary = CompiledProgramImage::scan_const(&source);
    let bytes = Box::new(ProgramImageBytes::<B>::from_image(&source, plan.columns()));
    // SAFETY: the compiled reference and its derived index stay in this call.
    // Their backing Box remains alive until all comparisons finish, including
    // during unwinding. No reference escapes the test's temporary storage.
    let temporary = unsafe { &*core::ptr::from_ref(bytes.as_ref()) };
    let image = temporary.compiled_ref(&summary, plan.columns());
    let index = SourceOrderIndex::<E>::from_program(&image).expect("source order index");
    let mut routes = Vec::new();
    tree.route_paths(0, &mut Vec::new(), &mut routes);
    for (descendant, path) in &routes {
        for (ancestor, _) in &routes {
            let expected = path
                .iter()
                .find_map(|&(scope, arm)| scope.same(*ancestor).then_some(arm));
            assert_eq!(
                image.source_route_ancestor_arm(*descendant, *ancestor),
                expected,
                "route ancestry {tree:?}: {descendant:?} / {ancestor:?}"
            );
        }
        for absent in [
            ScopeId::none(),
            ScopeId::parallel(8191),
            ScopeId::roll_scope(8191),
            ScopeId::route(8191),
        ] {
            assert_eq!(image.source_route_ancestor_arm(*descendant, absent), None);
            assert_eq!(image.source_route_ancestor_arm(absent, *descendant), None);
        }
    }
    for marker in 0..=source.scope_markers().len() {
        assert_eq!(
            image.source_roll_at(marker),
            image.source_roll_at_scan(marker),
            "roll bounds {tree:?}: {marker}"
        );
        if let Some((child, start, end)) = image.source_roll_at_scan(marker) {
            let expected: Vec<_> = rolls[start]
                .iter()
                .copied()
                .skip_while(|scope| !scope.same(child))
                .skip(1)
                .collect();
            assert_eq!(
                image.source_roll_parents(child).collect::<Vec<_>>(),
                expected,
                "roll parents {tree:?}: {child:?}",
            );
            for event in (0..=events + 1).chain([usize::MAX]) {
                let expected = (0..source.scope_markers().len()).any(|m| {
                    image.source_parallel_at(m).is_some_and(|(a, split, b)| {
                        (a <= start && end <= split && split <= event && event < b)
                            || (a <= event && event < split && split <= start && end <= b)
                    })
                });
                assert_eq!(
                    image.source_roll_has_parallel_entry(child, event),
                    expected,
                    "parallel entry {tree:?}: {child:?} / {event}"
                );
            }
        }
    }
    for invalid in [
        ScopeId::none(),
        ScopeId::parallel(8191),
        ScopeId::route(8191),
        ScopeId::roll_scope(8191),
    ] {
        assert_eq!(image.source_roll_parents(invalid).next(), None);
    }
    for event in (0..=events + 1).chain([usize::MAX]) {
        assert_eq!(
            image.source_unconditional_once(event),
            tree.unconditional_once(event),
            "mandatory single occurrence {tree:?}: {event}"
        );
        assert_eq!(
            image.source_roll_ancestors(event).collect::<Vec<_>>(),
            rolls.get(event).map(Vec::as_slice).unwrap_or_default(),
            "roll ancestors {tree:?}: {event}"
        );
    }
    for first in (0..=events + 1).chain([usize::MAX]) {
        for second in (0..=events + 1).chain([usize::MAX]) {
            let containing = rolls.get(first).and_then(|ancestors| {
                ancestors.iter().copied().find(|scope| {
                    first < second
                        && second <= events
                        && rolls[first..second].iter().all(|path| path.contains(scope))
                })
            });
            assert_eq!(
                image.source_roll_containing(first, second),
                containing,
                "containing roll {tree:?}: {first}..{second}"
            );
            let expected = before(first, second);
            assert_eq!(
                image
                    .source_separating_route(first, second)
                    .map(|(route, left)| (route, left.end as usize)),
                tree.separating_route(first, second, 0, 0),
                "separating route {tree:?}: {first}->{second}"
            );
            assert_eq!(
                image.source_precedes(first, second),
                expected,
                "{tree:?}: {first}->{second}"
            );
            assert_eq!(
                image.source_precedes_scan(first, second),
                expected,
                "marker oracle {tree:?}: {first}->{second}"
            );
            if first < second
                && second < events
                && let Some(cut) = image.source_predecessor_cut(first, second)
            {
                assert!(cut <= first, "cut {tree:?}: {first}->{second}");
                for omitted in cut..=first {
                    assert!(
                        !before(omitted, second),
                        "skipped interval {tree:?}: {omitted}->{second}"
                    );
                }
            }
            assert_eq!(
                index.before(first, second),
                expected,
                "{tree:?}: {first}->{second}"
            );
        }
    }
    // This is the skip rule used by the compiled same-view predecessor chain.
    // Derive its premise and conclusion from the grammar, independently of
    // image links, row order indexes and the topology emitter/validator.
    for after in 0..events {
        for skipped in 0..after {
            for before in 0..skipped {
                if order[before][after] && !order[skipped][after] {
                    assert!(
                        order[before][skipped],
                        "predecessor skip: {tree:?} {before}/{skipped}/{after}"
                    );
                }
            }
        }
    }
}

fn grammar(depth: usize) -> Vec<Tree> {
    if depth == 0 {
        return vec![Tree::Send];
    }
    let children = grammar(depth - 1);
    let mut trees = vec![Tree::Send];
    for a in &children {
        trees.push(Tree::Roll(Box::new(a.clone())));
        for b in &children {
            trees.push(Tree::Seq(Box::new(a.clone()), Box::new(b.clone())));
            trees.push(Tree::Par(Box::new(a.clone()), Box::new(b.clone())));
            trees.push(Tree::Route(Box::new(a.clone()), Box::new(b.clone())));
        }
    }
    trees
}

#[test]
fn source_order_matches_every_depth_three_scope_tree() {
    let trees = grammar(3);
    assert_eq!(trees.len(), 19765);
    for tree in &trees {
        compare::<64, 512>(tree);
    }
}

fn sampled_tree(state: &mut u64, depth: usize) -> Tree {
    *state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
    if depth == 0 {
        return Tree::Send;
    }
    match (*state >> 32) % 5 {
        0 => Tree::Send,
        1 => Tree::Roll(Box::new(sampled_tree(state, depth - 1))),
        kind => {
            let a = Box::new(sampled_tree(state, depth - 1));
            let b = Box::new(sampled_tree(state, depth - 1));
            match kind {
                2 => Tree::Seq(a, b),
                3 => Tree::Par(a, b),
                4 => Tree::Route(a, b),
                _ => unreachable!(),
            }
        }
    }
}

#[test]
fn source_order_comparison_releases_its_temporary_storage() {
    let tree = Tree::Seq(
        Box::new(Tree::Par(
            Box::new(Tree::Send),
            Box::new(Tree::Roll(Box::new(Tree::Send))),
        )),
        Box::new(Tree::Route(Box::new(Tree::Send), Box::new(Tree::Send))),
    );
    compare::<32, 256>(&tree);
}

#[test]
fn source_order_matches_deep_mixed_scope_trees() {
    let mut seed = 0x686962616e61;
    for _ in 0..1000 {
        compare::<2048, 16384>(&sampled_tree(&mut seed, 8));
    }
}
