//! Opening the client control stream and exchanging the MOQT SETUP messages.

use std::fmt;

use moqumoqu::control;

use crate::control::{Message, ReadMessageError, read_message};

#[derive(Debug)]
pub enum SetupError {
    Connection(noq::ConnectionError),
    Write(noq::WriteError),
    Read(ReadMessageError),
    UnexpectedMessage(u64),
}

impl fmt::Display for SetupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connection(error) => write!(formatter, "connection error: {error}"),
            Self::Write(error) => write!(formatter, "failed to send CLIENT_SETUP: {error}"),
            Self::Read(error) => write!(formatter, "failed to read SERVER_SETUP: {error}"),
            Self::UnexpectedMessage(kind) => {
                write!(formatter, "expected SETUP, got message {kind:#x}")
            }
        }
    }
}

impl std::error::Error for SetupError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Connection(error) => Some(error),
            Self::Write(error) => Some(error),
            Self::Read(error) => Some(error),
            Self::UnexpectedMessage(_) => None,
        }
    }
}

/// Client control stream and the server's SETUP message.
///
/// The caller must keep `send` alive for the lifetime of the session.
pub struct ClientControl {
    pub send: noq::SendStream,
    pub recv: noq::RecvStream,
    pub server_setup: Message,
}

/// Sends a CLIENT_SETUP message, accepts the server's control stream, and
/// validates that its first message is SETUP.
pub async fn exchange_setup(
    connection: &noq::Connection,
    client_setup_message: &[u8],
) -> Result<ClientControl, SetupError> {
    let mut send = connection
        .open_uni()
        .await
        .map_err(SetupError::Connection)?;
    send.write_all(client_setup_message)
        .await
        .map_err(SetupError::Write)?;
    let mut recv = connection
        .accept_uni()
        .await
        .map_err(SetupError::Connection)?;
    let server_setup = read_message(&mut recv).await.map_err(SetupError::Read)?;
    if server_setup.kind != control::SETUP {
        return Err(SetupError::UnexpectedMessage(server_setup.kind));
    }
    Ok(ClientControl {
        send,
        recv,
        server_setup,
    })
}
