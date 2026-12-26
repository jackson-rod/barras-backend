//! The ids by which RevenueCat knows a person (BAR-53 spec §3.18): each is a credential, so all of
//! its bits come from ring's source of secrets, as a refresh token's do.

use barras_billing::domain::customer::CustomerId;
use barras_billing::domain::errors::BillingError;
use barras_billing::ports::CustomerIds;
use ring::rand::{SecureRandom as _, SystemRandom};

/// Draws the ids from the operating system's random source.
#[derive(Debug, Clone)]
pub struct RandomCustomerIds(SystemRandom);

impl RandomCustomerIds {
    #[must_use]
    pub fn new() -> Self {
        Self(SystemRandom::new())
    }
}

impl Default for RandomCustomerIds {
    fn default() -> Self {
        Self::new()
    }
}

impl CustomerIds for RandomCustomerIds {
    fn draw(&self) -> Result<CustomerId, BillingError> {
        let mut bytes = [0; 16];
        self.0
            .fill(&mut bytes)
            .map_err(|_| BillingError::Unavailable("the system's random source failed".into()))?;
        Ok(CustomerId::from_random_bytes(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_id_is_a_uuid_of_version_4_of_its_own() {
        let ids = RandomCustomerIds::default();
        let (one, other) = (ids.draw().unwrap(), ids.draw().unwrap());

        assert_ne!(one.expose(), other.expose());
        assert_eq!(one.expose().get_version_num(), 4);
        assert_ne!(one.expose().as_u128() & u128::from(u64::MAX >> 2), 0);
    }
}
