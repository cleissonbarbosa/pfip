//! The client id and client secret of a Pluggy application.

use std::fmt;

use super::error::PluggyError;
use crate::secret::SecretString;

/// The pair `POST /auth` turns into an API key. Both halves are secrets: `Debug` hides them,
/// and they only leave through the body of the authentication request.
#[derive(Clone, PartialEq, Eq)]
pub struct PluggyCredentials {
    client_id: SecretString,
    client_secret: SecretString,
}

impl PluggyCredentials {
    /// Surrounding whitespace is dropped (a line pasted into the terminal). Either half
    /// empty is [`PluggyError::EmptyCredentials`].
    pub fn new(
        client_id: impl Into<String>,
        client_secret: impl Into<String>,
    ) -> Result<Self, PluggyError> {
        let client_id = SecretString::new(client_id.into().trim());
        let client_secret = SecretString::new(client_secret.into().trim());
        if client_id.is_empty() || client_secret.is_empty() {
            return Err(PluggyError::EmptyCredentials);
        }
        Ok(Self {
            client_id,
            client_secret,
        })
    }

    pub(crate) fn client_id(&self) -> &SecretString {
        &self.client_id
    }

    pub(crate) fn client_secret(&self) -> &SecretString {
        &self.client_secret
    }
}

impl fmt::Debug for PluggyCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluggyCredentials")
            .field("client_id", &self.client_id)
            .field("client_secret", &self.client_secret)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_and_hides() {
        let creds = PluggyCredentials::new(" id-1 \n", "\tsecret-1 ").unwrap();
        assert_eq!(creds.client_id().expose(), "id-1");
        assert_eq!(creds.client_secret().expose(), "secret-1");
        let text = format!("{creds:?}");
        assert!(!text.contains("id-1"));
        assert!(!text.contains("secret-1"));
        assert_eq!(
            PluggyCredentials::new("", "x").unwrap_err(),
            PluggyError::EmptyCredentials
        );
    }
}
