//! The host's requests to other machines, the only crate that makes any:
//!
//! - [`http`]: the one HTTPS client, with a time and a size limit
//! - [`ggg`]: GGG's documented API, its fixed addresses, its rate limits
//!   ([`limits`]) and who asks
//! - [`prices`]: currency prices from the public Currency Exchange API
//! - [`login`]: the user's login with GGG and their characters
//!
//! Nothing here asks GGG for anything unless the user turned it on and gave
//! a contact (`online.*` in the settings). Only endpoints GGG documents are
//! used: never the trade site's own or `character-window`, never a
//! `POESESSID`. See `docs/agent.md`, "Online: GGG's API".

pub mod ggg;
pub mod http;
pub mod limits;
pub mod login;
pub mod prices;

/// The notice GGG asks for wherever its API's data is shown
pub const NOTICE: &str =
    "This product isn't affiliated with or endorsed by Grinding Gear Games in any way.";

/// Seconds since the Unix epoch
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// `n` random bytes from the system
pub fn random(n: usize) -> Result<Vec<u8>, String> {
    use ring::rand::SecureRandom;
    let mut buf = vec![0; n];
    ring::rand::SystemRandom::new()
        .fill(&mut buf)
        .map_err(|_| "no randomness from the system".to_string())?;
    Ok(buf)
}

/// Equal, in time that doesn't depend on where they differ
pub fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}
