//! Trusted parent ticket creation shared by Console and DevKit.
//! The ticket bytes travel only through each child's private stdin pipe.

pub fn issue<E>(
    owners: &[u8],
    ports: &[Vec<u8>],
    lan: bool,
    mut random: impl FnMut(&mut [u8]) -> Result<(), E>,
) -> Result<Vec<Vec<[u8; 44]>>, E> {
    let remotes = ports.len() - 1;
    let mut session = [0; 8];
    random(&mut session)?;
    let mut tickets = vec![vec![]; remotes + 1];
    let first: Vec<_> = (0..=remotes)
        .map(|id| {
            owners
                .iter()
                .position(|&peer| usize::from(peer) == id)
                .expect("dense ownership") as u8
                + 1
        })
        .collect();
    // Visit each pair once. This fills both lists in ascending remote order,
    // the same order as the provisioned peer command. Skip each row's own ID.
    for a in 0..remotes {
        for b in a + 1..=remotes {
            let mut bytes = [0; 44];
            bytes[4..12].copy_from_slice(&session);
            random(&mut bytes[12..])?;
            for (local, other) in [(a, b), (b, a)] {
                // On LAN only the lower owner listens. Both ends need its port.
                let (row, column) = if lan {
                    (a, b - 1)
                } else {
                    (other, local - usize::from(local > other))
                };
                let k = 2 * column;
                bytes[..2].copy_from_slice(&[local as u8, first[local]]);
                bytes[2..4].copy_from_slice(&ports[row][k..k + 2]);
                tickets[local].push(bytes);
            }
        }
    }
    Ok(tickets)
}
