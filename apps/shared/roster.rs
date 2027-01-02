//! Shared seat ownership and local seat listing for Console and DevKit.

pub fn valid_owners(owners: &[u8], count: usize, limit: usize) -> bool {
    let Some(&last) = owners.iter().max() else {
        return false;
    };
    owners.len() == count
        && last > 0
        && usize::from(last) < count
        && (0..=last)
            .all(|peer| (1..=limit).contains(&owners.iter().filter(|&&id| id == peer).count()))
}

pub fn local_seats(ids: &[u8], owner: u8) -> Vec<u8> {
    ids.iter()
        .enumerate()
        .filter_map(|(i, &id)| (id == owner).then_some(i as u8 + 1))
        .collect()
}
