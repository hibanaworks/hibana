// Generated accessor/count-only clones; see measurements-source.json.
impl RoleImageRef {
    fn measured_source_entry_owner<const E: usize>(
        &self,
        rows: &ValidationRows<E>,
        start: usize,
        end: usize,
        resource: u8,
        counts: &mut Counts,
    ) -> Option<u16> {
        counts.scalar_calls += 1;
        let mut event = start;
        while event < end {
            let (from, to) = read_roles(self.program, event, counts);
            let side = if from == resource
                || matches!(read_endpoint(self.program, event, counts), Some(role) if role == resource)
            {
                0
            } else if to == resource {
                1
            } else {
                event += 1;
                continue;
            };
            let bindings = match read_bindings(self.program, event, counts) {
                Some(bindings) => bindings,
                None => invalid_resident_descriptor(),
            };
            let direction = if from == to { 0 } else { side + 1 };
            let mut local = read_bound(rows, event, counts);
            while local < rows.len && rows.effects[local] as usize == event {
                counts.local_rows += 1;
                if rows.directions[local] as usize == direction {
                    return Some(bindings[side]);
                }
                local += 1;
            }
            return None;
        }
        None
    }

    fn measured_source_entry_owners<const E: usize>(
        &self,
        rows: &ValidationRows<E>,
        start: usize,
        end: usize,
        resources: &[u8; 32],
        mut remaining: usize,
        counts: &mut Counts,
    ) -> [Option<u16>; 256] {
        counts.collector_calls += 1;
        counts.owner_slots += 256;
        let mut owners = [None; 256];
        let mut unseen = *resources;
        let mut event = start;
        while event < end && remaining != 0 {
            let (from, to) = read_roles(self.program, event, counts);
            // A sender or payload occurrence takes precedence over a receiver
            // occurrence at the same event, as in source_entry_owner.
            let candidates = [
                Some(from),
                read_endpoint(self.program, event, counts),
                Some(to),
            ];
            let mut bindings = [0; 2];
            let mut directions = 0u8;
            let mut prepared = false;
            let mut candidate = 0;
            while candidate < candidates.len() && remaining != 0 {
                counts.candidates += 1;
                if let Some(resource) = candidates[candidate] {
                    let resource = resource as usize;
                    let bit = 1 << (resource % 8);
                    let byte = &mut unseen[resource / 8];
                    if *byte & bit != 0 {
                        // A first occurrence without a local side also settles
                        // the resource. A later acquisition is not its entry.
                        *byte &= !bit;
                        remaining -= 1;
                        if !prepared {
                            bindings = match read_bindings(self.program, event, counts) {
                                Some(bindings) => bindings,
                                None => invalid_resident_descriptor(),
                            };
                            // ValidationRows already checked all facets and
                            // source bounds independently of the producer.
                            let mut local = read_bound(rows, event, counts);
                            let limit = read_bound(rows, event + 1, counts);
                            while local < limit {
                                counts.local_rows += 1;
                                directions |= 1 << rows.directions[local] as u8;
                                local += 1;
                            }
                            prepared = true;
                        }
                        let side = (candidate == 2) as usize;
                        let direction = if from == to { 0 } else { side + 1 };
                        if directions & (1 << direction) != 0 {
                            owners[resource] = Some(bindings[side]);
                        }
                    }
                }
                candidate += 1;
            }
            event += 1;
        }
        owners
    }
}
