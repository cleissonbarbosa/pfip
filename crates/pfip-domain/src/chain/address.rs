//! Public address and token contract validation per network family.
//!
//! Error messages never echo the address: it identifies the user's wallet.

use sha3::{Digest, Keccak256};

use super::network::{Network, NetworkFamily};

/// Length of a Solana public key (address or mint).
const SOLANA_KEY_LEN: usize = 32;

/// Base58Check payload of a legacy Bitcoin address: version byte + 20-byte hash.
const BASE58_PAYLOAD_LEN: usize = 21;

/// Base58Check version byte of a mainnet P2PKH address (`1…`).
const P2PKH_VERSION: u8 = 0x00;

/// Base58Check version byte of a mainnet P2SH address (`3…`).
const P2SH_VERSION: u8 = 0x05;

/// Why an address or contract was refused. Messages are in Portuguese and
/// never contain the address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    #[error("Endereço vazio na rede {network}.")]
    Empty { network: Network },
    #[error("Endereço inválido na rede {network}: use 0x seguido de 40 dígitos hexadecimais.")]
    EvmFormat { network: Network },
    #[error(
        "Endereço da rede {network} com maiúsculas e minúsculas que não conferem com o dígito de controle (EIP-55). Confira o endereço ou informe-o todo em minúsculas."
    )]
    EvmChecksum { network: Network },
    #[error(
        "Endereço de Bitcoin inválido: use um endereço bc1… (Bech32 ou Bech32m) ou um endereço Base58Check que comece com 1 ou 3."
    )]
    BitcoinFormat,
    #[error("Endereço de Bitcoin com dígito de controle errado. Confira o endereço.")]
    BitcoinChecksum,
    #[error(
        "Endereço de Bitcoin de outra rede (por exemplo, testnet). Use um endereço da rede principal."
    )]
    BitcoinNotMainnet,
    #[error("Endereço inválido na rede solana: deve ser Base58 que decodifica em 32 bytes.")]
    SolanaFormat,
    #[error("A rede {network} não tem contratos de token. Use \"native\" para a moeda da rede.")]
    NoContracts { network: Network },
}

/// Validates a public address on `network` (spec section 2.1).
///
/// - EVM: `0x` + 40 hex digits; with mixed case, the EIP-55 checksum must match.
/// - Bitcoin: Bech32 (witness v0) or Bech32m (v1+) with hrp `bc`, or Base58Check
///   with version `0x00` (`1…`) or `0x05` (`3…`).
/// - Solana: Base58 that decodes to exactly 32 bytes.
pub fn validate_address(network: Network, address: &str) -> Result<(), AddressError> {
    if address.is_empty() {
        return Err(AddressError::Empty { network });
    }
    match network.family() {
        NetworkFamily::Evm => validate_evm(network, address),
        NetworkFamily::Bitcoin => validate_bitcoin(address),
        NetworkFamily::Solana => validate_solana(address),
    }
}

/// Validates a token contract on `network` (spec section 2.2): an EVM contract
/// follows the address rule, a Solana mint is a 32-byte Base58 key, and
/// Bitcoin has no contracts.
pub fn validate_contract(network: Network, contract: &str) -> Result<(), AddressError> {
    match network.family() {
        NetworkFamily::Bitcoin => Err(AddressError::NoContracts { network }),
        NetworkFamily::Evm | NetworkFamily::Solana => validate_address(network, contract),
    }
}

/// Whether two addresses on `network` are the same.
///
/// EVM addresses ignore case (EIP-55 case is only a checksum). Bech32 Bitcoin
/// addresses also ignore case, since BIP-173 defines the upper- and lowercase
/// forms as the same address. Base58 (legacy Bitcoin, Solana) is case-sensitive
/// and compared exactly.
pub fn same_address(network: Network, a: &str, b: &str) -> bool {
    match network.family() {
        NetworkFamily::Evm => a.eq_ignore_ascii_case(b),
        NetworkFamily::Bitcoin if is_bech32_candidate(a) && is_bech32_candidate(b) => {
            a.eq_ignore_ascii_case(b)
        }
        NetworkFamily::Bitcoin | NetworkFamily::Solana => a == b,
    }
}

fn validate_evm(network: Network, address: &str) -> Result<(), AddressError> {
    let hex = address
        .strip_prefix("0x")
        .ok_or(AddressError::EvmFormat { network })?;
    if hex.len() != 40 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AddressError::EvmFormat { network });
    }
    let has_lower = hex.bytes().any(|b| b.is_ascii_lowercase());
    let has_upper = hex.bytes().any(|b| b.is_ascii_uppercase());
    if has_lower && has_upper && !eip55_matches(hex) {
        return Err(AddressError::EvmChecksum { network });
    }
    Ok(())
}

/// EIP-55: the i-th letter is uppercase iff the i-th nibble of
/// keccak256(lowercase hex) is ≥ 8.
fn eip55_matches(hex: &str) -> bool {
    let lower = hex.to_ascii_lowercase();
    let hash = Keccak256::digest(lower.as_bytes());
    hex.bytes().enumerate().all(|(i, c)| {
        if !c.is_ascii_alphabetic() {
            return true;
        }
        let byte = hash[i / 2];
        let nibble = if i % 2 == 0 { byte >> 4 } else { byte & 0x0f };
        c.is_ascii_uppercase() == (nibble >= 8)
    })
}

/// Encodes a lowercase EVM address with the EIP-55 mixed-case checksum.
#[cfg(test)]
pub(crate) fn eip55_encode(address: &str) -> String {
    let lower = address.trim_start_matches("0x").to_ascii_lowercase();
    let hash = Keccak256::digest(lower.as_bytes());
    let body: String = lower
        .chars()
        .enumerate()
        .map(|(i, c)| {
            let byte = hash[i / 2];
            let nibble = if i % 2 == 0 { byte >> 4 } else { byte & 0x0f };
            if c.is_ascii_alphabetic() && nibble >= 8 {
                c.to_ascii_uppercase()
            } else {
                c
            }
        })
        .collect();
    format!("0x{body}")
}

fn is_bech32_candidate(address: &str) -> bool {
    !address.starts_with('1') && !address.starts_with('3') && address.contains('1')
}

fn validate_bitcoin(address: &str) -> Result<(), AddressError> {
    if address.starts_with('1') || address.starts_with('3') {
        return validate_base58check(address);
    }
    if !address.contains('1') {
        return Err(AddressError::BitcoinFormat);
    }
    use bech32::primitives::decode::SegwitHrpstringError as E;
    match bech32::segwit::decode(address) {
        Ok((hrp, _version, _program)) if hrp.is_valid_on_mainnet() => Ok(()),
        Ok(_) => Err(AddressError::BitcoinNotMainnet),
        Err(error) if matches!(error.0, E::Checksum(_)) => Err(AddressError::BitcoinChecksum),
        Err(_) => Err(AddressError::BitcoinFormat),
    }
}

fn validate_base58check(address: &str) -> Result<(), AddressError> {
    let payload = bs58::decode(address)
        .with_check(None)
        .into_vec()
        .map_err(|e| match e {
            bs58::decode::Error::InvalidChecksum { .. } => AddressError::BitcoinChecksum,
            _ => AddressError::BitcoinFormat,
        })?;
    if payload.len() != BASE58_PAYLOAD_LEN {
        return Err(AddressError::BitcoinFormat);
    }
    match payload[0] {
        P2PKH_VERSION | P2SH_VERSION => Ok(()),
        _ => Err(AddressError::BitcoinNotMainnet),
    }
}

fn validate_solana(address: &str) -> Result<(), AddressError> {
    match bs58::decode(address).into_vec() {
        Ok(bytes) if bytes.len() == SOLANA_KEY_LEN => Ok(()),
        _ => Err(AddressError::SolanaFormat),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // EIP-55 reference vectors (https://eips.ethereum.org/EIPS/eip-55).
    const EIP55_MIXED: [&str; 4] = [
        "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed",
        "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359",
        "0xdbF03B407c01E7cD3CBea99509d93f8DDDC8C6FB",
        "0xD1220A0cf47c7B9Be7A2E6BA89F429762e7b9aDb",
    ];
    const EIP55_ALL_CAPS: [&str; 2] = [
        "0x52908400098527886E0F7030069857D2E4169EE7",
        "0x8617E340B3D01FA5F11F306F4090FD50E238070D",
    ];
    const EIP55_ALL_LOWER: [&str; 2] = [
        "0xde709f2102306220921060314715629080e2fb77",
        "0x27b1fdb04752bbc536007a920d24acb045561c26",
    ];

    #[test]
    fn evm_eip55_vectors_are_accepted_on_every_evm_network() {
        for network in Network::ALL
            .into_iter()
            .filter(|n| n.family() == NetworkFamily::Evm)
        {
            for address in EIP55_MIXED
                .iter()
                .chain(EIP55_ALL_CAPS.iter())
                .chain(EIP55_ALL_LOWER.iter())
            {
                assert_eq!(validate_address(network, address), Ok(()), "{address}");
                assert_eq!(validate_contract(network, address), Ok(()));
            }
        }
    }

    #[test]
    fn evm_checksum_encoder_matches_vectors() {
        for address in EIP55_MIXED {
            assert_eq!(eip55_encode(&address.to_ascii_lowercase()), address);
        }
    }

    #[test]
    fn evm_wrong_checksum_is_refused() {
        // Last letter flipped from `d` to `D`.
        let wrong = "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAeD";
        assert_eq!(
            validate_address(Network::Ethereum, wrong),
            Err(AddressError::EvmChecksum {
                network: Network::Ethereum
            })
        );
        // The same address in lowercase has no checksum to check.
        assert_eq!(
            validate_address(Network::Ethereum, &wrong.to_ascii_lowercase()),
            Ok(())
        );
    }

    #[test]
    fn evm_format_errors() {
        let bad = [
            "5aaeb6053f3e94c9b9a09f33669435e7ef1beaed",
            "0X5aaeb6053f3e94c9b9a09f33669435e7ef1beaed",
            "0x5aaeb6053f3e94c9b9a09f33669435e7ef1beae",
            "0x5aaeb6053f3e94c9b9a09f33669435e7ef1beaed0",
            "0x5aaeb6053f3e94c9b9a09f33669435e7ef1beaeg",
            " 0x5aaeb6053f3e94c9b9a09f33669435e7ef1beaed",
        ];
        for address in bad {
            assert_eq!(
                validate_address(Network::Base, address),
                Err(AddressError::EvmFormat {
                    network: Network::Base
                }),
                "{address}"
            );
        }
        assert_eq!(
            validate_address(Network::Base, ""),
            Err(AddressError::Empty {
                network: Network::Base
            })
        );
    }

    // BIP-173 and BIP-350 test vectors.
    #[test]
    fn bitcoin_bech32_and_bech32m_valid() {
        let valid = [
            // v0 P2WPKH, Bech32, both cases.
            "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4",
            "BC1QW508D6QEJXTDG4Y5R3ZARVARY0C5XW7KV8F3T4",
            // v0 P2WSH, Bech32.
            "bc1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3qccfmv3",
            // v1+ with Bech32m.
            "bc1pw508d6qejxtdg4y5r3zarvary0c5xw7kw508d6qejxtdg4y5r3zarvary0c5xw7kt5nd6y",
            "BC1SW50QGDZ25J",
            "bc1zw508d6qejxtdg4y5r3zarvaryvaxxpcs",
            "bc1p0xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqzk5jj0",
        ];
        for address in valid {
            assert_eq!(
                validate_address(Network::Bitcoin, address),
                Ok(()),
                "{address}"
            );
        }
    }

    #[test]
    fn bitcoin_bech32_wrong_checksum() {
        let wrong_checksum = [
            // Last character changed.
            "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t5",
            // v1 with a Bech32 checksum instead of Bech32m.
            "bc1p0xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqh2y7hd",
            "BC1S0XLXVLHEMJA6C4DQV22UAPCTQUPFHLXM9H8Z3K2E72Q4K9HCZ7VQ54WELL",
            // v0 with a Bech32m checksum instead of Bech32.
            "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kemeawh",
        ];
        for address in wrong_checksum {
            assert_eq!(
                validate_address(Network::Bitcoin, address),
                Err(AddressError::BitcoinChecksum),
                "{address}"
            );
        }
    }

    #[test]
    fn bitcoin_bech32_invalid_structure() {
        let invalid = [
            "BC13W508D6QEJXTDG4Y5R3ZARVARY0C5XW7KN40WF2", // invalid witness version
            "bc1rw5uspcuh",                               // invalid program length
            "bc1zw508d6qejxtdg4y5r3zarvaryvqyzf3du",      // zero padding of more than 4 bits
            "bc1gmk9yu",                                  // empty data section
        ];
        for address in invalid {
            assert!(
                matches!(
                    validate_address(Network::Bitcoin, address),
                    Err(AddressError::BitcoinFormat | AddressError::BitcoinChecksum)
                ),
                "{address}"
            );
        }
    }

    #[test]
    fn bitcoin_testnet_is_refused() {
        assert_eq!(
            validate_address(
                Network::Bitcoin,
                "tb1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3q0sl5k7"
            ),
            Err(AddressError::BitcoinNotMainnet)
        );
    }

    #[test]
    fn bitcoin_base58check() {
        // P2PKH (genesis coinbase) and P2SH examples from the Bitcoin wiki.
        assert_eq!(
            validate_address(Network::Bitcoin, "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa"),
            Ok(())
        );
        assert_eq!(
            validate_address(Network::Bitcoin, "3J98t1WpEZ73CNmQviecrnyiWrnqRhWNLy"),
            Ok(())
        );
        // Last character changed: the checksum no longer matches.
        assert_eq!(
            validate_address(Network::Bitcoin, "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNb"),
            Err(AddressError::BitcoinChecksum)
        );
        assert_eq!(
            validate_address(Network::Bitcoin, "3J98t1WpEZ73CNmQviecrnyiWrnqRhWNLz"),
            Err(AddressError::BitcoinChecksum)
        );
        // Valid Base58Check with a non-mainnet version byte (0x6f, testnet).
        let testnet = bs58::encode([0x6f_u8; 21]).with_check().into_string();
        assert!(validate_address(Network::Bitcoin, &testnet).is_err());
        // Characters outside the Base58 alphabet.
        assert_eq!(
            validate_address(Network::Bitcoin, "1A1zP1eP5QGefi2DMPTfTL5SLmv7Divf0l"),
            Err(AddressError::BitcoinFormat)
        );
        assert_eq!(
            validate_address(Network::Bitcoin, "nope"),
            Err(AddressError::BitcoinFormat)
        );
    }

    #[test]
    fn solana_32_and_31_bytes() {
        // Token program id and the system program (32 zero bytes).
        for key in [
            "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
            "11111111111111111111111111111111",
        ] {
            assert_eq!(validate_address(Network::Solana, key), Ok(()));
            assert_eq!(validate_contract(Network::Solana, key), Ok(()));
        }
        let thirty_two = bs58::encode([7u8; 32]).into_string();
        assert_eq!(validate_address(Network::Solana, &thirty_two), Ok(()));

        let thirty_one = bs58::encode([7u8; 31]).into_string();
        assert_eq!(
            validate_address(Network::Solana, &thirty_one),
            Err(AddressError::SolanaFormat)
        );
        let thirty_three = bs58::encode([7u8; 33]).into_string();
        assert_eq!(
            validate_address(Network::Solana, &thirty_three),
            Err(AddressError::SolanaFormat)
        );
        assert_eq!(
            validate_address(Network::Solana, "0OIl"),
            Err(AddressError::SolanaFormat)
        );
    }

    #[test]
    fn bitcoin_has_no_contracts() {
        assert_eq!(
            validate_contract(
                Network::Bitcoin,
                "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4"
            ),
            Err(AddressError::NoContracts {
                network: Network::Bitcoin
            })
        );
    }

    #[test]
    fn same_address_rules() {
        let mixed = EIP55_MIXED[0];
        assert!(same_address(
            Network::Arbitrum,
            mixed,
            &mixed.to_ascii_lowercase()
        ));
        assert!(!same_address(Network::Arbitrum, mixed, EIP55_MIXED[1]));
        assert!(same_address(
            Network::Bitcoin,
            "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4",
            "BC1QW508D6QEJXTDG4Y5R3ZARVARY0C5XW7KV8F3T4"
        ));
        assert!(!same_address(
            Network::Bitcoin,
            "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa",
            "1a1zp1ep5qgefi2dmptftl5slmv7divfna"
        ));
        assert!(!same_address(
            Network::Solana,
            "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
            "tokenkegqfezyinwajbnbgkpfxcwubvf9ss623vq5da"
        ));
    }

    #[test]
    fn messages_never_echo_the_address() {
        let samples = [
            (
                Network::Ethereum,
                "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAeD",
            ),
            (Network::Ethereum, "0xnot-an-address"),
            (
                Network::Bitcoin,
                "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t5",
            ),
            (Network::Bitcoin, "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNb"),
            (Network::Solana, "abc"),
        ];
        for (network, address) in samples {
            let error = validate_address(network, address).unwrap_err();
            let text = format!("{error} {error:?}");
            assert!(!text.contains(address), "{text}");
        }
    }
}
