//! Authorization Token structure (draft-22 Section 8.9).
//!
//! The token body is carried inside the AUTHORIZATION_TOKEN message parameter
//! (0x03), whose length prefix is supplied by the parameter encoding.

use crate::{DecodeError, DecodeResult, InvalidData, varint};

pub mod alias_type {
    pub const DELETE: u64 = 0x0;
    pub const REGISTER: u64 = 0x1;
    pub const USE_ALIAS: u64 = 0x2;
    pub const USE_VALUE: u64 = 0x3;
}

/// One Authorization Token structure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub alias_type: u64,
    pub token_alias: Option<u64>,
    pub token_type: Option<u64>,
    pub token_value: Vec<u8>,
}

impl Token {
    pub fn delete(token_alias: u64) -> Self {
        Self {
            alias_type: alias_type::DELETE,
            token_alias: Some(token_alias),
            token_type: None,
            token_value: Vec::new(),
        }
    }

    pub fn register(token_alias: u64, token_type: u64, token_value: &[u8]) -> Self {
        Self {
            alias_type: alias_type::REGISTER,
            token_alias: Some(token_alias),
            token_type: Some(token_type),
            token_value: token_value.to_vec(),
        }
    }

    pub fn use_alias(token_alias: u64) -> Self {
        Self {
            alias_type: alias_type::USE_ALIAS,
            token_alias: Some(token_alias),
            token_type: None,
            token_value: Vec::new(),
        }
    }

    pub fn use_value(token_type: u64, token_value: &[u8]) -> Self {
        Self {
            alias_type: alias_type::USE_VALUE,
            token_alias: None,
            token_type: Some(token_type),
            token_value: token_value.to_vec(),
        }
    }

    /// Encodes the Token structure, without the parameter's length prefix.
    pub fn encode(&self) -> Result<Vec<u8>, InvalidData> {
        let mut out = Vec::new();
        varint::put(&mut out, self.alias_type);
        match self.alias_type {
            alias_type::DELETE | alias_type::USE_ALIAS => {
                varint::put(&mut out, self.token_alias.ok_or(InvalidData)?);
                if !self.token_value.is_empty() {
                    return Err(InvalidData);
                }
            }
            alias_type::REGISTER => {
                varint::put(&mut out, self.token_alias.ok_or(InvalidData)?);
                varint::put(&mut out, self.token_type.ok_or(InvalidData)?);
                out.extend_from_slice(&self.token_value);
            }
            alias_type::USE_VALUE => {
                varint::put(&mut out, self.token_type.ok_or(InvalidData)?);
                out.extend_from_slice(&self.token_value);
            }
            _ => return Err(InvalidData),
        }
        Ok(out)
    }

    /// Decodes a Token structure from the start of `input`. The Token Value
    /// runs to the end of the parameter value, so `consumed` is `input.len()`
    /// for REGISTER and USE_VALUE.
    pub fn parse(input: &[u8]) -> DecodeResult<(Self, usize)> {
        let (alias_type, a) = varint::get(input)?;
        let mut offset = a;
        let token = match alias_type {
            alias_type::DELETE | alias_type::USE_ALIAS => {
                let (token_alias, n) = varint::get(&input[offset..])?;
                offset += n;
                if offset != input.len() {
                    return Err(DecodeError::Invalid);
                }
                Self {
                    alias_type,
                    token_alias: Some(token_alias),
                    token_type: None,
                    token_value: Vec::new(),
                }
            }
            alias_type::REGISTER => {
                let (token_alias, n) = varint::get(&input[offset..])?;
                offset += n;
                let (token_type, m) = varint::get(&input[offset..])?;
                offset += m;
                Self {
                    alias_type,
                    token_alias: Some(token_alias),
                    token_type: Some(token_type),
                    token_value: input[offset..].to_vec(),
                }
            }
            alias_type::USE_VALUE => {
                let (token_type, n) = varint::get(&input[offset..])?;
                offset += n;
                Self {
                    alias_type,
                    token_alias: None,
                    token_type: Some(token_type),
                    token_value: input[offset..].to_vec(),
                }
            }
            _ => return Err(DecodeError::Invalid),
        };
        Ok((token, input.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_and_use_value_roundtrip() {
        let token = Token::register(1, 7, b"secret");
        let bytes = token.encode().unwrap();
        assert_eq!(Token::parse(&bytes).unwrap().0, token);

        let token = Token::use_value(7, b"secret");
        let bytes = token.encode().unwrap();
        assert_eq!(Token::parse(&bytes).unwrap().0, token);
    }

    #[test]
    fn delete_and_use_alias_roundtrip() {
        for token in [Token::delete(3), Token::use_alias(3)] {
            let bytes = token.encode().unwrap();
            assert_eq!(Token::parse(&bytes).unwrap().0, token);
        }
    }

    #[test]
    fn unknown_alias_type_is_rejected() {
        let mut bytes = Vec::new();
        varint::put(&mut bytes, 9);
        assert!(Token::parse(&bytes).is_err());
    }
}
