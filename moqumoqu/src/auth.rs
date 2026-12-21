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

/// Token Type used for opaque bearer credentials. The token value is
/// application-defined; policy and rotation live at the relay.
pub const TOKEN_TYPE_BEARER: u64 = 0;

/// Builds an AUTHORIZATION_TOKEN parameter carrying `token` as a bearer
/// `USE_VALUE` token. Empty tokens are rejected so callers do not silently
/// send an unauthenticated request.
pub fn bearer_parameter(
    token: &[u8],
) -> Result<crate::params::Entry, crate::InvalidData> {
    if token.is_empty() {
        return Err(crate::InvalidData);
    }
    let encoded = Token::use_value(TOKEN_TYPE_BEARER, token).encode()?;
    Ok(crate::params::Entry {
        kind: crate::params::AUTHORIZATION_TOKEN,
        value: crate::params::Value::Bytes(encoded),
    })
}

/// Appends a bearer AUTHORIZATION_TOKEN parameter when `token` is non-empty.
/// An empty token means the relay is being used without application auth.
pub fn add_bearer_parameter(
    parameters: &mut Vec<crate::params::Entry>,
    token: &[u8],
) -> Result<(), crate::InvalidData> {
    if token.is_empty() {
        return Ok(());
    }
    parameters.push(bearer_parameter(token)?);
    Ok(())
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

/// Why a Token Alias operation cannot be applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthError {
    DuplicateAlias,
    UnknownAlias,
    CacheFull,
    InvalidToken,
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuthError::DuplicateAlias => {
                f.write_str("authorization token alias is already registered")
            }
            AuthError::UnknownAlias => f.write_str("authorization token alias is not registered"),
            AuthError::CacheFull => f.write_str("authorization token cache is full"),
            AuthError::InvalidToken => f.write_str("invalid authorization token"),
        }
    }
}

impl std::error::Error for AuthError {}

#[derive(Debug, Clone)]
struct CachedToken {
    token_type: u64,
    value: Vec<u8>,
}

/// Session-local Authorization Token Alias cache (Section 8.9).
///
/// `max_size` is the peer's MAX_AUTH_TOKEN_CACHE_SIZE. A value of 0 means
/// aliases are not allowed, while USE_VALUE tokens still work.
#[derive(Debug, Clone)]
pub struct TokenCache {
    max_size: u64,
    used: u64,
    entries: std::collections::BTreeMap<u64, CachedToken>,
}

impl TokenCache {
    pub fn new(max_size: u64) -> Self {
        Self {
            max_size,
            used: 0,
            entries: std::collections::BTreeMap::new(),
        }
    }

    pub fn register(&mut self, alias: u64, token_type: u64, value: &[u8]) -> Result<(), AuthError> {
        if self.entries.contains_key(&alias) {
            return Err(AuthError::DuplicateAlias);
        }
        let size = 16 + value.len() as u64;
        if self.used + size > self.max_size {
            return Err(AuthError::CacheFull);
        }
        self.entries.insert(
            alias,
            CachedToken {
                token_type,
                value: value.to_vec(),
            },
        );
        self.used += size;
        Ok(())
    }

    pub fn delete(&mut self, alias: u64) -> Result<(), AuthError> {
        let entry = self.entries.remove(&alias).ok_or(AuthError::UnknownAlias)?;
        self.used = self.used.saturating_sub(16 + entry.value.len() as u64);
        Ok(())
    }

    pub fn use_alias(&self, alias: u64) -> Result<(u64, &[u8]), AuthError> {
        let entry = self.entries.get(&alias).ok_or(AuthError::UnknownAlias)?;
        Ok((entry.token_type, &entry.value))
    }

    /// Applies a Token structure. DELETE returns `None`; the other Alias Types
    /// return the Token Type and Value to use.
    pub fn resolve(&mut self, token: &Token) -> Result<Option<(u64, Vec<u8>)>, AuthError> {
        match token.alias_type {
            alias_type::DELETE => {
                self.delete(token.token_alias.ok_or(AuthError::InvalidToken)?)?;
                Ok(None)
            }
            alias_type::REGISTER => {
                let alias = token.token_alias.ok_or(AuthError::InvalidToken)?;
                let token_type = token.token_type.ok_or(AuthError::InvalidToken)?;
                self.register(alias, token_type, &token.token_value)?;
                Ok(Some((token_type, token.token_value.clone())))
            }
            alias_type::USE_ALIAS => {
                let alias = token.token_alias.ok_or(AuthError::InvalidToken)?;
                let (token_type, value) = self.use_alias(alias)?;
                Ok(Some((token_type, value.to_vec())))
            }
            alias_type::USE_VALUE => {
                let token_type = token.token_type.ok_or(AuthError::InvalidToken)?;
                Ok(Some((token_type, token.token_value.clone())))
            }
            _ => Err(AuthError::InvalidToken),
        }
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
    fn bearer_parameter_roundtrip_and_rejects_empty() {
        assert_eq!(bearer_parameter(b""), Err(crate::InvalidData));
        let entry = bearer_parameter(b"relay-secret").unwrap();
        assert_eq!(entry.kind, crate::params::AUTHORIZATION_TOKEN);
        let crate::params::Value::Bytes(body) = &entry.value else {
            panic!("token parameter must be bytes");
        };
        let (token, _) = Token::parse(body).unwrap();
        assert_eq!(token.alias_type, alias_type::USE_VALUE);
        assert_eq!(token.token_type, Some(TOKEN_TYPE_BEARER));
        assert_eq!(token.token_value, b"relay-secret");

        let mut parameters = Vec::new();
        add_bearer_parameter(&mut parameters, b"").unwrap();
        assert!(parameters.is_empty());
        add_bearer_parameter(&mut parameters, b"relay-secret").unwrap();
        assert_eq!(parameters, vec![entry]);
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
    #[test]
    fn token_cache_registers_uses_and_deletes_aliases() {
        let mut cache = TokenCache::new(1024);
        cache.register(1, 7, b"secret").unwrap();
        assert_eq!(cache.use_alias(1).unwrap().0, 7);
        assert_eq!(cache.use_alias(1).unwrap().1, b"secret");
        assert_eq!(
            cache.register(1, 7, b"other"),
            Err(AuthError::DuplicateAlias)
        );
        cache.delete(1).unwrap();
        assert_eq!(cache.use_alias(1), Err(AuthError::UnknownAlias));
    }

    #[test]
    fn token_cache_resolves_register_and_use_alias() {
        let mut cache = TokenCache::new(1024);
        let register = Token::register(2, 9, b"value");
        assert_eq!(
            cache.resolve(&register).unwrap(),
            Some((9, b"value".to_vec()))
        );
        let use_alias = Token::use_alias(2);
        assert_eq!(
            cache.resolve(&use_alias).unwrap(),
            Some((9, b"value".to_vec()))
        );
        assert_eq!(cache.resolve(&Token::delete(2)).unwrap(), None);
        assert_eq!(cache.resolve(&use_alias), Err(AuthError::UnknownAlias));
    }

    #[test]
    fn token_cache_enforces_the_size_limit() {
        let mut cache = TokenCache::new(19);
        assert_eq!(cache.register(1, 7, b"four"), Err(AuthError::CacheFull));
        cache.register(1, 7, b"abc").unwrap();
        assert_eq!(cache.register(2, 7, b"a"), Err(AuthError::CacheFull));
        cache.delete(1).unwrap();
        cache.register(2, 7, b"a").unwrap();
    }

    #[test]
    fn use_value_does_not_need_cache_space() {
        let mut cache = TokenCache::new(0);
        let token = Token::use_value(7, b"secret");
        assert_eq!(
            cache.resolve(&token).unwrap(),
            Some((7, b"secret".to_vec()))
        );
        assert_eq!(
            cache.resolve(&Token::use_alias(1)),
            Err(AuthError::UnknownAlias)
        );
    }
}
