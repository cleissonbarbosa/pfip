//! Closed list of blockchain networks read by the wallet connection.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A blockchain network accepted in `account.external_refs.wallet` and
/// `asset.identifiers.chains`. Adding a network means adding its reader and tests.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[schemars(
    description = "Rede de blockchain: `ethereum`, `arbitrum`, `optimism`, `base`, `polygon`, `bnb`, `bitcoin` ou `solana`."
)]
#[serde(rename_all = "snake_case")]
pub enum Network {
    Ethereum,
    Arbitrum,
    Optimism,
    Base,
    Polygon,
    Bnb,
    Bitcoin,
    Solana,
}

/// How a network is read: the protocol family shared by its nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkFamily {
    Evm,
    Bitcoin,
    Solana,
}

impl Network {
    /// Every accepted network, in a stable order.
    pub const ALL: [Network; 8] = [
        Network::Ethereum,
        Network::Arbitrum,
        Network::Optimism,
        Network::Base,
        Network::Polygon,
        Network::Bnb,
        Network::Bitcoin,
        Network::Solana,
    ];

    /// Stable wire name (`ethereum`, `arbitrum`, …).
    pub const fn as_str(self) -> &'static str {
        match self {
            Network::Ethereum => "ethereum",
            Network::Arbitrum => "arbitrum",
            Network::Optimism => "optimism",
            Network::Base => "base",
            Network::Polygon => "polygon",
            Network::Bnb => "bnb",
            Network::Bitcoin => "bitcoin",
            Network::Solana => "solana",
        }
    }

    /// Parses the exact wire name. Names are case-sensitive, like every other
    /// enumeration of the platform.
    pub fn parse(value: &str) -> Option<Network> {
        Network::ALL
            .into_iter()
            .find(|network| network.as_str() == value)
    }

    /// Protocol family used to read the network.
    pub const fn family(self) -> NetworkFamily {
        match self {
            Network::Ethereum
            | Network::Arbitrum
            | Network::Optimism
            | Network::Base
            | Network::Polygon
            | Network::Bnb => NetworkFamily::Evm,
            Network::Bitcoin => NetworkFamily::Bitcoin,
            Network::Solana => NetworkFamily::Solana,
        }
    }
}

impl fmt::Display for Network {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_names_round_trip() {
        for network in Network::ALL {
            assert_eq!(Network::parse(network.as_str()), Some(network));
            let json = serde_json::to_string(&network).unwrap();
            assert_eq!(json, format!("\"{}\"", network.as_str()));
            let back: Network = serde_json::from_str(&json).unwrap();
            assert_eq!(back, network);
        }
    }

    #[test]
    fn parse_rejects_unknown_and_other_case() {
        assert_eq!(Network::parse("Ethereum"), None);
        assert_eq!(Network::parse("tron"), None);
        assert_eq!(Network::parse(""), None);
        assert_eq!(Network::parse("coinbase"), None);
    }

    #[test]
    fn families() {
        let evm: Vec<Network> = Network::ALL
            .into_iter()
            .filter(|n| n.family() == NetworkFamily::Evm)
            .collect();
        assert_eq!(evm.len(), 6);
        assert_eq!(Network::Bitcoin.family(), NetworkFamily::Bitcoin);
        assert_eq!(Network::Solana.family(), NetworkFamily::Solana);
    }
}
