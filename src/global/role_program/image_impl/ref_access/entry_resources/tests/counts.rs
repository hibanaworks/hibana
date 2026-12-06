use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    scalar_calls: usize,
    collector_calls: usize,
    source_events: usize,
    endpoint_decodes: usize,
    bindings: usize,
    bounds: usize,
    local_rows: usize,
    candidates: usize,
    owner_slots: usize,
}

impl Counts {
    fn json(self) -> std::string::String {
        std::format!(
            "{{\"scalar_calls\":{},\"collector_calls\":{},\"source_events\":{},\"endpoint_decodes\":{},\"bindings\":{},\"bounds\":{},\"local_rows\":{},\"candidates\":{},\"owner_slots\":{}}}",
            self.scalar_calls,
            self.collector_calls,
            self.source_events,
            self.endpoint_decodes,
            self.bindings,
            self.bounds,
            self.local_rows,
            self.candidates,
            self.owner_slots,
        )
    }
}

fn read_roles(program: &CompiledProgramRef, event: usize, counts: &mut Counts) -> (u8, u8) {
    counts.source_events += 1;
    program.event_roles(event)
}

fn read_endpoint(program: &CompiledProgramRef, event: usize, counts: &mut Counts) -> Option<u8> {
    counts.endpoint_decodes += 1;
    program.event_endpoint(event)
}

fn read_bindings(
    program: &CompiledProgramRef,
    event: usize,
    counts: &mut Counts,
) -> Option<[u16; 2]> {
    counts.bindings += 1;
    program.actor_binding_at(event)
}

fn read_bound<const E: usize>(
    rows: &ValidationRows<E>,
    event: usize,
    counts: &mut Counts,
) -> usize {
    counts.bounds += 1;
    rows.bound(event)
}

// Generated directly from the production scalar/collector methods. Accessor
// wrappers and integer counters are the only changes; provenance is recorded.
include!("measured.rs");

fn measure<const E: usize>(
    image: &RoleImageRef,
    rows: &ValidationRows<E>,
    start: usize,
    end: usize,
    resources: &[u8; 32],
    candidate: bool,
) -> ([Option<u16>; 256], Counts) {
    let mut counts = Counts::default();
    let count = resource_count(resources);
    let mut result = [None; 256];
    if candidate && count > 1 {
        result =
            image.measured_source_entry_owners(rows, start, end, resources, count, &mut counts);
    } else {
        for resource in 0..256 {
            if resources[resource / 8] & (1 << (resource % 8)) != 0 {
                result[resource] = image.measured_source_entry_owner(
                    rows,
                    start,
                    end,
                    resource as u8,
                    &mut counts,
                );
            }
        }
    }
    (result, counts)
}

pub(super) fn compare_instrumented<const E: usize>(
    image: &RoleImageRef,
    rows: &ValidationRows<E>,
    start: usize,
    end: usize,
    resources: &[u8; 32],
) {
    let (old, _) = measure(image, rows, start, end, resources, false);
    let (new, _) = measure(image, rows, start, end, resources, true);
    let actual = image.collected_entry_owners(rows, start, end, resources);
    assert_eq!(new, old);
    assert_eq!(actual, old);
}

fn case(image: &RoleImageRef, name: &str, start: usize, end: usize) -> (Counts, Counts) {
    let rows = ValidationRows::<128>::new(image);
    let resources = resources(image.program);
    let count = resource_count(&resources);
    let (old, old_counts) = measure(image, &rows, start, end, &resources, false);
    let (new, new_counts) = measure(image, &rows, start, end, &resources, true);
    assert_eq!(old, new);
    assert_eq!(
        new,
        image.collected_entry_owners(&rows, start, end, &resources)
    );
    std::println!(
        "ENTRY_COUNT {{\"case\":\"{}\",\"resources\":{},\"start\":{},\"end\":{},\"baseline\":{},\"candidate\":{}}}",
        name,
        count,
        start,
        end,
        old_counts.json(),
        new_counts.json(),
    );
    (old_counts, new_counts)
}

#[test]
fn deterministic_counts_cover_long_absent_early_complete_and_small_resource_cases() {
    let idle = g::send::<0, 1, Msg<101, ()>>();
    let idle2 = g::seq(idle, idle);
    let idle4 = g::seq(idle2, idle2);
    let idle8 = g::seq(idle4, idle4);
    let idle16 = g::seq(idle8, idle8);
    let idle32 = g::seq(idle16, idle16);
    let idle64 = g::seq(idle32, idle32);
    let body = g::seq(g::send::<2, 0, Msg<100, ()>>(), idle64);
    let first_pair = g::seq(
        g::send::<0, 1, Msg<220, Endpoint<'static, 2>>>(),
        g::send::<0, 1, Msg<221, Endpoint<'static, 3>>>(),
    );
    let prefix = g::seq(
        g::seq(
            first_pair,
            g::seq(
                g::send::<0, 1, Msg<222, Endpoint<'static, 4>>>(),
                g::send::<0, 1, Msg<223, Endpoint<'static, 5>>>(),
            ),
        ),
        g::seq(
            g::seq(
                g::send::<0, 1, Msg<224, Endpoint<'static, 6>>>(),
                g::send::<0, 1, Msg<225, Endpoint<'static, 7>>>(),
            ),
            g::seq(
                g::send::<0, 1, Msg<226, Endpoint<'static, 8>>>(),
                g::send::<0, 1, Msg<227, Endpoint<'static, 9>>>(),
            ),
        ),
    );
    let source = g::seq(prefix, body.roll());
    assert!(g::diagnose(&source).is_none());
    let image = project::<1>(&source).role_image_ref();
    assert_eq!(image.program.columns.atom_count(), 73);
    let (old, new) = case(image, "eight_resources_one_present_65_events", 8, 73);
    assert_eq!((old.source_events, new.source_events), (456, 65));
    let (old, new) = case(image, "eight_resources_absent_64_events", 9, 73);
    assert_eq!((old.source_events, new.source_events), (512, 64));
    let (old, new) = case(image, "all_found_before_long_suffix", 0, 73);
    assert_eq!((old.source_events, new.source_events), (36, 8));
    let (old, new) = case(image, "one_event_eight_resources", 8, 9);
    assert_eq!((old.source_events, new.source_events), (8, 1));

    let source = g::seq(first_pair, body.roll());
    assert!(g::diagnose(&source).is_none());
    let image = project::<1>(&source).role_image_ref();
    let (old, new) = case(image, "two_resources_one_present_65_events", 2, 67);
    assert_eq!((old.source_events, new.source_events), (66, 65));
    assert_eq!(new.owner_slots, 256);

    let source = g::seq(g::send::<0, 1, Loan>(), body.roll());
    assert!(g::diagnose(&source).is_none());
    let image = project::<1>(&source).role_image_ref();
    for (name, start, end) in [
        ("single_resource_first_event", 1, 66),
        ("single_resource_absent", 2, 66),
        ("single_resource_tiny", 1, 2),
    ] {
        let (old, new) = case(image, name, start, end);
        assert_eq!(
            new, old,
            "one-resource path must retain all old work counts"
        );
        assert_eq!(new.owner_slots, 0);
    }

    let source = idle.roll();
    let image = project::<0>(&source).role_image_ref();
    let (old, new) = case(image, "no_endpoint_resources", 0, 1);
    assert_eq!(new, old);
    assert_eq!(new, Counts::default());
}
